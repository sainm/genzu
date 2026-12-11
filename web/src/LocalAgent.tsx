import {useState} from 'react';
import './local-agent.css';

type Setup = {command:string;args:['mcp'];env:{GENZU_DATA_DIR:string}};
export type AgentStage = 'waiting' | 'claimed' | 'paused' | 'stale' | 'assemble' | 'review';

const stages: Record<AgentStage,{title:string;text:string;step:number}> = {
  waiting:{title:'Agent の受付待ち',text:'下のボタンでこの Run を開き、Agent の入力欄で送信してください。',step:1},
  claimed:{title:'Agent が作業を取得済み',text:'別の Agent を開かず、この画面で草案が戻るのを待てます。',step:1},
  paused:{title:'続きの作業を受付待ち',text:'稼働中の作業は確認できません。元の Agent で同じ Run の続きを依頼してください。',step:1},
  stale:{title:'最新の状態を取得できません',text:'表示は最後に取得した計画です。再取得してから、Agent の作業を確認してください。',step:-1},
  assemble:{title:'章を受領済み・統合待ち',text:'Agent が草案を統合します。止まっている場合は下の「提出済みの章を統合する」で続けられます。',step:1},
  review:{title:'草案が Web に戻りました',text:'二冊の草案を開き、本文と根拠を人が照合します。',step:2},
};

export function agentPrompt(runId:string, snapshotId:string):string {
  return [
    'Genzu の日本語設計書一式を、この固定された Run のまま作成してください。',
    `Run ID: ${runId}`,
    `Snapshot ID: ${snapshotId}`,
    'Genzu MCP の genzu_get_generation_guide と genzu_get_generation に runId を渡し、固定版が一致することを確認してください。',
    '調査で必要な明細章を発見したらガイドに従って同じ Run に追加し、利用者に再入力を求めず、追加章を含めて草案をまとめてください。',
    'ガイドに従って作業単位を取得し、原文の根拠つきで執筆・提出し、一式の草案まで統合してください。新しい Run や固定版は作らないでください。',
    'Genzu MCP が利用できない場合は接続エラーとして報告し、別のファイルを探したり草案を推測したりしないでください。承認と正式交付は Web で人が行います。',
  ].join('\n');
}

export function AgentSetup() {
  const [setup,setSetup] = useState<Setup|null>(null);
  const [state,setState] = useState<'idle'|'loading'|'error'>('idle');
  const [copyState,setCopyState] = useState('');
  async function load() {
    setState('loading');
    try {
      const res = await fetch('/api/v1/local-agent/setup',{headers:{'X-Genzu-Local':'1'}});
      if (!res.ok) throw Error();
      const body = await res.json();
      if (typeof body.command !== 'string' || typeof body.env?.GENZU_DATA_DIR !== 'string'
          || body.args?.length !== 1 || body.args[0] !== 'mcp') throw Error();
      setSetup(body);
      setState('idle');
    } catch { setState('error'); }
  }
  const install = setup ? `vscode:mcp/install?${encodeURIComponent(JSON.stringify({name:'genzu',type:'stdio',...setup}))}` : null;
  const codex = setup ? [
    '[mcp_servers.genzu]',`command = ${JSON.stringify(setup.command)}`,'args = ["mcp"]',
    '[mcp_servers.genzu.env]',`GENZU_DATA_DIR = ${JSON.stringify(setup.env.GENZU_DATA_DIR)}`,
  ].join('\n') : '';
  const copilot = setup ? JSON.stringify({mcpServers:{genzu:{type:'stdio',...setup}}},null,2) : '';
  async function copy(text:string, name:string) {
    try { await navigator.clipboard.writeText(text); setCopyState(`${name} の構成をコピーしました。`); }
    catch { setCopyState('コピーできませんでした。表示された構成を選択してコピーしてください。'); }
  }
  return <section className="la-setup" id="agent-setup" aria-labelledby="agent-setup-heading">
    <div className="la-kicker">実行方法</div>
    <h3 id="agent-setup-heading">ローカル Agent で実行</h3>
    <p>Copilot または Codex を選べます。Run 作成後、Web のボタンから依頼文が入った Agent の画面を開きます。</p>
    <div className="la-clients">
      <div><strong>GitHub Copilot</strong><span>VS Code の Agents ウィンドウで確認・実行</span></div>
      <div><strong>Codex</strong><span>ChatGPT デスクトップの Codex で確認・実行</span></div>
    </div>
    <details className="la-config">
      <summary>初回だけ：この PC の Genzu MCP を登録</summary>
      <p>Web と Agent は同じ PC・同じデータディレクトリを使います。登録しても依頼は送信されません。</p>
      {!setup && <button type="button" className="secondary" disabled={state==='loading'} onClick={()=>void load()}>
        {state==='loading' ? '設定を取得中…' : 'この Genzu の接続設定を表示'}</button>}
      {state==='error' && <p role="alert">接続設定を取得できません。本機で Genzu を起動し、起動時に表示されたアドレスを開いてください。</p>}
      {install && <><div className="la-config-grid">
        <section><h4>Copilot</h4><p>ローカルの Copilot で使う設定です。<code>~/.copilot/mcp-config.json</code> の <code>mcpServers</code> に Genzu を追加します（COPILOT_HOME を設定している場合はその下）。既存のサーバーは残してください。</p>
          <pre>{copilot}</pre>
          <button type="button" className="secondary" onClick={()=>void copy(copilot,'Copilot')}>Copilot の構成をコピー</button>
          <details><summary>VS Code 管理の MCP 設定を使用中の場合</summary><p>この追加リンクは VS Code 管理の設定を開きます。Copilot が認識しない場合は上記の Copilot 用設定を使用してください。</p>
            <a className="la-action la-secondary" href={install}>VS Code の MCP 追加画面を開く</a>
          </details>
        </section>
        <section><h4>Codex</h4><p>次の内容を Codex の設定ファイル（<code>~/.codex/config.toml</code>）に登録して、新しいチャットを開きます。既存の <code>genzu</code> 設定があれば置き換えます。</p>
          <pre>{codex}</pre><button type="button" className="secondary" onClick={()=>void copy(codex,'Codex')}>Codex の構成をコピー</button>
        </section>
      </div>{copyState && <p role="status">{copyState}</p>}</>}
    </details>
  </section>;
}

export function LocalAgentHandoff({runId,snapshotId,stage}:{runId:string;snapshotId:string;stage:AgentStage}) {
  const [copyState,setCopyState]=useState('');
  const content=stages[stage];
  const idsValid=/^[0-9a-f]{64}$/.test(runId) && /^[0-9a-f]{64}$/.test(snapshotId);
  const prompt=idsValid ? agentPrompt(runId,snapshotId) : '';
  const query=`prompt=${encodeURIComponent(prompt)}`;
  async function copy() {
    try { await navigator.clipboard.writeText(prompt); setCopyState('この Run の依頼文をコピーしました。'); }
    catch { setCopyState('コピーできませんでした。依頼文を選択してコピーしてください。'); }
  }
  return <section className="la-handoff" aria-labelledby="la-handoff-heading">
    <div className="la-kicker">WEB → AGENT → WEB</div>
    <h3 id="la-handoff-heading">この Run をローカル Agent に渡す</h3>
    <ol className="la-steps" aria-label="Agent 連携の進み具合">
      {['Web で作成','Agent で作業','Web で草案確認'].map((text,index)=><li key={text}
        className={index<content.step ? 'la-done' : undefined} aria-current={index===content.step ? 'step' : undefined}>
        <span aria-hidden="true">{index<content.step ? '✓' : index+1}</span>{text}</li>)}
    </ol>
    <div className="la-status" role="status" aria-live="polite"><strong>{content.title}</strong><p>{content.text}</p></div>
    {prompt && stage!=='review' && <>
      {(stage==='waiting' || stage==='paused') && <div className="la-launch">
        <a className="la-action" href={`vscode://agents/new?${query}`}>Copilot でこの Run を開く</a>
        <a className="la-action la-secondary" href={`codex://threads/new?${query}`}>Codex でこの Run を開く</a>
      </div>}
      {(stage==='waiting' || stage==='paused') && <p className="la-help">依頼文を入力した状態で開きます。Agent 側で内容を確認して送信します。Web から自動送信はしません。</p>}
      <details><summary>開けない場合・Agent への指示を表示</summary>
        <p><a href="#agent-setup">初回の MCP 設定を確認</a>。アプリが開かない、または既存の入力が残っている場合は、同じ依頼文をコピーして続けられます。</p>
        <button type="button" className="secondary" onClick={()=>void copy()}>Agent への指示をコピー</button>
        <pre>{prompt}</pre>{copyState && <p role="status">{copyState}</p>}
      </details>
    </>}
  </section>;
}

export function LocalAgentRepair({runId,snapshotId,active,count}:{runId:string;snapshotId:string;active:boolean;count:number}) {
  const [message,setMessage]=useState('');
  if(!/^[a-f0-9]{64}$/.test(runId)|| !/^[a-f0-9]{64}$/.test(snapshotId))return null;
  const prompt=[
    'Genzu の差戻し・留保箇所のみ、この固定 Run で再調査してください。',
    `Run ID: ${runId}`, `Snapshot ID: ${snapshotId}`,
    'まず genzu_get_generation_guide の revisionRepair と genzu_get_run の指摘を取得し、固定版と対象を確認してください。',
    'genzu_claim_run で試行を取得し、genzu_submit_draft には revisionRepair.statementIds 内の修正した記述だけを元の ID で提出してください。ほかの記述と承認は変更しないでください。',
    '再実行のため新しい Run や固定版を作らず、根拠が不足する場合は未確認として返してください。',
  ].join('\n');
  const query=`prompt=${encodeURIComponent(prompt)}`;
  async function copy() {
    try {await navigator.clipboard.writeText(prompt);setMessage('再調査の依頼をコピーしました。');}
    catch {setMessage('コピーできませんでした。下の依頼文を選択してください。');}
  }
  return <section className="la-handoff" aria-label="差戻し・留保の再調査">
    <h3>同じ固定版で再調査</h3>
    {active?<p role="status">Agent が再調査を取得しました。草案が戻るまでこのページで確認できます。</p>:<>
      <p>差戻し・留保の {count} 件が対象です。確認済みの他の記述は、この依頼では変更しません。</p>
      <div className="la-launch"><a className="la-action" href={`vscode://agents/new?${query}`}>Copilot で再調査する</a>
        <a className="la-action la-secondary" href={`codex://threads/new?${query}`}>Codex で再調査する</a></div>
      <details><summary>Agent が開けないとき</summary><button type="button" className="secondary" onClick={()=>void copy()}>再調査の依頼をコピー</button><pre>{prompt}</pre>{message&&<p role="status">{message}</p>}</details>
    </>}
  </section>;
}
