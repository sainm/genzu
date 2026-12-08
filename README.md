# Genzu（源図）

日本の複雑な既存システムから、**一度復元して、人に引き継げる日本語の設計書**を AI で作るプロジェクトです。論点の根拠を仕様やソースの固定版に戻せるようにし、交付後は受領チームが Excel を手動で維持できます。

> 現在は設計・操作原型の段階です。このリポジトリに運用アプリケーションは含まれていません。

## 現行設計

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
- 実装言語は未確定。 Java は検証例の一つであり、製品を Java に限定しない。

旧版の詳細、AI 調査、画面構成は v0.2 として履歴に残しています。矛盾する箇所は v0.3 を優先します。
