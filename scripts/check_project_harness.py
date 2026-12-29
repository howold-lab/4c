#!/usr/bin/env python3
"""Enforce 4C's Project Harness guardrails against unchecked AI file bloat and layer leaks.

Checks enforced:
1. File production line budgets & one-way ratchets:
   - New frontend source files (`web/src/**/*.{ts,tsx,css}` excluding tests/d.ts): <= 500 lines.
   - New Rust source files (`crates/**/*.rs` excluding tests/vendor/bindings, measured before any
     trailing top-level `#[cfg(test)] mod ...` block): <= 700 lines.
   - Legacy oversized files listed in `.config/project-harness/baseline.json` cannot grow by even
     1 line (ratchet: shrink-only).
2. Directory direct-file sprawl ceilings on high-density directories.
3. Frontend UI layer purity: `web/src/components/ui/**` must never import upward from
   `stores/`, `features/`, `pages/`, or `services/`.
"""

from __future__ import annotations

import argparse
import json
from pathlib import Path
import re
import sys

DEFAULT_BASELINE_REL = Path(".config/project-harness/baseline.json")
MAX_WEB_SOURCE_LINES = 500
MAX_RUST_SOURCE_LINES = 700

WATCHED_SPRAWL_DIRS = (
    "crates/cccc-daemon/src/ops",
    "web/src/components",
    "web/src/components/messageBubble",
    "web/src/components/modals",
    "web/src/pages/chat",
)

FORBIDDEN_UI_TARGETS = ("stores", "features", "pages", "services")
IMPORT_SPEC_RE = re.compile(
    r"""(?:from\s+["']([^"']+)["']|import\s*\(\s*["']([^"']+)["']\s*\))"""
)
RUST_CFG_TEST_RE = re.compile(r"^#\[\s*cfg\s*\(\s*test\s*\)\s*\]\s*$")
RUST_MOD_DECL_RE = re.compile(r"^(?:pub(?:\([^)]*\))?\s+)?mod\s+[A-Za-z_][A-Za-z0-9_]*\s*\{")


def is_web_production_source(rel_posix: str) -> bool:
    if not rel_posix.startswith("web/src/"):
        return False
    if "/__tests__/" in rel_posix or rel_posix.endswith(".d.ts"):
        return False
    name = rel_posix.rsplit("/", 1)[-1]
    if ".test." in name or ".spec." in name:
        return False
    return name.endswith((".ts", ".tsx", ".css"))


def is_rust_production_source(rel_posix: str) -> bool:
    if not rel_posix.startswith("crates/") or not rel_posix.endswith(".rs"):
        return False
    if rel_posix.startswith(("crates/third-party/", "crates/cccc-client-core/bindings/")):
        return False
    if "/tests/" in rel_posix or "/benches/" in rel_posix:
        return False
    name = rel_posix.rsplit("/", 1)[-1]
    return not (name == "tests.rs" or name.endswith("_tests.rs"))


def count_rust_production_lines(text: str) -> int:
    """Count lines preceding a trailing top-level `#[cfg(test)] mod ...` block so adding unit tests
    at the bottom of a module is never penalized as production bloat."""
    lines = text.splitlines()
    for idx, line in enumerate(lines):
        if RUST_CFG_TEST_RE.match(line):
            lookahead = idx + 1
            while lookahead < len(lines) and (
                not lines[lookahead].strip()
                or lines[lookahead].lstrip().startswith(("//", "#["))
            ):
                lookahead += 1
            if lookahead < len(lines) and RUST_MOD_DECL_RE.match(lines[lookahead]):
                end = idx
                while end > 0 and not lines[end - 1].strip():
                    end -= 1
                return end
    return len(lines)


def measure_production_file_lines(root: Path) -> dict[str, tuple[int, int]]:
    """Return `{rel_posix: (production_lines, default_budget)}` for all watched source files."""
    measured: dict[str, tuple[int, int]] = {}
    web_src = root / "web/src"
    if web_src.is_dir():
        for path in sorted(web_src.rglob("*")):
            if not path.is_file():
                continue
            rel = path.relative_to(root).as_posix()
            if is_web_production_source(rel):
                count = len(path.read_text(encoding="utf-8").splitlines())
                measured[rel] = (count, MAX_WEB_SOURCE_LINES)

    crates_dir = root / "crates"
    if crates_dir.is_dir():
        for path in sorted(crates_dir.rglob("*.rs")):
            if not path.is_file():
                continue
            rel = path.relative_to(root).as_posix()
            if is_rust_production_source(rel):
                count = count_rust_production_lines(path.read_text(encoding="utf-8"))
                measured[rel] = (count, MAX_RUST_SOURCE_LINES)
    return measured


def measure_directory_direct_files(root: Path, watched_dirs: tuple[str, ...]) -> dict[str, int]:
    counts: dict[str, int] = {}
    for rel_dir in watched_dirs:
        directory = root / rel_dir
        if not directory.is_dir():
            continue
        total = 0
        for child in directory.iterdir():
            if not child.is_file():
                continue
            rel = child.relative_to(root).as_posix()
            if is_web_production_source(rel) or is_rust_production_source(rel):
                total += 1
        counts[rel_dir] = total
    return counts


def check_ui_layer_imports(root: Path) -> list[str]:
    ui_dir = root / "web/src/components/ui"
    if not ui_dir.is_dir():
        return []
    web_src = (root / "web/src").resolve()
    forbidden_roots = {
        name: (web_src / name).resolve() for name in FORBIDDEN_UI_TARGETS
    }
    errors: list[str] = []
    for path in sorted(ui_dir.rglob("*")):
        if not path.is_file() or path.suffix not in {".ts", ".tsx"}:
            continue
        rel = path.relative_to(root).as_posix()
        if not is_web_production_source(rel):
            continue
        for lineno, line in enumerate(path.read_text(encoding="utf-8").splitlines(), start=1):
            stripped = line.lstrip()
            if stripped.startswith("//"):
                continue
            for match in IMPORT_SPEC_RE.finditer(line):
                spec = match.group(1) or match.group(2) or ""
                if not spec:
                    continue
                hit_layer: str | None = None
                if spec.startswith("."):
                    resolved = (path.parent / spec).resolve()
                    for layer, layer_root in forbidden_roots.items():
                        if resolved == layer_root or layer_root in resolved.parents:
                            hit_layer = layer
                            break
                else:
                    normalized = spec.lstrip("@~/")
                    for layer in FORBIDDEN_UI_TARGETS:
                        if normalized == layer or normalized.startswith(f"{layer}/"):
                            hit_layer = layer
                            break
                if hit_layer:
                    errors.append(
                        f"{rel}:{lineno}: forbidden upward UI import '{spec}' -> web/src/{hit_layer}"
                    )
    return errors


def build_baseline_payload(root: Path) -> dict[str, object]:
    measured = measure_production_file_lines(root)
    legacy = {
        rel: lines
        for rel, (lines, limit) in sorted(measured.items())
        if lines > limit
    }
    dir_counts = measure_directory_direct_files(root, WATCHED_SPRAWL_DIRS)
    return {
        "max_web_source_lines": MAX_WEB_SOURCE_LINES,
        "max_rust_source_lines": MAX_RUST_SOURCE_LINES,
        "directory_direct_file_ceilings": dict(sorted(dir_counts.items())),
        "legacy_file_line_ceilings": legacy,
    }


def check_repo(root: Path, baseline_path: Path | None = None) -> list[str]:
    bpath = baseline_path or (root / DEFAULT_BASELINE_REL)
    if not bpath.is_file():
        return [f"Missing project harness baseline file: {bpath}"]

    baseline = json.loads(bpath.read_text(encoding="utf-8"))
    web_limit = int(baseline.get("max_web_source_lines", MAX_WEB_SOURCE_LINES))
    rust_limit = int(baseline.get("max_rust_source_lines", MAX_RUST_SOURCE_LINES))
    legacy_ceilings: dict[str, int] = {
        k: int(v) for k, v in (baseline.get("legacy_file_line_ceilings") or {}).items()
    }
    dir_ceilings: dict[str, int] = {
        k: int(v) for k, v in (baseline.get("directory_direct_file_ceilings") or {}).items()
    }

    errors: list[str] = []
    measured = measure_production_file_lines(root)
    for rel, (lines, _) in sorted(measured.items()):
        limit = web_limit if rel.startswith("web/") else rust_limit
        if rel in legacy_ceilings:
            ceiling = legacy_ceilings[rel]
            if lines > ceiling:
                errors.append(
                    f"{rel}: {lines} production lines exceeds legacy ratchet ceiling {ceiling} "
                    f"(extract a cohesive submodule instead of growing this monolith)"
                )
        elif lines > limit:
            errors.append(
                f"{rel}: {lines} production lines exceeds max file budget {limit} "
                f"(split responsibilities into smaller focused modules)"
            )

    dir_counts = measure_directory_direct_files(root, tuple(dir_ceilings.keys()))
    for rel_dir, actual in sorted(dir_counts.items()):
        ceiling = dir_ceilings[rel_dir]
        if actual > ceiling:
            errors.append(
                f"{rel_dir}: {actual} direct non-test files exceeds directory sprawl ceiling "
                f"{ceiling} (reuse an existing module or organize into a domain subfolder)"
            )

    errors.extend(check_ui_layer_imports(root))
    return errors


def tighten_baseline(root: Path, baseline_path: Path) -> bool:
    baseline = json.loads(baseline_path.read_text(encoding="utf-8"))
    web_limit = int(baseline.get("max_web_source_lines", MAX_WEB_SOURCE_LINES))
    rust_limit = int(baseline.get("max_rust_source_lines", MAX_RUST_SOURCE_LINES))
    old_legacy: dict[str, int] = {
        k: int(v) for k, v in (baseline.get("legacy_file_line_ceilings") or {}).items()
    }
    old_dirs: dict[str, int] = {
        k: int(v) for k, v in (baseline.get("directory_direct_file_ceilings") or {}).items()
    }

    measured = measure_production_file_lines(root)
    new_legacy: dict[str, int] = {}
    for rel, old_ceiling in sorted(old_legacy.items()):
        if rel not in measured:
            continue
        actual, _ = measured[rel]
        limit = web_limit if rel.startswith("web/") else rust_limit
        tightened = min(old_ceiling, actual)
        if tightened > limit:
            new_legacy[rel] = tightened

    dir_counts = measure_directory_direct_files(root, tuple(old_dirs.keys()))
    new_dirs = {
        rel_dir: min(old_ceiling, dir_counts.get(rel_dir, old_ceiling))
        for rel_dir, old_ceiling in sorted(old_dirs.items())
    }

    updated = {
        "max_web_source_lines": web_limit,
        "max_rust_source_lines": rust_limit,
        "directory_direct_file_ceilings": new_dirs,
        "legacy_file_line_ceilings": new_legacy,
    }
    changed = updated != baseline
    if changed:
        baseline_path.parent.mkdir(parents=True, exist_ok=True)
        baseline_path.write_text(
            json.dumps(updated, indent=2, ensure_ascii=False) + "\n", encoding="utf-8"
        )
    return changed


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parents[1])
    parser.add_argument("--baseline", type=Path, default=None)
    parser.add_argument(
        "--write-baseline",
        action="store_true",
        help="Write the initial baseline snapshot from current repository measurements.",
    )
    parser.add_argument(
        "--tighten-baseline",
        action="store_true",
        help="Ratchet ceilings downward where files or directories have shrunk (never loosens).",
    )
    args = parser.parse_args()
    root = args.root.resolve()
    bpath = (args.baseline or (root / DEFAULT_BASELINE_REL)).resolve()

    if args.write_baseline:
        payload = build_baseline_payload(root)
        bpath.parent.mkdir(parents=True, exist_ok=True)
        bpath.write_text(json.dumps(payload, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
        print(f"Wrote project harness baseline to {bpath}")
        return 0

    if args.tighten_baseline:
        errors = check_repo(root, bpath)
        if errors:
            print("\n".join(errors), file=sys.stderr)
            return 1
        changed = tighten_baseline(root, bpath)
        print("Tightened project harness baseline." if changed else "Baseline already at minimum.")
        return 0

    errors = check_repo(root, bpath)
    if errors:
        print(
            "Project Harness check failed (see .config/project-harness/ARCHITECTURE_MAP.md):\n"
            + "\n".join(f"  - {err}" for err in errors),
            file=sys.stderr,
        )
        return 1
    print("OK: Project Harness file budgets, directory sprawl, and UI layer boundaries")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
