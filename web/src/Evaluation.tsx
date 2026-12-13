import { useEffect, useState } from 'react';
type Rubric = { name: string; checks: unknown[] };
type Check = {
  id: string;
  label: string;
  passed: boolean;
  fields: string[];
  missingFields: string[];
  missingTerms: string[][];
  forbidden: string[];
  missingProofs: { path: string; contains: string }[];
  proofs: { matchLine: number; sourceId: string; path: string; startLine: number; endLine: number }[];
};
type Decision = { accepted: boolean; reason: string };
type RecordRow = {
  evaluationId: string;
  recordId: string;
  revision: number;
  initialRevision: number;
  useCaseId: string;
  client: string;
  model: string;
  mode: string;
  rubric: Rubric;
  rubricSha256: string;
  total: number;
  passed: number;
  semanticAcceptance: string;
  checks: Check[];
  evaluatedFields?: Record<string, string>;
};
type Props = {
  runId: string;
  revision: number;
  cases: { id: string; name: string }[];
  onEvidence?: (id: string, start: number, end: number) => void;
};
const status: Record<string, string> = {
  fixture_only: '動作確認専用',
  pending_review: '人による確認待ち',
  accepted: '当該用例の基準に適合',
  rejected: '基準未達',
};
function download(value: unknown, name: string) {
  const url = URL.createObjectURL(new Blob([JSON.stringify(value, null, 2)], { type: 'application/json' }));
  const a = document.createElement('a');
  a.href = url;
  a.download = name + '.json';
  a.click();
  setTimeout(() => URL.revokeObjectURL(url), 1500);
}
export default function Evaluation({ runId, revision, cases, onEvidence }: Props) {
  const [open, setOpen] = useState(false),
    [example, setExample] = useState<Rubric>(),
    [history, setHistory] = useState<RecordRow[]>([]);
  const [useCaseId, setId] = useState(''),
    [client, setClient] = useState('Claude Code'),
    [model, setModel] = useState('');
  const [rubric, setRubric] = useState<Rubric>(),
    [trace, setTrace] = useState(''),
    [live, setLive] = useState(false);
  const [report, setReport] = useState<RecordRow>(),
    [error, setError] = useState(''),
    [busy, setBusy] = useState(false);
  const [reviewer, setReviewer] = useState(''),
    [verified, setVerified] = useState(false),
    [decisions, setDecisions] = useState<Record<string, Decision>>({});
  const url = '/api/v1/projects/workspace/runs/' + runId + '/evaluations';
  useEffect(() => {
    if (!open) return;
    const c = new AbortController();
    fetch(url, { headers: { 'X-Genzu-Local': '1' }, signal: c.signal })
      .then(async (r) => {
        if (!r.ok) throw Error();
        const data = await r.json();
        if (!c.signal.aborted) {
          setExample(data.example);
          setHistory(data.history);
        }
      })
      .catch(() => {
        if (!c.signal.aborted) setError('評価履歴を読み込めません。');
      });
    return () => c.abort();
  }, [open, url]);
  function reset() {
    setError('');
    setReport(undefined);
    setVerified(false);
    setDecisions({});
  }
  async function fileInput(file: File | undefined, isTrace: boolean) {
    reset();
    if (isTrace) setTrace('');
    else setRubric(undefined);
    if (!file) return;
    setBusy(true);
    try {
      if (!file.size || file.size > (isTrace ? 32 * 1024 * 1024 : 240 * 1024))
        throw Error('空のファイルまたは容量の上限を超えています。');
      if (isTrace) {
        const bytes = new Uint8Array(await crypto.subtle.digest('SHA-256', await file.arrayBuffer()));
        setTrace(Array.from(bytes, (b) => b.toString(16).padStart(2, '0')).join(''));
      } else {
        const data = JSON.parse(await file.text());
        if (typeof data.name !== 'string' || !Array.isArray(data.checks)) throw Error();
        setRubric(data);
      }
    } catch {
      setError(
        'ファイル内容と容量を確認してください。評価基準は JSON 形式で 240 KiB、実行記録は 32 MiB までです。',
      );
    } finally {
      setBusy(false);
    }
  }
  async function run(review = false) {
    setBusy(true);
    setError('');
    try {
      const payload = {
        revision,
        useCaseId,
        client: live ? client : 'fixture',
        model: live ? model : 'scripted',
        mode: live ? 'live' : 'fixture',
        traceSha256: live ? trace : undefined,
        rubric,
        review: review
          ? { evaluationId: report?.evaluationId, reviewer, traceVerified: verified, decisions }
          : undefined,
      };
      const response = await fetch(url, {
        method: 'POST',
        headers: { 'X-Genzu-Local': '1', 'Content-Type': 'application/json' },
        body: JSON.stringify(payload),
      });
      const r = await response.json();
      if (!response.ok) throw Error(r.message ?? '評価対象を確認してください。');
      setReport(r);
      setHistory((prev) => [r, ...prev.filter((i) => i.recordId !== r.recordId)]);
    } catch (e) {
      setError(e instanceof Error ? e.message : '評価できません。');
    } finally {
      setBusy(false);
    }
  }
  return (
    <details className="iv-panel" onToggle={(e) => setOpen(e.currentTarget.open)}>
      <summary>AI 生成結果の受入評価</summary>
      <p>
        人が修正する前の初回統合草案を、別途用意した正解基準と照合します。評価結果は設計書の承認には使用されません。
      </p>
      <fieldset disabled={busy} className="iv-form">
        <label>
          評価対象
          <select
            aria-label="評価対象"
            value={useCaseId}
            onChange={(e) => {
              reset();
              setId(e.target.value);
            }}
          >
            <option value="">用例を選択</option>
            {cases.map((c) => (
              <option key={c.id} value={c.id}>
                {c.id}　{c.name}
              </option>
            ))}
          </select>
        </label>
        <label>
          試験区分
          <select
            aria-label="試験区分"
            value={live ? 'live' : 'fixture'}
            onChange={(e) => {
              reset();
              setLive(e.target.value === 'live');
              setTrace('');
            }}
          >
            <option value="fixture">動作確認（合格判定なし）</option>
            <option value="live">実際の AI 実行を評価</option>
          </select>
        </label>
        {live && (
          <>
            <label>
              クライアント
              <select
                value={client}
                onChange={(e) => {
                  reset();
                  setClient(e.target.value);
                }}
              >
                {['Claude Code', 'Codex', 'GitHub Copilot', 'その他'].map((k) => (
                  <option key={k}>{k}</option>
                ))}
              </select>
            </label>
            <label>
              実行したモデル・版
              <input
                value={model}
                onChange={(e) => {
                  reset();
                  setModel(e.target.value);
                }}
              />
            </label>
            <label>
              実行記録（端末内でハッシュ化）
              <span className="iv-upload">
                {trace ? '選択済み · ' + trace.slice(0, 12) : '記録ファイルを選択'}
                <input type="file" onChange={(e) => void fileInput(e.target.files?.[0], true)} />
              </span>
            </label>
            <p>記録の本文は送信しません。実行者・モデル・対象版は評価者が元の記録と照合してください。</p>
          </>
        )}
        <label>
          評価基準（JSON）
          <span className="iv-upload">
            評価基準ファイルを選択
            <input type="file" accept=".json" onChange={(e) => void fileInput(e.target.files?.[0], false)} />
          </span>
        </label>
        {example && (
          <div className="iv-nav">
            <button
              type="button"
              className="secondary"
              onClick={() => download(example, 'evaluation-example')}
            >
              基準例を保存
            </button>
            <button
              type="button"
              className="secondary"
              onClick={() => {
                reset();
                setRubric(example);
              }}
            >
              Shirube 公開判定の基準を使う
            </button>
          </div>
        )}
      </fieldset>
      {rubric && (
        <p>
          使用する基準　{rubric.name}（{rubric.checks.length} 項目）
        </p>
      )}
      <button
        type="button"
        disabled={busy || !rubric || !useCaseId || (live && (!model.trim() || !trace))}
        onClick={() => void run()}
      >
        初回草案を評価
      </button>
      {error && <p role="alert">{error}</p>}
      {report && (
        <>
          <h4>
            機械照合 {report.passed} / {report.total} 項目一致　{status[report.semanticAcceptance]}
          </h4>
          <p>
            用語・根拠の一致だけでは、意味や条件の正しさを判定できません。引用先の原文と初回の記述を比較してください。
          </p>
          <div className="iv-list">
            {report.checks.map((c) => (
              <article key={c.id}>
                <strong>
                  {c.passed ? '一致' : '要確認'}　{c.label}
                </strong>
                {c.missingFields.length > 0 && <p>空欄　{c.missingFields.join('、')}</p>}
                {c.missingTerms.map((t, i) => (
                  <p key={i}>不足　{t.join(' または ')}</p>
                ))}
                {c.forbidden.length > 0 && <p>矛盾候補　{c.forbidden.join('、')}</p>}
                {c.missingProofs.map((p, i) => (
                  <p key={i}>
                    根拠不足　{p.path} · {p.contains}
                  </p>
                ))}
                {c.fields.map((k) => (
                  <p key={k}>{report.evaluatedFields?.[k]}</p>
                ))}
                <div className="iv-nav">
                  {c.proofs.map((p, i) => (
                    <button
                      key={i}
                      type="button"
                      className="secondary"
                      disabled={!onEvidence}
                      onClick={() => onEvidence?.(p.sourceId, p.matchLine, p.matchLine)}
                    >
                      {p.path.split('/').pop()} · {p.matchLine} 行
                    </button>
                  ))}
                </div>
                {report.semanticAcceptance === 'pending_review' && (
                  <div className="iv-form">
                    <label>
                      意味の判定
                      <select
                        value={decisions[c.id] ? String(decisions[c.id].accepted) : ''}
                        onChange={(e) =>
                          setDecisions({
                            ...decisions,
                            [c.id]: {
                              accepted: e.target.value === 'true',
                              reason: decisions[c.id]?.reason ?? '',
                            },
                          })
                        }
                      >
                        <option value="" disabled>
                          選択
                        </option>
                        <option value="true">適合</option>
                        <option value="false">不適合</option>
                      </select>
                    </label>
                    <label>
                      根拠と判定理由
                      <input
                        disabled={!decisions[c.id]}
                        value={decisions[c.id]?.reason ?? ''}
                        onChange={(e) =>
                          setDecisions({
                            ...decisions,
                            [c.id]: { ...decisions[c.id], reason: e.target.value },
                          })
                        }
                      />
                    </label>
                  </div>
                )}
              </article>
            ))}
          </div>
          {report.semanticAcceptance === 'pending_review' && (
            <>
              <label>
                評価者
                <input value={reviewer} onChange={(e) => setReviewer(e.target.value)} />
              </label>
              <label>
                <input type="checkbox" checked={verified} onChange={(e) => setVerified(e.target.checked)} />
                元の実行記録でモデル・対象版・生成内容を確認した
              </label>
              <button
                type="button"
                disabled={
                  busy ||
                  !verified ||
                  !reviewer.trim() ||
                  report.checks.some((c) => !decisions[c.id]?.reason.trim())
                }
                onClick={() => void run(true)}
              >
                人の評価を記録
              </button>
            </>
          )}
        </>
      )}
      {history.length > 0 && (
        <details>
          <summary>この調査の評価履歴（{history.length} 件）</summary>
          {history.map((h) => (
            <div key={h.recordId} className="iv-nav">
              <strong>
                {h.useCaseId} · {h.client} / {h.model}
              </strong>
              <span>
                {h.rubric.name} · {h.rubricSha256.slice(0, 10)} · {h.passed}/{h.total} ·{' '}
                {status[h.semanticAcceptance]}
              </span>
              <button
                className="secondary"
                type="button"
                onClick={() => download(h, 'evaluation-' + h.recordId.slice(0, 12))}
              >
                結果を保存
              </button>
            </div>
          ))}
        </details>
      )}
    </details>
  );
}
