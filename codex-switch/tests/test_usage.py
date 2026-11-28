"""Quota regression: actual reader/pool/RPC with fake processes only. No real credentials/network.
Build first: cargo build --offline --examples
Run: python -B tests/test_usage.py
"""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time
ROOT = Path(__file__).resolve().parents[1]
TARGET = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target"))
FAKE = TARGET / "debug/examples/fake_usage.exe"
HARNESS = TARGET / "debug/examples/usage_transport.exe"

def run():
    with tempfile.TemporaryDirectory(prefix="codex-usage-test-") as temporary:
        base = Path(temporary)
        data = base / "data"
        data.mkdir()
        homes = []
        scenarios = ["slow-init"] + ["healthy"] * 15 + ["transient", "legacy", "auth", "stale-catalog", "free", "free-no-quota", "plus", "pro", "team", "prolite", "all-windows"]
        for i, scenario in enumerate(scenarios):
            home = data / "profiles" / f"profile-{i}"
            home.mkdir(parents=True)
            (home / "fixture.json").write_text(json.dumps({"scenario":scenario,"used":i}))
            # Harmless model metadata; fixture never reads credentials or network.
            (home / "models_cache.json").write_text(json.dumps({"models":[{"slug":"synthetic"}]}))
            homes.append(home)
        for limit in [1, 5, 16]:
            before = time.monotonic()
            p = subprocess.run([str(HARNESS), str(FAKE), str(limit), *map(str,homes)],
                capture_output=True, text=True, encoding="utf-8", timeout=30)
            assert p.returncode == 0, (p.stdout,p.stderr)
            output = list(map(json.loads,p.stdout.splitlines()))
            if limit > 1:
                assert output[0]["id"] != "0", "slow initialize blocked unrelated profiles"
            results = {int(v["id"]):v for v in output}
            assert len(results) == len(homes), p.stdout
            for i, result in results.items():
                if scenarios[i] == "auth":
                    assert "401 Unauthorized" in result["error"], result
                elif scenarios[i] == "free":
                    assert result["five"] == 100-i and result["weekly"] is None and result["plan"] == "free", result
                    assert len(result["windows"]) == 1 and result["windows"][0]["minutes"] == 300, result
                elif scenarios[i] == "free-no-quota":
                    assert result["five"] is None and result["weekly"] is None and result["plan"] == "free", result
                    assert result["windows"] == [], result
                elif scenarios[i] in ("plus", "pro", "team", "prolite"):
                    assert result["plan"] == scenarios[i], result
                elif scenarios[i] == "all-windows":
                    assert result["plan"] == "free", result
                    assert {(w["limit"],w["minutes"],w["remaining"]) for w in result["windows"] if w["minutes"] is not None} == {
                        ("Codex",60,75),("Codex",240,60),("Workspace",4320,90)
                    }, result
                    assert {(w["limit"],w["period"],w["remaining"],w["detail"]) for w in result["windows"] if w["period"] is not None} == {
                        ("Codex","用量上限",68,"已用 8000 / 25000"),("Codex","Credits",None,"12.50 credits")
                    }, result
                else:
                    assert result["five"] == 100-i and result["weekly"] == 70 and result["resets"] == 2 and result["plan"] is None, result
            events=[]
            for i,home in enumerate(homes):
                calls=[]
                logs=list(home.glob("transport-*.jsonl"))
                for log in logs:
                    records=[json.loads(s) for s in log.read_text().splitlines()]
                    calls += [(log,r) for r in records if r['event']=='start' and r['method']=='account/rateLimits/read']
                    events += [(r['time'],1 if r['event']=='start' else -1) for r in records if r['method']=='account/rateLimits/read']
                    init=[r for r in records if r['method']=='initialize' and r['event']=='start']
                    assert len(init)==1, records
                    assert init[0]['catalog']==(scenarios[i]!='stale-catalog')
                expected=2 if scenarios[i] in ('transient','legacy') else 1
                assert len(calls)==expected,(i,calls)
                if expected==2:
                    assert calls[0][0]==calls[1][0], 'retry should reuse the initialized child'
                for log in logs: log.unlink()
            active=peak=0
            for _,delta in sorted(events):
                active+=delta; peak=max(peak,active)
            assert active==0 and peak<=limit, (limit,peak)
            if limit>1: assert peak>1, 'quota requests were accidentally serialized'
            print(f'PASS: {limit} slots, {len(homes)} actual child/RPC reads, peak {peak}; {time.monotonic()-before:.2f}s')
        executable = os.environ.get("CODEX_SWITCH_TEST_EXE")
        if executable:
            (data / "index.json").write_text(json.dumps({"version":1,"accounts":[
                {"id":f"profile-{i}","email":f"synthetic-{i}@example.com","added_at":1}
                for i in range(len(homes))]}))
            active = base / "active"
            active.mkdir()
            env = dict(os.environ, CODEX_SWITCH_DATA_HOME=str(data), CODEX_HOME=str(active),
                       CODEX_CLI_PATH=str(FAKE))
            p = subprocess.run([executable,"usage"],env=env,capture_output=True,
                               text=True,encoding="utf-8",timeout=30)
            assert p.returncode==0,(p.stdout,p.stderr)
            assert p.stdout.count("额度读取失败")==1,p.stdout
            assert "401 Unauthorized" in p.stdout,p.stdout
            for i, scenario in enumerate(scenarios):
                block = p.stdout.split(f"synthetic-{i}@example.com\n", 1)[1].split("\n\n", 1)[0]
                if scenario == "auth":
                    assert "额度读取失败" in block, block
                    assert "重置卡:" not in block, block
                else:
                    expected = "—" if scenario in ("free", "free-no-quota", "all-windows") else "2"
                    assert f"重置卡: {expected}张" in block, (scenario, block)
            print('PASS: packaged EXE reads the same synthetic profiles through fake RPC only')
        print('PASS: no reset detail lookup; cached catalog; one transient retry; legacy and stale catalog fallback; no auth retry')

if __name__ == '__main__': run()
