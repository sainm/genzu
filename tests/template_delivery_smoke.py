"""Real HTTP structured template authoring, confirmation gate and offline handoff."""
import io
import sys
import json
import subprocess
import tempfile
import zipfile
from pathlib import Path

import openpyxl

from handoff_check import check
from smoke import PROJECT, call, start, stop


def main():
    with tempfile.TemporaryDirectory() as temp:
        process = start(temp)
        try:
            base = process.stdout.readline().strip().removeprefix("Genzu: ")
            assert base.startswith("http://127.0.0.1:")
            template = call(base, "/api/v1/templates")
            profiles = {profile["profileId"]: profile for profile in template["profiles"]}
            assert {x["sectionId"] for x in profiles["screen_spec"]["sections"]} == {
                "image", "io", "items", "events", "db",
            }
            method = profiles["api_spec"]["sections"][0]["fields"][0]
            assert method == {"key": "method", "label": "HTTP メソッド", "required": True}
            source = {
                "sourceSetId": "business", "relativePath": "screen.md",
                "text": "注文番号を表示する\nGET /orders で表示する\n",
            }
            snapshots = PROJECT + "/snapshots"
            snapshot = call(base, snapshots, {"files": [source], "excluded": []})
            read = f"{snapshots}/{snapshot['snapshotId']}/read"
            quote = {"sourceId": snapshot["files"][0]["sourceId"], "startLine": 1, "endLine": 1}
            evidence = call(base, read, quote)
            refs = [{**quote, "evidenceId": evidence["evidenceId"], "side": "business"}]
            run = call(base, PROJECT + "/runs", {
                "snapshotId": snapshot["snapshotId"], "target": "受注", "idempotencyKey": "templates-run",
            })
            route = f"{PROJECT}/runs/{run['runId']}"
            screen = {
                "id": "screen-1", "profileId": "screen_spec", "sectionId": "items", "text": "注文番号を表示",
                "status": "observed", "fields": {"screenId": "S-1", "itemId": "order", "itemName": "注文番号"},
                "sourceRefs": refs,
            }
            api = {
                "id": "api-1", "profileId": "api_spec", "sectionId": "main", "text": "取得 API を照合",
                "status": "observed", "fields": {"method": "GET"}, "sourceRefs": refs,
            }
            draft = {"expectedRevision": 0, "idempotencyKey": "template-1", "statements": [screen, api]}
            unknown = {**draft, "statements": [{**screen, "fields": {"fakeField": "value"}}]}
            call(base, route + "/draft", unknown, status=422)
            empty_unknown = {**draft, "statements": [{**screen, "sectionId": "does-not-exist", "fields": {}}]}
            call(base, route + "/draft", empty_unknown, status=422)
            saved = call(base, route + "/draft", draft)
            confirmed = {"statementId": "screen-1", "decision": "confirmed"}
            confirm_all = {
                "expectedRevision": saved["revision"], "idempotencyKey": "template-review-1",
                "reviewer": "レビュー担当",
                "decisions": [confirmed, {"statementId": "api-1", "decision": "confirmed"}],
            }
            call(base, route + "/review", confirm_all, status=422)
            deferred = {
                "statementId": "api-1", "decision": "deferred", "reason": "パス未確認",
                "nextOwner": "受領チーム", "nextAction": "配置設定を照合",
            }
            approved = call(base, route + "/review", {**confirm_all, "decisions": [confirmed, deferred]})
            link = f"{route}/export?kind=handoff&revision={approved['revision']}"
            payload = call(base, link)
            assert call(base, link) == payload, "repeat export of an immutable revision changed"
        finally:
            stop(process)

        delivery = Path(temp) / "templates.zip"
        delivery.write_bytes(payload)
        check(delivery)
        with zipfile.ZipFile(delivery) as bundle:
            book = openpyxl.load_workbook(io.BytesIO(bundle.read("design.xlsx")))
            assert {
                "表紙", "改訂履歴", "画面イメージ", "IO関連", "画面項目", "イベント処理", "DB処理", "API仕様",
            } <= set(book.sheetnames)
            header = lambda name: [c.value for c in book[name][1]]
            assert book["画面項目"].cell(2, 1 + header("画面項目").index("項目名")).value == "注文番号"
            assert book["API仕様"].cell(2, 1 + header("API仕様").index("未入力の必須項目")).value == "パス"
            assert book["API仕様"].cell(2, 1 + header("API仕様").index("レビュー判断")).value == "留保・引継ぎ"
        script = Path(__file__).resolve().parents[1] / "tools/delivery.py"
        def tool(*args, status=0):
            result = subprocess.run([sys.executable, script, delivery, *args], capture_output=True)
            assert result.returncode == status, result.stderr.decode()
            return json.loads(result.stdout) if result.stdout else None
        tool("verify")
        suite = Path(temp) / "criteria.json"
        rule = dict(id="screen", book="design.xlsx", terms=["注文番号"], source="screen.md",
                    statementId="screen-1", reviewer="fixture", reason="screen item", verdict="pass")
        for verdict in ("pending", "pass"):
            rule["verdict"] = verdict
            suite.write_text(json.dumps(dict(runId=run["runId"], snapshotId=snapshot["snapshotId"],
                             client="fixture", model="none", criteria=[rule])))
            report = tool("evaluate", suite, status=2 if verdict=="pending" else 0)
            assert report["allDeclaredChecksPassed"] == (verdict=="pass")
        template = Path(temp) / "customer.xlsx"
        out = Path(temp) / "output.xlsx"
        config = Path(temp) / "map.json"
        dst = openpyxl.Workbook()
        dst.active["A1"] = "保護"
        dst.save(template)
        col = openpyxl.utils.get_column_letter(header("画面項目").index("項目名")+1)
        config.write_text(json.dumps([dict(book="design.xlsx",sheet="画面項目",range=col+"2",targetSheet="Sheet",target="B4")]))
        tool("adapt", template, config, out)
        converted = openpyxl.load_workbook(out)
        assert converted.active["A1"].value == "保護" and converted.active["B4"].value == "注文番号"
        tool("adapt", template, config, out, status=1)
    print("Passed: HTTP template schema, structured draft, required fields gate, and released Japanese XLSX.")


if __name__ == "__main__":
    main()
