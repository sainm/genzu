import { useEffect, useState } from 'react';
import './investigation.css';

const root = '/api/v1/projects/workspace';
const views = {
  modules: 'モジュール別',
  logic: '条件と処理',
  dependencies: '参照関係',
  changes: '差分と影響',
  tasks: '補足調査',
};
type View = keyof typeof views;
const labels: Record<string, string> = {
  entry: '入口',
  result: '戻り値',
  case: '選択肢',
  branch: '条件分岐',
  exception: '例外',
  transaction: 'トランザクション',
  read: '参照候補',
  write: '更新候補',
  data: 'データ定義・操作',
  java_type: '型の参照',
  added: '追加',
  deleted: '削除',
  not_indexed: '今回未索引',
  newly_indexed: '比較元未索引',
  coverage_unknown: '取込範囲不明',
  modified: '変更',
  dependent: '間接影響',
  resolution: '参照先・所属の変更',
};
type Fact = { kind: string; condition: string; action: string; startLine: number; endLine: number };
type Link = { path: string; sourceId: string; fact: Fact; distance?: number; alreadyCited?: boolean };
type Item = Link & {
  module: string;
  layer: string;
  kind: string;
  target: string;
  files: number;
  facts: number;
  relations: number;
  via?: string;
  affected: number;
  useCaseId?: string;
  label: string;
  action: string;
  statementId: string;
  title: string;
  candidates: Link[];
  priority: string;
};
type Report = {
  items: Item[];
  matched: number;
  nextOffset: number | null;
  partial: boolean;
  modules: number;
  files: number;
  dependencies: number;
  facts: number;
  ambiguous: number;
  affected: number;
  parsedJava: number;
  reusedJava: number;
  revision: number;
  baseRevision: number;
  baseReady: boolean;
  changes: Record<string, number>;
};
type Props = {
  runId: string;
  caseId?: string;
  revision?: number;
  onEvidence?: (id: string, start: number, end: number) => void;
  onFocus?: (id: string) => void;
  onApply?: (baseRunId: string, baseRevision: number) => void;
};
const headers = { 'X-Genzu-Local': '1' };
export default function Investigation({ runId, caseId, revision, onEvidence, onFocus, onApply }: Props) {
  const review = revision !== undefined;
  const [open, setOpen] = useState(false),
    [view, setView] = useState<View>(review ? 'tasks' : 'modules');
  const [base, setBase] = useState(''),
    [bases, setBases] = useState<string[]>([]);
  const [scope, setScope] = useState<{ module: string; layer: string }>();
  const [offset, setOffset] = useState(0),
    [search, setSearch] = useState(''),
    [reload, setReload] = useState(0);
  const [report, setReport] = useState<Report>(),
    [error, setError] = useState('');
  const select = (v: View, filter?: { module: string; layer: string }) => {
    setScope(filter);
    setView(v);
    setOffset(0);
    setSearch('');
    setReport(undefined);
    setReload((r) => r + 1);
  };
  useEffect(() => {
    if (!open || !caseId) return;
    const c = new AbortController();
    fetch(root + '/cases/' + caseId, { headers, signal: c.signal })
      .then(async (r) => {
        if (!r.ok) throw Error();
        const data = await r.json();
        if (!c.signal.aborted) setBases(data.runIds.filter((id: string) => id !== runId));
      })
      .catch(() => {
        if (!c.signal.aborted) setError('同じ案件の記録を取得できません。');
      });
    return () => c.abort();
  }, [open, caseId, runId, reload]);
  useEffect(() => {
    if (!open) return;
    const c = new AbortController();
    setError('');
    setReport(undefined);
    if (view === 'changes' && !base) return () => c.abort();
    const params = new URLSearchParams({ view, offset: String(offset), search, ...scope });
    if (view === 'changes') params.set('baseRunId', base);
    if (revision !== undefined) params.set('expectedRevision', String(revision));
    const delay = setTimeout(
      async () => {
        try {
          const r = await fetch(root + '/runs/' + runId + '/investigation?' + params, {
            headers,
            signal: c.signal,
          });
          const result = await r.json();
          if (!r.ok || result.runId !== runId || result.view !== view)
            throw Error(result.message ?? '固定版と調査範囲を確認してください。');
          if (!c.signal.aborted) setReport(result);
        } catch (e) {
          if (!c.signal.aborted) setError(e instanceof Error ? e.message : '取得に失敗しました。');
        }
      },
      search ? 240 : 0,
    );
    return () => {
      clearTimeout(delay);
      c.abort();
    };
  }, [view, base, offset, search, open, scope, revision, reload, runId]);
  const proof = ({ sourceId, path, fact: f, distance, alreadyCited }: Link, i: number) => (
    <div key={i} className="iv-proof">
      <div>
        <span className="iv-tag">{labels[f.kind] ?? f.kind}</span>{' '}
        {distance !== undefined && (alreadyCited ? '引用済み' : distance ? '関連ファイル' : '同じファイル')}
      </div>
      {f.condition && <code>{f.condition}</code>}
      {f.action && (
        <code>
          {f.condition ? '→ ' : ''}
          {f.action}
        </code>
      )}
      <button
        type="button"
        className="secondary"
        disabled={!onEvidence}
        onClick={() => onEvidence?.(sourceId, f.startLine, f.endLine)}
      >
        {path}　{f.startLine}
        {f.endLine !== f.startLine ? '–' + f.endLine : ''} 行
      </button>
    </div>
  );
  return (
    <details className="iv-panel" onToggle={(e) => setOpen(e.currentTarget.open)}>
      <summary>{review ? '品質診断と補足調査' : '業務ロジックと変更の影響'}</summary>
      <p>
        {review
          ? 'この版の記述から不足項目を抽出し、引用元と参照先を最大 3 段階まで調べます。原文を確認し、必要な記述だけ差し戻してください。'
          : 'ソースの所属と役割を確認し、条件分岐や更新候補を原文と照合します。処理の実行結果は別途確認してください。'}
      </p>
      {!review && (
        <div className="iv-nav">
          {(['modules', 'logic', 'dependencies', 'changes'] as View[]).map((v) => (
            <button
              type="button"
              key={v}
              className={v === view ? '' : 'secondary'}
              aria-pressed={view === v}
              onClick={() => select(v)}
            >
              {views[v]}
            </button>
          ))}
        </div>
      )}
      {view === 'changes' && (
        <>
          {bases.length ? (
            <label>
              同じ案件の比較元
              <select
                value={base}
                onChange={(e) => {
                  setOffset(0);
                  setReport(undefined);
                  setBase(e.target.value);
                }}
              >
                <option value="">比較元を選択</option>
                {bases.map((id) => (
                  <option value={id} key={id}>
                    {id.slice(0, 16)}
                  </option>
                ))}
              </select>
            </label>
          ) : (
            <p>比較には同じ案件で作成した別の調査記録が必要です。</p>
          )}
        </>
      )}
      {scope && (
        <button className="secondary" type="button" onClick={() => select(view)}>
          {scope.module} ／ {scope.layer}　絞り込み解除 ×
        </button>
      )}
      {(view !== 'changes' || base) && (
        <>
          <div className="iv-nav">
            <input
              type="search"
              maxLength={128}
              aria-label={views[view] + 'を検索'}
              placeholder={review ? '用例名・指摘・ID を検索' : '名称・条件・パスを検索'}
              value={search}
              onChange={(e) => {
                setOffset(0);
                setSearch(e.target.value);
              }}
            />
            <button
              className="secondary"
              type="button"
              onClick={() => {
                setOffset(0);
                setReload((x) => x + 1);
              }}
            >
              再取得
            </button>
          </div>
          {error ? (
            <p role="alert">{error}</p>
          ) : !report ? (
            <p role="status">関連する原文を調べています…</p>
          ) : (
            <>
              {!review && (
                <div className="iv-metrics">
                  {[
                    ['モジュール', report.modules],
                    ['対象資料', report.files],
                    ['処理の候補', report.facts],
                    ['ファイル間の参照', report.dependencies],
                  ].map(([k, v]) => (
                    <div key={k}>
                      <small>{k}</small>
                      <strong>{v.toLocaleString('ja-JP')}</strong>
                    </div>
                  ))}
                </div>
              )}
              {report.partial && (
                <p className="iv-warning">
                  解析上限・除外・未対応構文または同名の定義があります。候補のない箇所も原文をご確認ください。曖昧な参照は{' '}
                  {report.ambiguous} 件です。
                </p>
              )}
              {view === 'changes' && (
                <>
                  <p>
                    要確認 {report.affected} 件　
                    {Object.entries(report.changes)
                      .map(([k, n]) => labels[k] + ' ' + n)
                      .join(' ／ ')}
                  </p>
                  <p>比較元と現在の参照をたどった候補です。動的呼出しや外部設定は個別に確認してください。</p>
                  {onApply && report.baseReady ? (
                    <>
                      <p>
                        {report.partial
                          ? '解析範囲に制約があるため、変更の影響を受ける資料を優先します。旧版の記述は使用しません。'
                          : '変更の影響を受ける資料を先に調べます。対象資料と引用が変わらず、照合済みの章だけを草案に取り込みます。概要・用例は再調査し、承認は引き継ぎません。'}
                      </p>
                      <button type="button" onClick={() => onApply(base, report.baseRevision)}>
                        この比較を調査計画に反映
                      </button>
                    </>
                  ) : (
                    <p>計画に反映するには、調査開始前に草案のある比較元を選択してください。</p>
                  )}
                </>
              )}
              <div className="iv-nav">
                <strong>
                  {report.matched ? offset + 1 : 0}–{offset + report.items.length} / {report.matched} 件
                </strong>
                <button
                  type="button"
                  className="secondary"
                  disabled={!offset}
                  onClick={() => setOffset(offset - 20)}
                >
                  前の結果
                </button>
                <button
                  type="button"
                  className="secondary"
                  disabled={report.nextOffset === null}
                  onClick={() => setOffset(report.nextOffset ?? 0)}
                >
                  次の結果
                </button>
              </div>
              {!report.matched && (
                <p>
                  {review
                    ? '該当する機械点検の指摘はありません。内容の妥当性は人が確認してください。'
                    : '該当する候補はありません。'}
                </p>
              )}
              <div className="iv-list">
                {report.items.map((r, i) => (
                  <article key={i}>
                    {view === 'modules' ? (
                      <div className="iv-nav">
                        <span className="iv-tag">{r.layer}</span>
                        <strong>{r.module}</strong>
                        <span>
                          {r.files} ファイル · 処理 {r.facts} 件 · 参照 {r.relations} 件
                        </span>
                        <button
                          type="button"
                          className="secondary"
                          disabled={!r.facts}
                          onClick={() => select('logic', { module: r.module, layer: r.layer })}
                        >
                          処理を確認
                        </button>
                      </div>
                    ) : view === 'logic' ? (
                      proof(r, i)
                    ) : view === 'dependencies' ? (
                      <>
                        <span className="iv-tag">{labels[r.kind] ?? r.kind}</span> {r.path} → {r.target}
                      </>
                    ) : view === 'changes' ? (
                      <>
                        <span className="iv-tag">{labels[r.kind]}</span> {r.path}
                        {r.via && <p>影響元　{r.via}</p>}
                      </>
                    ) : (
                      <>
                        <span className="iv-tag">
                          {r.priority === 'review' ? '要確認' : '確認推奨'} · {r.label}
                        </span>{' '}
                        <strong>
                          {r.useCaseId} {r.title}
                        </strong>
                        <p>{r.action}</p>
                        <button type="button" className="secondary" onClick={() => onFocus?.(r.statementId)}>
                          対象の記述を開く
                        </button>
                        {r.candidates.length ? (
                          <details>
                            <summary>関連する原文候補 {r.candidates.length} 件</summary>
                            {r.candidates.map(proof)}
                          </details>
                        ) : (
                          <p>原文候補を特定できません。資料の追加または担当者への確認が必要です。</p>
                        )}
                      </>
                    )}
                  </article>
                ))}
              </div>
            </>
          )}
        </>
      )}
    </details>
  );
}
