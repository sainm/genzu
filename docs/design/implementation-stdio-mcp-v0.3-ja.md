# Genzu v0.3 | 取込記録とローカル Agent 読取の実装

## 動作する範囲

これは読取スライスの実装メモ。現在はさらに既存 Snapshot の列挙、Run の作成、Graph 照会、Attempt の取得と同じ Run への草案提出に対応（署名と引数は MCP のツール一覧に掲載）。レビューと交付は Web 専用。[現在の非 AI ワークフロー](implementation-non-ai-workbench-ja.md)

Web の Run ID をローカル Agent に渡し、MCP stdio で同じ Run、固定版の資料範囲、検索結果、原文と Evidence ID を確認できる。Rust の単一バイナリは引数なしで HTTP を提供し、`mcp` 引数で stdio を提供する。両者は同じ Rust の Repository と同じローカルデータディレクトリを使用する。プロトコルは公式 Rust SDK（rmcp）で処理する。

| Tool | 引数 | 出力 |
| --- | --- | --- |
| `genzu_get_run` | runId、offset・expectedRevision（任意） | run、runPath、索引数・除外数、workflow と当該ページの記述・照合結果 |
| `genzu_resume` | runId、snapshotId | 次の操作（nextAction）、作業数、修正対象 ID |
| `genzu_get_generation` | runId、offset（任意） | nextAction、unitCount、units、nextOffset。索引が 500 件超または計画が 48 単位超の場合は 12 単位ずつ |
| `genzu_read_structure` | runId、page・pageSize・search・profile（任意） | anchors、contextAnchors、links、gaps、nextPage、analysisTruncated |
| `genzu_list_sources` | runId、offset（任意） | 50 件ごとの索引対象・除外記録、nextOffset |
| `genzu_search_source` | runId、query、limit（任意） | search。検索結果は位置案内であり根拠ではない |
| `genzu_indexed_search` | runId、query、sourceSetId・pathPrefix・extension・limit・cursor（任意） | 対象件数、検索済み件数、除外・読取不能件数、一致箇所、nextCursor |
| `genzu_read_source` | runId、sourceId、startLine、endLine | evidence。Web と同一の ID、範囲、SHA-256 |

### 資料範囲と再開の判定

- 案件の Run は作成時の計画に記録した資料群だけを調査する。生成開始前も同じ。旧 Run は生成計画の資料群を使い、計画のない旧 Run に限って固定版全体を参照する。資料一覧・除外記録・版管理情報・構造索引・検索・引用は、ページ分割の前に絞り込む。同名ファイルがあっても資料群をまたがない。
- Web の `GET /runs/{id}/sources`、`POST /runs/{id}/search`、`POST /runs/{id}/indexed-search`、`POST /runs/{id}/read` は MCP と同じ範囲・同じ根拠 ID を使う。取込時の全体確認は従来の `/snapshots/{id}` 配下で行う。Run では範囲外の資料群を指定した検索は 422、範囲外の原文取得は 404。検索カーソルは別の Run で再利用できない。除外記録がない旧版の件数は引き続き不明。
- `GET /runs/{id}/generation` と MCP は全作業の状態から同じ `nextAction` を判定する。通常は `claim_next`（作業取得）→ `wait_for_lease`（取得済み、別の担当は待つ）→ `assemble`（統合）→ `return_to_web`（人が確認）。必須章の停止で後続に進めなければ `resolve_blocked_in_web`。差戻しは `repair_only`、中止は `stop_cancelled`。生成計画がなければ `genzu_resume` は `check_plan_in_web` を返す。ページ内に未着手の章があるだけでは取得可能とは判定しない。

構造索引の page は 0 から始め、同じフィルターで nextPage が null になるまで取得する。contextAnchors は当該ページの関係や未接続箇所の参照先であり、宣言の総件数に重複加算しない。従来の truncated は分割表示でも true になる。解析上限の到達は analysisTruncated で判定する。

計画の nextOffset は `genzu_get_generation` に渡す。統合後の記述が 48 件を超える場合は 12 件ずつ返す。workflow.nextOffset を `genzu_get_run` の offset に、最初の workflow.revision を expectedRevision に指定する。版が変わった場合は conflict を返す。照合結果はそのページの記述に対応するものだけを返す。

ツールは Run から Snapshot を取得し、呼出側の Snapshot 指定、任意フォルダー、URL、ファイル書込を受け付けない。現在の MCP 対象はローカル単一利用者の `workspace` プロジェクト。Run ID は認証情報ではない。この実装を共有ネットワーク上に公開しない。エディターが使うモデルへの送信は Genzu の制御外なので、社内資料での利用はその環境で許可されている場合に限る。

## 取込と検索の意味

ブラウザーは複数回の選択を通してソース群 ID・相対パス・除外理由を保持する。除外された本文は送信しない。固定版と同じファイルを再選択しても除外扱いにはしない。バージョン管理内部や依存・ビルドディレクトリは対象範囲の外とする。

- `excluded` のある新規保存は `genzu.snapshot.v2`。同じ一覧と資料なら選択順で ID は変わらない。除外記録が異なれば別の Snapshot とする。
- `excluded` がない従来の `genzu.snapshot.v1` は ID と Evidence ID を維持する。取込範囲は不明であり、除外なしとは見なさない。
- `no_match` は索引対象内の正常 0 件。除外資料は未検索。固定版の保存済み本文を読み出せない場合は `source_unavailable`。いずれも資料全体の不存在を示さない。

## Web → デスクトップ Agent → Web

1. 取り込み前でも「ローカル Agent で実行」を確認できる。「初回だけ」からこの Web と同じ `GENZU_DATA_DIR` と実行ファイルを含む設定を表示し、選んだクライアントに登録する。Web はクライアントの設定ファイルを変更しない。
2. ソースを取り込んで「設計書一式の作成を始める」を選ぶ。作成済みの Run で「Copilot でこの Run を開く」または「Codex でこの Run を開く」をクリックする。外部アプリを開く確認が出た場合は、表示されたアプリを確認する。
3. ローカル Agent に同じ Run・Snapshot の依頼文が入る。内容を確認して一度だけ送信する。Agent は MCP の `genzu_get_generation_guide` から、同梱 Skill とテンプレート定義を読むため、この連携に別の Skill インストールは不要。
4. Web は作業の取得と草案の返却を表示する。アプリを開いただけでは「作業を取得済み」にならない。返却後は Web で両冊を照合・交付する。

### 初回の接続先と動作条件

- **GitHub Copilot**: [VS Code Agents ウィンドウのディープリンク](https://code.visualstudio.com/docs/configure/command-line#_prepare-a-new-agent-session-draft)に対応した VS Code（1.140 以降）が必要。登録は [Copilot Global の構成](https://code.visualstudio.com/docs/agents/reference/mcp-configuration)を優先し、`~/.copilot/mcp-config.json`（`COPILOT_HOME` を設定した場合はその下）の `mcpServers.genzu` に表示された内容をマージする。既存の VS Code 管理設定向けの追加リンクは別に設けている。リモート環境ではなく同じ PC のローカルセッションを選ぶ。
- **Codex**: [ChatGPT デスクトップの Codex ディープリンク](https://learn.chatgpt.com/docs/reference/commands#deep-links)を使う。Web の設定を `~/.codex/config.toml` の `[mcp_servers.genzu]` と `[mcp_servers.genzu.env]` に登録し、新しいローカルチャットを開く。既に同名があれば重複登録せず更新する。
- 連携ボタンはクライアントの入力欄を準備するもので、自動送信はしない。開けない場合、古いクライアント、既存の入力がある場合は、同じ Run の指示をコピーして渡せる。URL には固定の依頼文と ID のみを入れ、資料、ローカルパス、認証情報は入れない。
- 「受付待ち」は作業の取得がまだ観測されていない状態で、MCP 未登録を意味しない。「取得済み」は有効な作業割当を示し、クライアントの生存やオンライン状態を保証しない。期限切れや一時停止時は同じ Run で続けられる。画面からネットワーク状態を取得できない場合は最終取得結果として表示する。
- Genzu の Web／MCP がローカルでもモデルへのデータ転送がないとは言えない。資料は利用するモデルでの処理が許可されたものに限る。初回は公開サンプルを使う。[現行の一式生成・受入手順](project-design-book-ja.md)

## 検証と未実装

`tests/workbench-mcp.cjs` は Chromium で二つのフォルダーを取込み、Run を作って開き直し、別プロセスの MCP で同じ Run と引用を検証する。索引外にしかない語の正常 0 件、別版の原文拒否、保存済み原文の取得失敗も区別する。Playwright と Chromium が使用できる開発環境で実行する。

```sh
node tests/workbench-mcp.cjs
```

この検証は MCP プロトコルと Web の連携確認であり、VS Code Copilot の実機確認ではない。AI 内蔵実行は対象外。企業向け認証・権限管理と実クライアントの受入は、このローカル実装では提供・検証していない。

## 固定範囲を対象とした補足調査

`genzu_investigate` は runId と view（modules、logic、dependencies、tasks）を受け取り、20 件ずつ返す。次ページでは同じ条件に offset と expectedRevision を付ける。logic と dependencies は module、layer、sourceId、search で、tasks は statementId と search で絞り込める。処理候補は証拠ではない。開始行と終了行を使い `genzu_read_source` で引用を確定する。比較元の指定、調査計画への反映、受入評価は Web の操作に分離している。

同じ資料群の版を比較するときは、資料群 ID と相対パスで除外記録も照合する。片方だけに索引がある場合、今回未索引（`not_indexed`）、比較元未索引（`newly_indexed`）、索引のない側の取込範囲不明（`coverage_unknown`）は追加・削除に数えない。関連する記述と参照元は再照合候補として残し、解析範囲に制約がある場合は旧版の章を再利用しない。

| Run 配下の API | 用途 |
| --- | --- |
| GET investigation?view=changes&baseRunId=… | 同じ案件・同じ資料群の変更点と間接影響を確認する |
| POST generation/increment | baseRunId と baseRevision を確認し、最初の作業取得前に差分計画を保存する |
| GET evaluations | 評価基準の例と当該調査の評価履歴を読む |
| POST evaluations | revision、useCaseId、client、model、mode、rubric と実行記録の traceSha256 を照合する。人の判定時は同じ入力に review を加える |

評価用 API は初回統合時の版、草案ハッシュ、対象用例と基準を評価 ID に含める。照合中の版変更や別のモデルの評価 ID に対する判定は conflict で拒否する。結果はデータ領域の evaluations に追記し、確認時は記録のハッシュを検証する。
