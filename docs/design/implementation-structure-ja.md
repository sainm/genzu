# ソース構造索引（決定的・非 AI）

## 操作

固定版を選び Run を作成し、「ソース構造索引 → 構造を抽出」を押します。抽出プロファイル／ファイル名／宣言値で絞り込み、該当行を根拠ビューで開けます。表示上の「宣言値」とは、解析対象ファイル上の文字列表現であり、業務上の確定事項ではありません。原文・ハッシュ付きの証拠は、同じ Snapshot の原文取得機能で別途取得します。

## 判定範囲

| プロファイル | 読出し対象 | 構造索引に含む内容 | 確定しない内容 |
|---|---|---|---|
| JSP | `.jsp`, `.jspx` | `form` / `html:form` の引用符付き action、`jsp:include` / `jsp:forward` の page と行範囲 | JS のイベントハンドラー、独自タグ、動的な EL、実際の遷移 |
| Struts | `struts-config*.xml` と `struts.xml` | `action` / `forward` の path | Action の Java 実行体、外部 XML、prefix / extension の処理、redirect |
| Java / Spring 形式 | `.java` | RequestMapping／各 HTTP メソッドの Mapping 注釈の単一文字列。平文・path/value 属性・6 継続行まで | 注釈の import 解決、クラスとメソッドのパス合成、複数パス配列、定数展開、動的設定、DI |
| Python Web 形式 | `.py` | `@app.get('/x')` や `@router.route('/x')` に類するデコレーターの単一文字列。6 継続行まで | Flask / FastAPI の実体判定、router の prefix・登録、継承、実際の HTTP バインド |
| SQL | `.sql` | 一行の `CREATE TABLE [IF NOT EXISTS] name` 形式の単純識別子 | 動的 SQL、DB ベンダー固有構文・前処理、実際の DB アクセス |

該当する構文は文字列として走査し、ソースや設定の実行・ビルド、XML エンティティの解決、外部通信は行いません。構文エラー・字句の変則・未対応形式により抽出漏れがあり得ます。「未解決」や結果 0 件を、宣言の不存在と読み替えません。

JSP のフォーム action と Struts action path が**同じソース群で完全一致**し、返却された Struts 候補が一つだけなら `same_literal_path` 候補として提示します。曖昧一致、別ソース群、動的値は自動接続しません。取込除外や保存資料の読出不能があれば候補範囲は部分的と示します。候補は Business Graph に自動登録せず、確定には別途人の判断と証拠が必要です。

## インターフェース／上限

`GET /api/v1/projects/{projectId}/runs/{runId}/structure`。Run が固定した Snapshot だけを読むため、別のパスや Snapshot を指定できません。走査済み、走査対象外、読出不能、取込除外（旧版は不明）を別々に返します。返却上限は宣言 400 件、同一パス候補 200 件、読出不能の場所一覧 50 件。宣言は全走査で得た件数も保持し、上限で部分返却したことを通知します。宣言上限を超えた場合は情報不足のまま候補が一意であるとしないため、同一パス候補を返しません。取込処理の既存上限は別に適用されます。

解析プロファイルを増やす場合は、字句の直接検出、対応形式、未解決の扱い、固定版との出典整合をテストで宣言します。実案件の全言語・全規模・性能を保証するものではありません。

検証は `cargo test --locked --manifest-path server/Cargo.toml structure` と、Playwright／Chromium が使える開発環境での `node tests/source_structure_browser.cjs`。代表例は JSP／Struts／Spring／Python／SQL、別ソース群・重複パス・長すぎる宣言、650 ファイルでの上限と一部読出不能です。
