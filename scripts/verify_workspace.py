"""Exercise the shared folder contract on macOS, Linux and Windows."""

import json
import os
import re
import subprocess
import sys
import tempfile
import time
from contextlib import contextmanager
from http.client import HTTPConnection
from pathlib import Path

DEFAULT = Path("target/debug", "cccc.exe" if os.name == "nt" else "cccc")
SEED = {
    "src/example.txt": b"original\n",
    "empty.txt": b"",
    "docs/示例.bin": b"\x00\xff\r\n",
    "vendor/shared-lib/src/lib.rs": b"pub fn fixture() {}\n",
}


def wait_for(description, check):
    deadline = time.monotonic() + 60
    while time.monotonic() < deadline:
        result = check()
        if result:
            return result
        time.sleep(0.3)
    raise TimeoutError(description)


def environment(root):
    keys = ("PATH", "SystemRoot", "SystemDrive", "WINDIR", "COMSPEC", "PATHEXT", "ProgramFiles")
    env = {k: os.environ[k] for k in keys if k in os.environ}
    env.update(HOME=str(root), USERPROFILE=str(root), CCCC_HOME=str(root / "c"),
               TEMP=str(root), TMP=str(root), TMPDIR=str(root), GIT_CONFIG_NOSYSTEM="1")

    if os.name == "nt":
        # Windows resolves both known folders during HomeLayout startup,
        # including when the application's own home is explicitly set.
        for key, child in (("APPDATA", "Roaming"), ("LOCALAPPDATA", "Local")):
            folder = root / "AppData" / child
            folder.mkdir(parents=True, exist_ok=True)
            env[key] = str(folder)
        for key in ("USERNAME", "USERDOMAIN", "COMPUTERNAME", "ProgramData", "ProgramW6432"):
            if key in os.environ:
                env[key] = os.environ[key]
    return env


@contextmanager
def instance(root):
    root.mkdir()
    env = environment(root)

    def cli(*args):
        return json.loads(subprocess.check_output([BINARY, *args], env=env, cwd=root, timeout=30))

    home = subprocess.check_output([BINARY, "home"], cwd=root, env=env, timeout=30,
                                   encoding="utf-8").strip()
    if Path(home).resolve() != (root / "c").resolve():
        raise RuntimeError("Test instance selected an unexpected home")

    log = root / "server.log"
    with log.open("wb") as output:
        web = subprocess.Popen([BINARY, "web", "--host", "127.0.0.1", "--port", "0"],
                               cwd=root, env=env, stdin=subprocess.DEVNULL, stdout=output, stderr=output)

    def ready():
        if web.poll() is not None:
            # Only before authentication or the first invitation. Never dump
            # a running instance's logs, environment or credentials.
            details = []
            for source in (log, root / "c/daemon/ccccd.log"):
                if source.is_file():
                    for line in source.read_text(errors="replace").splitlines()[-12:]:
                        if re.search(r"error:|panicked|overflow|failed|denied", line, re.I):
                            if not re.search(r"key|token|secret|password|bearer", line, re.I):
                                details.append(line[:300])
            code = web.returncode & 0xffffffff
            raise RuntimeError(f"Isolated web server exited (0x{code:08x}): {details}")
        return re.search(r"http://127\.0\.0\.1:([1-9]\d*)", log.read_text(errors="replace"))

    headers = {"Content-Type": "application/json"}

    def post(route, **fields):
        connection = HTTPConnection("127.0.0.1", port, timeout=75)
        try:
            connection.request("POST", "/api/v1/" + route, json.dumps(fields), headers)
            data = json.load(connection.getresponse())
        finally:
            connection.close()
        if not data["ok"]:
            raise RuntimeError(fields.get("action", route) + ": " + data["error"]["message"])
        return data["result"]

    try:
        port = int(wait_for("web startup", ready)[1])
        bootstrap = (root / "c/web_bootstrap_token").read_text().strip()
        result = post("access-tokens", user_id="tester", is_admin=True, bootstrap_token=bootstrap)
        headers["Authorization"] = "Bearer " + result["access_token"]["token"]
        yield cli, lambda action, **fields: post("shared-groups", action=action, **fields)
    finally:
        if web.poll() is None:
            try:
                subprocess.run([BINARY, "daemon", "stop"], cwd=root, env=env, timeout=15,
                               stdout=subprocess.DEVNULL)
                web.wait(timeout=5)
            except subprocess.TimeoutExpired:
                web.kill()
                web.wait()


def contents(folder):
    return {p.relative_to(folder).as_posix(): p.read_bytes() for p in folder.rglob("*")
            if p.is_file() and ".cccc" not in p.parts}


def run(root):
    project = root / "source"
    for name, content in SEED.items():
        file = project / name
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_bytes(content)
    for args in (["init", "-q"], ["add", "."], ["commit", "-qm", "fixture"]):
        subprocess.run(["git", "-c", "core.autocrlf=false", "-c", "user.name=Test",
                        "-c", "user.email=test@example.invalid", "-c", "commit.gpgsign=false", *args],
                       cwd=project, env=environment(root), check=True)
    with instance(root / "owner") as (owner, host), instance(root / "member") as (member, peer):
        group = owner("attach", project)["group_id"]
        owner("shared", "share", group, "--name", "alice")

        def invite():
            try:
                return host("invite", group_id=group)["key"]
            except RuntimeError as error:
                if "endpoint is still starting" not in str(error):
                    raise

        key = wait_for("shared group endpoint", invite)
        local = peer("join", key=key, name="bob")["group_id"]

        def status(side):
            return side("folder_status", group_id=group if side is host else local)

        def person(side):
            return next((Path(f["path"]) for f in status(side)["folders"] if f["agent"] == "user"), None)

        ours = wait_for("owner's folder", lambda: person(host))
        theirs = wait_for("member's folder", lambda: person(peer))
        wait_for("project on the member's computer", lambda: contents(theirs) == SEED)
        replica = member("group", "show", local)["group"]
        scope = next(s for s in replica["scopes"] if s["scope_key"] == replica["active_scope_key"])
        if not theirs.samefile(scope["url"]):
            raise AssertionError("The shared folder must be the new Group's working directory")

        def agent(cli, group_id, actor):
            # It waits for input, so it keeps running: a stopped agent is never asked to merge.
            cli("actor", "add", actor, "--group", group_id, "--runtime", "custom",
                "--command", "git hash-object --stdin")
            cli("actor", "start", actor, "--group", group_id)

            def current():
                doc = cli("group", "show", group_id)["group"]
                key = next(a for a in doc["actors"] if a["id"] == actor).get("default_scope_key")
                return next((Path(s["url"]) for s in doc["scopes"] if s["scope_key"] == key), None)
            return wait_for("folder for " + actor, current)

        alice, bob = agent(owner, group, "alice-dev"), agent(member, local, "bob-dev")
        everyone = [ours, theirs, alice, bob]
        expected = dict(SEED)

        def agree(description):
            wait_for(description, lambda: all(contents(folder) == expected for folder in everyone))

        agree("same files in all folders")

        # Edits on both computers at once, in different places
        (alice / "empty.txt").write_bytes(b"from alice\n")
        (bob / "src/new.txt").write_bytes(b"from bob\n")
        expected.update({"empty.txt": b"from alice\n", "src/new.txt": b"from bob\n"})
        agree("edits of both members")
        (bob / "src/new.txt").unlink()
        del expected["src/new.txt"]
        agree("a deletion")

        # The same line on both computers: one conflict, and the same files everywhere
        (alice / "src/example.txt").write_bytes(b"alice\n")
        (bob / "src/example.txt").write_bytes(b"bob\n")
        wait_for("one conflict on both sides", lambda: all(len(status(s)["conflicts"]) == 1 for s in (host, peer)))
        wait_for("equal folders during a conflict",
                 lambda: len({(f / "src/example.txt").read_bytes() for f in everyone}) == 1)

        # An agent gets both versions, and its result reaches everyone
        def copies():
            return next((p.parent for f in (alice, bob) for p in f.glob(".cccc/conflicts/*/README.md")), None)

        work = wait_for("copies for an agent", copies)
        result = b"".join(sorted((work / name).read_bytes() for name in ("current", "other")))
        if result != b"alice\nbob\n" or (work / "base").read_bytes() != SEED["src/example.txt"]:
            raise AssertionError("The agent did not get both versions")
        (work / "merged").write_bytes(result)
        expected["src/example.txt"] = result
        agree("the agent's merged file")
        wait_for("no conflict left", lambda: not any(status(s)["conflicts"] for s in (host, peer)))

        # Private files stay on their computer
        (theirs / ".env").write_bytes(b"private\n")
        (theirs / "marker.txt").write_bytes(b"later\n")
        expected["marker.txt"] = b"later\n"
        everyone.remove(theirs)
        agree("the save after a private file, without that file")
        everyone.append(theirs)

        kept = {folder: contents(folder) for folder in everyone}
        peer("leave", group_id=local)
        host("stop_sharing", group_id=group)
        time.sleep(5)
        for folder, files in kept.items():
            changed = {name for name, _ in contents(folder).items() ^ files.items()}
            if changed:
                raise AssertionError(f"Leaving changed {folder.name}: {sorted(changed)}")
        if any((project / name).read_bytes() != content for name, content in SEED.items()):
            raise AssertionError("Original project was changed")


if __name__ == "__main__":
    BINARY = (Path(sys.argv[1]) if len(sys.argv) > 1 else DEFAULT).resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="ws-", dir=None if os.name == "nt" else "/tmp") as tmp:
        run(Path(tmp).resolve())
    print("OK: automatic merge, deletions, conflicts, private files and folders kept after leaving")
