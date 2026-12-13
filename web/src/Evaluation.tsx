import { useEffect, useState } from 'react';
import { ReadingResults, emptyReading, type Scenario } from './BlindReading';
type Rubric = { name: string; checks: unknown[] };
type Check = {
  id: string;
  label: string;
  passed: boolean;
  fields?: string[];
  evaluatedFields?: Record<string, string>;
  useCaseId?: string;
  observed?: boolean;
  missingBusiness?: string[][];
  missingTechnical?: string[][];
  missingFields?: string[];
  missingTerms?: string[][];
  forbidden?: string[];
  missingProofs: { path: string; contains: string }[];
  proofs: { matchLine: number; sourceId: string; path: string; startLine: number; endLine: number }[];
};
type Decision = { accepted: boolean; reason: string };
type RecordRow = {
  suiteId?: string;
  scenarios?: Scenario[];
  scenariosPassed?: number;
  scenariosTotal?: number;
  unlocated?: number;
  onePrompt?: boolean;
  priorAbort?: boolean;
  additionalInputs?: string[];
  latestDraft?: {revision: number; passed: number; total: number};
  evaluationId: string;
  recordId: string;
  gradedRecordId?: string;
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
  accepted: '指定した基準に適合',
  aborted: '中断・未統合',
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
    [client, setClient] = useState('GitHub Copilot'),
    [model, setModel] = useState('');
  const [rubric, setRubric] = useState<Rubric>(),
    [trace, setTrace] = useState(''),
    [live, setLive] = useState(false);
  const [suiteId, setSuiteId] = useState<string>(),
    [blind, setBlind] = useState(false),
    [reading, setReading] = useState(emptyReading),
    [execution, setExecution] = useState({
      clientVersion: '', launch: 'Web リンク', promptCount: 1, resumeCount: 0, elapsedSeconds: 0, note: '',
    });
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
          setSuiteId(data.blindSuite);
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
    setReading(emptyReading);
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
      const payload = review ? {
        recordId: report?.recordId, revision,
        review: { evaluationId: report?.evaluationId, reviewer, traceVerified: verified, decisions },
        reading: report?.suiteId ? reading : undefined,
      } : {
        revision,
        client: live ? client : 'fixture',
        model: live ? model : 'scripted',
        mode: live ? 'live' : 'fixture',
        traceSha256: live ? trace : undefined,
        ...(blind ? { suiteId, execution: live ? execution : undefined } : { useCaseId, rubric }),
      };
      const body = JSON.stringify(payload);
      if (new TextEncoder().encode(body).length > 256 * 1024)
        throw Error('送信する内容が 256 KiB を超えました。入力を短くして再送してください。');
      const response = await fetch(url, {
        method: 'POST', headers: { 'X-Genzu-Local': '1', 'Content-Type': 'application/json' }, body,
      });
      if (!response.ok) {
        const message = (await response.json().catch(() => null))?.message;
        throw Error(message ?? (response.status === 409 ? '草案の版が変わりました。対象を確認してください。' :
          '評価対象と入力を確認してください。各理由は UTF-8 で 512 バイトまでです。'));
      }
      const r = await response.json();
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
      {suiteId && (
        <div className="iv-nav">
          <button className="secondary" disabled={busy} type="button" aria-pressed={blind}
            onClick={()=>{reset();setBlind(!blind);}}>
            {blind ? '用例単位の照合に戻る' : 'Shirube 全5業務を一括評価'}
          </button>
          {blind && <span className="iv-tag">コード限定 109 件・未生成も全 11 分岐の分母に含めます</span>}
        </div>
      )}
      <fieldset disabled={busy} className="iv-form">
        {!blind && <label>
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
        </label>}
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
        {blind && live && <>
          {(['clientVersion','launch','note'] as const).map(k=><label key={k}>
            {{clientVersion:'クライアントの版',launch:'起動経路',note:'障害・補足（なければ「なし」）'}[k]}
            <input value={execution[k]} onChange={e=>{reset();setExecution({...execution,[k]:e.target.value});}}/>
          </label>)}
          {(['promptCount','resumeCount','elapsedSeconds'] as const).map(k=><label key={k}>
            {{promptCount:'依頼の送信回数',resumeCount:'中断後の再開回数',elapsedSeconds:'生成時間（秒）'}[k]}
            <input type="number" min={k==='resumeCount'?0:1} value={execution[k]}
              onChange={e=>{reset();setExecution({...execution,[k]:Number(e.target.value)});}}/>
          </label>)}
        </>}
        {!blind && <label>
          評価基準（JSON）
          <span className="iv-upload">
            評価基準ファイルを選択
            <input type="file" accept=".json" onChange={(e) => void fileInput(e.target.files?.[0], false)} />
          </span>
        </label>}
        {!blind && example && (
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
      {!blind && rubric && (
        <p>
          使用する基準　{rubric.name}（{rubric.checks.length} 項目）
        </p>
      )}
      <button
        type="button"
        disabled={busy || (blind ? !suiteId : !rubric || !useCaseId) || (live && (!model.trim() || !trace ||
          (blind && (!execution.clientVersion.trim() || !execution.note.trim() || !execution.launch.trim() ||
          execution.promptCount<1 || execution.elapsedSeconds<1))))}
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
          {report.initialRevision != null && <p>
            初回統合 版{report.initialRevision} の結果です。
            {report.latestDraft && <>修正後（版{report.latestDraft.revision}）は {report.latestDraft.passed} / {report.latestDraft.total} 項目一致。初回の判定には含めません。</>}
            {Boolean(report.additionalInputs?.length) && <>追加調査・再開・変更の記録があり、初回のみの成功とは扱いません。</>}
          </p>}
          {report.scenarios && <>
            <div className="iv-metrics">
              <div><strong>{report.scenariosPassed} / {report.scenariosTotal}</strong>全分岐が一致した業務</div>
              <div><strong>{report.unlocated} 件</strong>引用から用例を特定できない分岐</div>
              <div><strong>{report.mode==='fixture'?'対象外':report.onePrompt?'1 回':report.priorAbort?'中断記録あり':'追加依頼・再開あり'}</strong>依頼の送信</div>
            </div>
            <ul>{report.scenarios.map(s=><li key={s.id}>{s.label}　{s.passed} / {s.total} 分岐一致
              {s.located===0?'（対応する引用なし）':s.complete?'（機械照合のみ）':'（要確認）'}</li>)}</ul>
            <p>一致は固定した 5 業務のみの目安です。未生成・未確認・表記違いは自動で区別できません。原文と照合してください。</p>
          </>}
          <p>
            用語・根拠の一致だけでは、意味や条件の正しさを判定できません。引用先の原文と初回の記述を比較してください。
          </p>
          <div className="iv-list">
            {report.checks.map((c) => (
              <article key={c.id}>
                <strong>
                  {c.passed ? '一致' : '要確認'}　{c.label}
                </strong>
                {report.scenarios && <p>{c.useCaseId ? '照合候補　'+c.useCaseId+(c.observed?'':'（未確認）') : '引用から用例を特定できません'}</p>}
                {c.missingBusiness?.map((g,i)=><p key={i}>業務冊の不足候補　{g.join(' または ')}</p>)}
                {c.missingTechnical?.map((g,i)=><p key={i}>技術冊の不足候補　{g.join(' または ')}</p>)}
                {!!c.missingFields?.length && <p>空欄　{c.missingFields.join('、')}</p>}
                {c.missingTerms?.map((t, i) => (
                  <p key={i}>不足　{t.join(' または ')}</p>
                ))}
                {!!c.forbidden?.length && <p>矛盾候補　{c.forbidden.join('、')}</p>}
                {c.missingProofs.map((p, i) => (
                  <p key={i}>
                    根拠不足　{p.path} · {p.contains}
                  </p>
                ))}
                {c.evaluatedFields && c.useCaseId && <details>
                  <summary>照合した初回の用例を開く</summary>
                  {Object.entries(c.evaluatedFields).map(([k,v])=><p key={k}>{k}　{v}</p>)}
                </details>}
                {c.fields?.map((k) => (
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
              {report.scenarios && <ReadingResults scenarios={report.scenarios} value={reading} onChange={setReading}/>}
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
                {h.suiteId ? '双冊・全5業務' : h.useCaseId} · {h.client} / {h.model}
              </strong>
              <span>
                {h.rubric.name} · {h.rubricSha256.slice(0, 10)} · {h.passed}/{h.total} ·{' '}
                {status[h.semanticAcceptance]}
                {h.latestDraft && <> · 修正後 {h.latestDraft.passed}/{h.latestDraft.total}</>}
              </span>
              {h.semanticAcceptance==='pending_review'&&h.revision===revision&&!history.some(r=>r.gradedRecordId===h.recordId)&&(
                <button type="button" className="secondary" disabled={busy} onClick={()=>{reset();setReport(h);}}>
                  評価を開く
                </button>
              )}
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
