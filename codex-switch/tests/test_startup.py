"""Offline Desktop startup regression: fake executables and isolated settings only."""
import json
import os
from pathlib import Path
import queue
import subprocess
import tempfile
import threading

from test_seamless import EXE, ROOT, FAKE, credential


def run():
    with tempfile.TemporaryDirectory(prefix="codex-startup-test-") as temporary:
        base = Path(temporary)

        def environment(name):
            directory = base / name
            home, data = directory / "home", directory / "data"
            home.mkdir(parents=True); data.mkdir()
            auth = json.dumps(credential("synthetic")).encode()
            (home / "auth.json").write_bytes(auth)
            settings = directory / "settings.json"
            settings.write_text("null", encoding="utf-8")
            env = dict(os.environ, CODEX_HOME=str(home), CODEX_SWITCH_DATA_HOME=str(data),
                       CODEX_SWITCH_REAL_CLI=str(FAKE), CODEX_SWITCH_SETTINGS_FILE=str(settings),
                       CODEX_SWITCH_DESKTOP_EXE=str(directory / "missing-desktop.exe"))
            env.pop("CODEX_CLI_PATH", None)
            return env, home, data, settings, auth

        args = ["-c", "features.code_mode_host=true", "app-server", "--analytics-default-enabled",
                "--print-startup-config", "--startup-client-info",
                json.dumps({"name": "codex_desktop", "title": "Desktop fixture", "version": "1"})]
        env, home, data, settings, auth = environment("oneshot")
        for mode in ["", "error", "rpc-error", "missing", "invalid", "empty"]:
            test_env = dict(env, CODEX_SWITCH_FIXTURE_STARTUP=mode)
            for suffix in [[], ["--startup-sign-out"]]:
                direct = subprocess.run([str(FAKE), *args, *suffix], env=test_env,
                                        stdin=subprocess.DEVNULL, capture_output=True, timeout=10)
                proxy = subprocess.run([str(EXE), "bridge-run", *args, *suffix], env=test_env,
                                       stdin=subprocess.DEVNULL, capture_output=True, timeout=10)
                assert (proxy.returncode, proxy.stdout, proxy.stderr) == (
                    direct.returncode, direct.stdout, direct.stderr), (mode, proxy)
                assert not list((data / "bridge/sessions").glob("*.json"))
        print("PASS: one-shot startup/sign-out preserves multiline JSON, errors, stderr and exit codes with closed stdin")

        for index, transport in enumerate([[], ["--listen", "stdio://"], ["--listen=stdio://"]]):
            env, home, data, settings, auth = environment("transport-" + str(index))
            p = subprocess.Popen([str(EXE), "bridge-run", "app-server", *transport], env=env,
                                 stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                 text=True, encoding="utf-8")
            try:
                p.stdin.write(json.dumps({"id": 1, "method": "initialize", "params": {
                    "clientInfo": {"name": "fixture", "version": "1"}}}) + "\n")
                p.stdin.flush()
                messages = queue.Queue()
                threading.Thread(target=lambda: messages.put(p.stdout.readline()), daemon=True).start()
                assert "result" in json.loads(messages.get(timeout=10))
                assert list((data / "bridge/sessions").glob("*.json")), transport
            finally:
                p.stdin.close()
                try: p.wait(timeout=5)
                except subprocess.TimeoutExpired: p.kill(); p.wait()
                p.stdout.close(); p.stderr.close()
        print("PASS: default and both explicit stdio spellings keep the seamless control bridge")

        env, home, data, settings, auth = environment("discovery-failure")
        saved = data / "bridge/install.json"
        for existing in [None, json.dumps({"version": 1, "real_cli": str(FAKE),
                                          "previous_cli_override": None}).encode()]:
            if existing is not None:
                saved.parent.mkdir(parents=True, exist_ok=True); saved.write_bytes(existing)
            before = settings.read_bytes()
            p = subprocess.run([str(EXE), "connect-seamless"], env=env,
                               capture_output=True, timeout=15)
            assert p.returncode != 0
            assert settings.read_bytes() == before, "failed setup left a user CLI override"
            assert (saved.read_bytes() if saved.exists() else None) == existing
            assert (home / "auth.json").read_bytes() == auth
        print("PASS: failed Desktop discovery restores previous settings and installation without changing auth")

        env, home, data, settings, auth = environment("launch-failure")
        env["CODEX_SWITCH_DESKTOP_EXE"] = str(ROOT / "target/debug/examples/fake_desktop.exe")
        env["CODEX_SWITCH_FIXTURE_DESKTOP_EXIT"] = "1"
        before = settings.read_bytes()
        p = subprocess.run([str(EXE), "connect-seamless"], env=env,
                           capture_output=True, timeout=50)
        assert p.returncode != 0
        assert (home / "startup-checks.jsonl").exists(), "preflight did not succeed before launch failure"
        assert settings.read_bytes() == before
        assert not (data / "bridge/install.json").exists()
        assert (home / "auth.json").read_bytes() == auth
        assert len((home / "desktop-launches.jsonl").read_text(encoding="utf-8").splitlines()) == 1
        print("PASS: Desktop exit after successful preflight restores settings without a restart loop")

        # An existing normal fake Desktop must survive a failed policy preflight.
        # The executable path is exact and no real Desktop discovery is allowed.
        desktop = ROOT / "target/debug/examples/fake_desktop.exe"
        for mode in ["error", "rpc-error", "missing", "invalid", "empty", "oversize", "slow"]:
            env, home, data, settings, auth = environment("preflight-" + mode)
            env["CODEX_SWITCH_DESKTOP_EXE"] = str(desktop)
            parent = subprocess.Popen([str(desktop)], env=env, stdout=subprocess.DEVNULL,
                                      stderr=subprocess.DEVNULL)
            try:
                import time
                for _ in range(100):
                    if (home / "desktop-launches.jsonl").exists(): break
                    time.sleep(.02)
                before = (home / "desktop-launches.jsonl").read_bytes()
                p = subprocess.run([str(EXE), "connect-seamless"],
                                   env=dict(env, CODEX_SWITCH_FIXTURE_STARTUP=mode),
                                   capture_output=True, timeout=45)
                assert p.returncode != 0
                assert parent.poll() is None, "preflight failure stopped the running Desktop"
                assert (home / "desktop-launches.jsonl").read_bytes() == before
                assert json.loads(settings.read_text(encoding="utf-8")) is None
                assert not (data / "bridge/install.json").exists()
                assert (home / "auth.json").read_bytes() == auth
            finally:
                from fixture_process import stop_fixture
                # This fixture was deliberately launched without a bridge. Its
                # child is terminated using a verified parent process tree.
                subprocess.run(["taskkill", "/PID", str(parent.pid), "/T", "/F"],
                               capture_output=True)
                stop_fixture(parent.pid, base, [desktop])
                parent.wait(timeout=5)
        print("PASS: rejected, malformed, empty, oversized and timed-out startup checks preserve the running fake Desktop")

        # Simulate another writer after this attempt has installed its override.
        # A failed attempt must not roll back that writer's newer values.
        env, home, data, settings, auth = environment("external-writer")
        env["CODEX_SWITCH_DESKTOP_EXE"] = str(desktop)
        p = subprocess.Popen([str(EXE), "connect-seamless"],
                             env=dict(env, CODEX_SWITCH_FIXTURE_STARTUP="error"),
                             stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        saved = data / "bridge/install.json"
        try:
            import time
            for _ in range(1000):
                if (home / "startup-checks.jsonl").exists(): break
                assert p.poll() is None, "setup failed before preflight"
                time.sleep(.005)
            else: raise AssertionError("preflight did not start")
            external_setting = json.dumps(str(base / "external-cli.exe")).encode()
            external_config = b'{"externalWriter":true}'
            settings.write_bytes(external_setting)
            saved.write_bytes(external_config)
            p.communicate(timeout=10)
            assert p.returncode != 0
            assert settings.read_bytes() == external_setting
            assert saved.read_bytes() == external_config
            assert (home / "auth.json").read_bytes() == auth
        finally:
            if p.poll() is None: p.kill(); p.wait()
        print("PASS: rollback preserves settings and installation changed by another writer")


if __name__ == "__main__":
    run()
