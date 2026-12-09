"""Verify genuine ZIP import, explicit Windows-31J recovery, and fixed input provenance."""
import hashlib
import io
import json
import tempfile
import time
import urllib.error
import urllib.request
import warnings
import zipfile

from smoke import PROJECT, call, start, stop

GROUP = "export"
ARCHIVE = f"{PROJECT}/archive/{GROUP}"
SOURCES = f"{PROJECT}/snapshots"
SOURCE_TEXT = "注文の確定条件\r\n保留中は出荷しない\r\n"


def archive(entries):
    out = io.BytesIO()
    with zipfile.ZipFile(out, "w", compression=zipfile.ZIP_DEFLATED) as z:
        for filename, content in entries:
            z.writestr(filename, content)
    return out.getvalue()


def upload(url, payload, cp932=False, status=200):
    request = urllib.request.Request(
        f"{url}{ARCHIVE}?cp932={'true' if cp932 else 'false'}", data=payload,
        headers={"X-Genzu-Local": "1", "Content-Type": "application/zip"},
        method="POST",
    )
    try:
        response = urllib.request.urlopen(request, timeout=20)
    except urllib.error.HTTPError as error:
        if error.code != status:
            raise AssertionError((error.code, status, error.read().decode(errors="replace"))) from error
        response = error
    with response:
        assert response.status == status, (response.status, status)
        return json.loads(response.read())


def main():
    with tempfile.TemporaryDirectory() as tmp:
        process = start(tmp)
        try:
            url = process.stdout.readline().strip().removeprefix("Genzu: ")
            assert url.startswith("http://127.0.0.1:"), url
            # Japanese filenames via ZIP Unicode metadata; only the contents optionally
            # need an explicit Windows-31J conversion. This malformed workbook cannot be read.
            payload = archive([
                ("仕様/発送.txt", SOURCE_TEXT.encode("cp932")),
                ("app/Main.java", b"class Main {}\n"),
                ("reference/仕様.xlsx", b"not parsed"),
                ("__MACOSX/._Main.java", b"Mac metadata"),
            ])
            ordinary = upload(url, payload)
            assert len(ordinary["files"]) == 1
            excluded = {e["relativePath"]: e["reason"] for e in ordinary["excluded"]}
            assert excluded == {"仕様/発送.txt": "non_utf8_or_unreadable", "reference/仕様.xlsx": "non_utf8_or_unreadable"}
            legacy = upload(url, payload, cp932=True)
            assert legacy["snapshotId"] != ordinary["snapshotId"]
            assert len(legacy["files"]) == 2
            assert upload(url, payload, cp932=True) == legacy
            file = next(f for f in legacy["files"] if f["relativePath"] == "仕様/発送.txt")
            assert file["contentHash"] == hashlib.sha256(SOURCE_TEXT.encode("utf-8")).hexdigest()
            assert file["archiveOrigin"] == {
                "encoding": "windows-31j",
                "originalSha256": hashlib.sha256(SOURCE_TEXT.encode("cp932")).hexdigest(),
            }
            snapshot_path = f'{SOURCES}/{legacy["snapshotId"]}'
            assert call(url, snapshot_path) == legacy
            result = call(url, snapshot_path + "/read",
                          {"sourceId": file["sourceId"], "startLine": 2, "endLine": 2})
            assert result["excerpt"] == "保留中は出荷しない"
            # Ambiguous and unusable archives must not leave new visible snapshots.
            saved = call(url, SOURCES)
            upload(url, b"not a ZIP", status=422)
            upload(url, archive([("attachment.xlsx", b"unparsed")]), status=422)
            with warnings.catch_warnings():
                warnings.simplefilter("ignore", UserWarning)
                duplicated = archive([("same.txt", b"first"), ("same.txt", b"second")])
            upload(url, duplicated, status=422)
            assert call(url, SOURCES) == saved

            # Larger synthetic but bounded, with multiple technical languages/modules.
            # This is an observed intake smoke check, not a production capacity guarantee.
            count = 1000
            corpus = archive([
                (f"app/module-{i // 100:02d}/file-{i:04d}.{('java', 'ts', 'sql', 'yml')[i % 4]}",
                 (f"module={i // 100}; record={i}\n" * 35).encode())
                for i in range(count)
            ])
            before = time.monotonic()
            large = upload(url, corpus)
            elapsed = time.monotonic() - before
            assert len(large["files"]) == count and large["excluded"] == []
            result = call(url, f'{SOURCES}/{large["snapshotId"]}/search',
                          {"query": "record=999", "limit": 2})
            assert len(result["hits"]) == 2 and result["truncated"]
            print(f"ZIP intake verified for a {count:,}-file synthetic export in {elapsed:.2f} s; immutable provenance/receipt and search passed.")
        finally:
            stop(process)


if __name__ == "__main__":
    main()
