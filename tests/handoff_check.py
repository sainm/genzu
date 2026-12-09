"""Independently open a Genzu handoff ZIP and round-trip the editable Excel workbook.

Run with openpyxl installed. To test the synthetic workbook produced by the
Rust unit test, pass --fixture to check its Unicode, formula-like source cell,
and held review in addition to the general package contract. For the generated
book fixture, pass --human-fixture to check the read-first overview and appendices.
"""
import argparse
import csv
import hashlib
import io
import json
import zipfile

import openpyxl


def check(path, fixture=False, template_fixture=False, human_fixture=False):
    with zipfile.ZipFile(path) as bundle:
        assert bundle.testzip() is None
        names = set(bundle.namelist())
        human = "design-book.md" in names
        assert names - {"graph.json", "design-book.md"} == {
            'README-HANDOFF.md', 'design.xlsx', 'source-register.csv',
            'evidence.csv', 'open-items.csv', 'delivery-manifest.json',
        }
        manifest = json.loads(bundle.read('delivery-manifest.json'))
        assert {f['path'] for f in manifest['files']} == set(bundle.namelist()) - {'delivery-manifest.json'}
        for entry in manifest['files']:
            content = bundle.read(entry['path'])
            assert len(content) == entry['size']
            assert hashlib.sha256(content).hexdigest() == entry['sha256']
        csv_rows = {}
        for name in ('source-register.csv', 'evidence.csv', 'open-items.csv'):
            raw = bundle.read(name)
            assert raw.startswith(b'\xef\xbb\xbf')
            csv_rows[name] = list(csv.DictReader(io.StringIO(raw.decode('utf-8-sig'), newline='')))
        raw_xlsx = bundle.read('design.xlsx')
        with zipfile.ZipFile(io.BytesIO(raw_xlsx)) as xlsx_zip:
            assert xlsx_zip.testzip() is None
            assert not any('vbaProject' in name or 'externalLinks' in name for name in xlsx_zip.namelist())
        book = openpyxl.load_workbook(io.BytesIO(raw_xlsx))
        assert {'版情報','根拠','残課題'} <= set(book.sheetnames)
        assert not any(cell.data_type == 'f' for sheet in book for row in sheet.iter_rows() for cell in row)
        assert not any(sheet.protection.sheet for sheet in book)
        editable = [sheet for sheet in book if sheet.title not in {'版情報','表紙','改訂履歴','根拠','残課題'} and sheet['A2'].value]
        assert editable
        design = next((sheet for sheet in editable if '業務ルール' in sheet.title), editable[0])
        if human:
            assert book.sheetnames[0] == '業務概要'
            assert all(sheet.max_row > 1 for sheet in book if sheet.title not in {'根拠','残課題'})
            overview = {r[0]: r[1] for r in book['業務概要'].iter_rows(values_only=True)}
            assert set(overview) >= {'目的・対象範囲','担当と役割','業務の流れ','判断条件','例外時の対応','重要な残課題'}
            assert not {'Snapshot ID','Run ID','記述 ID','根拠 ID'} & set(overview)
            md = bundle.read('design-book.md').decode('utf-8')
            narrative, evidence = md.split('## 付録：根拠と固定版', maxsplit=1)
            assert manifest['snapshotId'] not in narrative and manifest['runId'] not in narrative
            assert '## 3 / 業務の流れ' in narrative and '## 4 / 判断条件' in narrative
            assert '照合番号' == book['根拠']['A1'].value
            assert '残っていること' == book['残課題']['B1'].value
            design = book['業務概要']
            if human_fixture:
                assert '未完了の指摘があると公開できない。' == overview['判断条件']
                assert '再試験に失敗したら指摘を未対応に戻す。' == overview['例外時の対応']
                assert '確認担当' in narrative and '配布手順を照合する。' in narrative
                assert 'src/受注' not in narrative and 'src/受注' in evidence
                assert 'イベント処理' in book.sheetnames and '画面項目' not in book.sheetnames
                assert book['イベント処理']['A2'].value == '指摘を閉じてから公開する。'
                events = book['イベント処理']
                col = next(cell.column for cell in events[1] if cell.value == '照合番号')
                linked = events.cell(2, col)
                target = linked.hyperlink.location
                assert target.startswith("'根拠'!A")
                assert book['根拠'][target.rsplit('!', 1)[1]].value == linked.value
                assert book['関係と根拠']['A2'].value == '公開処理'
                assert book['関係と根拠']['D2'].value == '候補・要照合'
                assert '業務と実装の関係' in evidence
        if human_fixture:
            assert human
        if fixture:
            assert design['D2'].value.startswith('=HYPERLINK')
            assert design['D2'].data_type == 's'
            assert any(r['相対パス'] == "'=除外.xls" for r in csv_rows['source-register.csv'])
            assert csv_rows['open-items.csv'][0]['次担当'] == '移管先'
            assert manifest['reviewer'] == '確認担当'
            assert csv_rows['source-register.csv'][0]['原本文字コード'] == 'windows-31j'
            assert manifest['reviewSummary'] == {'confirmed': 1, 'open': 1, 'total': 2}
            assert csv_rows['evidence.csv'][0]['原本の位置'] == '画面項目!B11'
        if template_fixture:
            assert {
                '表紙', '改訂履歴', '画面イメージ', 'IO関連', '画面項目', 'イベント処理', 'DB処理',
                'API仕様', 'DB定義', '画面遷移', 'ER関係', 'バッチジョブ', '帳票定義', '外部IF定義',
            } <= set(book.sheetnames)
            rows = lambda name: dict(zip(
                (c.value for c in book[name][1]), (c.value for c in book[name][2]),
            ))
            assert rows('画面項目')['項目名'] == '注文番号'
            assert rows('API仕様')['HTTP メソッド'] == 'GET'
            assert rows('API仕様')['パス'] == '/api/shipments'
            assert rows('DB定義')['データ型'] == 'BIGINT'
            assert rows('外部IF定義')['相手先'] is None
            assert rows('外部IF定義')['未入力の必須項目'] == '相手先'
            assert json.loads(bundle.read('graph.json'))['revision'] == 2
        cell = 'B2' if human else 'D2'
        design[cell] = '受領者が手動で更新'
        edited = io.BytesIO()
        book.save(edited)
        edited.seek(0)
        assert openpyxl.load_workbook(edited)[design.title][cell].value == '受領者が手動で更新'
        print('Passed: ZIP CRC, manifest hashes, BOM, literal worksheet cells, and offline workbook editing.')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('path')
    parser.add_argument('--fixture', action='store_true')
    parser.add_argument('--template-fixture', action='store_true')
    parser.add_argument('--human-fixture', action='store_true')
    args = parser.parse_args()
    check(args.path, args.fixture, args.template_fixture, args.human_fixture)
