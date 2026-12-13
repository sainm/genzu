# 根拠の区分と項目別引用

## 作成前に決めること

業務資料に基づく業務判断と、ソースから観測した現行動作を区別する。既定は指定なし。Web の「業務資料の指定」で選んだ文書の source ID を、Run 作成時に `studio.businessDocumentIds` として渡す。資料群の名前や引用者の `side` は権限を付与しない。既存の固定版を加工しない。

- 範囲内の索引済み文書だけを指定できる。重複、範囲外、コード、テスト専用資料は拒否する。
- 指定リストを整列して計画のハッシュに含める。指定なしの既存計画は旧ハッシュを保持する。同じ作成キーでの指定変更は競合となる。別の固定版・別の Run に指定を引き継がない。
- この指定はローカル利用者が選んだ分類であり、文書の正しさや社内での承認を認証する仕組みではない。

## Agent とサーバーの契約

`genzu_get_generation_guide.restorationPlan.businessDocumentIds` に指定済み文書を返す（省略時は空集合）。`genzu_read_source.sourceRole` は `business_document`（指定済み業務資料）、`reference_document`（その他の文書）、`implementation`（実装・画面・DDL・構成）、`supporting`（テスト・ビルド等）、`unknown`（分類不能）。引用者が指定する `sourceRefs[].side` とは別の値である。文書の引用は business、その他は implementation。補助資料と分類不能資料だけでは実装の根拠にならない。

1 記述の引用は通常 12 箇所まで。業務・技術両冊の記述と項目別根拠を束ねる `use_case` のみ 20 箇所まで。Web は `GET /api/v1/templates`、MCP は `genzu_get_generation_guide.templates` の `sourceRefLimits` を参照する。旧版でこの項目がなければ一律 12 箇所とする。引用 1 件につき 100 行、草案全体で通常 500 件・生成管理下 30,000 件の上限は変えない。引用 ID の重複・範囲外・改変は従来どおり拒否する。

観測済みの use_case では各項目の引用先を `fields` と同じ階層の `claimEvidence` に指定する。各値は同じ行の `sourceRefs` にある重複しない evidence ID の配列で、少なくとも一つは実装資料とする。異なる項目を同じ引用箇所で裏付ける場合は、実際に両方を確認できることを原文で確かめる。

| 適用条件 | キー |
|---|---|
| 全用例（観測済み） | rules、exceptions、data、transaction、failure |
| 本文に記載がある場合 | preconditions、postconditions、readSet、writeSet |
| 試験条件・期待結果を記載する場合 | normalCondition、normalExpected、errorCondition、errorExpected、boundaryCondition、boundaryExpected |
| businessBasis = documented | rules に実装と指定済み業務資料の両方を関連付ける |

未記載・対象外の欄への付与、他行だけにある ID、空配列、重複を受け付けない。引用は固定版から再検証する。確証がなければ根拠のない断定を避け、未確認と理由を残す。実行時の挙動や業務上の意味まで機械検証するものではない。

## 照合と交付

作業単位の提出、修訂、確認時に検査する。人が確認した後も交付時に再検査する。対象用例の引用が不足すれば正式交付・当該用例の限定交付は不可。他の条件を満たす別用例の限定交付を妨げない。旧版に欠ける対応関係は推測で補完しない。既に確定した版は履歴の草案で参照し、指定不足の場合は新規 Run を作成する。

Web は用例内の各項目から根拠を開く。両冊の Markdown は付録、Excel は「根拠」シート、共通台帳は evidence.csv に固定資料の区分と対象項目を出力する。対象項目が空欄の引用は記述全体の参考情報であり、個別項目の裏付けではない。引用本文は ZIP に含めない。
