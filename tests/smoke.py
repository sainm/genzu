"""Exercise the built Rust server and React entry point over real loopback HTTP."""
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import urllib.error
import urllib.request

ROOT = Path(__file__).resolve().parents[1]
BINARY = ROOT / "server/target/debug" / ("genzu.exe" if os.name == "nt" else "genzu")
PROJECT = "/api/v1/projects/fixture"


def start(directory):
    proc = subprocess.Popen(
        [str(BINARY)], cwd=ROOT, stdout=subprocess.PIPE, text=True,
        env={**os.environ, "GENZU_PORT": "0", "GENZU_DATA_DIR": directory},
    )
    return proc


def call(base, path, data=None, *, status=200, headers=None):
    settings = {"X-Genzu-Local": "1", "Content-Type": "application/json"}
    settings.update(headers or {})
    req = urllib.request.Request(
        base + path, data=None if data is None else json.dumps(data).encode(),
        headers=settings,
    )
    try:
        response = urllib.request.urlopen(req, timeout=5)
    except urllib.error.HTTPError as error:
        response = error
    with response:
        assert response.status == status, (path, response.status, status)
        body = response.read()
        return json.loads(body) if "application/json" in response.headers["Content-Type"] else body


def stop(proc):
    proc.terminate()
    proc.wait(timeout=5)
    proc.stdout.close()


def main():
    with tempfile.TemporaryDirectory() as tmp:
        proc = start(tmp)
        try:
            url = proc.stdout.readline().strip().removeprefix("Genzu: ")
            assert url.startswith("http://127.0.0.1:")
            home = call(url, "/").decode()
            assert "Genzu" in home
            asset = re.search(r'src="(/assets/[^"]+\.js)"', home)
            assert asset and len(call(url, asset[1])) > 1000
            call(url, "/api/v1/health", headers={"Origin":"https://other.example"}, status=403)
            call(url, "/api/v1/health", headers={"Host":"other.example"}, status=403)
            call(url, "/api/v1/health", headers={"X-Genzu-Local":"0"}, status=403)
            assert call(url, "/api/v1/health") == {"status":"ok","stage":"non_ai_workbench"}

            f = {"sourceSetId": "business", "relativePath": "注文.md", "text": "業務条件\r\n出荷できない\r\n"}
            g = {"sourceSetId": "implementation", "relativePath": "注文.md", "text": "処理\n出荷条件\n"}
            path = PROJECT + "/snapshots"
            call(url, path, {"files": [{**f,"relativePath":"../secret"}]},status=422)
            call(url, path, {"files": [f,f]},status=422)
            snap = call(url, path, {"files":[f,g]})
            assert len(snap["files"]) == 2 and snap["files"][0]["sourceId"] != snap["files"][1]["sourceId"]
            assert call(url, path, {"files":[g,f]}) == snap, "manifest must be order independent"
            rejected = {"sourceSetId": "business", "relativePath": "old.xls", "reason": "unsupported"}
            v2 = call(url, path, {"files":[f,g], "excluded":[rejected]})
            assert call(url, path, {"files":[g,f], "excluded":[rejected]}) == v2
            assert v2["snapshotId"] != snap["snapshotId"]
            assert call(url, path + "/" + v2["snapshotId"])["excluded"] == [rejected]
            assert call(url, path + "/" + v2["snapshotId"] + "/search", {"query":"only in workbook"})["excludedCount"] == 1
            assert "excluded" not in call(url, path + "/" + snap["snapshotId"])
            call(url, path, {"files":[f,g], "excluded":[{**rejected,"relativePath":f["relativePath"]}]}, status=422)
            sid = snap["snapshotId"]
            evidence_path = path + "/" + sid + "/read"
            req = {"sourceId":snap["files"][0]["sourceId"],"startLine":2,"endLine":2}
            e = call(url, evidence_path, req)
            assert e["excerpt"] == "出荷できない"
            assert e["excerptHash"] == hashlib.sha256(e["excerpt"].encode()).hexdigest()
            call(url, evidence_path, {**req, "endLine":3},status=422)
            call(url, evidence_path.replace("fixture","other"), req,status=404)
            search = call(url, path + "/" + sid + "/search", {"query":"出荷","limit":1})
            assert search["status"] == "matched" and search["truncated"] and len(search["hits"]) == 1
            assert call(url, path + "/" + sid + "/search", {"query":"not present"})["status"] == "no_match"
            new = call(url, path, {"files":[{**f,"text":"業務条件\n出荷できる\n"},g]})
            assert new["snapshotId"] != sid and call(url, evidence_path, req) == e

            new_run = {"snapshotId":sid,"target":"出荷条件","idempotencyKey":"try-001"}
            run = call(url, PROJECT + "/runs", new_run)
            assert run["state"] == "scope_frozen" and call(url, PROJECT + "/runs", new_run) == run
            call(url, PROJECT + "/runs", {**new_run,"target":"別対象"},status=409)
            run_path = PROJECT + "/runs/" + run["runId"]
            assert call(url, run_path) == run
        finally:
            stop(proc)
        proc = start(tmp)
        try:
            url = proc.stdout.readline().strip().removeprefix("Genzu: ")
            assert call(url, evidence_path, req) == e
            assert call(url, run_path) == run
            path = Path(tmp) / "fixture" / "blobs" / snap["files"][0]["contentHash"]
            path.unlink()
            err = call(url, evidence_path, req, status=503)
            assert err["code"] == "source_unavailable"
        finally:
            stop(proc)
    print("Passed: React entry, loopback guard, multi-source intake, immutable snapshot, search, evidence, idempotent Run, restart and missing-source state.")


if __name__ == "__main__":
    main()
