"""Reset-credit RPC regression with an isolated fake app-server only."""
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
TARGET = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target"))
FAKE = TARGET / "debug/examples/fake_reset_credit.exe"
HARNESS = TARGET / "debug/examples/reset_credit_transport.exe"


def run():
    scenarios = ["reset", "already", "nothing", "no-credit", "unknown", "rejected"]
    expected = ["Reset", "AlreadyRedeemed", "NothingToReset", "NoCredit"]
    with tempfile.TemporaryDirectory(prefix="codex-reset-credit-test-") as temporary:
        homes = []
        for index, scenario in enumerate(scenarios):
            home = Path(temporary) / f"profile-{index}"
            home.mkdir()
            (home / "fixture.json").write_text(json.dumps({"scenario": scenario}), encoding="utf-8")
            homes.append(home)
        process = subprocess.run(
            [str(HARNESS), str(FAKE), *map(str, homes)],
            capture_output=True,
            text=True,
            encoding="utf-8",
            timeout=30,
        )
        assert process.returncode == 0, (process.stdout, process.stderr)
        results = [json.loads(line) for line in process.stdout.splitlines()]
        assert [item["result"]["Ok"] if isinstance(item["result"], dict) and "Ok" in item["result"] else item["result"] for item in results[:4]] == expected, results
        for index, item in enumerate(results[4:], start=4):
            assert isinstance(item["result"], dict) and "Err" in item["result"], (index, item)

        keys = []
        for index, home in enumerate(homes):
            records = [
                json.loads(line)
                for log in home.glob("reset-transport-*.jsonl")
                for line in log.read_text(encoding="utf-8").splitlines()
            ]
            assert [entry["method"] for entry in records] == [
                "initialize",
                "account/rateLimitResetCredit/consume",
            ], records
            params = records[1]["params"]
            key = params["idempotencyKey"]
            assert re.fullmatch(r"[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}", key), params
            assert "creditId" not in params, params
            keys.append(key)
        assert len(set(keys)) == len(keys), keys
    print("PASS: reset outcomes, one-shot mutation, idempotency keys, and no credit-detail lookup")


if __name__ == "__main__":
    run()
