# Genzu v0.3 | 取込記録とローカル Agent 読取の実装

## 動作する範囲

これは読取スライスの実装メモ。現在はさらに既存 Snapshot の列挙、Run の作成、Graph 照会、Attempt の取得と同じ Run への草案提出に対応（署名と引数は MCP のツール一覧に掲載）。レビューと交付は Web 専用。[現在の非 AI ワークフロー](implementation-non-ai-workbench-ja.md)

Web の Run ID をローカル Agent に渡し、MCP stdio で同じ Run、固定版の資料範囲、検索結果、原文と Evidence ID を確認できる。Rust の単一バイナリは引数なしで HTTP を提供し、`mcp` 引数で stdio を提供する。両者は同じ Rust の Repository と同じローカルデータディレクトリを使用する。プロトコルは公式 Rust SDK（rmcp）で処理する。

| Tool | 引数 | 出力 |
| --- | --- | --- |
| `genzu_get_run` | runId | run、runPath、索引数・除外数 |
| `genzu_list_sources` | runId、offset（任意） | 50 件ごとの索引対象・除外記録、nextOffset |
| `genzu_search_source` | runId、query、limit（任意） | search。検索結果は位置案内であり根拠ではない |
| `genzu_read_source` | runId、sourceId、startLine、endLine | evidence。Web と同一の ID、範囲、SHA-256 |

ツールは Run から Snapshot を取得し、呼出側の Snapshot 指定、任意フォルダー、URL、ファイル書込を受け付けない。現在の MCP 対象はローカル単一利用者の `workspace` プロジェクト。Run ID は認証情報ではない。この実装を共有ネットワーク上に公開しない。エディターが使うモデルへの送信は Genzu の制御外なので、社内資料での利用はその環境で許可されている場合に限る。

## 取込と検索の意味

ブラウザーは複数回の選択を通してソース群 ID・相対パス・除外理由を保持する。除外された本文は送信しない。固定版と同じファイルを再選択しても除外扱いにはしない。バージョン管理内部や依存・ビルドディレクトリは対象範囲の外とする。

- `excluded` のある新規保存は `genzu.snapshot.v2`。同じ一覧と資料なら選択順で ID は変わらない。除外記録が異なれば別の Snapshot とする。
- `excluded` がない従来の `genzu.snapshot.v1` は ID と Evidence ID を維持する。取込範囲は不明であり、除外なしとは見なさない。
- `no_match` は索引対象内の正常 0 件。除外資料は未検索。固定版の保存済み本文を読み出せない場合は `source_unavailable`。いずれも資料全体の不存在を示さない。

## VS Code から試す

まず Web を起動して資料を保存し、Run を作る。VS Code の MCP 設定にローカル stdio サーバーを追加する。以下の絶対パスは利用者の環境に合わせる。

```json
{
  "servers": {
    "genzu": {
      "type": "stdio",
      "command": "/absolute/path/to/genzu/server/target/debug/genzu",
      "args": ["mcp"],
      "env": {"GENZU_DATA_DIR": "/absolute/path/to/genzu/.genzu"}
    }
  }
}
```

`GENZU_DATA_DIR` は引数なしで起動した Web と同じ、既存の絶対パス。Windows の場合は実際の `genzu.exe` パスに置き換える。Copilot の Agent 画面で「Genzu の Run ID … を取得し、出荷条件を検索して根拠 ID と未検索範囲を示して」と指定する。[VS Code の MCP 設定](https://code.visualstudio.com/docs/agent-customization/mcp-servers) · [共通 Skill](../../skills/genzu-source-investigation/SKILL.md)

### 設計書一式を作る場合

1. Web で資料を取り込んで Run を開始し、「設計書一式の作成を始める」を選ぶ。接続確認にはまず公開サンプルを使う。
2. VS Code Copilot のワークスペースで [共通 Skill](../../skills/genzu-source-investigation/SKILL.md) を利用できるようにし、画面に表示された依頼文を一回渡す。Web を閉じても Agent が別 Run を作らないよう、指示された Run ID と固定版を確認する。
3. Copilot の実行結果が元の Run に戻ったことを Web で確認する。業務概要・技術概要・同じ用例 ID の両視点の記述を照合する。調査が中断したら、同じ Run の未完了の単位を再開する。
4. レビューで確認した後、二冊の Excel／Markdown を一つの ZIP で交付する。MCP の作業完了だけで正式交付が済んだとは扱わない。

Copilot の Agent が読む資料は、そのモデル経由での処理が許可されたものに限る。Genzu の Web／MCP がローカルであることだけでは、利用するモデルへのデータ転送がないとは言えない。[現行の一式生成・受入手順](project-design-book-ja.md)

## 検証と未実装

`tests/workbench-mcp.cjs` は Chromium で二つのフォルダーを取込み、Run を作って開き直し、別プロセスの MCP で同じ Run と引用を検証する。索引外にしかない語の正常 0 件、別版の原文拒否、保存済み原文の取得失敗も区別する。Playwright と Chromium が使用できる開発環境で実行する。

```sh
node tests/workbench-mcp.cjs
```

この検証は MCP プロトコルと Web の連携確認であり、VS Code Copilot の実機確認ではない。AI 内蔵実行は対象外。企業向け認証・権限管理と実クライアントの受入は、このローカル実装では提供・検証していない。
