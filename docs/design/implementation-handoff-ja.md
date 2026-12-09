# オフライン引継ぎの実装

Genzu を停止した後でも、受領者が ZIP を展開し、日本語設計書を編集できる成果物を出力する。外部サービス・AI は不要。交付用 ZIP は人の判断が揃った文書版だけで作り、未確認と不一致は理由・次担当・次の確認を付けて残す。未レビューのダウンロードは草案扱いとする。

| ファイル | 内容 |
| --- | --- |
| `design.xlsx` | 版情報、文書プロファイルごとの編集可能な設計シート、根拠、残課題 |
| `source-register.csv` | 固定版、相対パス、索引済み／除外、索引本文 SHA-256、原本の SHA-256 と文字コード（取得できる資料のみ）。除外記録がない旧版は版情報で対象範囲不明と表示 |
| `evidence.csv` | 記述 ID と Evidence ID、資料側／実装側、原本の行範囲、引用ハッシュ、レビュー判断 |
| `open-items.csv` | 未処置・留保・不採用の判断、担当、次の確認、関連する根拠 ID |
| `README-HANDOFF.md` | 開き方、編集方法、資料範囲の注意 |
| `delivery-manifest.json` | 固定した Run・Snapshot・文書版、レビュー担当と判断件数、各ファイルのバイト数と SHA-256 |

既定出力に原文や引用本文・マクロ・外部リンクのオブジェクトは含めない。原文照合時は、別途保管した同じ固定版を相対パス・行範囲・ハッシュで参照する。CSV は UTF-8 BOM、セルを引用符で囲み、数式として解釈されうる値にアポストロフィを付ける。XLSX の値は文字列セルのみ。手動編集は元 ZIP のコピーで行う。

交付 ID は型付け済みの出力データの SHA-256。ファイルの破損検知は別途マニフェストの各ファイルハッシュで行う。Graph は運用時に閲覧する別機能であり、既定 ZIP には含めない。

## 検証

```sh
GENZU_HANDOFF_FIXTURE_OUT=/tmp/genzu-handoff.zip cargo test --locked --manifest-path server/Cargo.toml handoff::tests
python3 tests/handoff_check.py /tmp/genzu-handoff.zip --fixture
```

独立した Python 検査には `openpyxl` が必要。通常の出力を検査する場合は `--fixture` を省略する。ZIP の CRC とハッシュ、文字列セル（数式なし）、日本語セルの編集と再保存を確認する。

## 文書プロファイル v2

- **画面詳細設計**（`screen_spec`）の記述があれば、表紙／改訂履歴／画面イメージ／IO関連／画面項目／イベント処理／DB処理の 7 シートを出力します。各行は `image`, `io`, `items`, `events`, `db` の入力区分で振り分けます。個別フォーマットを決めていない旧記述を無理に振り分けません。改訂履歴は出力した版の事実を記載し、過去の履歴は補作しません。
- **API 仕様**（`api_spec`）と **DB 定義**（`database`）は別様式です。前者は HTTP メソッド・パス・入出力・エラー仕様、後者はテーブル・列・データ型・キー／制約を持ちます。画面の DB 処理は画面詳細の別シートです。
- 画面遷移、ER 関係、バッチ・ジョブ、帳票、外部 IF も各専用列で出力できます。実際のレイアウト図、式、画像、元の書式を再現する機能ではありません。画面・帳票の実物は参照先として記入できます。
- 既知の値だけ構造化して記入します。未記載は空欄で、必須未入力列に項目名を明示します。根拠・事実区分・留保・照合判断を各行に残します。項目を部分的に入力した「確認済み」の行に必須漏れがあれば交付不可です。既存の汎用文章のみの行は互換性のためそのまま可とし、構造化項目を推定しません。
- 原本のセル／段落／ページ位置が得られる書類の引用は、従来の索引本文行範囲と並べて根拠票に出力します。既定の ZIP に Graph は含めず、利用者が版番号を指定した場合のみ `graph.json` を含めます。固定版と実ファイルのハッシュはマニフェストで確認できます。

```sh
GENZU_HANDOFF_TEMPLATE_FIXTURE_OUT=/tmp/genzu-handoff-templates.zip cargo test --locked --manifest-path server/Cargo.toml handoff::tests
python3 tests/handoff_check.py /tmp/genzu-handoff-templates.zip --template-fixture
```

`python3 tests/template_delivery_smoke.py` は、実 HTTP でテンプレート取得、構造化草案の保存、必須項目不足の確認拒否、留保としての交付、サーバー停止後のワークブック検査まで実行します。事前にサーバーをビルドし、Python の `openpyxl` を用意してください。
