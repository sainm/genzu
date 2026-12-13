import {useMemo, useState} from 'react';
import type {Coverage, CoverageRow} from './RestorationOverview';
import type {Statement, Decision} from './RunReview';

type Source = {sourceId:string; sourceSetId:string; relativePath:string};
type Props = {
  coverage: Coverage;
  statements: Statement[];
  decisions?: Decision[];
  sources?: Source[];
  missingClaims: (row:Statement)=>{key:string;label:string}[];
  canReview: boolean;
  disabled: boolean;
  onRead?: (sourceId:string, start:number, end:number)=>void;
  onFind?: ()=>void;
  onSelect: (row:Statement, technical:boolean)=>void;
};

const issueLabels:Record<string,string> = {
  conflict:'原文と記述の不一致', unresolved:'根拠の確認が必要', candidate:'候補のままの記述',
  deferred:'留保', rejected:'差し戻し', review_pending:'人による照合待ち',
};
const technicalKeys = new Set(['writeOutcome','reconcileBy','reconcileAt','retryPolicy','retryWhen','entry','processing','data','readSet','writeSet','transaction','failure','regression',
  'normalCondition','normalExpected','errorCondition','errorExpected','boundaryCondition','boundaryExpected']);

// One task per statement, not per referring use case. A UC citation never becomes
// the evidence for a missing common rule. Only the server decides delivery gates.
function priorities(coverage:Coverage, statements:Statement[], decisions?:Decision[]) {
  const byId = new Map(statements.map(s=>[s.id,s]));
  const byRule = new Map<string,Set<string>>();
  const saved = new Map(decisions?.map(d=>[d.statementId,d]));
  for (const row of coverage.rows) {
    for (const id of row.pendingRuleIds??[]) {
      const refs=byRule.get(id)??new Set<string>();
      refs.add(row.useCaseId??row.title);
      byRule.set(id,refs);
    }
  }
  const tasks=coverage.rows.flatMap(audit=>{
    const row=byId.get(audit.statementId);
    if (!row) return [];
    const ruleId=row.profileId==='business_rule'?row.fields?.ruleId?.trim():undefined;
    const affected=ruleId?byRule.get(ruleId):undefined;
    const decision=saved.get(row.id);
    const blocked=audit.qualityFindings?.find(f=>f.blocking);
    const repair=decision?.decision==='rejected'||decision?.decision==='deferred';
    if(!affected && !blocked && !audit.claimIssue && audit.status==='confirmed')return [];
    const priority=affected?0:blocked||audit.claimIssue||audit.status==='conflict'?1:
      repair?2:audit.status!=='review_pending'||!row.sourceRefs.length?(row.profileId==='use_case'?3:4):
      row.profileId==='use_case'?5:6;
    return [{row,audit,ruleId,affected,decision,blocked,repair,priority}];
  });
  return tasks.sort((a,b)=>a.priority-b.priority);
}

function issue(audit:CoverageRow, row:Statement, decision?:Decision) {
  if(audit.claimIssue)return audit.claimIssue.replaceAll('claimEvidence','項目別の引用').replaceAll('sourceRefs','原文の引用一覧');
  const blocking=audit.qualityFindings?.find(f=>f.blocking);
  if(blocking)return blocking.label+'：'+blocking.action;
  if(decision?.reason)return decision.reason;
  if(decision?.decision==='confirmed' && audit.status==='unresolved')return '確認時の固定版の根拠を再取得できません。原資料の保存状態を確認してください。';
  if(row.reason)return row.reason;
  if(!row.sourceRefs.length)return 'この記述に原文の引用がありません。';
  if(audit.status==='review_pending')return '引用と記述が一致するか、人による照合が済んでいません。';
  return issueLabels[audit.status]??'本文と原文の対応を確認してください。';
}

export default function ReviewPriorities({coverage,statements,decisions,sources,missingClaims,canReview,disabled,onRead,onFind,onSelect}:Props) {
  const tasks=useMemo(()=>priorities(coverage,statements,decisions),[coverage,statements,decisions]);
  const files=useMemo(()=>new Map(sources?.map(f=>[f.sourceId,f])),[sources]);
  const [index,setIndex]=useState(0);
  const current=Math.min(index,tasks.length-1);
  // Deferred detail chapters may remain even when the independent inventory is eligible.
  const delivery = coverage.formalAllowed ? <p className="rr-band">正式交付の条件を満たしています。<a href="#deliver">交付範囲とファイルを確認</a></p> :
    coverage.discovery?.eligible&&!coverage.discoveryComplete ? <p className="rr-band">次は業務一覧と実装入口を照合します。 <button type="button" className="secondary" onClick={()=>{
      const panel=document.querySelector<HTMLDetailsElement>('#review .audit');
      if(panel){panel.open=true;panel.querySelector('summary')?.focus();}
    }}>業務一覧の照合へ</button></p> : null;
  if(!tasks.length)return delivery??<p className="rr-band">{coverage.reasons[0]??'照合状況を確認してください。'} <a href="#deliver">交付条件を確認</a></p>;
  const {row,audit,ruleId,affected,decision,blocked,repair}=tasks[current];
  const scopeProblem=row.profileId==='book_coverage';
  const missing=audit.claimIssue && row.profileId==='use_case'?missingClaims(row):[];
  const field=missing[0]?.key??blocked?.field;
  const isTechnical=Boolean(field && technicalKeys.has(field));
  // An invalid attribution is not made trustworthy by a different, valid citation on the same UC.
  const links=audit.claimIssue?[]:field&&row.profileId==='use_case'?
    row.sourceRefs.filter(r=>row.claimEvidence?.[field]?.includes(r.evidenceId)):row.sourceRefs;
  const ref=links[0], source=ref&&files.get(ref.sourceId);
  const cases=Array.from(affected??[]);
  const needsProof=!links.length||!!audit.claimIssue||row.status!=='observed'||audit.status==='unresolved';
  const next=scopeProblem?'AI 調査で停止した明細と未分類の資料を確認します。':
    repair?'保存済みの差し戻し・留保を同じ Run で再調査できます。':
    !canReview?'保存済みの判断を確認し、必要なら草案を改訂します。':
    needsProof||blocked?'不足内容を理由に記入し、差し戻しまたは留保を保存すると、同じ Run で再調査できます。':
      '原文と照合して判断を記録します。一致しない場合は差し戻してください。';

  return <>{delivery}<section className="review-priority" aria-label="優先して確認する記述">
    <header><strong>先に確認すること</strong>
      {tasks.length>1 && <div className="rr-actions">
        <button type="button" className="secondary" disabled={!current} onClick={()=>setIndex(current-1)}>前の指摘</button>
        <span>{current+1} / {tasks.length} 件</span>
        <button type="button" className="secondary" disabled={current+1===tasks.length} onClick={()=>setIndex(current+1)}>次の指摘</button>
      </div>}
    </header>
    <div aria-live="polite">
      <h3>{ruleId?'共通ルール '+ruleId:row.fields?.useCaseId??'記述'} · {audit.title}</h3>
      {cases.length>0 && <p>このルールの確認を待つ用例：{cases.slice(0,3).join('、')}{cases.length>3?' ほか '+(cases.length-3)+' 件':''}</p>}
      {ruleId && row.fields?.condition && <p>条件：{row.fields.condition}{row.fields.outcome && ' → '+row.fields.outcome}</p>}
      <dl>
        <div><dt>未確認の点</dt><dd>{issue(audit,row,decision)}</dd></div>
        {!!missing.length && <div><dt>引用の不足</dt><dd>{missing.map(f=>f.label).join('、')}</dd></div>}
        {decision?.nextAction && <div><dt>引継ぎ</dt><dd>{decision.nextOwner}：{decision.nextAction}</dd></div>}
        <div><dt>次の操作</dt><dd>{next}</dd></div>
      </dl>
    </div>
    <div className="rr-actions">
      {scopeProblem?<a href="#book">調査範囲の確認へ</a>:
        <button type="button" disabled={disabled} onClick={()=>onSelect(row,isTechnical)}>
          {canReview?'対象の記述を照合する':'記述と判断を開く'}
        </button>}
      {source && onRead ? <button className="secondary" type="button" onClick={()=>onRead(ref.sourceId,ref.startLine,ref.endLine)}>
        原文を開く：{source.sourceSetId} / {source.relativePath} · {ref.startLine}–{ref.endLine} 行
      </button>:onFind && <button className="secondary" type="button" onClick={onFind}>
        {audit.claimIssue?'引用を要確認':ref?'引用元を特定できません':'該当の引用なし'} · 固定版を検索
      </button>}
    </div>
  </section></>;
}
