# ソース構造索引（決定的・非 AI）

固定 Run の「構造を抽出」で言語ごとの宣言と根拠行を確認する。構造の根拠は不変 Snapshot のファイルから取得し、元ファイルを実行しない。候補は実行時の経路、設計の意図、承認を意味しない。未確認の関係は Graph 上の確定関係に自動変換しない。

| 対象 | 構造の抽出／接続候補 | 調査が必要なもの |
|---|---|---|
| JSP・Struts・Java | 同一ソース群のフォーム action → Struts 1 の path / type、または JSP の s:form・s:url・s:a → Struts 2 の name / class → 完全修飾名で一致した Java クラス → 一意な execute / perform。通常の JSP form は同一モジュールの HTTP メソッド・パスが一致すれば Spring 受付にも接続（既知の `${pageContext.request.contextPath}` 接頭辞だけを除去） | JS によるイベント置換、EL、Struts の module prefix/extension、継承、ワイルドカード、明示メソッドへの振り分け、実行時の遷移 |
| Web 配置設定 | `WEB-INF/web.xml` の Struts `ActionServlet` の `config` / `config/N` で指定された単一の文字列パスを、同じ Web ルートの Struts 構成ファイルに照合 | web-fragment、vendor 設定、複数ファイルリスト、外部 XML、変数 |
| Java / Spring 表記 | 単一のトップレベルクラスに隣接した一意のクラス `RequestMapping` と、クラス直下の具体的なメソッドに隣接した単一リテラルの Mapping を合成。クラス側・メソッド側を別証拠として参照 | インポート解決、継承、コンテキストパス、プレースホルダー、複数パス、定数、DI |
| Thymeleaf + Spring MVC | 同一ソース群・同一 Maven 風 Web モジュールの `th:action` と HTTP メソッドを、唯一の `@Controller` の単一リテラル Mapping に照合。リテラル戻り値の画面名 → テンプレート、フォームの静的 `name` → 単純な `@RequestParam` も候補を出す | 動的 URL、複数候補、フォーム設定の置換、`th:field` と DTO/Bean の展開、プロファイルや JavaScript による実行時変更 |
| 画面のない入口 | Spring `@Controller`・`@RestController` の単純な GET / POST / PUT / PATCH / DELETE / RequestMapping、引数なしの `@Scheduled`、Tasklet.execute、CommandLineRunner.run からも追跡 | 配備済み API の存在、スケジュールの有効性、Batch の実行順・結果、複合条件の Mapping |
| Java 呼出・JDBC | 同一ソース群で型と呼出先が一意なフィールド／同クラスの呼出を最大 5 段たどる。明示 `JdbcTemplate` の SQL リテラルは同じ群の一意な DDL へ照合 | 依存性注入の実体、継承、オーバーロード、SQL 組立て・間接変数、データベースでの実行と結果 |
| MyBatis / JPA | 直接呼出 → Mapper のメソッド → namespace / id または注釈 → 表。Repository の宣言メソッド → JPQL → エンティティ → 明示テーブル、またはネイティブ SQL → 表 | 同名メソッド、継承した CRUD、表名生成、実際に選ばれる SQL 分岐、コミット・ロールバック |
| JS/TS（React 等）＋ Express 表記 | 引数が単一のルート文字列の `fetch('/x')` と、同一ソース群・別ファイルの `app.get('/x', handler)` / `router.get(...)` の一意な静的 GET パスを照合 | リクエストオプション、Axios、ルーター mount、import、base URL、別環境、動的パス |
| Python Web 表記 | Flask／FastAPI 類似の単一のルート文字列を持つデコレーターの宣言 | ルーター登録・実体判定・prefix・実際のバインド |
| Java ORM 表記／SQL | Java の明示的な `@Table(name = "...")` と同じソース群の一意な `CREATE TABLE` を文字列で照合 | SQL 構文全体、実行クエリ、クラス名から推定したテーブル、動的 SQL、実 DB |

ソースや設定を実行しない。曖昧、動的、欠落、走査対象外は不明として扱う。コメント／一般的な文字列は除外するが、完全な言語構文木や名前解決ではない。つながる構造候補も人が設定や原文を確認する。

## 設計書での扱い

- **業務冊**では操作と成立条件を説明する。例えば「注文が確定したとき」の分岐が必要であり、更新 SQL だけでは確定条件を説明できない。
- **技術冊**では受付 → 判定 → データアクセスを原文で照合する。表・エンティティのアンカーの `access` は `read`（参照候補）と `write`（更新候補）を区別する。`INSERT INTO archive SELECT ... FROM orders` は archive が更新先、orders が参照元。DDL や操作が不明な SQL 断片を両方の根拠にはしない。Java の呼出名による調査の手掛かりは SQL や実行記録ではない。
- 動的 SQL、反射、DI、重複する表定義などは原文・設定・実行資料へ戻る。到達可能性も結果件数も静的候補だけで断定しない。動的処理のすべてが `gaps` に現れるわけではない。

## API と上限

`GET /api/v1/projects/{projectId}/runs/{runId}/structure`。各関係は `candidateId`、`kind`、両側の `anchorId`、`status=candidate` を返し、アンカーは source ID と原文の行範囲を返す。同じ Run で候補の ID は安定する。変換版の異なる索引を再生成する場合は安定性を保証しない。対応する静的接続先が複数／なしの場合は `gaps` とし、別のソース群にある一致を代用しない。除外資料・読出不能・親版の不明な範囲があれば候補の網羅性は保証されない。

1 ページの既定値は宣言 600 件、候補 350 件、未接続 350 件。読出不能のパス一覧は先頭 50 件。固定版を通して同名の定義を照合し、絞り込みとページ分割はその後に行う。宣言 100,000 件、関係 150,000 件が解析上限。走査した結果の宣言数は保持し、上限で宣言の一意性を確認できないときは自動接続しない。Java の入れ子判定は 1 ファイル 20,000 行以内。これは実案件の全言語・全規模・性能を保証するものではない。

構造索引 v6 の `withPaths=true` は、取得ページの関係に前後の候補を最大 350 件追加する。`contextLinks` と `contextAnchors` は補足情報であり件数・カーソルには含めない。画面は最大 60 経路、各 12 項目で表示し、項目から当該版の原文を開く。全件の取得はフィルターを固定し、`nextPage` が null になるまで行う。Java 追跡は 1 ファイル 40,000 トークン、1 件の根拠 100 行の上限があり、超過した処理の連結は保証しない。フォルダー・ZIP・VCS のテキスト取込に `.ddl`、`.mjs`、`.cjs`、`.ksh`、`.job` を追加した。取込可否と処理内容の解析可否は別である。

検証：`cargo test --locked --manifest-path server/Cargo.toml structure`。Chromium を使う操作試験は `node tests/source_structure_browser.cjs`。複数モジュールの旧 Java Web、新規 Spring、JS/TS、ORM/DDL、曖昧な参照先、650 件の宣言をまたぐ検索、固定版の証拠クリックを対象とする。

## 固定版を使った確認

`cargo test --locked --manifest-path server/Cargo.toml --test java_paths` で Struts 1 → BLogic → DataFunc → Mapper → DDL、REST → JPQL、Batch → JDBC、曖昧な呼出の保留を検証する。以下は別途ローカルの Git アーカイブを取り込んだ結果。コードのビルド・実行、実 AI の品質判定は行わない。

| 対象（固定版） | 索引 / 除外 / 構造走査 | 宣言 / 関係 / 未接続 | 確認した範囲 |
|---|---:|---:|---|
| [Shirube](https://github.com/sainm/genzu-samples/tree/d38a623de7ee6dfa9e052cd9c8de5a34613c77fd/samples/shirube) | 115 / 1 / 105 | 612 / 488 / 23 | 公開フォーム → Controller → Service → ReleasePolicy。JDBC → change_release 定義。資料を含む ZIP であり、109 件のソース限定試験とは別。 |
| [Apache Roller](https://github.com/apache/roller/tree/ca84e3c2b22d59ca48a3ea4fbd5a7dcf28c79e36) | 1,087 / 352 / 894 | 982 / 222 / 9 | JSP の entryEdit 参照 → Struts 2 → EntryEdit.execute → requireEntry。動的な送信先は未解決。publish や DB 更新までの復元ではない。 |
| [MyBatis JPetStore](https://github.com/mybatis/jpetstore-6/tree/015a0b4c074eaf139ebcbef9dbe80b99cf2841ae) | 109 / 54 / 77 | 245 / 135 / 35 | 注文確認 JSP → Controller → Service → Mapper → XML → 受注・状態・明細・在庫の更新候補。data.sql と schema.sql に同名の定義があり、片方を勝手に選ばない。 |

上表は固定入力の回帰指標であり、網羅率ではない。いずれも取込除外があるため `linkCandidatesPartial=true`。実案件の規模上限、正答率、業務上の承認は別に評価する。

各ローカルリポジトリーのパスを `SAMPLES`・`ROLLER`・`JPETSTORE` に設定し、Genzu のルートから実行する。

```sh
out=$(mktemp -d)
git -C "$SAMPLES" archive --format=zip -o "$out/shirube.zip" d38a623de7ee6dfa9e052cd9c8de5a34613c77fd samples/shirube
git -C "$ROLLER" archive --format=zip -o "$out/roller.zip" ca84e3c2b22d59ca48a3ea4fbd5a7dcf28c79e36
git -C "$JPETSTORE" archive --format=zip -o "$out/jpetstore.zip" 015a0b4c074eaf139ebcbef9dbe80b99cf2841ae
GENZU_SHIRUBE_ZIP="$out/shirube.zip" GENZU_ROLLER_ZIP="$out/roller.zip" GENZU_JPETSTORE_ZIP="$out/jpetstore.zip" \
  cargo test --locked --manifest-path server/Cargo.toml --lib structure::spring_trace -- --ignored --nocapture --test-threads=1
```
