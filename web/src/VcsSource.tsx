export type VcsSystem = 'git' | 'svn';
export type VcsSelection = { system: '' | VcsSystem; revision: string };
export type VcsOrigin = { sourceSetId: string; system: VcsSystem; revision: string; resolvedFrom?: { url: string; branch?: string } };
export const blankVcs: VcsSelection = { system: '', revision: '' };
const name = (system: VcsSystem) => system === 'git' ? 'Git' : 'SVN';

export function readVcs(value: VcsSelection, sourceSetId: string): VcsOrigin | undefined {
  if (!value.system) return undefined;
  const revision = value.revision.trim();
  if (value.system === 'git' && !/^(?:[a-f0-9]{40}|[a-f0-9]{64})$/i.test(revision))
    throw Error('Git の完全なコミット ID（40 桁または 64 桁）を指定してください。');
  if (value.system === 'svn' && !/^[0-9]{1,19}$/.test(revision))
    throw Error('SVN の数値リビジョンを指定してください。');
  return { sourceSetId, system: value.system, revision };
}

export function VcsSource({ value, change, disabled }: {
  value: VcsSelection; change: (v: VcsSelection) => void; disabled: boolean;
}) {
  return <fieldset className="vcs-source" disabled={disabled}>
    <legend>取得元</legend>
    <label>バージョン管理<select aria-label="バージョン管理" value={value.system} onChange={e=>change({system:e.target.value as VcsSelection['system'],revision:''})}>
      <option value="">指定なし（フォルダー・ZIP）</option><option value="git">Git</option><option value="svn">SVN</option>
    </select></label>
    {value.system && <>
      <p>{value.system === 'git'
        ? <>対象コミットのファイルを用意します。作業ツリーを使う場合は未コミットの変更を含めず、<code>git rev-parse HEAD</code> で版を確認してください。</>
        : <>対象リビジョンを指定して <code>svn export</code> し、出力されたファイルを選んでください。</>}</p>
      <label>{value.system === 'git' ? 'Git コミット ID' : 'SVN リビジョン'}
        <input value={value.revision} onChange={e=>change({...value,revision:e.target.value})}
          required maxLength={value.system==='git'?64:19} spellCheck={false} autoComplete="off"
          inputMode={value.system==='svn'?'numeric':'text'}/></label>
      <small>入力された版を申告として記録します。手入力ではリポジトリと照合しません。</small>
    </>}
  </fieldset>;
}

export function VcsOrigins({ list }: { list?: VcsOrigin[] }) {
  return list?.length ? <div className="vcs-origins"><strong>ソースの取得元</strong>
    <ul>{list.map(item=><li key={item.sourceSetId+":"+item.revision}>
      {item.sourceSetId} / {name(item.system)} {item.resolvedFrom ? '（URL から取得）' : '（版の申告）'}
      {item.resolvedFrom?.branch && <span> · {item.resolvedFrom.branch}</span>}
      {item.resolvedFrom && <div className="muted">{item.resolvedFrom.url}</div>}
      <details><summary>バージョン詳細</summary>
        <code>{item.revision}</code>
      </details>
    </li>)}</ul>
  </div> : null;
}
