#!/usr/bin/env python3
"""Prepare the blind sample or mechanically check a Genzu export. Standard library only."""
import argparse
import csv
import hashlib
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


def prepare(repo, dest):
    seed = subprocess.check_output(["git", "-C", str(repo), "archive", "--format=zip", PIN, ROOT])
    with zipfile.ZipFile(io.BytesIO(seed)) as source:
        keep = sorted(x for x in names(source) if allow_source(x))
        require(len(keep) == SOURCE_COUNT, "Pinned source allowlist count changed")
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
        require(len(included) == SOURCE_COUNT and all(map(allow_source, included)), "Input is not a source-only Shirube ZIP")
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
    args = parser.parse_args()
    if args.command == "prepare":
        prepare(args.sample_repo, args.zip_out)
    else:
        check(args.source_zip, args.delivery_zip, args.run_id, args.snapshot_id)


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, KeyError, zipfile.BadZipFile, subprocess.CalledProcessError) as error:
        sys.exit(f"FAIL: {error}")
