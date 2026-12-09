# Genzu（源図）

日本の複雑な既存システムから、**一度復元して、人に引き継げる日本語の設計書**を AI で作るプロジェクトです。論点の根拠を仕様やソースの固定版に戻せるようにし、交付後は受領チームが Excel を手動で維持できます。

> Rust と React/TypeScript によるローカル開発版が起動できます。取込・固定版・根拠・調査範囲と、ローカル Agent の読取専用 MCP が動作します。

## ローカル開発版を起動

リポジトリのルートで実行します。Rust 1.90 以上と Node.js 22 以上が必要です。

```sh
npm --prefix web ci
npm --prefix web run build
cargo run --locked --manifest-path server/Cargo.toml
```

ブラウザーで `http://127.0.0.1:4318` を開きます。Git のないフォルダー、または ZIP を展開したフォルダーを追加し、固定版として保存します。「原文を開く」で根拠 ID と SHA-256 を確認できます。別の固定版を保存しても、既存版の引用は残ります。

現在は UTF-8 のテキスト資料が対象です。ZIP の直接展開、バイナリ Office/PDF、構造解析、実 Graph、内蔵 AI、Agent 草案の書戻し、正式な Excel 交付は未実装です。取込上限は 2,500 ファイル・合計 16 MiB・1 ファイル 1 MiB。この段階は大規模案件の性能を保証しません。保存先は既定で `.genzu/`、上書きする場合は `GENZU_DATA_DIR` を設定します。ローカル単一利用者用なのでネットワークに公開しないでください。

```sh
cargo test --locked --manifest-path server/Cargo.toml
cargo build --locked --manifest-path server/Cargo.toml
python3 tests/smoke.py
```

## ローカル Agent と同じ Run を参照

Web で Run を作り、表示された ID をローカル Agent に渡します。MCP は `genzu mcp` で起動し、Web と同じ既存の `GENZU_DATA_DIR` を絶対パスで指定します。検索範囲と除外資料は区別され、Agent の引用は Web と同じ Evidence ID になります。

- [VS Code の設定・実装ノート](docs/design/implementation-stdio-mcp-v0.3-ja.md)
- [Agent 用共通 Skill](skills/genzu-source-investigation/SKILL.md)

## 現行設計

- [取込・証拠スライスの実装ノート](docs/design/implementation-intake-v0.3-ja.md)

- [詳細設計 v0.3：一回の復元と引継ぎ](docs/design/detailed-design-v0.3-ja.md)
- [開発着手仕様](docs/design/development-start-v0.3-ja.md)
- [ローカル Agent・Web 連携契約](docs/design/local-agent-web-contract-v0.3-ja.md)
- [操作原型 v5.1](prototypes/genzu-handoff-v5.1.html)：合成データの単体 HTML。保存してブラウザーで開けます。
- [引継ぎパッケージ契約](docs/design/handoff-package-v0.3-ja.md)
- [文書カタログ](docs/design/document-catalog-v0.2-ja.md)

## 決めた境界

- フォルダー、ZIP、管理系からのエクスポートを入力とする。Git commit は任意の来歴で、必須ではない。
- 構造索引と解析は AI 調査を助ける。業務仕様と実装を分け、Graph の関係も根拠を確認する。
- 編集できる日本語設計書、根拠、残課題、照合用マニフェストを交付する。運用時の常時同期と RAG 入庫は対象外。
- 実装は Rust と React/TypeScript。解析対象の言語とは独立しており、Java は検証例の一つです。

旧版の詳細、AI 調査、画面構成は v0.2 として履歴に残しています。矛盾する箇所は v0.3 を優先します。
