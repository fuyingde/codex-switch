"""Readiness is not restart permission. Uses only a fake backend and loopback status."""
import json
import socket
import tempfile
import threading
import time

from test_seamless import Fixture, ROOT


def run():
    with tempfile.TemporaryDirectory(prefix="codex-readiness-test-") as directory:
        fixture = Fixture(directory)
        listener = socket.socket()
        listener.bind(("127.0.0.1", 0))
        listener.listen()
        listener.settimeout(.2)
        stopped = threading.Event()
        ready_at = [float("inf")]

        def serve():
            while not stopped.is_set():
                try:
                    stream, _ = listener.accept()
                except socket.timeout:
                    continue
                except OSError:
                    break
                with stream:
                    stream.settimeout(2)
                    try:
                        request = json.loads(stream.makefile("rb").readline())
                        assert request["method"] == "status"
                        stream.sendall((json.dumps({"ok": True, "result": {
                            "ready": time.monotonic() >= ready_at[0], "protocol": 1,
                            "activeTurns": 0, "proxyPid": fixture.p.pid,
                        }}) + "\n").encode())
                    except OSError:
                        pass

        server = threading.Thread(target=serve, daemon=True)
        descriptor = fixture.data / "bridge/sessions" / f"{fixture.p.pid}.json"
        original = descriptor.read_bytes()
        altered = json.loads(original)
        altered["port"] = listener.getsockname()[1]
        fixture.env["CODEX_SWITCH_DESKTOP_EXE"] = str(ROOT / "target/debug/examples/fake_desktop.exe")
        try:
            descriptor.write_text(json.dumps(altered), encoding="utf-8")
            server.start()
            before_auth = (fixture.home / "auth.json").read_bytes()
            before_index = (fixture.data / "index.json").read_bytes()
            fixture.cli("connect-seamless", ok=False)
            assert fixture.p.poll() is None
            assert not (fixture.home / "desktop-launches.jsonl").exists()
            assert not (fixture.data / "bridge/install.json").exists()
            assert (fixture.home / "auth.json").read_bytes() == before_auth
            assert (fixture.data / "index.json").read_bytes() == before_index
            print("PASS: responsive ready=false preserves the running backend, settings and auth; no restart")
            ready_at[0] = time.monotonic() + 1
            fixture.cli("connect-seamless")
            assert fixture.p.poll() is None
            assert not (fixture.home / "desktop-launches.jsonl").exists()
            assert (fixture.home / "auth.json").read_bytes() == before_auth
            print("PASS: initialization that becomes ready is reused without a client restart")
        finally:
            descriptor.write_bytes(original)
            stopped.set()
            listener.close()
            if server.is_alive():
                server.join(timeout=3)
            fixture.close()


if __name__ == "__main__":
    run()
