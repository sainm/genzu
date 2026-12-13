#!/usr/bin/env python3
"""Prepare the blind sample or mechanically check a Genzu export. Standard library only."""
import argparse
import csv
import hashlib
import http.client
import io
import json
import re
import subprocess
import sys
import zipfile
from pathlib import Path

PIN = "d38a623de7ee6dfa9e052cd9c8de5a34613c77fd"
ROOT = "samples/shirube/"
SOURCE_COUNT = 109
BOOKS = {"business-spec.md", "business-spec.xlsx", "technical-design.md", "technical-design.xlsx"}
PATHS = re.compile(
    r"(?:pom\.xml|db/h2/(?:ddl|seed)\.sql|shirube-(?:domain|web)/(?:pom\.xml|"
    r"src/main/java/[\w/]+\.java|src/main/resources/[\w./-]+\.(?:html|css|js|properties|sql|xml)))"
)


def require(condition, why):
    if not condition:
        raise ValueError(why)


def digest(data):
    return hashlib.sha256(data).hexdigest()


def names(archive):
    paths = [entry.filename for entry in archive.infolist() if not entry.is_dir()]
    require(len(paths) == len(set(paths)), "ZIP contains duplicate paths")
    return set(paths)


def allow_source(path):
    return (path.startswith(ROOT) and all(part not in {"", ".", ".."} for part in path.split("/"))
            and PATHS.fullmatch(path.removeprefix(ROOT)) is not None)


def suite_bytes():
    return (Path(__file__).resolve().parents[1] / "eval" / "shirube-blind.json").read_bytes().replace(b"\r\n", b"\n")


def verify_scope(source, files):
    # Compare all paths AND contents, independent of archive compression/timestamps.
    ledger = json.loads(suite_bytes())
    require(ledger["sampleCommit"] == PIN, "Benchmark sample pin changed")
    require(len(files) == SOURCE_COUNT and all(map(allow_source, files)), "Source-only allowlist mismatch")
    manifest = "".join(f"{name}\0{digest(source.read(name))}\n" for name in sorted(files))
    require(digest(manifest.encode()) == ledger["sourceManifestSha256"], "Input does not match pinned source bytes")
    for scenario in ledger["scenarios"]:
        for branch in scenario["checks"]:
            for proof in branch["proofs"]:
                matches = [name for name in files if name.endswith("/" + proof["path"])]
                require(len(matches) == 1 and proof["contains"].encode() in source.read(matches[0]),
                        f"Reviewer reference is missing or ambiguous: {branch['id']}")


def prepare(repo, dest):
    seed = subprocess.check_output(["git", "-C", str(repo), "archive", "--format=zip", PIN, ROOT])
    with zipfile.ZipFile(io.BytesIO(seed)) as source:
        keep = sorted(x for x in names(source) if allow_source(x))
        verify_scope(source, keep)
        require(ROOT + "pom.xml" in keep and ROOT + "db/h2/ddl.sql" in keep, "Pinned sample incomplete")
        require(any(x.endswith("publication.html") for x in keep), "Expected publication screen not found")
        with dest.open("xb") as target, zipfile.ZipFile(target, "w", zipfile.ZIP_DEFLATED) as out:
            for name in keep:
                out.writestr(zipfile.ZipInfo(name, (2000, 1, 1, 0, 0, 0)), source.read(name),
                            compress_type=zipfile.ZIP_DEFLATED)
    print(json.dumps({"mode": "source-only", "sampleCommit": PIN, "files": len(keep),
                      "zipSha256": digest(dest.read_bytes())}))


def rows(archive, file):
    return list(csv.DictReader(io.StringIO(archive.read(file).decode("utf-8-sig"), newline="")))


def check(source_path, package_path, expected_run, expected_snapshot):
    with zipfile.ZipFile(source_path) as source, zipfile.ZipFile(package_path) as book:
        included, emitted = names(source), names(book)
        verify_scope(source, included)
        require(BOOKS <= emitted, "Both Markdown and XLSX editions must be present")
        manifest = json.loads(book.read("delivery-manifest.json"))
        require(manifest["schemaVersion"] == "genzu.handoff.v2", "Unsupported delivery schema")
        kind = manifest["outputKind"]
        require(kind in {"draft", "limited", "formal", "handoff"}, f"Unsupported output kind: {kind}")
        run, snap = manifest["runId"], manifest["snapshotId"]
        require(not expected_run or run == expected_run, "Export belongs to a different Run")
        require(not expected_snapshot or snap == expected_snapshot, "Export has a different Snapshot")
        receipts = manifest["files"]
        declared = {row["path"] for row in receipts}
        require(len(declared) == len(receipts) and emitted == declared | {"delivery-manifest.json"},
                "Manifest and ZIP members disagree")
        for row in receipts:
            data = book.read(row["path"])
            require(len(data) == row["size"] and digest(data) == row["sha256"],
                    f"Artifact has changed: {row['path']}")
        registered, evidence = rows(book, "source-register.csv"), rows(book, "evidence.csv")
        require(registered and evidence, "The source and evidence ledgers must not be empty")
        sources = {}
        for row in registered:
            path, source_id = row["相対パス"], row["資料 ID"]
            require(row["固定版"] == snap and path in included and source_id and source_id not in sources,
                    f"Out-of-scope, duplicate or mismatched source: {path}")
            data = source.read(path)
            original = row["原本 SHA-256"] or row["索引本文 SHA-256"]
            require(digest(data) == original, f"Original byte hash mismatch: {path}")
            sources[source_id] = path
        require(len(sources) == len(set(sources.values())), "Source registered more than once")
        require(kind == "limited" or set(sources.values()) == included, "Full book has incomplete source scope")
        for row in evidence:
            source_id, path = row["資料 ID"], row["相対パス"]
            require(sources.get(source_id) == path, f"Unregistered evidence: {path}")
            lo, hi = int(row["開始行"]), int(row["終了行"])
            raw = source.read(path).decode("utf-8").removeprefix("\ufeff")
            # Mirror Rust str::lines: LF and CRLF delimiters; don't invent a trailing line.
            lines = raw.replace("\r\n", "\n").removesuffix("\n").split("\n") if raw else []
            require(1 <= lo <= hi <= len(lines), f"Invalid citation: {path}:{lo}-{hi}")
            quoted = digest("\n".join(lines[lo - 1:hi]).encode())
            require(quoted == row["引用 SHA-256"], f"Quoted line hash mismatch: {path}:{lo}-{hi}")
            evidence_id = digest(f"genzu.evidence.v1\0{snap}\0{source_id}\0{lo}\0{hi}\0{quoted}".encode())
            require(evidence_id == row["根拠 ID"], f"Evidence is not pinned to this Snapshot: {path}:{lo}-{hi}")
        print(json.dumps({"mechanicalCheck": "pass", "semanticAcceptance": "not_assessed",
                          "outputKind": manifest["outputKind"], "runId": run, "snapshotId": snap,
                          "registeredSources": len(sources), "verifiedEvidenceRows": len(evidence)}))


def attempt(args):
    """No model invocation, workspace access, or network destination except local Genzu."""
    require(1 <= args.port <= 65535 and re.fullmatch(r"[a-f0-9]{64}", args.run_id), "Bad port or Run ID")
    root = "/api/v1/projects/workspace/runs/" + args.run_id

    def call(route, body=None):
        conn = http.client.HTTPConnection("127.0.0.1", args.port, timeout=20)
        try:
            conn.request("GET" if body is None else "POST", root + route,
                         json.dumps(body).encode() if body is not None else None,
                         {"X-Genzu-Local": "1", "Content-Type": "application/json"})
            response = conn.getresponse()
            require(response.status == 200, f"Genzu HTTP {response.status} on {route}")
            return json.loads(response.read())
        finally:
            conn.close()

    suite = digest(suite_bytes())
    plan = call("/generation")
    ledger = call("/evaluations")
    require(plan["runId"] == args.run_id and plan["scope"]["indexedCount"] == SOURCE_COUNT
            and not plan.get("increment") and ledger["blindSuite"] == suite,
            "Run must use all pinned sources, a fresh plan, and the same reviewer benchmark")
    require(not plan.get("workflowRevision"), "An integrated draft exists; grade it in the Web review instead")
    if args.command == "preflight":
        require(not any(r["semanticAcceptance"] == "aborted" for r in ledger["history"]),
                "An aborted trial is already recorded: use a new Run for a first attempt")
        require(plan.get("planRevision") == 1 and not plan.get("startRevision")
                and all(u["status"] == "pending" and u["attempts"] == 0
                        and not u.get("retryCount") for u in plan["units"]),
                "Work already started: do not present a resumed Run as a fresh attempt")
        print(json.dumps({"status": "preflight_only", "modelVerified": False, "runId": args.run_id,
                          "snapshotId": plan["snapshotId"], "suiteId": suite, "units": len(plan["units"])}))
        return
    require(args.snapshot_id == plan["snapshotId"], "Unexpected Snapshot")
    record = call("/evaluations", {"suiteId": suite, "revision": call("/workflow")["revision"],
                  "mode": "aborted", "client": args.client, "model": args.model,
                  "execution": {"clientVersion": args.client_version, "launch": args.launch,
                                "promptCount": args.prompts, "resumeCount": args.resumes,
                                "elapsedSeconds": args.seconds, "note": args.reason}})
    print(json.dumps({k:record[k] for k in ("runId", "snapshotId", "recordId", "semanticAcceptance",
                                          "scenariosPassed", "scenariosTotal", "passed", "total")}))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)
    p = sub.add_parser("prepare")
    p.add_argument("sample_repo", type=Path)
    p.add_argument("zip_out", type=Path)
    v = sub.add_parser("verify")
    v.add_argument("source_zip", type=Path)
    v.add_argument("delivery_zip", type=Path)
    v.add_argument("--run-id")
    v.add_argument("--snapshot-id")
    preflight = sub.add_parser("preflight")
    a = sub.add_parser("abort")
    for command in (preflight, a):
        command.add_argument("--run-id", required=True)
        command.add_argument("--port", type=int, default=4318)
    a.add_argument("--snapshot-id", required=True)
    a.add_argument("--client", required=True)
    a.add_argument("--client-version", required=True)
    a.add_argument("--model", default="未確認")
    a.add_argument("--launch", required=True)
    a.add_argument("--reason", required=True)
    a.add_argument("--seconds", type=int, required=True)
    a.add_argument("--prompts", type=int, required=True)
    a.add_argument("--resumes", type=int, default=0)
    args = parser.parse_args()
    if args.command == "prepare":
        prepare(args.sample_repo, args.zip_out)
    elif args.command == "verify":
        check(args.source_zip, args.delivery_zip, args.run_id, args.snapshot_id)
    else:
        attempt(args)


if __name__ == "__main__":
    try:
        main()
    except (OSError, http.client.HTTPException, ValueError, KeyError, zipfile.BadZipFile, subprocess.CalledProcessError) as error:
        sys.exit(f"FAIL: {error}")
