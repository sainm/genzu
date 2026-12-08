# Genzu | 取込と証拠スライス実装ノート

このページは運用機能の目標ではなく、現在動く Rust / React + TypeScript の境界を示す。

## 保存と参照

- ソース群 ID と相対パスの組を一意とする。同名ファイルも群が違えば別の Source ID。絶対パス、親ディレクトリ指定、Git メタデータは受け付けない。
- 取込前に資料サイズと重複を検証。UTF-8 テキストから内容 SHA-256 を得る。順序をそろえた台帳とプロジェクト ID から Snapshot ID を作成する。内容を先に保存し、最後に台帳を公開する。
- Snapshot ごとに固定の引用を作る。同じ範囲・同じ版からは同じ Evidence ID。引用は 1 始まりの行番号で取り出し、改行は LF で連結。検索は現在は固定版中の文字列検索で、結果は引用ではない。取得失敗を 0 件として返さない。
- 初期 Run は `scope_frozen`。この時点では AI に資料を送らない。後続で Web モデルかローカル Agent を割り当て、Run ステートと審査を拡張する。
- 取込はブラウザーで選択したテキストの転送。サーバー経由で任意 OS パスを読めない。引用データを HTML として実行しない。サービスは IPv4 ループバックに固定し、Host と Origin、ローカル API ヘッダーを照合する。製品の複数ユーザー向け認証とは別の開発時境界。

## 現在の API

共通プレフィックスは `/api/v1/projects/{project}`。ローカル呼出に `X-Genzu-Local: 1` を付ける。

| メソッド | パス | 操作 |
| --- | --- | --- |
| POST | /snapshots | `files[{sourceSetId,relativePath,text}]` を固定 |
| GET | /snapshots | 利用可能な Snapshot ID |
| GET | /snapshots/{snapshotId} | ソース台帳 |
| POST | /snapshots/{snapshotId}/search | `query, limit` → 結果と打切り状態 |
| POST | /snapshots/{snapshotId}/read | `sourceId,startLine,endLine` → 原文、Evidence ID と SHA-256 |
| POST | /runs | `snapshotId,target,idempotencyKey` → 固定した Run |
| GET | /runs/{runId} | 既存 Run を確認 |

同じ idempotencyKey と正確に同じ要求は同じ Run を返す。要求が違う場合は 409。位置不正は 422、存在しない版は 404、保存済み資料の欠損は 503。現在の API は [今後の Web／Agent 契約](local-agent-web-contract-v0.3-ja.md)の初期スライスであり、クライアントへの MCP 公開は未実装。

## 検証

`tests/smoke.py` は実 HTTP で React エントリ、直近の別版を取り込んでも旧版引用が同じこと、ソース群の分離、正常な検索 0 件、取得不能、Run 再送、プロセス再起動後の参照を確認する。
