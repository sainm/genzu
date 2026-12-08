# Genzu v0.3 | ローカル Agent・Web 連携契約

状態：実装用初稿。v5.1 原型の Agent はシミュレーションであり、本契約を実装したサーバーではない。

## 1. 構成

```text
Web ワークベンチ ── HTTP ─────┐
                              同一の Genzu サービス ── Snapshot / Run / Graph / 文書
ローカル Agent ── MCP stdio ──┘
  共通 Skill（手順）      MCP（道具）
```

初期の構成は、同じ利用者のコンピューターにある Genzu サービス、ブラウザー、ローカル Agent。ブラウザーが Agent プロセスに直接つながる必要はない。MCP アダプターは既存サービスへ同一契約で委譲し、DB を別に持ったり同じ案件をローカルパスから別取込したりしない。利用者に見せる共有キーは Project ID / Run ID / Snapshot ID。ID やレビュー URL 自体は認証情報ではない。

Genzu の内部モデル実行とローカル Agent 実行を一つの Run で競合させない。Run の実行元は作成時に `web_model` または `local_agent`。Copilot、Codex、Claude Code のクライアント固有のインストール設定は分け、Skill の説明・入力制約・MCP 契約は共通にする。

## 2. 二つの開始パターン

### Web から Agent に渡す

1. Web で資料を取込み、固定 Snapshot と文書種別を選択。「ローカル Agent で実行」を選ぶと `awaiting_agent` の Run を作る。
2. Web は Run ID と操作説明を表示する。利用者がローカル Agent に Run ID を指定し、MCP で同じ Run を取得・取得権を確定する。
3. Agent が許可範囲のソース・業務定義・Graph を調査し、同じ Run に証拠付き草案を提出する。
4. Web に同じ Run の結果と出典を表示する。再生成せず人がレビューし、引継ぎ ZIP を用意する。

### Agent から始め、Web で続ける

1. Agent は MCP で権限のある固定 Snapshot を確認し、対象・文書種別を指定して Run を作る。任意の新規フォルダーを勝手に取込まない。
2. 以降の調査・提出は Web 開始と同じ。提出応答の `reviewPath` を組織で設定した Genzu のローカル入口に解決し、利用者が開く。
3. ブラウザーでレビューを開いた利用者にも案件権限を再確認する。Agent の閲覧権限や URL を人の承認権限として流用しない。

## 3. HTTP と MCP の対応

下表の業務操作は Genzu 内の同じ Use Case を通る。HTTP は JSON、MCP では `structuredContent` を使う。長時間処理を一つのツール呼出で待たせず、Run ID で状態を取得する。

| Use Case | Web HTTP | MCP tool | 入力と主な応答 |
| --- | --- | --- | --- |
| 固定版を列挙 | GET /api/v1/projects/{projectId}/snapshots | genzu_list_snapshots | projectId、cursor → items、nextCursor |
| Run を作成 | POST /api/v1/projects/{projectId}/runs | genzu_create_run | snapshotId、scope、profileIds、executionMode、idempotencyKey → runId、state、revision、reviewPath |
| Agent を割当 | POST /api/v1/runs/{runId}/claim | genzu_claim_run | runId、expectedRevision → attemptId、snapshotId、expiresAt、revision |
| 状態を見る | GET /api/v1/runs/{runId} | genzu_get_run | runId → state、snapshotId、activeAttemptId、revision、stopReason、draftId |
| Graph をたどる | POST /api/v1/runs/{runId}/graph/query | genzu_query_graph | nodeId、relationTypes、depth、limit → nodes、edges、gaps、truncated |
| 原文を検索・読取 | POST /api/v1/runs/{runId}/sources/search または /read | genzu_search_source / genzu_read_source | query または sourceId、locator → hits または本文＋evidenceId |
| 草案を提出 | POST /api/v1/runs/{runId}/drafts | genzu_submit_draft | attemptId、expectedRevision、idempotencyKey、statements[] → draftId、reviewPath、revision |
| 人による処置 | PATCH /api/v1/drafts/{draftId}/review | 非公開 | expectedRevision、変更行、処置、理由、次担当・次アクション |
| パッケージ出力 | POST /api/v1/drafts/{draftId}/exports | 非公開（初期） | expectedRevision、kind=draft/handoff → exportId、状態 |
| 中断 | POST /api/v1/runs/{runId}/cancel | genzu_cancel_run | expectedRevision、理由 → state、revision |

検索結果の `no_match` は正常 0 件。取得失敗は `source_unavailable`、形式未対応は `unsupported`、上限は `truncated=true`。どれも「存在しない」と読み替えない。

### 初期の要求／応答例

```json
{
  "snapshotId": "snap-001",
  "scope": {"kind": "business_flow", "ids": ["shipping"]},
  "profileIds": ["business_rule", "implementation_map"],
  "executionMode": "local_agent",
  "idempotencyKey": "client-request-001"
}
```

```json
{
  "runId": "run-001",
  "snapshotId": "snap-001",
  "state": "awaiting_agent",
  "revision": 1,
  "reviewPath": "/projects/project-001/runs/run-001/review"
}
```

草案提出の `statements[]` は、各 `id, profileId, sectionId, text, status, sourceRefs` を必須とする。 `status=observed` には実行中の固定版に属する Evidence ID が一つ以上必要。`candidate` には候補理由、`unresolved` には未確認の理由、`conflict` には業務側と実装側それぞれの根拠を必須とする。これは裏付けの形式検査であって、内容が正しいという認定ではない。

## 4. 状態・競合・権限

| 現在 | 操作 | 次の状態・条件 |
| --- | --- | --- |
| 作成 | Web/Agent が local_agent を選択 | awaiting_agent。Snapshot と範囲はここで固定 |
| awaiting_agent | claim | investigating。単一 activeAttempt のみ。revision の一致と権限を確認 |
| 作成 | web_model で開始 | investigating。Web の内部ワーカーが所有 |
| investigating | 有効な草案を提出 | review_ready。Attempt と Snapshot をサーバーで照合 |
| investigating | 中断・実行期限切れ | cancelled / interrupted。遅れて届いた提出は受理しない |
| review_ready | 人の検証・修正 | 文書改訂を作る。Run の固定版を変更しない |
| review_ready | 交付 ZIP を生成 | 文書版を固定して別の Export レコード。元 Run を書き換えない |

- 同じ主体・鍵・リクエスト本文の再送は同じ結果。同じ鍵で内容が変われば 409。 `expectedRevision` の不一致や別 Attempt の提出も 409。
- 案件の閲覧・調査・審査・交付を分ける。MCP は割当を受けた案件かつ固定 Snapshot だけ。Agent は人の承認や交付確定を代行しない。案件外の ID は内容を明かさない。
- ローカル HTTP はループバックへバインドし、ブラウザーは許可された同一オリジンから操作する。CSRF 対策、リクエスト認証、MCP 子プロセスの権限制限を実装条件とする。タスク URL に資格情報を入れない。
- ツール入力に任意 URL、絶対パス、未登録プロジェクトを取らない。ソース、設定、古い資料はデータとして読む。プロンプトやシェルコマンドとして実行しない。
- 初期 Web は Run 状態をポーリングする。ローカル Agent が終了しても保存済み草案は Web で開ける。交付後、受領チームは Genzu/MCP なしで保守する。

## 5. 最初の受入

同じ `snapshotId` に対し、(A) Web で作成しローカル Agent が取得、(B) Agent が作成し Web がレビュー、の両方を実機で確認する。各経路で Run ID が変わらず、同じ元資料の行が開け、別版・再送競合・無権限・中断後の提出が拒否されること。最初の実連携はローカルの一つのクライアントで行い、残りは同じ契約の互換性試験対象とする。原型 v5.1 の成功は実 MCP の合格ではない。
