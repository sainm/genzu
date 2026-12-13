import {useEffect, useState, type ReactNode} from 'react';
import './restoration.css';

export type ProfileEvidence = { sourceId:string; sourceSetId?:string; relativePath:string; startLine:number; endLine:number };
type ProfileClaim = {claimId:string; kind:string; label:string; status:string; reason?:string; evidence:ProfileEvidence[]};
type ProfileModule = {moduleId:string; label:string; path:string; roles:string[]; sourceCount:number; sourceSetId?:string};
type PlanEntry = {catalogId:string; book:string; title:string; status:string; reason:string; evidence:ProfileEvidence[]};
type ProjectProfile = {
  snapshotId:string; scannerVersion:string; status?:string; bookPlanRevision?:string;
  coverage:{indexedCount:number; excludedCount:number|null; unclassifiedCount:number; unavailableCount:number};
  fileKinds:{kind:string; label?:string; count:number}[];
  modules:ProfileModule[];
  claims:ProfileClaim[];
  gaps?:{kind:string;reason:string;count?:number}[];
  relations?:{fromModuleId:string;toModuleId:string;kind:string;status:string;evidence:ProfileEvidence[]}[];
  plan:{catalogVersion:string;entries:PlanEntry[]};
};
export type CoverageRow = {useCaseId:string|null;title:string;status:string;evidenceCount:number;profileId?:string;statementId:string;pendingRuleIds?:string[];claimIssue?:string;sourceRoles?:Record<string,string>;qualityFindings?:{field:string;label:string;action:string;blocking:boolean}[];facets?:Record<string,string>};
export type Coverage = {studioRequired?:boolean;discovery?:import("./Discovery").Inventory;discoveryComplete?:boolean;runId:string;snapshotId:string;revision:number;rows:CoverageRow[];formalAllowed:boolean;limitedAllowed:boolean;
  reasons:string[];gaps?:{gapId:string;reason:string;nextAction?:string;statementIds:string[];useCaseIds:string[];blocking:boolean}[]};
type FetchState<T> = {value:T|null;status:'pending'|'ready'|'unavailable'|'legacy';message?:string};
const ROOT='/api/v1/projects/workspace';
const pending = {value:null,status:'pending'} as const;

async function json<T>(url:string,signal:AbortSignal):Promise<T> {
  const res=await fetch(ROOT+url,{signal,headers:{'X-Genzu-Local':'1'}});
  const body=await res.json().catch(()=>null);
  if(!res.ok) throw Object.assign(new Error(body?.message ?? `HTTP ${res.status}`),{status:res.status});
  return body as T;
}
export function useCoverage(runId:string,snapshotId:string|undefined,revision:number|undefined,refresh=0) {
  const [result,setResult]=useState<FetchState<Coverage>>(pending);
  useEffect(()=>{
    const controller=new AbortController();
    setResult(pending);
    if(revision===undefined || !snapshotId) return;
    json<Coverage>(`/runs/${encodeURIComponent(runId)}/coverage`,controller.signal).then(c=>{
      if(c?.runId!==runId || c.snapshotId!==snapshotId || c.revision!==revision ||
        !Array.isArray(c.rows)||!Array.isArray(c.reasons)||typeof c.formalAllowed!=='boolean'||typeof c.limitedAllowed!=='boolean') {
        throw Error('対象の固定版・改訂と照合情報が一致しません。');
      }
      if(!controller.signal.aborted)setResult({value:c,status:'ready'});
    }).catch(e=>{
      if(!controller.signal.aborted)setResult({value:null,status:e?.status===404?'legacy':'unavailable',message:e instanceof Error?e.message:undefined});
    });
    return ()=>controller.abort();
  },[runId,snapshotId,revision,refresh]);
  // An older decision must never enable a download while the new revision is pending.
  return result.value && result.value.revision!==revision ? pending : result;
}
const words:Record<string,string> = {
  adopted:'採用',pending:'判定待ち',not_applicable:'対象外', observed:'根拠あり',declared:'宣言を確認',candidate:'候補',
  unresolved:'未確認',conflict:'不一致', confirmed:'確認済み',deferred:'留保',rejected:'差し戻し',
  review_pending:'照合待ち',complete:'確認済み',review_required:'要確認',ready:'準備済み',partial:'一部未確認', blocked:'阻止', missing:'根拠不足', uncovered:'未復元',
  source:'ソース', configuration:'設定', application_code:'実装',build:'ビルド',screen:'画面',ddl:'DDL',
  code:'実装', test:'テスト',document:'資料', other:'その他', business:'業務仕様書', technical:'システム詳細設計書',appendix:'共通付録',
  framework:'フレームワーク',language:'言語',build_tool:'ビルド',architecture:'システム構成', frontend:'フロントエンド',backend:'バックエンド',
 MISSING:'根拠不足',
};
const label=(key:string)=>words[key]??key;
export function RestorationStatus({code}:{code:string}) {return <span className="rs-badge" data-status={code}>{label(code)}</span>;}

function Refs({items,open}: {items:ProfileEvidence[];open:(ref:ProfileEvidence)=>void}) {
  if(!items.length)return null;
  return <ul className="rs-refs" aria-label="根拠">
    {items.map(r=><li key={`${r.sourceId}:${r.startLine}:${r.endLine}`}>
      <button type="button" className="secondary" onClick={()=>open(r)}>
        <code>{r.relativePath}</code><span>{r.startLine}–{r.endLine} 行を表示</span>
      </button>
    </li>)}
  </ul>;
}
const n=(v:number|null|undefined)=>v==null?'記録なし':`${v.toLocaleString('ja-JP')} 件`;
const groupNames=['business','technical','appendix'];
export default function RestorationOverview({snapshotId,onEvidence,children,scopeSelected=false,showStart,retryRun,onPlanRevision}:{
  snapshotId:string;onEvidence:(ref:ProfileEvidence)=>void;children?:ReactNode;scopeSelected?:boolean;showStart:boolean;retryRun:boolean;onPlanRevision?:(revision:string|undefined)=>void;
}) {
  const [result,setResult]=useState<FetchState<ProjectProfile>>(pending);
  const [retry,setRetry]=useState(0);
  const [moduleId,setModule]=useState('');
  useEffect(()=>{
    const controller=new AbortController();
    setResult(pending);setModule('');
    json<ProjectProfile>(`/snapshots/${encodeURIComponent(snapshotId)}/project-profile`,controller.signal).then(p=>{
      if(p?.snapshotId!==snapshotId||!p.coverage||!p.plan||!Array.isArray(p.plan.entries)||
        !Array.isArray(p.modules)||!Array.isArray(p.claims)||!Array.isArray(p.fileKinds))throw Error('対象の固定版と鳥瞰情報が一致しません。');
      if(!controller.signal.aborted){setResult({value:p,status:'ready'});onPlanRevision?.(p.bookPlanRevision);}
    }).catch(e=>{
      if(!controller.signal.aborted)setResult({value:null,status:'unavailable',message:e instanceof Error?e.message:undefined});
    });
    return ()=>controller.abort();
  },[snapshotId,retry,onPlanRevision]);
  const p=result.value?.snapshotId===snapshotId?result.value:null;
  const chosen=p?.modules.find(m=>m.moduleId===moduleId);
  const moduleLabel=(id:string)=>p?.modules.find(m=>m.moduleId===id)?.label??id;
  const allGroups=p?[...new Set([...groupNames,...p.plan.entries.map(e=>e.book)])]:groupNames;
  return <section id="profile" className="panel rs-overview" aria-labelledby="rs-overview-title">
    <header className="rs-heading"><div><h2 id="rs-overview-title">システム鳥瞰と生成計画</h2>
      <p>{showStart?'固定版全体の内訳です。取込除外・読取不能の資料は調査できません。':'固定版全体の初期提案です。実際の対象範囲と追加した章は AI 調査で確認できます。'}</p></div>
      {p?.status && <RestorationStatus code={p.status}/>}
    </header>
    {result.status==='pending' && <p className="rs-banner" role="status">固定版を読み取り、システム構成と必要な章を確認しています。</p>}
    {result.status==='unavailable' && <div className="rs-banner rs-warn" role="status">
      <p>鳥瞰・生成計画を表示できません。固定版は保存されています。{result.message && <>（{result.message}）</>}</p>
      <button type="button" className="secondary" onClick={()=>setRetry(i=>i+1)}>鳥瞰を再取得</button>
    </div>}
    {p && <dl className="rs-facts">
        <div><dt>索引された資料</dt><dd>{n(p.coverage.indexedCount)}</dd></div>
        <div><dt>取込除外</dt><dd>{n(p.coverage.excludedCount)}</dd></div>
        <div><dt>分類未確定</dt><dd>{n(p.coverage.unclassifiedCount)}</dd></div>
        <div><dt>読取不能</dt><dd>{n(p.coverage.unavailableCount)}</dd></div>
      </dl>}
    {(p || retryRun || !showStart) && <section className="rs-proposal" aria-label="推奨の設計書と作成範囲">
      {p && <div className="suggested-books">
        <h3>推奨の設計書</h3>
        <dl>{allGroups.map(group=>{
          const titles=p.plan.entries.filter(e=>e.book===group && e.status==='adopted').map(e=>e.title);
          return titles.length>0 && <div key={group}><dt>{label(group)}</dt><dd>{titles.join(' ／ ')}</dd></div>;
        })}</dl>
        <button type="button" className="secondary" onClick={()=>document.getElementById('rs-reasons')?.focus()}>
          採用理由・判定待ち（{p.plan.entries.filter(e=>e.status==='pending').length} 件）を見る
        </button>
      </div>}
      <div className="rs-next">
        {showStart && <><h3>{retryRun?'保存済みの範囲で再試行':'二冊の草案をまとめて作成'}</h3>
          <p>章の選択は不要です。ここで範囲を固定し、次の画面からローカル Agent に依頼します。</p></>}
        {scopeSelected && <p className="rs-banner rs-warn" role="status">提案は固定版全体です。{showStart&&!retryRun?'絞り込んだ資料群に合わせて章を再判定します。依頼前に AI 調査で確認してください。':'この Run は一部の資料群に限定されています。実際の章は AI 調査で確認してください。'}</p>}
        {children}
      </div>
    </section>}
    {p && <>
      {p.modules.length>0&&<section className="module-flow">
        <h3>システム構成と参照方向</h3>
        <p>モジュールを選択して下の根拠を確認します。矢印は資料上の参照候補です。</p>
        {p.relations?.length?<div className="change-list">{p.relations.map((r,i)=><div className="module-pair" key={i}>
          <button type="button" className="secondary" aria-pressed={moduleId===r.fromModuleId} onClick={()=>setModule(r.fromModuleId)}>{moduleLabel(r.fromModuleId)}</button>
          <span>{label(r.kind)}<svg viewBox="0 0 100 10" aria-label="参照先" role="img"><path d="M0 5H98M90 1L98 5L90 9" stroke="currentColor" fill="none" strokeWidth="2"/></svg></span>
          <button type="button" className="secondary" aria-pressed={moduleId===r.toModuleId} onClick={()=>setModule(r.toModuleId)}>{moduleLabel(r.toModuleId)}</button>
        </div>)}</div>:<p>資料で確認できたモジュール間の参照はありません。</p>}
      </section>}
      <div className="rs-columns">
        <div className="rs-inset">
          <h3>どのようなシステムか</h3>
          {p.fileKinds.length>0 && <ul className="rs-chips" aria-label="ファイル内訳">{p.fileKinds.map(k=><li key={k.kind}>{k.label??label(k.kind)} <strong>{n(k.count)}</strong></li>)}</ul>}
          {p.claims.length ? p.claims.map(c=><details key={c.claimId} className="rs-claim">
            <summary><span>{c.label}</span> <RestorationStatus code={c.status}/></summary>
            {c.reason && <p>{c.reason}</p>}
            <Refs items={c.evidence} open={onEvidence}/>
            {!c.evidence.length && <p>参照できる固定版の根拠はありません。</p>}
          </details>) : <p>構成を示す根拠は確認できませんでした。存在しないという判定ではありません。</p>}
          {p.modules.length>0 && <div className="rs-module">
            <h4>モジュールのまとまり</h4>
            <label className="rs-select">資料のまとまり<select value={moduleId} onChange={e=>setModule(e.target.value)}>
              <option value="">すべて（{p.modules.length} 件）</option>
              {p.modules.map(m=><option key={m.moduleId} value={m.moduleId}>{m.label} · {m.path}</option>)}
            </select></label>
            <ul className="rs-module-map">{(chosen?[chosen]:p.modules.slice(0,6)).map(m=><li key={m.moduleId}>
              <button type="button" className="secondary" aria-pressed={chosen?.moduleId===m.moduleId} onClick={()=>setModule(chosen?.moduleId===m.moduleId?'':m.moduleId)}>
                <strong>{m.label}</strong><code>{m.path||'/'}</code>
                <small>{m.roles.map(label).join('、') || '層は未確定'} ・ {n(m.sourceCount)}</small>
              </button>
            </li>)}</ul>
            {p.modules.length>6 && !chosen && <p className="muted">先頭 6 件を表示しています。選択欄から他のモジュールを開けます。</p>}
            {chosen && p.relations && <div><h4>確認したモジュール間の関係</h4>
              {p.relations.filter(r=>r.fromModuleId===chosen.moduleId||r.toModuleId===chosen.moduleId).map((r,i)=><section className="rs-claim" key={i}>
                <p>{moduleLabel(r.fromModuleId)} → {moduleLabel(r.toModuleId)} <RestorationStatus code={r.status}/></p><Refs items={r.evidence} open={onEvidence}/>
              </section>)}
              {!p.relations.some(r=>r.fromModuleId===chosen.moduleId||r.toModuleId===chosen.moduleId) && <p>確認できたモジュール間の関係はありません。</p>}
            </div>}
          </div>}
        </div>
        <div className="rs-inset">
          <h3 id="rs-reasons" tabIndex={-1}>採用理由と判定待ちの章</h3>
          {allGroups.map(group=>{
            const entries=p.plan.entries.filter(e=>e.book===group);
            return entries.length>0 && <section key={group} className="rs-plan-group">
              <h4>{label(group)}</h4>
              {entries.map(e=><details key={e.catalogId} className="rs-claim">
                <summary><span>{e.title}</span> <RestorationStatus code={e.status}/></summary>
                <p>{e.reason}</p><Refs items={e.evidence} open={onEvidence}/>
              </details>)}
            </section>;
          })}
          <p className="muted">採用は生成の予定です。根拠を追加調査し、分からない内容は未確認事項として残します。</p>
        </div>
      </div>
      {Boolean(p.gaps?.length) && <details className="studio-extra"><summary>検出の制約・追加確認（{p.gaps!.length} 件）</summary>
        <ul>{p.gaps!.map((g,i)=><li key={`${g.kind}-${i}`}>{g.reason} {g.count==null?'':`（${n(g.count)}）`}</li>)}</ul>
      </details>}
    </>}
    <footer>
      {p && <details className="studio-extra"><summary>固定版と検出・カタログの版</summary><p><code>{snapshotId}</code></p><p>検出 {p.scannerVersion} ／カタログ {p.plan.catalogVersion}</p></details>}
    </footer>
  </section>;
}
