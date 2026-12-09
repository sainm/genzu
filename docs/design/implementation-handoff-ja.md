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
