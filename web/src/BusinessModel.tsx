import {useEffect,useState} from 'react';
import {RestorationStatus} from './RestorationOverview';

type Ref={sourceId:string;startLine:number;endLine:number;evidenceId:string};
type Row={id:string;profileId:string;text:string;status:string;fields?:Record<string,string>;sourceRefs:Ref[]};
type Flow={revision:number;draft?:{statements:Row[]}|null};
type ModelGraph={nodes:{id:string;kind:string;label:string;description:string}[]};
const labels:Record<string,string>={concept:'業務概念',state:'状態',rule:'業務判断',process:'業務プロセス',requirement:'要件'};
const ruleIds=(row:Row)=>row.fields?.ruleIds?.split(',').map(s=>s.trim()).filter(Boolean)??[];

export default function BusinessModel({runId,onReview,onGraph,onEvidence}:{
  runId:string;onReview:(statementId:string)=>void;onGraph:()=>void;onEvidence:(sourceId:string,start:number,end:number)=>void;
}) {
  const [flow,setFlow]=useState<Flow>();
  const [graph,setGraph]=useState<ModelGraph>();
  const [error,setError]=useState('');
  const [pending,setPending]=useState(true);
  useEffect(()=>{
    const abort=new AbortController();
    const root='/api/v1/projects/workspace/runs/'+encodeURIComponent(runId);
    const get=async<T,>(suffix:string)=> {
      const response=await fetch(root+suffix,{headers:{'X-Genzu-Local':'1'},signal:abort.signal});
      if(!response.ok)throw Error('業務本体を取得できません（HTTP '+response.status+'）');
      return await response.json() as T;
    };
    Promise.allSettled([get<Flow>('/workflow'),get<ModelGraph>('/graph')]).then(([a,b])=>{
      if(abort.signal.aborted)return;
      if(a.status==='fulfilled')setFlow(a.value); else setError(String(a.reason?.message??a.reason));
      if(b.status==='fulfilled')setGraph(b.value);
      else setError(prev=>prev||String(b.reason?.message??b.reason));
      setPending(false);
    });
    return ()=>abort.abort();
  },[runId]);
  const rows=flow?.draft?.statements??[];
  const cases=rows.filter(row=>row.profileId==='use_case');
  const rules=rows.filter(row=>row.profileId==='business_rule');
  const concepts=graph?.nodes.filter(node=>node.kind!=='implementation')??[];
  return <section id="model" className="panel" aria-labelledby="rs-model-title">
    <div className="tag">BUSINESS / MODEL</div>
    <div className="rs-heading"><div><h2 id="rs-model-title">業務本体</h2>
      <p>業務用例・共通判断・確認した概念を、実装層とは別に照合します。</p></div>
      <button type="button" className="secondary" onClick={onGraph}>関係グラフを開く</button></div>
    {pending&&<p role="status">固定版の業務情報を取得しています。</p>}
    {error&&<p role="alert" className="status error">{error}</p>}
    {!pending&&!cases.length&&!rules.length&&!concepts.length&&
      <p className="muted">まだ業務用例や概念が登録されていません。AI 調査の草案が戻ると、用例と根拠をここから開けます。<a href="#book">調査の状況を見る</a></p>}
    {!!cases.length&&<div className="rs-inset"><h3>業務用例</h3><ul className="rs-refs">{cases.map(row=>
      <li key={row.id}><button type="button" className="secondary" onClick={()=>onReview(row.id)}>
        <strong>{row.fields?.useCaseId} · {row.fields?.title??row.text}</strong>
      </button> <RestorationStatus code={row.status}/>{row.fields?.actors&&<p>役割：{row.fields.actors}</p>}</li>)}</ul></div>}
    {!!rules.length&&<div className="rs-inset"><h3>共通ルールと判断</h3><ul className="rs-refs">{rules.map(row=>{
      const id=row.fields?.ruleId;
      const uses=id?cases.filter(c=>ruleIds(c).includes(id)):[];
      return <li key={row.id}><strong>{id ? id+' · ':''}{row.fields?.title??row.text}</strong> <RestorationStatus code={row.status}/>
        {!!row.fields?.scope&&<p>範囲：{row.fields.scope}</p>}
        {!!row.fields?.condition&&<p>条件：{row.fields.condition}</p>}
        {!!row.fields?.outcome&&<p>結果：{row.fields.outcome}</p>}
        <div className="actions">{uses.map(c=><button type="button" className="secondary" key={c.id} onClick={()=>onReview(c.id)}>{c.fields?.useCaseId}</button>)}
          {row.sourceRefs.slice(0,3).map(ref=><button type="button" className="secondary" key={ref.evidenceId} onClick={()=>onEvidence(ref.sourceId,ref.startLine,ref.endLine)}>根拠 {ref.startLine}–{ref.endLine} 行</button>)}</div>
      </li>;
    })}</ul></div>}
    {!!concepts.length&&<div className="rs-inset"><h3>グラフ上の業務概念と状態</h3>
      <p>グラフの登録内容です。関係ごとの根拠と判定はグラフを開いて確認してください。</p>
      <ul className="rs-refs">{concepts.map(node=><li key={node.id}><strong>{node.label}</strong> · {labels[node.kind]??node.kind}<p>{node.description}</p></li>)}</ul>
    </div>}
  </section>;
}
