"""Fixed cell/paragraph/page references from an actual local Rust import."""
import base64
import hashlib
import io
import json
import shutil
import tempfile
import urllib.parse
import urllib.request
from zipfile import ZIP_DEFLATED, ZipFile

from smoke import ROOT, PROJECT, call, start, stop
from archive_smoke import upload


def make_zip(files):
    out = io.BytesIO()
    with ZipFile(out, "w", compression=ZIP_DEFLATED) as doc:
        for name, data in files:
            doc.writestr(name, data)
    return out.getvalue()


def main():
    from openpyxl import Workbook
    from reportlab.pdfgen import canvas

    legacy = base64.b64decode((ROOT / "tests/fixtures/docs_legacy_xls.b64").read_bytes())
    wb = Workbook()
    wb.active.title = "API項目"
    wb.active["C3"] = "伝票作成の入力値"
    wb.active["F8"] = "=1+2"
    xlsx = io.BytesIO()
    wb.save(xlsx)
    sparse = Workbook()
    sparse.active["XFD1048576"] = "cannot accept unsupported dimensions"
    sparse_buffer = io.BytesIO()
    sparse.save(sparse_buffer)
    docx = make_zip([("word/document.xml", '''<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
<w:p><w:r><w:t>設計仕様 &amp; 原本</w:t></w:r></w:p>
<w:p/><w:p><w:r><w:t>承認者が確認する</w:t></w:r></w:p>
</w:body></w:document>'''.encode())])
    rtf = br"{\rtf1\ansi\ansicpg932\uc1{\fonttbl ignored text}legacy paragraph\par \u21463?\u27880?\par}"
    pdf = io.BytesIO()
    writer = canvas.Canvas(pdf)
    writer.drawString(50, 650, "Page one rule")
    writer.showPage()
    writer.drawString(50, 650, "Page two rule")
    writer.save()
    files = [
        ("詳細設計/旧設計書.xls", legacy),
        ("API仕様.xlsx", xlsx.getvalue()),
        ("仕様.docx", docx),
        ("旧仕様.doc", rtf),
        ("過大.xlsx", sparse_buffer.getvalue()),
        ("破損.xlsx", b"not a workbook"),
    ]
    has_pdf = shutil.which("pdftotext") is not None
    if has_pdf:
        files.append(("印刷仕様.pdf", pdf.getvalue()))
    with tempfile.TemporaryDirectory() as temp:
        server = start(temp)
        try:
            url = server.stdout.readline().strip().removeprefix("Genzu: ")
            snapshot = upload(url, make_zip(files))
            rows = {x["relativePath"]: x for x in snapshot["files"]}
            rejected = {x["relativePath"]: x["reason"] for x in snapshot["excluded"]}
            assert len(rows) == 4 + has_pdf, rows
            assert rejected == {"過大.xlsx": "too_large", "破損.xlsx": "non_utf8_or_unreadable"}
            originals = dict(files)
            locators = {
                "詳細設計/旧設計書.xls": (1, "xls-cells-v1", {"kind":"cell","sheet":"出荷画面","cell":"D5"}, "支払確認済み"),
                "API仕様.xlsx": (1, "xlsx-cells-v1", {"kind":"cell","sheet":"API項目","cell":"C3"}, "伝票作成"),
                "仕様.docx": (2, "docx-paragraphs-v1", {"kind":"paragraph","paragraph":3}, "承認者"),
                "旧仕様.doc": (2, "rtf-paragraphs-v1", {"kind":"paragraph","paragraph":2}, "受注"),
            }
            if has_pdf:
                locators["印刷仕様.pdf"] = (2, "pdf-pages-v1", {"kind":"page","page":2}, "Page two")
            for path, (line, mode, expected, excerpt) in locators.items():
                row = rows[path]
                assert row["archiveOrigin"]["encoding"] == mode
                assert row["archiveOrigin"]["originalSha256"] == hashlib.sha256(originals[path]).hexdigest()
                assert row["contentHash"] != row["archiveOrigin"]["originalSha256"]
                route = PROJECT + "/snapshots/" + snapshot["snapshotId"] + "/read"
                evidence = call(url, route, {"sourceId":row["sourceId"],"startLine":line,"endLine":line})
                assert excerpt in evidence["excerpt"], evidence
                assert any(
                    all(row["locator"].get(k) == v for k, v in expected.items()) and excerpt in row["text"]
                    for row in evidence["documentLines"]
                ), evidence
            path = PROJECT + "/document/direct?" + urllib.parse.urlencode({"name": "直接資料.xls"})
            req = urllib.request.Request(
                url + path, data=legacy, method="POST",
                headers={"X-Genzu-Local":"1", "Content-Type":"application/octet-stream"},
            )
            with urllib.request.urlopen(req, timeout=8) as response:
                direct = json.loads(response.read())
            assert direct["files"][0]["relativePath"] == "直接資料.xls"
            assert direct["files"][0]["contentHash"] == rows["詳細設計/旧設計書.xls"]["contentHash"]
        finally:
            stop(server)
    print("Legacy binary XLS, XLSX, DOCX, RTF-in-DOC and optional PDF import + fixed locators passed.")


if __name__ == "__main__":
    main()
