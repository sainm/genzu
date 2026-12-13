"""Cold-restore a partially generated Run using the extracted native package."""
import hashlib
import json
import os
import shutil
import subprocess
import sys
import tempfile
from contextlib import contextmanager
from pathlib import Path
from zipfile import ZipFile

from smoke import call


def stop(process, tree=False):
    if process.poll() is None:
        if tree and os.name == "nt":
            # cmd is the launcher; stop its known disposable child as well.
            subprocess.run(["taskkill", "/T", "/F", "/PID", str(process.pid)],
                           timeout=10, stdout=subprocess.DEVNULL, check=True)
        else:
            process.terminate()
    process.wait(timeout=10)
    if process.stdout:
        process.stdout.close()
    if process.stdin:
        process.stdin.close()


@contextmanager
def running(directory, data):
    launcher = ["cmd.exe", "/d", "/c", "start.cmd"] if os.name == "nt" else ["sh", "start.sh"]
    process = subprocess.Popen(
        launcher, cwd=directory, text=True, stdout=subprocess.PIPE, stdin=subprocess.DEVNULL,
        env={**os.environ, "GENZU_DATA_DIR": str(data), "GENZU_PORT": "0"},
    )
    try:
        base = process.stdout.readline().strip().removeprefix("Genzu: ")
        assert base.startswith("http://127.0.0.1:"), base
        yield base
    finally:
        stop(process, tree=True)


@contextmanager
def agent_socket(setup, run_id):
    agent = subprocess.Popen(
        [setup["command"], *setup["args"]],
        env={**os.environ, **setup["env"], "GENZU_RUN_ID": run_id},
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8",
    )
    sequence = 0

    def rpc(method, params, notification=False):
        nonlocal sequence
        sequence += 1
        msg = {"jsonrpc": "2.0", "method": method, "params": params}
        if not notification:
            msg["id"] = sequence
        print(json.dumps(msg), file=agent.stdin, flush=True)
        if notification:
            return None
        result = json.loads(agent.stdout.readline())
        assert result.get("id") == sequence and "error" not in result, result
        return result["result"]

    try:
        rpc("initialize", {"protocolVersion": "2025-11-25", "capabilities": {},
                           "clientInfo": {"name": "package-smoke", "version": "2"}})
        rpc("notifications/initialized", {}, notification=True)

        def tool(name, **arguments):
            result = rpc("tools/call", {"name": name, "arguments": {"runId": run_id, **arguments}})
            assert not result.get("isError"), result
            return result["structuredContent"]

        yield tool
    finally:
        stop(agent)


def main(package):
    expected, name = package.with_suffix(".zip.sha256").read_text(encoding="ascii").split()
    assert name == package.name
    assert hashlib.sha256(package.read_bytes()).hexdigest() == expected
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp) / "Genzu 配置"
        root.mkdir()
        with ZipFile(package.resolve()) as archive:
            archive.extractall(root)
        if os.name != "nt":
            # Some ZIP extractors do not restore Unix mode bits. The launcher,
            # not this regression test, must make the private copy runnable.
            (root / "genzu").chmod(0o600)
        prefix = "/api/v1/projects/workspace"
        data = root / "記録 元"
        restored = root / "記録 復元"
        with running(root, data) as base:
            if os.name != "nt":
                assert (root / "genzu").stat().st_mode & 0o777 == 0o700
            assert b"/assets/" in call(base, "/")
            snapshot = call(base, prefix+"/snapshots", {"files": [{
                "sourceSetId": "app", "relativePath": "注文/Order.java", "text": "class Order {}\n"
            }], "excluded": []})
            bid = snapshot["snapshotId"]
            source = {"sourceId": snapshot["files"][0]["sourceId"], "startLine": 1, "endLine": 1}
            read = prefix+"/snapshots/"+bid+"/read"
            proof = call(base, read, source)
            body = {"snapshotId": bid, "target": "注文", "idempotencyKey": "legacy"}
            old = call(base, prefix+"/runs", body)
            assert call(base, prefix+"/runs/"+old["runId"]+"/coverage")["studioRequired"]
            run = call(base, prefix+"/runs", {**body, "idempotencyKey": "managed", "studio": {}})
            path = prefix+"/runs/"+run["runId"]
            call(base, path+"/generation", {"sourceSetIds": []})
            setup = call(base, "/api/v1/local-agent/setup")
            with agent_socket(setup, run["runId"]) as tool:
                claim = tool("genzu_claim_generation_unit")
                unit = claim["unit"]
                assert unit["profileId"] == "implementation_map", unit
                e = tool("genzu_read_source", **source)["evidence"]
                assert e["evidenceId"] == proof["evidenceId"]
                tool("genzu_complete_generation_unit", result={
                    "unitId": unit["unitId"], "leaseId": claim["leaseId"], "statements": [{
                        "id": "native-proof", "profileId": unit["profileId"], "sectionId": "構成",
                        "text": "注文の実装", "status": "observed",
                        "sourceRefs": [{**source, "side": "implementation", "evidenceId": e["evidenceId"]}],
                    }],
                })
            plan = call(base, path+"/generation")
            assert plan["units"][0]["status"] == "completed", plan
        shutil.copytree(data, restored)
        with running(root, restored) as base:
            assert call(base, path) == run
            assert call(base, path+"/generation") == plan
            assert call(base, read, source) == proof
            setup = call(base, "/api/v1/local-agent/setup")
            assert Path(setup["env"]["GENZU_DATA_DIR"]) == restored
            with agent_socket(setup, run["runId"]) as tool:
                result = tool("genzu_resume", snapshotId=bid)
                assert result["nextAction"] == "claim_next" and result["completed"] == 1, result
                next_unit = tool("genzu_claim_generation_unit")["unit"]
                assert next_unit["unitId"] != unit["unitId"], next_unit
    print("Passed: native package, Japanese path, strict delivery, fixed evidence, cold restore after submission and MCP continuation.")


if __name__ == "__main__":
    main(Path(sys.argv[1]))
