export type VcsSystem = 'git' | 'svn';
export type VcsSelection = { system: '' | VcsSystem; revision: string };
export type VcsOrigin = { sourceSetId: string; system: VcsSystem; revision: string };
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
      <small>入力された版を記録します。Genzu はリポジトリ接続や原本との照合を行いません。</small>
    </>}
  </fieldset>;
}

export function VcsOrigins({ list }: { list?: VcsOrigin[] }) {
  return list?.length ? <div className="vcs-origins"><strong>取得元の版（申告）</strong>
    <ul>{list.map(item=><li key={item.sourceSetId}>{item.sourceSetId} / {name(item.system)} <code>{item.revision}</code></li>)}</ul>
  </div> : null;
}
