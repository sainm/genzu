# リポジトリ URL 取込

Genzu の取込画面で Git または SVN を選び、URL を入力して「URL から取り込む」。版の指定は通常不要。取得結果には URL／既定ブランチ（取得できる場合）を表示し、コミット ID やリビジョンは「バージョン詳細」を開いたときに表示する。調査・Agent 連携の手順は従来の固定版と共通。

| 取得元 | 版未指定 | 版を指定した場合 |
| --- | --- | --- |
| Git | 既定ブランチを shallow clone し取得した HEAD を固定 | 完全なコミット ID を shallow fetch 可能な場合だけ取得 |
| SVN | 対象ディレクトリーの HEAD のリビジョンを解決し、その数値版を export | 数値リビジョンを peg／operative revision の両方に用いて export |

## 制約

- サーバーに Git CLI／Subversion 1.9 以降の CLI（`--show-item` 対応）が必要。Git は HTTPS、SVN は HTTPS または svn://。URL 内の認証情報・クエリ・フラグメント、Git リダイレクト、SSH、ローカルファイル URL は対象外。端末の対話・認証キャッシュや Git 設定を継承しない。認証が必要な場合や社内 CA を端末側で利用できない場合は取得済みのフォルダー／ZIP で取り込む。
- Git のソースは `git archive` に従う（`export-ignore`／`export-subst` を含む）。サブモジュールと Git LFS の実体は追加取得しない。SVN externals も取得しない。これらを含める必要がある場合は、必要な実体を確保したフォルダー／ZIP を取り込む。ソースを実行せず、Git 作業ツリーを checkout しない。
- 一度に一件の取得。子プロセスには最大 90 秒と一時領域の監視上限（256 MiB、24,000 エントリー）、索引側には従来の ZIP／固定版上限を適用。一時コピーを永続保管せず、正常に読み取れた場合だけ新しい固定版を保存する。Windows では時間超過時に起動した直接の子プロセスを停止する。Web は引き続きローカル単一利用者用であり、ネットワークに公開しない。
- ローカル固定版は URL と取得されたバージョンを保持する。MCP と交付マニフェストでは `resolvedVcsOrigins` に版を記載し、URL を渡さない。手入力の版は従来通り `declaredVcsOrigins`。旧固定版の ID・来歴は変更しない。

## 検証

基本検証: `cargo test`、`npm --prefix web run build`。実ブラウザー検証: `GENZU_TEST_GIT_URL=… GENZU_TEST_SVN_URL=… node tests/vcs-url-browser.cjs`。認証不要の検証リポジトリを一つ以上指定し、必要に応じて `GENZU_TEST_GIT_REVISION`／`GENZU_TEST_SVN_REVISION` に旧版を指定する。
