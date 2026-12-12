# Shirube コードのみの双冊受入（実 Copilot）

## 目的と準備

既存の設計書を要約させず、Genzu が「一度の依頼で、独立して読める業務冊・技術冊を復元できるか」を確認する。固定入力は [Shirube の d38a623](https://github.com/sainm/genzu-samples/tree/d38a623de7ee6dfa9e052cd9c8de5a34613c77fd/samples/shirube)。生成の担当者には、このページの「判定表」や原本リポジトリーを渡さない。

```sh
# genzu リポジトリー直下で実行。生成物は開発リポジトリーの外に置く。
python3 tests/shirube-live.py prepare ../genzu-samples /tmp/Shirube-source-only.zip
npm --prefix web ci && npm --prefix web run build
GENZU_DATA_DIR="$(mktemp -d)" cargo run --locked --manifest-path server/Cargo.toml
```

対象は production Java、Thymeleaf、静的ファイル、設定、Maven、DDL・初期データのみ。旧設計書・README・テスト・Git 履歴を除外する。固定対象は 109 ファイル。標準の実機試験では ZIP を Genzu だけに取り込む。Copilot の新規セッションは No Workspace とし、原文は MCP からだけ読む。設計・受入表のある Genzu ルート、既存セッション、外部検索・外部リポジトリー参照ツールを使わない。

## 実行担当の手順

1. VS Code で GitHub Copilot にログインし、Agents ウィンドウのローカルセッションを選ぶ。Genzu の「Copilot でこの Run を開く」はフォルダー URI を渡さないため、リンク先は No Workspace になる（[VS Code のディープリンク仕様](https://code.visualstudio.com/docs/configure/command-line#_prepare-a-new-agent-session-draft)）。ワークスペースが違う場合は送信前に止める。
2. Genzu の `http://127.0.0.1:4318` で Agent の設定を開き、同じ PC 上の実行ファイルと同じ絶対パスの `GENZU_DATA_DIR` を使う。[Copilot Global](https://code.visualstudio.com/docs/agents/reference/mcp-configuration) の `~/.copilot/mcp-config.json`（`COPILOT_HOME` があればその配下）に `mcpServers.genzu` を追記し、既存設定は残す。No Workspace では、ワークスペースの `.vscode/mcp.json` だけに頼らない。Skill は MCP の `genzu_get_generation_guide` が返すため、この経路では別途インストールしない。
3. ZIP を読み込み、鳥瞰で Maven／Spring Boot／Thymeleaf／DDL と版入力が任意であることを確認し、Run を一度だけ作る。計測前に、別の診断用セッションで `genzu_get_run` にその Run ID を渡し、期待する Snapshot ID が返ることを確認する。診断セッションは生成に再利用しない。
4. 新規セッションで「Copilot でこの Run を開く」から通常の依頼文を一度だけ送る。リンクが動かない場合は、No Workspace の新規ローカルセッションに同じ依頼文を一度貼り、起動経路を『手動』と記録する。エディター管理で試す場合は展開した Shirube だけを開いて別経路として記録し、ディープリンクの合格に数えない。
5. Genzu に草案が戻るまで章名・答え・原文の位置は教えない。モデルの追加指示が必要なら回数・理由を記録して「一回で完了」は不合格。ツール登録・個別のツール承認は追加入力とは別に記録する。Run／Snapshot ID、製品・版、モデル、章数、生成分数、障害、再開、証拠件数を記録する。
6. 再開は別試行。作業を一部提出後に Agent を中断し、**同じ Run** を再開する。すでに完了した明細が再割当されないかを確認する。自然完走と中断試験の計測を別に残す。

| 走行記録 | 記入 |
|---|---|
| Genzu commit / Shirube commit / ZIP SHA-256 | |
| VS Code / 拡張・モデル / 起動経路 | |
| Run ID / Snapshot ID / 草案版・レビュー版 | |
| 入力回数 / 生成分数 / 中断・再開 / 章の追加と理由 | |
| 業務冊・技術冊の確認者 / 各確認分数 / 根拠の合格数 / 重大誤り件数 | |
| 正式・限定・草案の結果 / 残課題 | |

## 判定表（レビュー担当のみ）

オフラインで業務担当は**業務冊だけ**、保守担当は**技術冊だけ**から回答する。先に答えを見せずに記録し、その後、固定版の引用を照合する。用例名や割当 ID は自由だが、両冊で同じ用例 ID を使う。

| 業務の対象 | 業務冊だけで答えること | 技術冊と固定原文で確かめること |
|---|---|---|
| 変更起案 | どの設計書・章を、何の理由で変更するかをどこで保存するか。 | 変更案の登録と対象章の選択、改訂の境界。 |
| チェックと是正 | 不合格から指摘・担当・修正・再試験へどう進み、いつ完了か。 | 指摘状態の遷移。単なる修正や再試験不合格では閉じない。 |
| 版別レビュー | 承認対象はどの版か、承認後に修訂した場合どうするか。 | 対象改訂版と承認の照合。旧版の承認で新しい版を公開できない。 |
| 公開と阻止 | 必須チェックが全て合格し、現行版が承認済みでも、任意チェックから生じた未解消指摘があれば公開できない。再試験合格で閉じてから公開する。 | 公開フォーム → Controller → Service → Policy の `OPEN_FINDING` は必須チェック判定と別。阻止時は `change_release` に書かず、条件充足後は 1 行。静的読解と実行の立証は区別する。 |
| 公開履歴と追跡 | 過去の公開版について、元の変更・章・チェック・指摘・再試験・承認へどう辿るか。 | 公開履歴が参照する版と明細を特定する。現行版を過去の証拠の代わりにしない。 |

主な結論は全件、固定版の原文に追跡できること。重要な分岐・副作用・条件に誤りが一つでもある場合は不合格。未確認に置くことは捏造より正しいが、主要ケースが欠けていれば達成には数えない。ソースのみから確かめた業務内容は現行実装として記述し、未入力の正式要件・意図を断言しない。正式交付に足りなければ限定交付または草案を保持し、無理に承認しない。

```sh
# 人が取得した二冊 ZIP（草案・限定・正式）を元入力と照合する。
python3 tests/shirube-live.py verify /tmp/Shirube-source-only.zip /path/to/delivery.zip \
  --run-id <Run-ID> --snapshot-id <Snapshot-ID>
```

検査は成果物ハッシュ、二冊の体裁、掲載された引用の固定版・行・ハッシュを判定する。引用が主張を裏付けるか、主要な主張が漏れていないかは人が判定する。スクリプトが成功しても意味上の合格ではない。旧設計書を含む検証と比較する場合は別の Snapshot、別の Run で行う。公開可否の原本動作は `bash tests/shirube-release-runtime.sh` で独立に確認し、そのテストや答えを Agent の入力にはしない。
