"""Runtime discovery regression: isolated LOCALAPPDATA, fake EXEs and credentials only.
Build: cargo build --offline --bin codex-switch --examples
"""
import json
import os
from pathlib import Path
import shutil
import subprocess
import socket
from fixture_process import stop_fixture
import tempfile
import time

from test_seamless import EXE, ROOT, FAKE, credential

DESKTOP = ROOT / "target/debug/examples/fake_desktop.exe"
HELPERS = ["codex-code-mode-host.exe", "codex-command-runner.exe", "codex-windows-sandbox-setup.exe"]


def run():
    with tempfile.TemporaryDirectory(prefix="codex-runtime-test-") as temporary:
        base = Path(temporary)
        home, data, local = base / "home", base / "data", base / "local"
        home.mkdir(); data.mkdir(); local.mkdir()
        auth = json.dumps(credential("synthetic")).encode()
        (home / "auth.json").write_bytes(auth)
        settings = base / "settings.json"
        settings.write_text("null")
        bin_dir = local / "OpenAI/Codex/bin"
        full, partial = bin_dir / "opaque-full", bin_dir / "opaque-newer"
        for directory in [full, partial]:
            directory.mkdir(parents=True)
        good = full / "codex.exe"
        bad = partial / "codex.exe"
        shutil.copyfile(FAKE, good)
        # If this invalid candidate is ever launched, the command cannot pass.
        bad.write_bytes(b"incomplete runtime must never execute")
        for helper in HELPERS:
            (full / helper).write_bytes(b"fixture helper placeholder")
        os.utime(good, (1000000000, 1000000000))
        os.utime(bad, (1900000000, 1900000000))
        system32 = Path(os.environ["SystemRoot"]) / "System32"
        env = dict(os.environ, LOCALAPPDATA=str(local), CODEX_HOME=str(home),
                   CODEX_SWITCH_DATA_HOME=str(data), CODEX_SWITCH_SETTINGS_FILE=str(settings),
                   CODEX_SWITCH_DESKTOP_EXE=str(DESKTOP),
                   PATH=os.pathsep.join([str(partial), str(system32), str(system32 / "WindowsPowerShell/v1.0")]))
        for key in ["CODEX_CLI_PATH", "CODEX_SWITCH_REAL_CLI"]:
            env.pop(key, None)
        installation = data / "bridge/install.json"
        installation.parent.mkdir(parents=True)

        def saved(path, previous=None):
            installation.write_text(json.dumps({"version": 1, "real_cli": str(path),
                                                "previous_cli_override": previous}))

        def cli(*args, extra=None, ok=True):
            p = subprocess.run([str(EXE), *args], env=dict(env, **(extra or {})),
                               capture_output=True, text=True, encoding="utf-8", timeout=45)
            assert (p.returncode == 0) == ok, (args, p.stdout, p.stderr)
            assert (home / "auth.json").read_bytes() == auth
            return p


        # Auto discovery and every cached/override branch must reject the newer
        # incomplete runtime, including when PATH points straight at it.
        for cached in [bad, bin_dir / "deleted" / "codex.exe"]:
            for previous in [None, str(cached)]:
                saved(cached, previous)
                assert "fake-codex" in cli("bridge-run", "--version").stdout
        assert "fake-codex" in cli("bridge-run", "--version", extra={"CODEX_SWITCH_REAL_CLI": str(bad)}).stdout
        print("PASS: discovery/proxy skip newer incomplete runtime; stale cached and saved override paths rediscover")

        # Exercise actual bridge installation via the isolated fake Desktop.
        saved(bad)
        try:
            for cached in [bad, bin_dir / "deleted" / "codex.exe"]:
                for previous in [None, str(cached)]:
                    saved(cached, previous)
                    cli("connect-seamless")
                    assert Path(json.loads(installation.read_text())["real_cli"]) == good
            print("PASS: install.json is repaired to the complete runtime before fake Desktop launch")
        finally:
            # Desktop activation can outlive its launcher. Kill the exact fake
            # bridge tree from this fixture's private descriptors as well.
            for descriptor in (data / "bridge/sessions").glob("*.json"):
                session = json.loads(descriptor.read_text())
                with socket.create_connection(("127.0.0.1", session["port"]), timeout=3) as stream:
                    stream.sendall((json.dumps({"capability": session["capability"], "method": "status"}) + "\n").encode())
                    status = json.loads(stream.makefile().readline())
                stop_fixture(status["result"]["backendPid"], base)
                stop_fixture(session["proxy_pid"], base)
            log = home / "desktop-launches.jsonl"
            if log.exists():
                for line in log.read_text().splitlines():
                    stop_fixture(json.loads(line)["pid"], base, [DESKTOP])
                time.sleep(.4)

        # Each helper is independently mandatory, not merely code-mode-host.
        for helper in HELPERS:
            component = full / helper
            component.unlink()
            saved(bad)
            p = cli("bridge-run", "--version", ok=False)
            assert helper in p.stderr and "不完整" in p.stderr, p.stderr
            component.write_bytes(b"fixture helper placeholder")

        shutil.rmtree(full)
        saved(bad)
        # Keep a normal fake client running while discovery fails. Failure must
        # not stop/relaunch it or change settings, installation or auth files.
        parent = subprocess.Popen([str(FAKE), "app-server"], env=env, stdin=subprocess.PIPE,
                                  stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            log = home / "desktop-launches.jsonl"
            time.sleep(.1)
            assert parent.poll() is None
            before = {p: p.read_bytes() for p in [settings, installation, log]}
            for _ in range(2):
                p = cli("connect-seamless", ok=False)
                assert HELPERS[0] in p.stderr and "未改动" in p.stderr, p.stderr
                assert parent.poll() is None
                assert all(p.read_bytes() == content for p, content in before.items())
            cli("bridge-run", "--version", ok=False)
            print("PASS: no complete runtime fails explicitly; no incomplete launch, restart, config or auth changes")
        finally:
            parent.kill()
            parent.wait(timeout=10)
            parent.stdin.close()
            time.sleep(.4)

        # Independent explicit CLI / fixture / PATH executable do not need helpers.
        standalone = base / "standalone/codex.exe"
        standalone.parent.mkdir()
        shutil.copyfile(FAKE, standalone)
        for extra in [{"CODEX_SWITCH_REAL_CLI": str(FAKE)}, {"CODEX_SWITCH_REAL_CLI": str(standalone)},
                      {"PATH": str(standalone.parent)}]:
            assert "fake-codex" in cli("bridge-run", "--version", extra=extra).stdout
        saved(standalone, str(standalone))
        assert "fake-codex" in cli("bridge-run", "--version").stdout
        saved(standalone)
        assert "fake-codex" in cli("bridge-run", "--version").stdout
        saved(bad)
        cli("bridge-run", "--version", extra={"CODEX_SWITCH_REAL_CLI": str(base / "missing.exe")}, ok=False)
        print("PASS: explicit standalone CLI, saved standalone override, PATH CLI and fixtures stay compatible")


if __name__ == "__main__":
    run()
