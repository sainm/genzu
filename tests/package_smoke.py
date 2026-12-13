"""Start an extracted Linux distribution, restore a cold backup and verify the same Run."""
import json
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

from smoke import call


def start(directory, data):
    process = subprocess.Popen(["sh", "start.sh"], cwd=directory, text=True, stdout=subprocess.PIPE,
                               env={**os.environ, "GENZU_DATA_DIR": str(data), "GENZU_PORT": "0"})
    base = process.stdout.readline().strip().removeprefix("Genzu: ")
    assert base.startswith("http://127.0.0.1:")
    return process, base


def main(package):
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        subprocess.run(["unzip", "-q", str(package.resolve()), "-d", str(root)], check=True)
        prefix = "/api/v1/projects/workspace"
        proc, base = start(root, root / "data")
        try:
            assert b"/assets/" in call(base, "/")
            snapshot = call(base, prefix+"/snapshots", {"files": [{
                "sourceSetId": "app", "relativePath": "Order.java", "text": "class Order {}\n"
            }], "excluded": []})
            body = {"snapshotId": snapshot["snapshotId"], "target": "注文", "idempotencyKey": "legacy"}
            old = call(base, prefix+"/runs", body)
            assert call(base, prefix+"/runs/"+old["runId"]+"/coverage")["studioRequired"]
            run = call(base, prefix+"/runs", {**body, "idempotencyKey": "managed", "studio": {}})
            path = prefix+"/runs/"+run["runId"]
            plan = call(base, path+"/generation", {"sourceSetIds": []})
        finally:
            proc.terminate()
            proc.wait(timeout=10)
        shutil.copytree(root/"data", root/"restore")
        proc, base = start(root, root/"restore")
        try:
            assert call(base, path) == run
            assert call(base, path+"/generation") == plan
            setup = call(base, "/api/v1/local-agent/setup")
            assert Path(setup["env"]["GENZU_DATA_DIR"]) == root/"restore"
            agent = subprocess.Popen([setup["command"], *setup["args"]], env={**os.environ, **setup["env"],
                                     "GENZU_RUN_ID": run["runId"]}, stdin=subprocess.PIPE,
                                     stdout=subprocess.PIPE, text=True)
            try:
                def rpc(method, params, request_id=None):
                    msg = {"jsonrpc": "2.0", "method": method, "params": params}
                    if request_id:
                        msg["id"] = request_id
                    print(json.dumps(msg), file=agent.stdin, flush=True)
                    if request_id:
                        return json.loads(agent.stdout.readline())["result"]
                rpc("initialize", {"protocolVersion": "2025-11-25", "capabilities": {},
                                   "clientInfo": {"name": "package-smoke", "version": "1"}}, 1)
                rpc("notifications/initialized", {})
                result = rpc("tools/call", {"name": "genzu_resume", "arguments": {
                    "runId": run["runId"], "snapshotId": snapshot["snapshotId"]}}, 2)
                assert result["structuredContent"]["nextAction"] == "claim_next", result
            finally:
                agent.terminate()
                agent.wait(timeout=10)
        finally:
            proc.terminate()
            proc.wait(timeout=10)
    print("Passed: packaged Web, strict delivery, cold restore, generation plan and MCP resume.")


if __name__ == "__main__":
    main(Path(sys.argv[1]))
