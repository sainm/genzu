"""Offline delivery QA and literal cell mapping. No network or Agent credentials."""
import argparse
import csv
import hashlib
import io
import json
import sys
from pathlib import Path
from zipfile import ZipFile


def require(ok, message):
    if not ok:
        raise ValueError(message)


def verify(bundle):
    names = bundle.namelist()
    require(len(names) == len(set(names)), "duplicate ZIP members")
    require(sum(x.file_size for x in bundle.infolist()) <= 256 * 1024**2, "delivery over 256 MiB")
    m = json.loads(bundle.read("delivery-manifest.json"))
    require(m["schemaVersion"] == "genzu.handoff.v2", "unsupported manifest")
    files = m["files"]
    require(len(files) + 1 == len(names) and {x["path"] for x in files} ==
            set(names) - {"delivery-manifest.json"}, "unexpected ZIP members")
    for f in files:
        raw = bundle.read(f["path"])
        require(len(raw) == f["size"] and hashlib.sha256(raw).hexdigest() == f["sha256"], f["path"])
    return m


def evaluate(bundle, manifest, suite):
    """Evaluate declared acceptance criteria, with explicit human adjudication."""
    require(suite["snapshotId"] == manifest["snapshotId"] and suite["runId"] == manifest["runId"],
            "different Run or Snapshot")
    items = suite["criteria"]
    require(items and len({x["id"] for x in items}) == len(items), "missing or duplicate criteria")
    evidence = list(csv.DictReader(io.StringIO(bundle.read("evidence.csv").decode("utf-8-sig"))))
    result = []
    texts = {}
    for rule in items:
        book = rule["book"]
        require(book in ("technical-design.md", "business-spec.md", "design-book.md", "design.xlsx",
                         "technical-design.xlsx", "business-spec.xlsx") and book in bundle.namelist(), "invalid book")
        if book not in texts:
            if book.endswith(".xlsx"):
                import openpyxl
                wb = openpyxl.load_workbook(io.BytesIO(bundle.read(book)), read_only=True)
                texts[book] = "\n".join(str(v) for ws in wb for row in ws.values for v in row if v is not None)
                wb.close()
            else:
                texts[book] = bundle.read(book).decode("utf-8-sig")
        text = texts[book]
        require(rule["terms"] and all(t.strip() for t in rule["terms"]) and rule["source"].strip()
                and rule["statementId"].strip(), "missing oracle")
        matched = any(row["記述 ID"] == rule["statementId"] and row["相対パス"] == rule["source"]
                      and row["引用 SHA-256"] for row in evidence)
        absent = [t for t in rule["terms"] if t not in text]
        forbidden = [t for t in rule.get("forbidden", []) if t in text]
        verdict = rule.get("verdict", "pending")
        require(verdict in ("pass", "fail", "pending"), "unknown verdict")
        human = verdict == "pass" and bool(rule.get("reviewer", "").strip()) and bool(rule.get("reason", "").strip())
        result.append(dict(id=rule["id"], evidence=matched, absent=absent, forbidden=forbidden,
                           verdict=verdict, accepted=bool(matched and not absent and not forbidden and human)))
    return {"client": suite["client"], "model": suite["model"], "runId": manifest["runId"],
            "outputKind": manifest["outputKind"], "criteria": result,
            "acceptedCount": sum(x["accepted"] for x in result), "total": len(result),
            "allDeclaredChecksPassed": all(x["accepted"] for x in result)}


def adapt(bundle, template, mapping, dest):
    import openpyxl
    from openpyxl.utils import get_column_letter
    from openpyxl.utils.cell import range_boundaries
    require(template.suffix.lower() == dest.suffix.lower() == ".xlsx", "only XLSX supported")
    require(not dest.exists(), "output exists")
    with ZipFile(template) as f:
        require(sum(x.file_size for x in f.infolist()) <= 128 * 1024**2, "template over 128 MiB")
        require(not any(x.startswith(("xl/externalLinks/", "xl/drawings/", "xl/activeX/"))
                        or x.endswith("vbaProject.bin") for x in f.namelist()), "unsupported template objects")
    out = openpyxl.load_workbook(template)
    books, used = {}, set()
    require(mapping, "no mapping")
    for rule in mapping:
        book = rule["book"]
        require(book in {"business-spec.xlsx", "technical-design.xlsx", "design.xlsx"}, "unsupported workbook")
        if book not in books:
            books[book] = openpyxl.load_workbook(io.BytesIO(bundle.read(book)), read_only=True)
        src, dst = books[book][rule["sheet"]], out[rule["targetSheet"]]
        c, r, last_c, last_r = range_boundaries(rule["range"])
        x, y, x2, y2 = range_boundaries(rule["target"])
        require(x == x2 and y == y2 and 1 <= r <= last_r <= src.max_row and 1 <= c <= last_c <= src.max_column
                and (last_r-r+1)*(last_c-c+1) <= 100000 and 1 <= x <= 16384-(last_c-c)
                and 1 <= y <= 1048576-(last_r-r), "invalid or excessive range")
        for i, row in enumerate(src.iter_rows(min_row=r, max_row=last_r, min_col=c, max_col=last_c)):
            for j, cell in enumerate(row):
                if cell.value is None:
                    continue
                address = get_column_letter(x+j) + str(y+i)
                target = dst[address]
                require((dst.title, address) not in used and target.value is None and
                        not isinstance(target, openpyxl.cell.cell.MergedCell), "occupied cell " + address)
                require(cell.data_type != "f", "formula source rejected")
                target.value = cell.value
                if isinstance(cell.value, str):
                    target.data_type = "s"
                used.add((dst.title, address))
    require(used, "no cells written")
    with io.BytesIO() as raw:
        out.save(raw)
        raw.seek(0)
        openpyxl.load_workbook(raw, read_only=True).close()
        with dest.open("xb") as f:
            f.write(raw.getvalue())
    return {"derivedWorkbook": str(dest), "cells": len(used), "sha256": hashlib.sha256(dest.read_bytes()).hexdigest()}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("package", type=Path)
    sub = parser.add_subparsers(dest="command", required=True)
    sub.add_parser("verify")
    sub.add_parser("evaluate").add_argument("suite", type=Path)
    adapter = sub.add_parser("adapt")
    for key in ("template", "mapping", "dest"):
        adapter.add_argument(key, type=Path)
    args = parser.parse_args()
    with ZipFile(args.package) as bundle:
        m = verify(bundle)
        result = dict(runId=m["runId"], snapshotId=m["snapshotId"], outputKind=m["outputKind"])
        if args.command == "evaluate":
            result.update(evaluate(bundle, m, json.loads(args.suite.read_text("utf-8-sig"))))
        if args.command == "adapt":
            result.update(adapt(bundle, args.template, json.loads(args.mapping.read_text("utf-8-sig")), args.dest))
        print(json.dumps(result, ensure_ascii=False, indent=2))
        return 0 if result.get("allDeclaredChecksPassed", True) else 2


if __name__ == "__main__":
    sys.exit(main())
