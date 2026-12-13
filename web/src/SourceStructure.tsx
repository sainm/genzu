import {useEffect, useState} from 'react';
import './source-structure.css';

type Anchor = {
  anchorId: string;
  sourceId: string;
  sourceSetId: string;
  relativePath: string;
  startLine: number;
  endLine: number;
  profile: string;
  kind: string;
  value: string | null;
  relatedValue: string | null;
  access?: 'read' | 'write';
  status: 'literal_declaration' | 'unresolved';
  note: string | null;
};
type Edge = {candidateId:string; fromAnchorId:string; toAnchorId:string; kind:string};
type Structure = {
  snapshotId: string;
  indexedCount: number;
  excludedCount: number | null;
  scannedCount: number;
  unsupportedCount: number;
  unavailableCount: number;
  unavailable: {sourceId:string; sourceSetId:string; relativePath:string}[];
  profiles: Record<string, number>;
  detectedAnchors: number;
  anchors: Anchor[];
  contextAnchors?: Anchor[];
  page:number;pageCount:number;matchedAnchors:number;matchedLinks:number;matchedGaps:number;
  analysisTruncated?:boolean;
  links: Edge[];
  contextLinks?: Edge[];
  gaps: {anchorId:string; kind:string; reason:string}[];
  truncated: boolean;
  linkCandidatesPartial: boolean;
};
type Props = {
  runId: string;
  onEvidence?: (sourceId:string,startLine:number,endLine:number)=>void;
};

const profileLabels: Record<string,string> = {
  jpa:'JPA／Repository',mybatis:'MyBatis／Mapper',thymeleaf:'Thymeleaf',
  jsp:'JSP フォーム／遷移',struts:'Struts 設定',spring:'Java／Spring 注釈',
  python_web:'Python ルート形式',sql:'SQL テーブル定義',webxml:'Web 配置設定',js_http:'JS/TS HTTP 呼出し',
};
const kindLabels: Record<string,string> = {
  jpa_entity:'JPA エンティティ',jpa_table:'テーブル指定',jpa_column:'列・結合列',jpa_repository:'Repository と対象型',
  jpa_method:'Repository メソッド',jpa_query:'クエリメソッド',jpa_jpql:'JPQL の対象',jpa_native_table:'ネイティブ SQL の参照表',
  mybatis_fragment:'共通 SQL 断片',mybatis_fragment_table:'共通 SQL の参照表',mybatis_include:'共通 SQL の参照',
  mybatis_result_ref:'取得結果の変換先',mybatis_result_map:'結果マッピング定義',
  mybatis_method:'Mapper メソッド',mybatis_statement:'Mapper XML の SQL 定義',mybatis_table:'XML 内の参照表',
  mybatis_annotation:'SQL 注釈メソッド',mybatis_annotation_table:'注釈 SQL の参照表',
  jsp_struts_action:'JSP の Action 指定',struts_named_action:'Struts 2 の Action 名',
  java_trace_method:'Java 処理',spring_route_entry:'HTTP 受付',java_batch_entry:'バッチ入口',
  thymeleaf_form:'送信フォーム',thymeleaf_form_field:'送信項目',spring_request_parameter:'リクエスト引数',
  thymeleaf_template:'画面テンプレート',spring_jdbc_sql:'JDBC の対象表',
  jsp_form_action:'フォーム送信先',jsp_page_reference:'ページ参照',
  struts_action:'Action パス',struts_forward:'Forward パス',struts_config_file:'Struts 構成ファイル',
  java_declared_class:'Java 完全修飾クラス名',webxml_struts_config:'Struts 構成参照',
  spring_request:'RequestMapping',spring_get:'GET',spring_post:'POST',
  spring_put:'PUT',spring_patch:'PATCH',spring_delete:'DELETE',
  python_route_candidate:'ルート形式のデコレーター',sql_create_table:'CREATE TABLE',
  spring_class_prefix:'クラス共通パス',spring_composed_route:'合成されたルート候補',
  orm_table:'ORM テーブル名',frontend_fetch_get:'fetch GET',express_get:'GET ハンドラー',
};
const notes: Record<string,string> = {
  dynamic_sql:'動的な条件・SQL 断片などがあるため、原文の確認が必要',
  implicit_table:'テーブル名の指定を確認できないため、命名規則を要確認',
  invalid_mapper_xml:'XML の構造を確認できません。タグの対応を確認してください',
  mapper_identity:'namespace または SQL の id が未確定',
  missing_or_dynamic_literal:'属性がない、または値を静的に取得できない',
  non_literal_or_multiple_routes:'単一の文字列定数として確認できない',
  declaration_span_limit:'抽出可能な宣言の範囲を超過',
  unclosed_declaration:'閉じ括弧を確認できない',
  non_literal_identifier:'単純な識別子として確認できない',
  no_explicit_route_arguments:'明示的なパス指定がない',
};
export const linkLabels: Record<string,string> = {
  mapper_reference:'SQL → 参照指定',fragment_access:'共通 SQL → 参照表',include_fragment:'参照指定 → 共通 SQL',statement_result:'変換先 → 結果マッピング',
  mapper_binding:'Mapper → XML 定義',mapper_access:'SQL → 参照表',entity_mapping:'エンティティ → テーブル指定',
  table_definition:'テーブル名 → テーブル定義',repository_entity:'Repository → エンティティ',jpql_entity:'JPQL → エンティティ',
  repository_method:'Repository → 操作',query_access:'操作 → クエリ対象',
  same_action_name:'JSP → Struts 2 の Action 名',struts_handler:'Action → 処理メソッド',
  spring_handler:'HTTP 受付 → 処理メソッド',batch_handler:'バッチ入口 → 処理メソッド',
  jsp_form_route:'JSP → Spring 受付',thymeleaf_form_route:'Thymeleaf → Spring 受付',
  java_typed_call:'型に基づく呼出し',java_persistence_call:'Java → Mapper／Repository',
  jdbc_literal_sql:'Java → JDBC の SQL',literal_sql_table:'SQL → テーブル定義',
  spring_returns_template:'処理 → 画面',form_request_parameter:'送信項目 → リクエスト引数',
  same_literal_path:'画面 → Action パス',declared_action_class:'Action 設定 → Java クラス',
  literal_config_reference:'配置設定 → Struts 構成',spring_prefix_composition:'Spring クラス／メソッドのパス合成',
  literal_http_route:'fetch GET → ハンドラー候補',explicit_orm_table:'ORM テーブル宣言 → DDL',
};
const PAGE = 30;
const accessLabel=(a:Anchor)=>a.access==='read'?' · 参照候補':a.access==='write'?' · 更新候補':'';
const traceKinds=new Set([
  'jsp_form_action','jsp_struts_action','struts_action','struts_named_action','java_declared_class',
  'spring_route_entry','java_batch_entry','java_trace_method','thymeleaf_form','spring_jdbc_sql',
]);

// Show complete paths when any step matches the filter. Shared fragments can
// create cycles or many paths, so keep the raw link list below as the full index.
function dataPaths(links:{from:Anchor;to:Anchor}[], visible:Anchor[]) {
  const outgoing=new Map<Anchor,Anchor[]>(), incoming=new Set<Anchor>();
  const matching=new Set(visible);
  for(const {from,to} of links) {
    if(!['mybatis','jpa'].includes(from.profile)&&!traceKinds.has(from.kind))continue;
    if(!outgoing.has(from))outgoing.set(from,[]);
    outgoing.get(from)!.push(to);
    incoming.add(to);
  }
  const paths:Anchor[][]=[];
  let remaining=1500;
  function walk(path:Anchor[]){
    if(--remaining<0 || paths.length>=60)return;
    const last=path[path.length-1];
    const next=outgoing.get(last)?.filter(a=>!path.includes(a))??[];
    if(!next.length || path.length>=12){
      if(path.some(a=>matching.has(a)))paths.push(path);
      return;
    }
    for(const a of next)walk([...path,a]);
  }
  // Prefer business entry points to isolated data mappings.
  const roots=[...outgoing.keys()].filter(a=>!incoming.has(a));
  roots.sort((a,b)=>Number(traceKinds.has(b.kind))-Number(traceKinds.has(a.kind)));
  for(const a of roots)walk([a]);
  return paths;
}

export default function SourceStructure({runId,onEvidence}: Props) {
  const [data,setData] = useState<Structure|null>(null);
  const [error,setError] = useState('');
  const [loading,setLoading] = useState(false);
  const [opened,setOpened] = useState(false);
  const [request,setRequest] = useState(0);
  const [profile,setProfile] = useState('');
  const [search,setSearch] = useState('');
  const [chunk,setChunk] = useState(0);
  const [page,setPage] = useState(0);

  useEffect(() => {
    if (!opened) return;
    const abort = new AbortController();
    setError(''); setLoading(true); setPage(0);
    const params=new URLSearchParams({page:String(chunk),profile,search:search.trim(),withPaths:'true'});
    const timer=setTimeout(()=>{
    void (async () => {
      try {
        const response = await fetch(`/api/v1/projects/workspace/runs/${encodeURIComponent(runId)}/structure?${params}`,
          {headers:{'X-Genzu-Local':'1'},signal:abort.signal});
        if (!response.ok) throw new Error(`構造索引を取得できませんでした（HTTP ${response.status}）`);
        const result: Structure = await response.json();
        if (!abort.signal.aborted) setData(result);
      } catch (error) {
        if (!abort.signal.aborted) setError(error instanceof Error ? error.message : '構造索引を取得できませんでした');
      } finally {
        if (!abort.signal.aborted) setLoading(false);
      }
    })();
    }, search ? 180 : 0);
    return () => {clearTimeout(timer);abort.abort();};
  }, [opened,request,runId,chunk,profile,search]);

  const rows = data?.anchors??[];
  const endpoints = [...rows,...(data?.contextAnchors??[])];
  const anchorsById = new Map(endpoints.map(a=>[a.anchorId,a]));
  const resolve = (link:Edge) => {
    const from=anchorsById.get(link.fromAnchorId),to=anchorsById.get(link.toAnchorId);
    return from && to ? [{from,to,link}] : [];
  };
  const linkRows = data?.links.flatMap(resolve) ?? [];
  const paths=dataPaths([...linkRows,...(data?.contextLinks??[]).flatMap(resolve)],endpoints);
  return <section id="structure" className="panel source-structure">
    <div className="tag">SOURCE / STRUCTURE</div>
    <h2>ソース構造索引</h2>
    <p>固定版から静的な宣言とソース位置だけを抽出します。動作、業務ルール、影響範囲の確定ではありません。</p>
    <div className="actions">
      <button type="button" disabled={loading} onClick={()=>{setOpened(true); setRequest(x=>x+1);}}>
        {loading ? '抽出中…' : opened ? '構造を再抽出' : '構造を抽出'}
      </button>
    </div>
    {error && <p className="status error" role="alert">{error}</p>}
    {data && <>
      <p className="muted">
        固定版 <code>{data.snapshotId.slice(0,12)}</code> · 索引済み {data.indexedCount} 件 · 構造走査 {data.scannedCount} 件 ·
        対象形式外 {data.unsupportedCount} 件 · 読出不能 {data.unavailableCount} 件 ·
        {data.excludedCount === null ? '除外履歴不明' : `取込除外 ${data.excludedCount} 件`}
      </p>
      {data.unavailableCount > 0 && <details><summary>走査できない資料</summary>
        <ul>{data.unavailable.map(x=><li key={x.sourceId}>{x.sourceSetId} / {x.relativePath}</li>)}</ul>
      </details>}
      {(data.analysisTruncated??data.truncated) && <p className="source-structure-warning">抽出上限に達しました（検出した宣言 {data.detectedAnchors} 件）。関係が表示されない場合は、関連するソースとテーブル定義をまとめて小さな単位で取り込んでください。</p>}
      {data.linkCandidatesPartial && <p className="source-structure-warning">除外・読出不能・解析上限がある場合、構造候補の照合は部分的です。</p>}
      <div className="source-structure-filters">
        <label>抽出プロファイル
          <select value={profile} onChange={event=>{setProfile(event.target.value);setChunk(0);setPage(0);}}>
            <option value="">すべて</option>
            {Object.entries(data.profiles).map(([k,v])=><option key={k} value={k}>{profileLabels[k] ?? k} ({v} ファイル)</option>)}
          </select>
        </label>
        <label>宣言値／ファイルで絞る
          <input maxLength={128} value={search} onChange={event=>{setSearch(event.target.value);setChunk(0);setPage(0);}}/>
        </label>
      </div>
      {loading && <p role="status">全ファイルを検索しています…</p>}
      {!loading && !error && <>
      <div className="actions">
        <strong>検索結果　宣言 {data.matchedAnchors??rows.length} 件 · 関係 {data.matchedLinks??linkRows.length} 件 · 要確認 {data.matchedGaps??data.gaps.length} 件</strong>
        {data.pageCount>1 && <>
          <button type="button" className="secondary" disabled={!chunk} onClick={()=>setChunk(chunk-1)}>前の取得範囲</button>
          <label>取得範囲 <select value={chunk} onChange={e=>setChunk(Number(e.target.value))}>{Array.from({length:data.pageCount},(_,i)=><option key={i} value={i}>{i+1} / {data.pageCount}</option>)}</select></label>
          <button type="button" className="secondary" disabled={chunk+1>=data.pageCount} onClick={()=>setChunk(chunk+1)}>次の取得範囲</button>
        </>}
      </div>
      {data.pageCount>1 && <p className="muted">宣言・関係・要確認事項は別々に分割されます。経路図には取得範囲の前後の関係も補足します。特定の宣言を探すには上の検索欄を使ってください。</p>}
      {paths.length>0&&<section className="db-trace" aria-label="データアクセスの候補">
        <h3>処理とデータのつながり</h3>
        <p>項目を選ぶと原文が開きます。参照・更新は SQL から読み取った候補です。実行やコミットを確認したものではありません。</p>
        <ol>{paths.map(path=><li key={path.map(a=>a.anchorId).join('/')}>
          <strong>{path[0].profile==='mybatis'?'MyBatis':path[0].profile==='jpa'?'JPA':kindLabels[path[0].kind]}</strong>
          {path.map((a,i)=><button type="button" key={a.anchorId} className="secondary" disabled={!onEvidence} onClick={()=>onEvidence?.(a.sourceId,a.startLine,a.endLine)}>
            <small>{i>0?'→ ':''}{kindLabels[a.kind]??a.kind}{accessLabel(a)}</small>{a.value}
            <small>{a.relativePath}:{a.startLine}</small>
          </button>)}
        </li>)}</ol>
        <small>主な候補を最大 60 経路、各 12 項目まで表示します。個別の関係は下の「静的関係候補」を参照してください。</small>
      </section>}
      {rows.length===0 && <p className="muted">この範囲に該当する宣言はありません。宣言が存在しないことを示すものではありません。</p>}
      {rows.length>0 && <div className="source-structure-scroll">
        <table>
          <thead><tr><th>宣言種別</th><th>宣言値</th><th>出典</th></tr></thead>
          <tbody>{rows.slice(page*PAGE,(page+1)*PAGE).map(a=><tr key={a.anchorId}>
            <td>{kindLabels[a.kind] ?? a.kind}{accessLabel(a)}</td>
            <td>{a.value ? <><code>{a.value}</code>{a.relatedValue && <> · <code>{a.relatedValue}</code></>}</> : <span className="source-structure-warning">未解決{a.note ? `：${notes[a.note] ?? a.note}` : ''}</span>}</td>
            <td>
              {onEvidence ? <button className="secondary" type="button" onClick={()=>onEvidence(a.sourceId,a.startLine,a.endLine)}>
                {a.sourceSetId} / {a.relativePath}:{a.startLine}{a.endLine === a.startLine ? '' : `–${a.endLine}`}
              </button> : <span>{a.sourceSetId} / {a.relativePath}:{a.startLine}</span>}
            </td>
          </tr>)}</tbody>
        </table>
      </div>}
      {rows.length>PAGE && <div className="actions">
        <button type="button" className="secondary" disabled={page===0} onClick={()=>setPage(x=>x-1)}>前へ</button>
        <span>{page*PAGE+1}–{Math.min((page+1)*PAGE,rows.length)} / {rows.length}</span>
        <button type="button" className="secondary" disabled={(page+1)*PAGE>=rows.length} onClick={()=>setPage(x=>x+1)}>次へ</button>
      </div>}
      {linkRows.length>0 && <details>
        <summary>静的関係候補（実行時の接続は未確認） {linkRows.length} 件</summary>
        <p>候補を利用する場合は <a href="#graph">業務関係図</a> で同じ固定版の原文を確認してください。</p>
        <ul>{linkRows.map(({from,to,link})=><li key={link.candidateId}>
          <strong>{linkLabels[link.kind] ?? link.kind}</strong> <code>{from.value}</code>：
          {onEvidence ? <button className="secondary" type="button" onClick={()=>onEvidence(from.sourceId,from.startLine,from.endLine)}>{from.relativePath}:{from.startLine}</button> : <span>{from.relativePath}:{from.startLine}</span>}
          {' → '}
          {onEvidence ? <button className="secondary" type="button" onClick={()=>onEvidence(to.sourceId,to.startLine,to.endLine)}>{to.relativePath}:{to.startLine}</button> : <span>{to.relativePath}:{to.startLine}</span>}
        </li>)}</ul>
      </details>}
      {data.gaps.length>0 && <details>
        <summary>自動接続しない関係 {data.gaps.length} 件</summary>
        <ul>{data.gaps.map((gap,i)=>{
          const anchor=anchorsById.get(gap.anchorId);
          return <li key={gap.anchorId+gap.kind+i}><code>{anchor?.value}</code> {anchor?.relativePath}:{anchor?.startLine}：
            {gap.kind==='java_depth_limit' ? '呼出し追跡は 5 段まで' : gap.reason==='ambiguous_static_targets' ? '候補が複数あり未確定' : '一意な静的参照先なし'}</li>;
        })}</ul>
      </details>}
      </>}
    </>}
  </section>;
}
