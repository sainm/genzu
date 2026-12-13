import { useState, type FormEvent } from 'react';
import { readVcs, type VcsSystem, type VcsOrigin } from './VcsSource';

type Props<T> = {
  busy: boolean;
  beforeImport:()=>boolean;
  run: (request: { system: VcsSystem; url: string; sourceSetId: string; revision?: string; cp932: boolean }) => Promise<T>;
  onImported: (snapshot: T) => void;
};
export function RepositoryImport<T>({busy, beforeImport, run, onImported}: Props<T>) {
  const [system, setSystem] = useState<VcsSystem>('git');
  const [url, setUrl] = useState('');
  const [revision, setRevision] = useState('');
  const [advanced, setAdvanced] = useState(false);
  const [cp932, setCp932] = useState(false);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState('');
  const disabled = pending || busy;
  const isGit = system === 'git';
  const setType = (type: VcsSystem) => { setSystem(type); setRevision(''); setError(''); };
  async function submit(e: FormEvent<HTMLFormElement>) {
    e.preventDefault();
    if (disabled || !url.trim() || !beforeImport()) return;
    setError('');
    setPending(true);
    try {
      const sourceSetId = 'repo-01';
      const selected: VcsOrigin | undefined = advanced && revision.trim()
        ? readVcs({system, revision}, sourceSetId) : undefined;
      onImported(await run({system, url:url.trim(), sourceSetId, cp932, ...(selected && {revision:selected.revision})}));
    } catch(e) { setError(e instanceof Error ? e.message : 'リポジトリを取り込めませんでした。'); }
    finally { setPending(false); }
  }

  return <div className="repo-import">
    <form aria-label="リポジトリ URL から取り込む" onSubmit={submit}>
      <fieldset disabled={disabled}>
        <legend>リポジトリ URL から取り込む</legend>
        <div className="repo-types">
          <label><input type="radio" name="repo-type" value="git" checked={isGit} onChange={()=>setType('git')}/> Git</label>
          <label><input type="radio" name="repo-type" value="svn" checked={!isGit} onChange={()=>setType('svn')}/> SVN</label>
        </div>
        <p>{isGit?'Git の「Code」などから HTTPS のクローン用 URL をコピーします。ファイル一覧ページの URL は使用できません。':'取得するフォルダーの HTTPS URL を指定します。'}認証情報は入力しないでください。</p>
        <label>リポジトリ URL
          <input type="url" inputMode="url" autoComplete="off" spellCheck={false} value={url}
            onChange={e=>setUrl(e.target.value)} required maxLength={2048}
            placeholder={isGit?'https://git.example.jp/team/project.git':'https://svn.example.jp/repos/project/trunk'}/>
        </label>
        <p>{isGit ? '既定ブランチの最新コミットを取得します。' : '入力したディレクトリーの最新リビジョンを取得します。'}取得した版は自動で固定されます。</p>
        <details open={advanced} onToggle={e=>setAdvanced(e.currentTarget.open)}>
          <summary>指定バージョン・文字コード（任意）</summary>
          <label>{isGit ? 'Git コミット ID（指定する場合）' : 'SVN リビジョン（指定する場合）'}
            <input value={revision} onChange={e=>setRevision(e.target.value)} autoComplete="off"
              spellCheck={false} maxLength={isGit?64:19} inputMode={isGit?'text':'numeric'}/>
          </label>
          <label className="inline-check"><input type="checkbox" checked={cp932} onChange={e=>setCp932(e.target.checked)}/> Windows-31J（CP932）を許可</label>
        </details>
        <div className="actions">
          <button disabled={disabled || !url.trim()}>{pending ? '取得・固定中…' : 'URL から取り込む'}</button>
          <small>認証が必要な場合は取得済みのフォルダー／ZIPをご利用ください。</small>
        </div>
      </fieldset>
    </form>
    {error && <p className="status error" role="alert">{error}</p>}
    {pending && <p className="muted" role="status">リポジトリから読み取り専用で取得しています。別の操作は完了後に行ってください。</p>}
  </div>;
}
