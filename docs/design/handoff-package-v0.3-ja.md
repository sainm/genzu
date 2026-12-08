# Genzu v0.3 | 引継ぎパッケージ契約

## 1. 設計上のゴール

受領者は ZIP を展開し、ネット接続なしで内容を読み、Excel を編集できる。Genzu の画面、サーバー、アカウント、Agent の実行履歴に依存しない。マクロ、実行ファイル、認証情報、組織外のサービス URL、ソース全文を既定では含めない。

```text
genzu-handoff/
  README-HANDOFF.md           # 開き方・更新方法・対象外・判定と保管の注意
  design.xlsx                 # 人が編集する日本語設計書（固定版）
  source-register.csv         # ソース群、資料名、版、相対パス、位置、状態
  evidence.csv                # 記述／関係ID、両側の出典、許可済み抜粋・参照
  open-items.csv              # 未解決・不一致、理由、次担当、次アクション
  delivery-manifest.json      # 契約版、成果物版、案件／Run、各ファイルのSHA-256
```

任意の `graph.json` は関係の再利用が必要な案件でだけ出力する。既定は設計書と証拠だけで確認できることを優先する。CSV は Excel から文字化けなく開ける構成とし、外部文字列を式として実行しない。XLSX も実行可能な数式やマクロを出典に埋め込まない。

## 2. 最小カラム

- `source-register.csv`：Source ID、Source set、種別、来歴ラベル、内部スナップショット、相対パス、位置、原本ハッシュ（取得可能時）、状態、対象範囲。
- `evidence.csv`：Evidence ID、対象（statement/edge）、対象 ID、資料側／実装側、Source ID、位置、確認区分、抜粋許可、抜粋または参照方法。複数根拠は複数行。
- `open-items.csv`：案件内 ID、関連記述、状態、不明点または相違、引継ぎ処置、次担当、次の確認、根拠 ID。公開不可の個人情報は別管理。
- Excel：既定で「版情報／選択文書シート／根拠・留保」を含む。文書種類ごとの列定義はプロファイルとして管理する。各記述 ID は CSV と一致させる。
- `delivery-manifest.json`：schemaVersion、deliveryId、documentVersion、snapshotId、outputKind（draft/handoff）、scope、reviewSummary、files（path/sha256/size）。マニフェスト自体は自己ハッシュに含めない。受領後の手動修正で元のハッシュが変わるのは正常と説明する。

## 3. 離脱シナリオ

1. 同じ固定版から Excel と補助ファイルをまとめて作り、内容が揃ってから ZIP を確定。
2. Excel が開くこと、文字化けがないこと、記述 ID と根拠が揃うこと、留保が目立つことを検査。
3. Genzu を使わずに別の端末で開き、対象範囲、判断、次担当が分かることを受領者と確認。
4. 元パッケージを必要な期間保管し、以後はコピーを編集する。手動更新を本製品に戻す運用は不要。

## 4. 原型と実装の区別

原型は、合成資料で「Git なしで取込 → 根拠確認 → 留保を残した交付 → ZIP を展開して編集」を再現する。実企業ソースは読み込まず、実 AI、MCP、RAG、外部発行を行わない。
