"""Bridge survives its launcher exiting while its client transport stays open."""
import ctypes
import json
import os
from pathlib import Path
import queue
import shutil
import subprocess
import sys
import tempfile
import threading
import time

from fixture_process import stop_fixture
from test_seamless import EXE, PROXY, Fixture


def run():
    with tempfile.TemporaryDirectory(prefix="codex-launcher-test-") as temporary:
        base = Path(temporary)
        f = Fixture(base / "fixture")
        try:
            directory = f.data / "bridge/sessions"
            duplicate = directory / "duplicate.json"
            shutil.copyfile(directory / (str(f.p.pid) + ".json"), duplicate)
            try:
                assert len(json.loads(f.cli("seamless-status"))["sessions"]) == 1
            finally:
                duplicate.unlink()
            pid_file, exit_file = base / "pid", base / "exit"
            command = [str(PROXY), *([] if PROXY.stem == "codex-switch-bridge" else ["bridge-run"]),
                       "app-server", "--stdio"]
            launcher = subprocess.Popen([sys.executable, "-B", str(Path(__file__).resolve()),
                "--launcher", str(pid_file), str(exit_file), *command], env=f.env,
                stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                text=True, encoding="utf-8", bufsize=1)
            lines = queue.Queue()
            reader = threading.Thread(target=lambda: [lines.put(line) for line in launcher.stdout], daemon=True)
            reader.start()
            pid = None
            kernel = ctypes.WinDLL("kernel32", use_last_error=True)
            kernel.OpenProcess.restype = ctypes.c_void_p
            kernel.WaitForSingleObject.argtypes = [ctypes.c_void_p, ctypes.c_ulong]
            kernel.CloseHandle.argtypes = [ctypes.c_void_p]
            handle = None
            try:
                for _ in range(200):
                    if pid_file.exists(): break
                    time.sleep(.02)
                pid = int(pid_file.read_text())
                handle = kernel.OpenProcess(0x100000, False, pid)
                assert handle
                launcher.stdin.write(json.dumps({"id":"init", "method":"initialize", "params":{
                    "clientInfo":{"name":"launcher_fixture", "version":"1"}}}) + "\n")
                launcher.stdin.flush()
                assert json.loads(lines.get(timeout=10))["id"] == "init"
                exit_file.touch()
                launcher.wait(timeout=5)
                launcher.stdin.write(json.dumps({"id":"ping", "method":"test/ping", "params":{}}) + "\n")
                launcher.stdin.flush()
                assert json.loads(lines.get(timeout=10))["result"]["pong"]
                sessions = json.loads(f.cli("seamless-status"))["sessions"]
                assert any(s["proxyPid"] == pid and s["ready"] for s in sessions)
                f.cli("switch", "b", ok=False)
                assert f.active() == "a"
                print("PASS: launcher exit preserves a live bridge; multiple backends fail closed")
            finally:
                exit_file.touch()
                if launcher.poll() is None: launcher.kill()
                launcher.wait(timeout=5)
                launcher.stdin.close()
                if handle and kernel.WaitForSingleObject(handle, 5000) != 0:
                    stop_fixture(pid, base, [EXE, PROXY])
                if handle:
                    kernel.CloseHandle(handle)
                reader.join(timeout=5)
                launcher.stdout.close()
                launcher.stderr.close()
        finally:
            f.close()


if __name__ == "__main__":
    if len(sys.argv) > 1 and sys.argv[1] == "--launcher":
        child = subprocess.Popen(sys.argv[4:], stdin=sys.stdin, stdout=sys.stdout, stderr=sys.stderr)
        Path(sys.argv[2]).write_text(str(child.pid))
        while not Path(sys.argv[3]).exists(): time.sleep(.03)
        os._exit(0)
    else:
        run()
