from __future__ import annotations

import json
import subprocess
import sys
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
SCRIPT = ROOT / "scripts/check_project_harness.py"


def _run_harness(root: Path, *extra_args: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        [sys.executable, str(SCRIPT), "--root", str(root), *extra_args],
        capture_output=True,
        text=True,
        check=False,
    )


def test_product_repository_satisfies_project_harness_and_has_architecture_map() -> None:
    assert (ROOT / "AGENTS.md").is_file()
    assert ".config/project-harness/ARCHITECTURE_MAP.md" in (ROOT / "AGENTS.md").read_text(
        encoding="utf-8"
    )
    assert (ROOT / ".config/project-harness/ARCHITECTURE_MAP.md").is_file()
    assert (ROOT / ".config/project-harness/baseline.json").is_file()

    result = _run_harness(ROOT)
    assert result.returncode == 0, result.stderr


def test_harness_blocks_new_monoliths_legacy_growth_sprawl_and_upward_ui_imports(
    tmp_path: Path,
) -> None:
    ui_dir = tmp_path / "web/src/components/ui"
    chat_dir = tmp_path / "web/src/pages/chat"
    stores_dir = tmp_path / "web/src/stores"
    ops_dir = tmp_path / "crates/cccc-daemon/src/ops"
    for d in (ui_dir, chat_dir, stores_dir, ops_dir):
        d.mkdir(parents=True)

    (stores_dir / "useUIStore.ts").write_text("export const x = 1;\n", encoding="utf-8")
    (ui_dir / "button.tsx").write_text("export function Button() { return null; }\n", encoding="utf-8")
    (chat_dir / "LegacyMonolith.tsx").write_text("const a = 1;\n" * 620, encoding="utf-8")
    (ops_dir / "worker.rs").write_text("pub fn run() {}\n" * 750, encoding="utf-8")

    init = _run_harness(tmp_path, "--write-baseline")
    assert init.returncode == 0, init.stderr
    assert _run_harness(tmp_path).returncode == 0

    # 1. Adding inline `#[cfg(test)] mod tests` to an oversized Rust file must NOT be penalized.
    (ops_dir / "worker.rs").write_text(
        ("pub fn run() {}\n" * 750) + "\n#[cfg(test)]\nmod tests {\n" + ("    #[test] fn t() {}\n" * 80) + "}\n",
        encoding="utf-8",
    )
    assert _run_harness(tmp_path).returncode == 0

    # 2. Growing production lines of a legacy oversized file by 1 line must fail.
    (chat_dir / "LegacyMonolith.tsx").write_text("const a = 1;\n" * 621, encoding="utf-8")
    grew = _run_harness(tmp_path)
    assert grew.returncode == 1
    assert "LegacyMonolith.tsx: 621 production lines exceeds legacy ratchet ceiling 620" in grew.stderr
    (chat_dir / "LegacyMonolith.tsx").write_text("const a = 1;\n" * 620, encoding="utf-8")

    # 3. Adding a new direct file into a budgeted sprawl directory or exceeding new-file budget fails.
    (chat_dir / "BrandNewBloated.tsx").write_text("export const b = 2;\n" * 505, encoding="utf-8")
    bloated = _run_harness(tmp_path)
    assert bloated.returncode == 1
    assert "BrandNewBloated.tsx: 505 production lines exceeds max file budget 500" in bloated.stderr
    assert "web/src/pages/chat: 2 direct non-test files exceeds directory sprawl ceiling 1" in bloated.stderr
    (chat_dir / "BrandNewBloated.tsx").unlink()

    # 4. Upward import from components/ui into stores/features/pages/services must fail.
    (ui_dir / "button.tsx").write_text(
        'import { x } from "../../stores/useUIStore";\nexport const y = x;\n',
        encoding="utf-8",
    )
    leaked = _run_harness(tmp_path)
    assert leaked.returncode == 1
    assert "web/src/components/ui/button.tsx:1: forbidden upward UI import" in leaked.stderr
    (ui_dir / "button.tsx").write_text("export function Button() { return null; }\n", encoding="utf-8")

    # 5. Tightening the baseline ratchets shrunk legacy files downward and graduates compliant ones.
    (chat_dir / "LegacyMonolith.tsx").write_text("const a = 1;\n" * 420, encoding="utf-8")
    (ops_dir / "worker.rs").write_text("pub fn run() {}\n" * 710, encoding="utf-8")
    tighten = _run_harness(tmp_path, "--tighten-baseline")
    assert tighten.returncode == 0, tighten.stderr
    baseline = json.loads(
        (tmp_path / ".config/project-harness/baseline.json").read_text(encoding="utf-8")
    )
    assert "web/src/pages/chat/LegacyMonolith.tsx" not in baseline["legacy_file_line_ceilings"]
    assert baseline["legacy_file_line_ceilings"]["crates/cccc-daemon/src/ops/worker.rs"] == 710
