"""Check packaging version updates in temporary projects, without building/running any EXE."""
from pathlib import Path
import shutil
import subprocess
import tempfile
import tomllib


ROOT = Path(__file__).resolve().parents[1]


def run(project, fail=False, version=None):
    # Override Cargo only in this child PowerShell. The fixture EXE is inert bytes.
    command = (
        "function cargo { $global:LASTEXITCODE = "
        + ("1" if fail else "0")
        + " }; & './package.ps1'"
    )
    if version is not None:
        command += " -Version " + version
    return subprocess.run(
        ["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", command],
        cwd=project, capture_output=True, timeout=30,
    )


def main():
    with tempfile.TemporaryDirectory(prefix="codex-package-test-") as folder:
        project = Path(folder) / "project"
        project.mkdir()
        shutil.copy2(ROOT / "package.ps1", project / "package.ps1")
        manifest = project / "Cargo.toml"
        lock = project / "Cargo.lock"
        description = "个人版 Codex 账号切换器（Windows）"
        manifest.write_text(
            f'[package]\nname = "codex-switch"\nversion = "0.4.37"\ndescription = "{description}"\n'
            '[dependencies]\nanyhow = "1"\n', encoding="utf-8",
        )
        lock.write_text(
            'version = 4\n\n[[package]]\nname = "codex-switch"\nversion = "0.4.37"\n'
            '\n[[package]]\nname = "anyhow"\nversion = "1.0.104"\n', encoding="utf-8",
        )
        built = project / "target/release/codex-switch.exe"
        built.parent.mkdir(parents=True)
        built.write_bytes(b"inert packaging fixture; never execute")
        for version in ["0.4.38", "0.4.39"]:
            result = run(project)
            assert result.returncode == 0, result.stderr
            cargo = tomllib.loads(manifest.read_text(encoding="utf-8"))
            packages = tomllib.loads(lock.read_text(encoding="utf-8"))["package"]
            assert cargo["package"]["version"] == version
            assert cargo["package"]["description"] == description
            assert packages[0]["version"] == version
            assert packages[1]["version"] == "1.0.104"
            assert (project.parent / f"Codex切号-{version}.exe").read_bytes() == built.read_bytes()
        previous = (manifest.read_bytes(), lock.read_bytes())
        result = run(project, fail=True)
        assert result.returncode != 0
        assert (manifest.read_bytes(), lock.read_bytes()) == previous
        assert not (project.parent / "Codex切号-0.4.40.exe").exists()
        result = run(project, version="0.5.26")
        assert result.returncode == 0, result.stderr
        assert tomllib.loads(manifest.read_text(encoding="utf-8"))["package"]["version"] == "0.5.26"
        assert tomllib.loads(lock.read_text(encoding="utf-8"))["package"][0]["version"] == "0.5.26"
        assert (project.parent / "Codex切号-0.5.26.exe").read_bytes() == built.read_bytes()
        assert run(project).returncode == 0
        assert tomllib.loads(manifest.read_text(encoding="utf-8"))["package"]["version"] == "0.5.27"
        lock.write_text(lock.read_text(encoding="utf-8").replace('"0.5.27"', '"0.4.1"'), encoding="utf-8")
        previous = (manifest.read_bytes(), lock.read_bytes())
        assert run(project).returncode != 0
        assert (manifest.read_bytes(), lock.read_bytes()) == previous
    print("PASS: patch increments, UTF-8 preserved, lock synchronized, dependencies unchanged, failed package rolls back")


if __name__ == "__main__":
    main()
