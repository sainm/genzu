# Genzu（源図）

日本の複雑な既存システムから、**一度復元して、人に引き継げる日本語の設計書**を AI で作るプロジェクトです。論点の根拠を仕様やソースの固定版に戻せるようにし、交付後は受領チームが Excel を手動で維持できます。

> 一回の依頼で設計書一式を作るための固定 Run、Agent 作業の分割・再開・統合、日本語の業務仕様書・システム詳細設計書の草案と交付を扱います。ローカル Agent が MCP 経由で執筆し、Genzu 自体はモデルを呼び出しません。

## 単一端末への配置と業務受入

[運用・受入手順](docs/design/production-guide-ja.md) に、実行パッケージ、3 クライアントの設定、再開、業務一覧との照合、顧客 Excel への転記、復旧の手順を記載しています。正式交付を復元案件に限定する場合は `GENZU_REQUIRE_STUDIO=1` で起動します。クライアントからの参照を 1 Run に限定する場合は MCP に `GENZU_RUN_ID` を指定します。

## 変更箇所の調査と生成結果の確認

- **AI 調査** で「業務ロジックと変更の影響」を開くと、モジュールごとの条件分岐・処理候補と関連ファイルを確認できます。同じ案件に新版を追加した場合は作業取得前に差分を適用できます。
- **証拠・文書レビュー** の「品質診断と補足調査」から、記述が不足している項目と関係する原文を開けます。
- **AI 生成結果の受入評価** は人による修正前の初回草案を対象に、用例ごとの記述と引用原文を照合します。[評価基準の例](eval/shirube-publication.json) と [実クライアントによる評価方法](docs/design/production-guide-ja.md) を参照してください。動作確認に使用した原稿は実モデルの評価に含めません。

## ローカル開発版を起動

リポジトリのルートで実行します。Rust 1.90 以上、Node.js 22 以上、同梱 SQLite をビルドするための C コンパイラーが必要です。

```sh
npm --prefix web ci
npm --prefix web run build
cargo run --locked --manifest-path server/Cargo.toml
```

ブラウザーで `http://127.0.0.1:4318` を開き、次の順に操作します。

1. リポジトリ URL、フォルダー、ファイル、または ZIP から取り込みます。Git／SVN の URL を使う場合は既定で最新を取得し、版を自動で固定します。Excel・Word/RTF・テキスト PDF は対応範囲で原文位置付きで取り込めます。索引外の資料と理由は固定版に残ります。
2. 「設計書一式の作成を始める」を選ぶと、一つの Run に固定範囲、文書種別と作業単位の候補を保存します。
3. Web の Claude Code・Copilot・Codex のいずれかで依頼を開始し、開いた依頼文を確認して送信します。Agent が同じ Run の作業を順に取り、根拠付き記述を提出し、同じ用例 ID で業務仕様書とシステム詳細設計書を対応づけます。単独の手入力草案は別モードです。
4. 業務と技術の草案を人が照合します。未確認は理由を残します。復元案件では正式交付前に業務一覧と検出入口を照合します。正式交付は、二冊の日本語 Markdown・編集用 XLSX・根拠・残課題・照合情報を持つ一つの ZIP です。

**バージョン管理は任意、固定版は必須です。** Git（HTTPS）または SVN（HTTPS／svn://）を選び、リポジトリ URL を入力します。Git は既定ブランチの HEAD、SVN は指定ディレクトリーの HEAD を使い、取得時点の正確な版を固定します。「指定バージョン」で任意の版も指定できます。URL 取込はローカルの Git／Subversion CLI が必要で、対話認証・埋込み認証情報は扱いません。認証が必要な場合は先に取得したフォルダーや ZIP を読み込めます。詳細は [リポジトリ取込](docs/design/implementation-vcs-url-ja.md) を参照してください。

テキストは UTF-8、ZIP は利用者が明示した場合に Windows-31J にも対応します。固定版は 8,000 ファイル・索引本文合計 64 MiB・1 ファイルの索引本文 1 MiB まで。ZIP 送信は 16 MiB、直接送信する設計資料は 1 MiB まで。PDF と旧バイナリ Word の本文抽出は任意のローカル変換器に依存し、読み取れない資料は確認済みとして扱いません。実企業ソースでの性能、VS Code Copilot 実機、各社テンプレートの忠実出力は未検証または範囲外です。保存先は既定で `.genzu/`。ローカル単一利用者用でネットワークに公開しないでください。

```sh
cargo test --locked --manifest-path server/Cargo.toml
cargo build --locked --manifest-path server/Cargo.toml
python3 tests/smoke.py
# 実サンプル（genzu-samples を隣に clone、Playwright/Chromium が必要）
node tests/shirube-project-book.cjs
# 参照アプリ単体の公開ルール検証（Maven と JDK が必要。AI 評価とは別）
bash tests/shirube-release-runtime.sh
```

## ローカル Agent と同じ Run を参照・提出

Web の「ローカル Agent で実行」から、初回だけ MCP の設定を登録します。一式作成を始めた後、Claude Code・Copilot・Codex の CLI 起動コマンドをコピーできます。対応する Copilot・Codex のデスクトップ環境では起動リンクも利用できます。Web の受付待ち・作業取得・草案返却は、実際の Run の状態に基づきます。検索範囲と除外資料は区別され、Agent の引用は Web と同じ Evidence ID になります。

- [VS Code の設定・実装ノート](docs/design/implementation-stdio-mcp-v0.3-ja.md)
- [Agent 用共通 Skill](skills/genzu-source-investigation/SKILL.md)

## 復元・引継ぎスタジオ v0.4

- [復元・引継ぎスタジオ 詳細設計書 v0.4](docs/design/reconstruction-studio-v0.4-ja.md)：システム鳥瞰、自動選書、用例レビュー、交付判定の設計・受入基準。
- [v0.4 の実装と確認方法](docs/design/implementation-restoration-studio-v0.4-ja.md)：現行の画面・API・受入試験と適用限界。
- [Shirube のソースのみを使う Copilot 双冊受入](docs/design/acceptance-shirube-live-ja.md)：入力 ZIP、操作手順、根拠の機械照合、業務／技術の判定表。
- [Shirube による復元・照合・引継ぎの受入](docs/design/acceptance-shirube-review-ja.md)：設計変更、チェック、指摘解消、公開を主たる業務例とする。
- [公開 Java 案件の双冊検証](docs/design/acceptance-public-holdout-ja.md)：解析・交付経路の外部サンプルであり、Genzu の業務要件や実行依存ではない。初稿と補正稿を別に比較する。
- [合成大規模データでの受入検証](docs/design/acceptance-scale-ja.md)：取込・MCP・照合保存・ZIP・再起動を通した計測。

## 現行設計

- [設計書一式の計画・Agent 実行・人の照合](docs/design/project-design-book-ja.md)

- [非 AI ワークベンチの実装と運用](docs/design/implementation-non-ai-workbench-ja.md)
- [設計資料とセル・段落・ページの根拠](docs/design/implementation-document-archive-ja.md)
- [永続検索索引](docs/design/implementation-index-ja.md)
- [ZIP 取込](docs/design/implementation-archive-ja.md)
- [構造アンカー](docs/design/implementation-structure-ja.md)
- [業務関係図](docs/design/implementation-graph-ja.md)
- [オフライン交付](docs/design/implementation-handoff-ja.md)
- [取込・証拠スライスの実装ノート](docs/design/implementation-intake-v0.3-ja.md)

- [詳細設計 v0.3：一回の復元と引継ぎ](docs/design/detailed-design-v0.3-ja.md)
- [開発着手仕様](docs/design/development-start-v0.3-ja.md)
- [ローカル Agent・Web 連携契約](docs/design/local-agent-web-contract-v0.3-ja.md)
- [設計書閲覧・照合の操作原型](prototypes/genzu-reader/)：Shirube を使った文書中心の操作原型。製品本体とは別に試せます。
- [操作原型 v5.1](prototypes/genzu-handoff-v5.1.html)：合成データの単体 HTML。保存してブラウザーで開けます。
- [引継ぎパッケージ契約](docs/design/handoff-package-v0.3-ja.md)
- [文書カタログ](docs/design/document-catalog-v0.2-ja.md)

## 決めた境界

- フォルダー、ZIP、管理系からのエクスポートを入力とする。Git commit は任意の来歴で、必須ではない。対象システムのビルドや起動も取り込みの前提にしない。
- 構造索引と解析は AI 調査を助ける。業務仕様と実装を分け、Graph の関係も根拠を確認する。
- 編集できる日本語設計書、根拠、残課題、照合用マニフェストを交付する。運用時の常時同期と RAG 入庫は対象外。
- 実装は Rust と React/TypeScript。解析対象の言語とは独立しており、Java は検証例の一つです。

旧版の詳細、AI 調査、画面構成は v0.2 として履歴に残しています。一式生成と二冊の交付には[現行仕様](docs/design/project-design-book-ja.md)を優先し、その他の矛盾は v0.3 を優先します。
