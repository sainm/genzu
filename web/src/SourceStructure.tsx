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
  status: 'literal_declaration' | 'unresolved';
  note: string | null;
};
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
  links: {fromAnchorId:string; toAnchorId:string}[];
  truncated: boolean;
  linkCandidatesPartial: boolean;
};
type Props = {
  runId: string;
  onEvidence?: (sourceId:string,startLine:number,endLine:number)=>void;
};

const profileLabels: Record<string,string> = {
  jsp:'JSP フォーム／遷移',struts:'Struts 設定',spring:'Java／Spring 注釈',
  python_web:'Python ルート形式',sql:'SQL テーブル定義',
};
const kindLabels: Record<string,string> = {
  jsp_form_action:'フォーム送信先',jsp_page_reference:'ページ参照',
  struts_action:'Action パス',struts_forward:'Forward パス',
  spring_request:'RequestMapping',spring_get:'GET',spring_post:'POST',
  spring_put:'PUT',spring_patch:'PATCH',spring_delete:'DELETE',
  python_route_candidate:'ルート形式のデコレーター',sql_create_table:'CREATE TABLE',
};
const notes: Record<string,string> = {
  missing_or_dynamic_literal:'属性がない、または値を静的に取得できない',
  non_literal_or_multiple_routes:'単一の文字列定数として確認できない',
  declaration_span_limit:'抽出可能な宣言の範囲を超過',
  unclosed_declaration:'閉じ括弧を確認できない',
  non_literal_identifier:'単純な識別子として確認できない',
  no_explicit_route_arguments:'明示的なパス指定がない',
};
const PAGE = 30;

export default function SourceStructure({runId,onEvidence}: Props) {
  const [data,setData] = useState<Structure|null>(null);
  const [error,setError] = useState('');
  const [loading,setLoading] = useState(false);
  const [opened,setOpened] = useState(false);
  const [request,setRequest] = useState(0);
  const [profile,setProfile] = useState('');
  const [search,setSearch] = useState('');
  const [page,setPage] = useState(0);

  useEffect(() => {
    if (!opened) return;
    const abort = new AbortController();
    setData(null); setError(''); setLoading(true); setPage(0); setProfile(''); setSearch('');
    void (async () => {
      try {
        const response = await fetch(`/api/v1/projects/workspace/runs/${encodeURIComponent(runId)}/structure`,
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
    return () => abort.abort();
  }, [opened,request,runId]);

  const rs = search.trim().toLocaleLowerCase();
  const rows = data?.anchors.filter(x => (!profile || x.profile === profile) &&
    (!rs || `${x.sourceSetId}/${x.relativePath} ${x.value ?? ''}`.toLocaleLowerCase().includes(rs))) ?? [];
  const anchorsById = new Map(data?.anchors.map(a=>[a.anchorId,a]));
  const linkRows = data?.links.flatMap(link => {
    const from=anchorsById.get(link.fromAnchorId),to=anchorsById.get(link.toAnchorId);
    return from && to ? [{from,to}] : [];
  }) ?? [];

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
      {data.truncated && <p className="source-structure-warning">表示上限あり：返却された宣言は {data.anchors.length} / {data.detectedAnchors} 件です。</p>}
      {data.linkCandidatesPartial && <p className="source-structure-warning">除外・読出不能・表示上限がある場合、同一パス候補の照合は部分的です。</p>}
      <div className="source-structure-filters">
        <label>抽出プロファイル
          <select value={profile} onChange={event=>{setProfile(event.target.value);setPage(0);}}>
            <option value="">すべて</option>
            {Object.entries(data.profiles).map(([k,v])=><option key={k} value={k}>{profileLabels[k] ?? k} ({v} ファイル)</option>)}
          </select>
        </label>
        <label>宣言値／ファイルで絞る
          <input value={search} onChange={event=>{setSearch(event.target.value);setPage(0);}}/>
        </label>
      </div>
      {rows.length===0 && <p className="muted">該当する抽出結果はありません。宣言が存在しないことを示すものではありません。</p>}
      {rows.length>0 && <div className="source-structure-scroll">
        <table>
          <thead><tr><th>宣言種別</th><th>宣言値</th><th>出典</th></tr></thead>
          <tbody>{rows.slice(page*PAGE,(page+1)*PAGE).map(a=><tr key={a.anchorId}>
            <td>{kindLabels[a.kind] ?? a.kind}</td>
            <td>{a.value ? <code>{a.value}</code> : <span className="source-structure-warning">未解決{a.note ? `：${notes[a.note] ?? a.note}` : ''}</span>}</td>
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
        <summary>同一パス候補（実行時の接続は未確認） {linkRows.length} 件</summary>
        <ul>{linkRows.map(({from,to})=><li key={from.anchorId+to.anchorId}>
          <code>{from.value}</code>：{from.relativePath}:{from.startLine} → {to.relativePath}:{to.startLine}
        </li>)}</ul>
      </details>}
    </>}
  </section>;
}
