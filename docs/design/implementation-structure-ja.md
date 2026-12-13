# ソース構造索引（決定的・非 AI）

固定 Run の「構造を抽出」で言語ごとの宣言と根拠行を確認する。構造の根拠は不変 Snapshot のファイルから取得し、元ファイルを実行しない。候補は実行時の経路、設計の意図、承認を意味しない。未確認の関係は Graph 上の確定関係に自動変換しない。

| 対象 | 構造の抽出／接続候補 | 調査が必要なもの |
|---|---|---|
| JSP・Struts・Java | 同一ソース群のフォーム action → 一意な Struts action path → `type` に書かれた完全修飾名と一致する Java `package` / トップレベル class 宣言。Java ファイル名とクラス名を照合し、package と class を同じ根拠範囲で開けるものに限る | JS によるイベント置換、EL、Struts の module prefix/extension、継承、呼出チェーン、実行時の遷移 |
| Web 配置設定 | `WEB-INF/web.xml` の Struts `ActionServlet` の `config` / `config/N` で指定された単一の文字列パスを、同じ Web ルートの Struts 構成ファイルに照合 | web-fragment、vendor 設定、複数ファイルリスト、外部 XML、変数 |
| Java / Spring 表記 | 単一のトップレベルクラスに隣接した一意のクラス `RequestMapping` と、クラス直下の具体的なメソッドに隣接した単一リテラルの Mapping を合成。クラス側・メソッド側を別証拠として参照 | インポート解決、継承、コンテキストパス、プレースホルダー、複数パス、定数、DI |
| Thymeleaf + Spring MVC | 同一ソース群・同一 Maven 風 Web モジュールの `th:action` と HTTP メソッドを、唯一の `@Controller` の単一リテラル Mapping に照合。リテラル戻り値の画面名 → テンプレート、フォームの静的 `name` → 単純な `@RequestParam` も候補を出す | 動的 URL、複数候補、フォーム設定の置換、`th:field` と DTO/Bean の展開、プロファイルや JavaScript による実行時変更 |
| Java 呼出・JDBC | フォーム処理から、同一ソース群で型と呼出先が一意な final フィールド／同クラスの呼出を最大 5 段たどる。明示 `JdbcTemplate` の SQL リテラルは同じ群の一意な DDL へ照合 | 依存性注入の実体、継承、オーバーロード、SQL 組立て・間接変数、データベースでの実行と結果 |
| JS/TS（React 等）＋ Express 表記 | 引数が単一のルート文字列の `fetch('/x')` と、同一ソース群・別ファイルの `app.get('/x', handler)` / `router.get(...)` の一意な静的 GET パスを照合 | リクエストオプション、Axios、ルーター mount、import、base URL、別環境、動的パス |
| Python Web 表記 | Flask／FastAPI 類似の単一のルート文字列を持つデコレーターの宣言 | ルーター登録・実体判定・prefix・実際のバインド |
| Java ORM 表記／SQL | Java の明示的な `@Table(name = "...")` と同じソース群の一意な `CREATE TABLE` を文字列で照合 | SQL 構文全体、実行クエリ、クラス名から推定したテーブル、動的 SQL、実 DB |

ソースや設定を実行しない。曖昧、動的、欠落、走査対象外は不明として扱う。コメント／一般的な文字列は除外するが、完全な言語構文木や名前解決ではない。つながる構造候補も人が設定や原文を確認する。

## API と上限

`GET /api/v1/projects/{projectId}/runs/{runId}/structure`。各関係は `candidateId`、`kind`、両側の `anchorId`、`status=candidate` を返し、アンカーは source ID と原文の行範囲を返す。同じ Run で候補の ID は安定する。変換版の異なる索引を再生成する場合は安定性を保証しない。対応する静的接続先が複数／なしの場合は `gaps` とし、別のソース群にある一致を代用しない。除外資料・読出不能・親版の不明な範囲があれば候補の網羅性は保証されない。

1 ページの既定値は宣言 600 件、候補 350 件、未接続 350 件。読出不能のパス一覧は先頭 50 件。固定版を通して同名の定義を照合し、絞り込みとページ分割はその後に行う。宣言 100,000 件、関係 150,000 件が解析上限。走査した結果の宣言数は保持し、上限で宣言の一意性を確認できないときは自動接続しない。Java の入れ子判定は 1 ファイル 20,000 行以内。これは実案件の全言語・全規模・性能を保証するものではない。

検証：`cargo test --locked --manifest-path server/Cargo.toml structure`。Chromium を使う操作試験は `node tests/source_structure_browser.cjs`。複数モジュールの旧 Java Web、新規 Spring、JS/TS、ORM/DDL、曖昧な参照先、650 件の宣言をまたぐ検索、固定版の証拠クリックを対象とする。

実プロジェクト例：Shirube の公開フォームから公開 Controller → Service → 版判定（ReleasePolicy）および JDBC の公開記録 → `change_release` DDL の候補列を確認する。各辺は同じ固定版を参照し、Graph に取り込んでも候補のまま扱う。実行時の呼出・画面の動作を保証するものではない。

```sh
git -C /path/to/genzu-samples archive --format=zip -o /tmp/shirube.zip d38a623 samples/shirube
GENZU_SHIRUBE_ZIP=/tmp/shirube.zip cargo test --locked --manifest-path server/Cargo.toml --lib real_shirube_release_trace -- --ignored
```
