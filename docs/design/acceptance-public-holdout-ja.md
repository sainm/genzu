# 公開ソースによる業務・技術二冊の抜取検証

## 対象と結果

業務上の判断を、画面から更新先・異常時の扱いまで一冊ずつ読めるかを試す。各システムから**一用例だけ**を対象とした。全機能の網羅率ではない。

| 固定版・用例 | 初稿 | 評価基準を見せない再レビュー | 不足を開示した後の修正 |
|---|---:|---:|---:|
| [Apache Roller 6.1.8](https://github.com/apache/roller/tree/ca84e3c2b22d59ca48a3ea4fbd5a7dcf28c79e36)・記事の公開（UC-ROLL-01） | 9/10 | 9/10 | 10/10 |
| Spring Petclinic [Angular](https://github.com/spring-petclinic/spring-petclinic-angular/tree/9dad461e1539adc219d75fcaa3842c619ca9951c) ＋ [REST](https://github.com/spring-petclinic/spring-petclinic-rest/tree/476026ae8bc519b197bc70d55f936b3c6449972d)・診療履歴の新規登録（UC-PET-01） | 8/10 | 9/10 | 10/10 |

数値は、初稿を読む前に固定した各 10 項目について、対象項目の語句と該当原文をともに確認できた件数。原文は引用先ファイル・行範囲中の文字列で照合する。言い換えによる未検出、誤った説明でも語句一致する可能性がある。意味の正しさ、実動作、網羅性の認定ではない。初稿と再レビューを別の Agent が担当した。再レビューでは一用例の引用上限も 12 から 20 に広がったため、差をレビューだけの効果とは判断しない。

- **Roller**：権限不足なら審査待ち、公開日時が 60 秒先なら即時、60 秒超なら予約となる境界や、保存確定前後の補償差は記載された。初稿と再レビューは、日時未指定時の補完元を明示できなかった。修正では `EntryEdit.java:253–265` で公開済みかつ投稿日時なしの場合に初回更新時刻を補い、`JPAWeblogEntryManagerImpl.java:252–254` が保存直前に更新日時を再設定する点を区別した。最終更新日時と投稿日時は一致するとは限らない。
- **Petclinic**：単独の受診 API ではなく飼主・ペット配下への POST を追った。初稿は送信失敗時の画面処理を記したが、`error.service.ts:65` の再送出を引用できなかった。再レビューで追加。別構成の JDBC はなお不足。修正では既定の H2 + Spring Data JPA と分け、`JdbcVisitRepositoryImpl.java:58–138` の新規採番と既存更新を区別した。既存行向け UPDATE は新規登録の SQL ではない。実環境の生成 SQL とロールバック結果は未確認。
- 入力は Roller 861 ファイル、Petclinic 210 ファイル。対象外の明細単位（44／14）は未確認とし、業務概要・システム概要・用例の三単位だけを統合した。正式交付の拒否も検査。初稿は各 12 箇所、再レビューと修正稿は各 20 箇所を固定版で照合した。初稿からの 3 件の未一致と、修正後の一致は別の事実として記録する。

## 再現

Python 3.10 以上、Git、Rust を用意。リポジトリのルートで実施する。依存関係の取得と公開 Git の取得以外はローカルで完結する。外部プロジェクトのビルド・起動は不要。

```sh
cargo build --manifest-path server/Cargo.toml --locked
python3 -B tests/holdout/test_holdout.py
work=$(mktemp -d)
python3 -B tests/holdout/prepare.py "$work/inputs"
for project in roller petclinic; do
  for stage in draft rereview amend; do
    python3 -B tests/holdout/replay.py "$project" "$work/inputs" "$work/$project-$stage" \
      --answer "tests/holdout/$project-$stage.json"
  done
done
```

- `CARGO_TARGET_DIR` 等で生成先を変更した場合は `--bin <genzu実行ファイル>` を付ける。既存の Git オブジェクトを使う場合は `prepare.py` に `--cache <各リポジトリの親ディレクトリ>` を指定する。展開先と結果は毎回新しいディレクトリを使う。
- 取得対象は指定コミットの本番用コード、テンプレート、設定、ビルド定義、DDL 等。README、既存の設計書、テスト、解答は渡さない。空ファイルや UTF-8 外の箇所等も除外し、パスと原本バイトのハッシュ集合が一致しなければ停止する。Petclinic の二つの公開リポジトリは別の資料群。両者の実環境での組合せは未検証。
- `draft`、`rereview`、`amend` は別々の回答を固定した回帰用データであり、前段を上書きしない。各回独立の一時領域で HTTP 取込 → Studio 計画 → stdio MCP の原文取得・作業取得・提出・統合 → HTTP 草案 ZIP → 初回草案の評価を行う。JSON の各引用は資料相対パスと開始行・終了行（1 起点、両端含む）。先頭 12 箇所を両概要にも用い、用例には全引用と 13 項目の対応を付ける。
- `draft.zip` は同じ用例 ID の業務仕様書とシステム詳細設計書（各 Markdown／Excel）および台帳。全メンバーの SHA-256、固定版・資料・引用 ID を照合する。`evaluation.json` の `missingTerms`・`missingProofs` で本文と引用の不足を分ける。`summary.json` の `replaySeconds` はローカル処理時間のみ。執筆時間でも読者の確認時間でもない。
- 初回の執筆者には準備した当該プロジェクトの入力だけと用例・書式を渡した。今後も新規試験では別の作業領域に入力だけを渡す。`tests/holdout/`、過去の成果物、本文書は評価者側に置く。公開済みの評価基準を読める環境での再実行は盲検と呼ばない。

## 一冊だけで回答する試験

別々の読者が片方ずつ読む。別冊、原文、評価表は見せず、読者ごとに次のコマンドを実行する。端末に一冊だけを表示し、読解開始から三問の回答完了までを計時する。読者コードには個人名を使用しない。

```sh
python3 -B tests/holdout/reader.py "$work/roller-amend" business A
python3 -B tests/holdout/reader.py "$work/roller-amend" technical B
```

Petclinic も同じ手順。各 `reader-*.json` には回答・参照章または不足理由、読解と回答の所要時間、対象 ZIP のハッシュを保存する。同一コードでの兼任や回答の上書きを拒否するが、本人性や隔離を保証する仕組みではない。元の `summary.json` は変えない。回答の正否と不足の重大性は評価者が別途確認する。今回は人による所要時間を未測定（`null`）とした。

**区分**：AI が静的ソースから執筆した回答を、実際の Genzu へプログラムで再投入した検証。実機の Copilot が MCP で自律調査した結果ではない。評価は常に `fixture_only` とし、実機確認・人の承認・本番データベースでの実測と分離する。
