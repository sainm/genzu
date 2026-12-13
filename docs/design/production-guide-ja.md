# Genzu　単一端末での運用・受入手順

## 適用範囲

一人の利用者が管理する端末上で、既存システムの資料を固定し、業務仕様書・システム詳細設計書を再構成する。Web は IPv4 ループバック、Agent はローカル stdio MCP を使う。共有サーバーへの公開、端末をまたぐ同時利用、審査者の本人認証、署名付き監査証跡は対象外。確認者は自己申告名。これらが必要な案件は導入を保留する。

実装資料が外部モデルの入力に含まれる可能性がある。業務上の利用承認、組織のデータ取扱条件、対象端末、利用可能なモデルを確かめる。シークレットや個人情報を含むファイルは取込前に除外する。Agent に管理者権限を与えない。

## 配置と復旧

1. 配布元と ZIP のチェックサムを照合し、書込権限を管理したフォルダーに展開する。ハッシュは改ざん者の本人性を証明しない。
2. Windows 版は start.cmd、Linux 版は展開先で `sh start.sh` を実行する。画面は起動時に表示された URL を開く。通常は http://127.0.0.1:4318 。Git／SVN 取込には別途ローカル CLI が必要。
3. 配布版では GENZU_REQUIRE_STUDIO=1 を設定する。旧 Run は草案として参照し、正式交付は案件に所属する Run で行う。開発用バイナリーを直接起動する場合は互換動作が既定。既存データを引き継ぐ場合は起動前に GENZU_DATA_DIR に既存の絶対パスを指定する。未指定時、配布版は Windows で %LOCALAPPDATA%\Genzu\data、Linux で ~/.local/share/genzu を使う。
4. 更新前にすべての Agent と Web を停止し、データディレクトリ全体を世代別に退避する。SQLite と索引を含め、稼働中に一部だけコピーしない。退避先は端末のアクセス制御・暗号化の対象とする。
5. 別フォルダーに復元し、別ポートと復元先を指定して起動する。案件、固定版、引用、交付物の再取得と SHA-256 を照合する。失敗時は停止し、旧バイナリーと対応する退避世代の組合せに戻す。更新で実行ファイルの場所が変わると MCP 設定も更新が必要。

## 依頼から納品まで

- 資料を取り込む。システム鳥瞰で取込除外とモジュール間の参照を確認し、必要な資料群に絞る。固定版を追加した場合、同一案件の旧 Run を選択して差分と旧版の再照合候補を確認する。比較は内容ハッシュを用い、削除・変更資料を直接引用した記述を表示する。間接影響は別途調査する。
- 一式作成を開始する。Agent 連携で実行ファイルとデータディレクトリを確認する。案件の混在を防ぐには「この Run に MCP 操作を限定」を選ぶ。GENZU_RUN_ID があると他 Run とプロジェクト全体の操作を拒否する。制約は当該 MCP プロセスだけに効く。Agent 本体が持つファイル権限や、同じ固定版内の全資料へのアクセスは別に管理する。
- ローカル Agent で一度だけ依頼を送信する。デスクトップの起動リンクが非対応の場合は CLI のコマンドまたは依頼文を使う。コマンドには Run ID と固定版 ID が入るため端末の履歴を適切に管理する。
- 既存記述の修正は人が理由を残して差し戻し、同じ Run の再調査で行う。未発見の業務を加える場合は鳥瞰画面で別の調査を準備し、業務名、調査対象、正しい資料群を指定する。旧 Run の承認を引き継がない。
- レビューでは用例を選んで本文と原文を照合し、処置を保存する。入力の一時保存は同じブラウザーの同じタブ・Run・固定版・改訂に限定する。別のタブやタブ終了後の回復は保証しない。更新後は「照合を開始」で復元し、確認をやり直す。正式な途中保存には「入力した判断を保存」を使う。
- 正式交付は、別途確定した業務一覧の用例 ID、出典と版、確認者を入力する。業務一覧の ID 体系を先に Agent と合わせる。登録する ID は確認済み用例と完全一致させ、未引用の入口は個別に対象外理由を記録する。漏れを除外理由で消さない。全件照合後に確定する。記録は同じ改訂で上書きできない。再照合には新しい改訂が必要。
- 記録は POST /api/v1/projects/workspace/runs/{id}/coverage に送信する。revision、inventoryHash、reviewer、basis、expected、exclusions を検証する。入口の候補は JSP・HTML・Vue、特定のジョブ名やスクリプト、Struts・Spring・Python 等の静的な記述から抽出する。画面・ジョブはファイル単位、ルートは行範囲で確認済み引用と突合する。入口上限は 5,000 件。読取不能や上限超過時は正式交付を停止する。動的な入口、SQL、間接依存、条件分岐の正しさは人が別途検証する。
- discoveryComplete は指定した業務一覧と検出候補の照合完了を表す。未知の業務を含めた完全性は保証しない。限定交付では選択した確認済み範囲のみを出力し、全体の照合台帳は含めない。正式版の台帳は delivery-manifest.json の deliveryScope を確認する。

## クライアントの選択と切替

| クライアント | 設定と動作確認 |
|---|---|
| Claude Code | 作業フォルダーで画面の claude mcp add を実行。local はそのプロジェクトに限定。claude mcp get genzu または /mcp で確認 |
| Codex | codex mcp add または ~/.codex/config.toml のどちらかを使用。codex mcp get genzu で確認 |
| GitHub Copilot | ユーザーの mcp-config.json の mcpServers に追加し copilot mcp get genzu で確認。VS Code 管理の mcp.json を利用する場合は専用の追加画面で登録 |

設定が既にある場合は、既存の他サーバー設定を保持し genzu の値だけ確認する。設定ファイルに顧客データや鍵を入れない。既存セッションで反映されない場合は MCP を再起動し、新規セッションの「接続だけ確認する」で genzu_resume による実際の照会を行う。

切替時は前の Agent の作業停止を確認する。wait_for_lease は作業権が残る状態で、時間切れまたは提出後に再照会する。claim_next は未提出の作業、assemble は統合、repair_only は指摘箇所の修正、return_to_web は人への引渡し。接続先や計画が異なる場合、別の案件を作って回避しない。

参考資料　[Claude Code MCP](https://code.claude.com/docs/en/mcp) ・ [Codex MCP](https://developers.openai.com/codex/mcp/) ・ [VS Code MCP](https://code.visualstudio.com/docs/agents/reference/mcp-configuration) ・ [MCP Inspector](https://modelcontextprotocol.io/docs/tools/inspector)

## 配布物の機械検査と業務受入

ソース版は以下の delivery.py を tools/delivery.py と読み替える。Python 3.12 を使用し、Excel 入出力には openpyxl 3.1.5 を追加する。信頼できる組織内の成果物のみを対象にする。

```sh
python -m pip install openpyxl==3.1.5
python delivery.py package.zip verify
python delivery.py package.zip evaluate criteria.json
python delivery.py package.zip adapt customer.xlsx map.json output.xlsx
```

criteria.json の例。試験ケースごとに期待動作と引用すべきファイルを先に決める。試験後、実際の ID と独立した人の評価を記入する。

```json
{"client":"Claude Code","model":"利用したモデル名","runId":"対象Run","snapshotId":"対象固定版","criteria":[
 {"id":"release-block","book":"technical-design.md","terms":["公開"],"forbidden":["無条件で公開"],"source":"src/ReleasePolicy.java","statementId":"対象記述ID","verdict":"pending","reviewer":"","reason":""}
]}
```

verify は同梱ファイルのサイズとハッシュを照合する。evaluate は指定冊全体の語句と台帳上の記述 ID・相対パスを照合する。語句が該当記述の意味を証明するかは人が確認する。本人の判断は pass / fail / pending から選び、確認者と理由を記入する。全条件に合格した場合のみ終了コード 0、未合格は 2。これは交付権限を変更しない。別途、元資料との引用照合と人の業務受入を実施する。

map.json の例。書式を事前設定した空セルにのみ値を転記する。対象範囲を超える内容は自動追加しない。

```json
[{"book":"business-spec.xlsx","sheet":"業務概要","range":"A2:B4","targetSheet":"業務仕様","target":"C6"}]
```

既存値との衝突、結合セルの左上以外、転記元の数式、既存出力への上書きは拒否する。マクロ・図形・外部接続を含むテンプレートには対応しない。複雑な書式を維持できるか顧客様式で確認する。派生 Excel は元の交付 ZIP と区別して扱う。

## リリース可否

本番移行前に対象 OS・端末で全クライアントの実モデル試験を行う。仕様の正答を与えない試行で、重大分岐・更新対象・副作用・引用の誤りが残る場合は交付しない。各クライアントでモデル名、処理時間、追加入力回数、再開結果、業務確認者、技術確認者を記録する。バックアップ復元、顧客テンプレート、利用可能な外部送信範囲を確認する。スクリプトによる試験は実モデル試験と分ける。
