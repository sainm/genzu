# 復元・引継ぎスタジオ v0.4 | 実装と確認

1. URL、フォルダー、ZIP のいずれかを取り込む。Git／SVN は版の手入力不要。取込後、システム鳥瞰・生成計画を開く。旧固定版も開ける。
2. 鳥瞰からファイル分類、モジュール、技術・構成候補、根拠と未分類を確認。「設計書一式の作成を始める」で資料群・固定版・採用カタログを同じ Run に固定する。個別の出力文書を手で選ぶ必要はない。
3. ローカル Agent が同じ Run を調査し二冊の草案を返す。Web の業務本体、実装構造、関係グラフ、証拠・文書レビューは別の作業域。レビューの用例を選んだ状態で業務／技術の正文と根拠を往復できる。
4. 判断は必要な用例・記述から随時保存。照合後、残課題のある場合は確認済み範囲を明示して限定交付可能。正式交付の条件を満たさなければ草案のみ。正式／限定 ZIP は発行記録から再取得でき、オフライン双方向索引を含む。
5. 差戻し・留保を再調査する場合、固定版と Run を維持する。Agent へ渡すのはその記述のみ。完了済みの生成単位を一式やり直さない。

主な追加 API（`/api/v1/projects/{project}` 以下）：

- `GET /snapshots/{id}/project-profile`：固定版の鳥瞰、根拠、計画のプレビュー。決定的な出典を優先し、前後端構成の候補と独立配備の確認を区別。
- `GET|POST /cases`、`GET /cases/{id}`、`POST /cases/{id}/snapshots`：案件・固定版履歴。管理対象の Run を作成する場合は `POST /runs` の任意 `studio` に対象資料群を指定。
- `GET /runs/{id}/book-plan`、`GET /runs/{id}/coverage`、`POST /runs/{id}/review-decisions`：版固定の計画、用例／根拠不足、途中の照合を取得・記録。MCP の生成ガイドも固定計画を返す。
- `POST /runs/{id}/deliveries/limited`：人が確認した用例 ID の明示が必要。正式交付は既存 `/export` を利用。両方を `GET /runs/{id}/deliveries` で確認できる。

自動追加：アクティブな調査リースを持つ Agent は、登録済みの明細章に対応する未割当の実装資料を見つけた場合、`genzu_add_generation_chapter` で現在の計画版、理由、固定版の引用を提出する。対象外の資料、既存章の重複取り込み、整稿後の変更は拒否する。初期カタログは不変で、計画の変更履歴と追加単位は同じ Run に保存され、作成画面に表示される。詳細単位の既存原稿は保持し、執筆済みまたは執筆中の概要・用例だけ追加分を反映して再作成する。章の追加は内容の承認ではない。

**制約**：静的な接続は実行の立証ではない。動的 SQL、リフレクション、環境依存の処理、未取得資料は確認限界として示す。限定交付の範囲外の正文・出典は同梱しない。用例・技術・根拠の網羅性は、Scripted Agent の作業完了数から推定しない。今回のモデル接続は既存のローカル MCP。外部 RAG の連携、実案件での大規模性能、顧客様式の忠実再現は別の受入対象。

## 確認

```sh
cargo test --locked --manifest-path server/Cargo.toml
cargo build --locked --manifest-path server/Cargo.toml
npm --prefix web run build
node tests/restoration-studio-http.cjs
node tests/restoration-studio-browser.cjs
node tests/shirube-project-book.cjs
```

最後の二つには Playwright／Chromium、Shirube 試験には `genzu-samples` の対象固定版が必要。Shirube のブラウザー回帰は、取込から計画、同じ Run の MCP、レビュー、正式交付の阻止と限定 ZIP の取得を確認する。AI の文面は検証用で、実モデルの品質合格を意味しない。

## 統合後に停止した明細・未分類資料を解決する

この二つは照合での「差戻し」と区別する。業務上の誤りは該当記述の改訂、未調査の章は **AI 調査 → 調査範囲の確認** で扱う。固定版に存在しない原文を補う場合は別の固定版が必要。未取得の原文を確認済みと扱わない。

1. 統合済みの復元案件で、確認者・再調査理由を入力し、停止した明細だけを選ぶ。一度に複数選択できる。「選択した明細を再調査に戻す」で同じ Run のキューを再開する。編集中の記述は先に保存する。
2. 同じ Run のローカル Agent で続行する。選んだ明細と両冊の概要・用例を再作成する。選ばなかった停止明細は未確認のまま。完了した他の明細は保存済みの改訂を取り込む。変更のない明細は同一版・同一内容の場合のみ照合を継承し、共通ルール・概要が変わった場合は継承しない。再作成した概要と用例は同文でも再照合する。
3. 再統合後、記述を人が照合する。自動分類できなかったファイルは **調査範囲の確認** で原文を開き、各ファイルの判断理由を記入する。採用には当該ファイルを引用する確認済み記述が必要。対象外は草案に引用がない資料のみ。記入した行だけを保存でき、空欄の資料・索引対象外の履歴不明は正式交付を止める。これは資料の適用判定であり、業務資料への格上げや証拠の追加ではない。
4. 未判定がゼロになっても、業務一覧と実装入口の照合等は別途必要。新たに草案を提出した場合は資料判定をやり直す。正式 ZIP の `delivery-manifest.json` では `generationCoverage.fileDispositions` に資料 ID、処置、理由、確認者、改訂番号と採用時の記述 ID を記録する。限定 ZIP にこの一覧を含めない。交付済みの ZIP は発行記録から当時のバイト列を再取得する。

**更新規約**（案件の `/runs/{id}/generation` 以下）：

- GET の `reviewControl.revision` は現在の文書改訂、`workflowRevision` は今回の統合改訂。`POST /recover` と `POST /source-decisions` はそれぞれを `expectedRevision`・`assemblyRevision` とし、`snapshotId`・`reviewer`・`idempotencyKey` も必須。前者は `unitIds`・`reason`、後者は `decisions: [{sourceId, treatment: "included" | "out_of_scope", reason}]` を指定する。固定範囲、重複、資料と引用の関係をサーバーで検証する。直後の同一再送は冪等、異なる改訂や別の統合回は 409。これらの判断は MCP に委任しない。
- 不変の workflow 改訂を先に確定する。SQLite への反映が中断された場合、次の参照時に統合改訂と再開記録から同じキューを復元する。組立の冪等キーは再開改訂ごとに異なる。未統合の再試行は `startRevision` を `expectedRevision`（HTTP はクエリ、MCP は引数）に指定する。旧リース・統合済みキューへの書込みは不可。
- 回帰：`node tests/generation-recovery-http.cjs`。Playwright を導入し `CHROMIUM_BIN` を指定すると Web の再調査・資料判定操作も検証する。統合と再開の間の書込中断、二回の再調査、旧版・リースの拒否、担当者の追記、限定 ZIP と正式 ZIP の再取得を含む。MCP の記述は固定のテスト入力であり、実モデルの受入ではない。
