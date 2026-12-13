import { useEffect, useRef, useState, type FormEvent } from 'react';

type Hit = { file: { sourceId: string; sourceSetId: string; relativePath: string }; line: number; excerpt: string };
type Criteria = { query: string; sourceSetId: string; pathPrefix: string; extension: string };
type Page = {
  snapshotId: string;
  status: 'matched' | 'no_match' | 'incomplete';
  hits: Hit[];
  indexedCount: number;
  excludedCount: number | null;
  excludedInScopeCount: number | null;
  searchedCount: number;
  matchedScopeCount: number;
  unavailableCount: number;
  coverage: 'complete' | 'partial' | 'unknown';
  nextCursor: string | null;
};

type Props = { runId?:string; snapshotId: string; busy: boolean; onHit: (sourceId: string, line: number) => void };
const empty: Criteria = { query: '', sourceSetId: '', pathPrefix: '', extension: '' };

export default function IndexedSearch({ runId, snapshotId, busy, onHit }: Props) {
  const [draft, setDraft] = useState(empty);
  const [result, setResult] = useState<{ page: Page; criteria: Criteria; start: number }>();
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState('');
  const pending = useRef<AbortController | null>(null);

  useEffect(() => {
    setResult(undefined); setError(''); setLoading(false);
    return () => { pending.current?.abort(); };
  }, [snapshotId,runId]);

  async function find(criteria: Criteria, cursor?: string, start = 1) {
    pending.current?.abort();
    const req = new AbortController();
    pending.current = req;
    setLoading(true); setError('');
    if (!cursor) setResult(undefined);
    try {
      const body = { query:criteria.query, limit:20, ...(cursor && {cursor}),
        ...(criteria.sourceSetId.trim() && {sourceSetId:criteria.sourceSetId.trim()}),
        ...(criteria.pathPrefix.trim() && {pathPrefix:criteria.pathPrefix.trim()}),
        ...(criteria.extension.trim() && {extension:criteria.extension.trim()}),
      };
      const path=runId?'runs/'+encodeURIComponent(runId):'snapshots/'+encodeURIComponent(snapshotId);
      const response = await fetch(`/api/v1/projects/workspace/${path}/indexed-search`, {
        method:'POST', headers:{'X-Genzu-Local':'1', 'Content-Type':'application/json'},
        body:JSON.stringify(body), signal:req.signal,
      });
      const data = await response.json().catch(() => null);
      if (!response.ok) throw new Error(data?.message ?? `検索に失敗しました（HTTP ${response.status}）`);
      if (!data || data.snapshotId !== snapshotId) throw new Error('検索結果の固定版が一致しません。');
      if (!req.signal.aborted) setResult({page:data as Page,criteria,start});
    } catch (e) {
      if (!req.signal.aborted) setError(e instanceof Error ? e.message : '検索に失敗しました。');
    } finally {
      if (!req.signal.aborted) setLoading(false);
    }
  }

  const disabled = loading || busy;
  const page = result?.page;
  const changed = result && Object.keys(draft).some(k => draft[k as keyof Criteria] !== result.criteria[k as keyof Criteria]);

  return <>
    <form className="filter" onSubmit={(e: FormEvent) => { e.preventDefault(); void find(draft); }}>
      <label>検索語<input value={draft.query} onChange={e=>setDraft({...draft,query:e.target.value})} required maxLength={300} placeholder="例：受注" disabled={disabled}/></label>
      <label>検索のソース群<input value={draft.sourceSetId} onChange={e=>setDraft({...draft,sourceSetId:e.target.value})} placeholder="指定なし" maxLength={64} disabled={disabled}/></label>
      <label>相対パスの先頭<input value={draft.pathPrefix} onChange={e=>setDraft({...draft,pathPrefix:e.target.value})} placeholder="例：src/main/" maxLength={640} disabled={disabled}/></label>
      <label>拡張子<input value={draft.extension} onChange={e=>setDraft({...draft,extension:e.target.value})} placeholder="例：xlsx" maxLength={17} disabled={disabled}/></label>
      <button disabled={disabled}>検索</button>
    </form>
    {loading && <p className="muted" role="status">固定版を検索中です。初回は索引を作成します。</p>}
    {error && <p className="status error" role="alert">{error}</p>}
    {page && result && <div aria-live="polite">
      <p className="muted">{page.hits.length === 0 ? '索引済みの資料内で該当 0 件' : `一致行 ${result.start}–${result.start+page.hits.length-1}`}
        {page.excludedInScopeCount === null ? ' · 取込範囲の記録なし' : page.excludedInScopeCount > 0 ? ` · 除外 ${page.excludedInScopeCount} 件は未検索` : ''}
        {page.unavailableCount > 0 && ` · 読取不能 ${page.unavailableCount} 件は未検索`}
      </p>
      <p className="muted">検索済み {page.searchedCount} / 対象ファイル {page.matchedScopeCount} 件（{runId?'今回の範囲':'固定版全体'} {page.indexedCount} 件）</p>
      <ul className="hits">{page.hits.map(h => <li key={h.file.sourceId + ':' + h.line}><button className="hit" disabled={disabled} onClick={()=>onHit(h.file.sourceId,h.line)}><strong>{h.file.sourceSetId} / {h.file.relativePath}:{h.line}</strong><span>{h.excerpt}</span></button></li>)}</ul>
      {Boolean(page.nextCursor || result.start > 1) && <div className="actions">
        {result.start > 1 && <button className="secondary" disabled={disabled || changed} onClick={()=>void find(result.criteria)}>最初の結果</button>}
        {page.nextCursor && <button className="secondary" disabled={disabled || changed} onClick={()=>void find(result.criteria,page.nextCursor ?? undefined,result.start+page.hits.length)}>次の結果</button>}
      </div>}
    </div>}
  </>;
}
