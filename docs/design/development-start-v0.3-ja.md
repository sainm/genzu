# Genzu v0.3 | 開発着手仕様

本書は全機能の実装指示ではなく、最初の縦切りを合意・実装・検証するための契約。原型 v5.1 と下記を実装基準とし、前版と矛盾する場合は v0.3 を優先する。

- [全体設計](detailed-design-v0.3-ja.md)
- [ローカル Agent・Web 連携契約](local-agent-web-contract-v0.3-ja.md)
- [引継ぎパッケージ契約](handoff-package-v0.3-ja.md)
- [操作原型](../../prototypes/genzu-handoff-v5.1.html)（合成データ。ブラウザーでローカル実行）

## 1. 対象ユースケース

複雑な既存システムの一業務範囲から初回設計書を起こす。複数ソース群のなかで、方針・仕様・設定・処理をたどり、業務規則と現行挙動を対比し、Genzu を使用しない受領者へ引き継ぐ。初期のシナリオで出力対象を限定することと、製品を単一言語・単一画面に限定することを区別する。

**縦切りの順序**：Git なしの複数ソース取込 → 固定 Snapshot → AI 調査（Web またはローカル Agent）→ Graph と二系統の証拠を表示 → 人が照合または留保 → 編集可能な Excel と根拠付き ZIP → 受領者によるオフライン編集。

今回に含めないもの：常時同期、継続的な自動更新、RAG 入庫、任意の言語・全メソッドの解析、解析対象コードの実行、複雑な本体編集システム、独自 Agent マーケット。実装言語や DB 製品の選定をこの契約に埋め込まない。

## 2. 先に作るモジュール

```text
web/                  # 取込・Run・照合レビュー・交付
server/
  intake/             # 展開、対象確認、固定版の台帳
  investigation/      # 索引、解析アダプター、AI 実行、証拠の登録
  graph/              # 業務概念と関係の照会・証拠参照
  review/             # 草案版、人の処置、未解決管理
  delivery/           # Excel、ZIP、マニフェスト
  interfaces/         # HTTP と MCP、権限、同一 Use Case への委譲
  contracts/          # 同一版の識別・入出力型・エラー定義
skills/               # 共通手順。クライアントごとの設定例は分離
templates/ja/         # 文書の列と表示・出力
tests/cases/          # 合成と公開事例の期待表
```

大きなソース群でも、AI に全ファイルを渡さない。初回は索引を構築し、対象範囲を選んだ後は検索と行読取で絞り込む。可能な形式だけ構造を解析し、未対応では全文検索・原文読取を利用する。専用アダプターはプロジェクト固有の設定を含めず、公開された対応形式と回帰ケースを持つ。顧客ごとにコアを分岐させない。

## 3. 最小データモデルと守る制約

| データ | 主キー・重要項目 | 強制する制約 |
| --- | --- | --- |
| Project | projectId、ownerScope | すべての検索・読取・Run で所属を検査 |
| Snapshot | snapshotId、projectId、manifestHash、sourceSetCount | 確定後に内容変更不可。Git/SVN の来歴は任意 |
| SourceItem | sourceId、snapshotId、sourceSetId、relativePath、contentHash、encoding | snapshotId＋sourceSetId＋相対パスを一意。絶対パスは外に出さない |
| Evidence | evidenceId、sourceId、snapshotId、locatorType、locatorValue、excerptHash | 対象版、位置、抜粋を再検証。許可されない原文は出力しない |
| Relation | relationId、snapshotId、from、to、type、state、evidenceIds | 型と向きを検査。候補・不明と確定を混同しない |
| Run / Attempt | runId、snapshotId、scope、profileIds、executionMode、state、revision、attemptId | 一つの activeAttempt。遅延・再送で版が変わらない |
| DraftVersion | draftId、runId、revision、contentHash、statements | 保存後は不可変。修正は新しい revision |
| Disposition | draftId、statementId、action、reason、assignee、nextAction、actor | `approved` / `returned` / `handoff_with_gap` を区別。留保は理由・担当・次行動を必須 |
| Export | exportId、draftId、kind、packageHash、approvalState | 検査した同一文書版で生成。ファイルごとの版混在を禁止 |

業務資料の見解、現行コードの解釈、AI の判定、人の処置をそれぞれ別に保存する。人の文章修正後は、その行の判断を再確認に戻す。Graph で確定した関係に別版の証拠を上書きしない。

## 4. 実装順と完了条件

| 順 | 実装すること | 次に進める状態 |
| --- | --- | --- |
| 1 | ZIP・フォルダー由来の資料を固定し、棚卸しと範囲を表示 | 管理系不要で、同名ファイルを別ソース群で識別できる |
| 2 | Web/API と MCP から同一 Run を作成・取得 | 同じ Run ID を開け、二重実行と他案件アクセスを拒否 |
| 3 | 横断検索、原文、根拠 ID、Graph を接続 | 固定版に紐づく関係の候補と未確認を別々に表示 |
| 4 | AI による草案提出とレビュー | 不正な出典を拒否し、業務仕様・実装の比較と留保を保存 |
| 5 | 日本語 Excel＋交付 ZIP とオフライン編集 | ZIP 各ファイルのハッシュが一致し、Genzu 停止後に Excel を修正・保存できる |

## 5. 検証 ID

| ID | 試験 | 期待 |
| --- | --- | --- |
| E01 | Git メタデータのない複数ソース取込、同名ファイルあり | ID と出典が衝突しない。相対パスとソース群を保持 |
| E02 | Web で作成し Agent に引渡す | 複製のない一つの Run。同一 Snapshot の原文と草案が Web に戻る |
| E03 | Agent から作成し Web で継続 | 同じ権限、同じ履歴・草案。方法の違いで承認条件が変わらない |
| E04 | 別版の Evidence ID、架空の行、他案件 ID | 保存・閲覧を拒否し、既存の正しい文書は変更しない |
| E05 | 仕様とコードが異なる、または依存資料が未提供 | 不一致と未確認を区別。関係を捏造しない。根拠と次の確認先を出す |
| E06 | 返却、留保、未判定の混在 | 未判定・差し戻しがある場合は草案 ZIP のみ。留保には理由・担当・次行動が必須 |
| E07 | 交付 ZIP を Genzu を使わずに開く | Excel を編集して別名保存でき、ID で証拠と残課題を参照。ハッシュ照合が可能 |
| E08 | 複雑な事例の初回索引と調査 | ファイル数・ソース群数・処理時間を記録し、仕様⇄配置⇄複数モジュールの証拠付き経路を検証 |
| E09 | 中断後の遅延完了・再送・競合編集 | 取り消した Run が完了扱いにならず、同じ要求が重複作成されない |

品質の集計は、期待した関係の回収、誤関連、無根拠の断定、未確認の理由、初回索引と AI 待ち時間を分ける。具体的な規模と時間上限は対象事例の固定時に記録する。このドキュメントと原型の通過は、実企業システムや実ローカル Agent の合格を意味しない。
