import { useEffect, useState, type FormEvent } from 'react';
import { blankVcs, readVcs, VcsSource, type VcsOrigin } from './VcsSource';

export type ArchiveSnapshot = {
  snapshotId: string;
  files: {
    sourceId: string;
    sourceSetId: string;
    relativePath: string;
    bytes: number;
    lines: number;
    contentHash: string;
    archiveOrigin?: { encoding: string; originalSha256: string };
  }[];
  vcsOrigins?: VcsOrigin[];
  excluded?: {
    sourceSetId: string;
    relativePath: string;
    reason: 'unsupported' | 'non_utf8_or_unreadable' | 'too_large' | 'binary';
  }[];
};

type Props = { busy: boolean; onImported: (snapshot: ArchiveSnapshot) => void; baseSnapshotId?: string };

export function ArchiveImport({ busy, onImported, baseSnapshotId }: Props) {
  const [archive, setArchive] = useState<File | null>(null);
  const [sourceGroup, setSourceGroup] = useState('archive-01');
  const [vcs, setVcs] = useState(blankVcs);
  const [cp932, setCp932] = useState(false);
  const [mergeBaseId, setMergeBaseId] = useState<string>();
  const merge = Boolean(baseSnapshotId && mergeBaseId === baseSnapshotId);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState('');
  const [receipt, setReceipt] = useState('');
  const disabled = busy || pending;

  useEffect(() => { setMergeBaseId(undefined); }, [baseSnapshotId]);

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (disabled || !archive) return;
    const form = event.currentTarget;
    const group = sourceGroup.trim();
    setError('');
    setReceipt('');
    if (!/^[a-zA-Z0-9_-]{1,64}$/.test(group)) {
      setError('ソース群 ID は英数字、_、- の 1～64 文字です。');
      return;
    }
    if (archive.size > 16 * 1024 * 1024 || archive.size === 0) {
      setError('ZIP ファイルの上限は 16 MiB です。');
      return;
    }
    setPending(true);
    try {
      const query = new URLSearchParams({ cp932: String(cp932) });
      const origin = readVcs(vcs, group);
      if (origin) { query.set('vcsSystem', origin.system); query.set('vcsRevision', origin.revision); }
      if (merge && baseSnapshotId) query.set('baseSnapshotId', baseSnapshotId);
      const response = await fetch(`/api/v1/projects/workspace/archive/${encodeURIComponent(group)}?${query}`, {
        method: 'POST',
        headers: { 'X-Genzu-Local': '1', 'Content-Type': 'application/zip' },
        body: archive,
      });
      const data = await response.json().catch(() => null);
      if (!response.ok || !data?.snapshotId) {
        throw new Error(data?.message ?? `ZIP の取込に失敗しました（HTTP ${response.status}）。`);
      }
      const snapshot: ArchiveSnapshot = data;
      onImported(snapshot);
      setReceipt(`ZIP を固定版として保存しました。索引 ${snapshot.files.length} 件、除外 ${snapshot.excluded?.length ?? 0} 件。`);
      const fileInput = form.querySelector<HTMLInputElement>('input[type="file"]');
      if (fileInput) fileInput.value = '';
      setArchive(null);
      setVcs(blankVcs);
      setMergeBaseId(undefined);
    } catch (err) {
      setError(err instanceof Error ? err.message : 'ZIP の取込に失敗しました。');
    } finally {
      setPending(false);
    }
  }

  return <details>
    <summary>ZIP から固定版を作る</summary>
    <p>通常の ZIP を解凍せずに取り込みます。新しい固定版を作ります。保存済み資料に追加する場合は取込記録のある固定版を選び、別のソース群 ID を指定してください。取込待ちリストとは合流しません。暗号化 ZIP・分割 ZIP・ZIP64 は対象外です。</p>
    <form onSubmit={submit} className="filter">
      <label>ZIP のソース群 ID<input value={sourceGroup} disabled={disabled} onChange={e => setSourceGroup(e.target.value)} required maxLength={64}/></label>
      <details><summary>取得済み ZIP の版を手入力する（任意）</summary><VcsSource value={vcs} change={setVcs} disabled={disabled}/></details>
      <label className="upload">ZIP ファイル<input type="file" accept=".zip,application/zip" disabled={disabled} required onChange={e => setArchive(e.currentTarget.files?.[0] ?? null)}/></label>
      <label>Windows-31J（CP932）を許可 <input type="checkbox" checked={cp932} disabled={disabled} onChange={e => setCp932(e.target.checked)}/></label>
      {baseSnapshotId && <label>選択中の固定版に資料群を加える（新しい固定版） <input type="checkbox" checked={merge} disabled={disabled} onChange={e => setMergeBaseId(e.target.checked ? baseSnapshotId : undefined)}/></label>}
      <button disabled={!archive || disabled}>{pending ? '確認中…' : 'ZIP を取り込む'}</button>
    </form>
    {archive && <p className="muted">{archive.name} · {archive.size.toLocaleString('ja-JP')} バイト</p>}
    {error && <p className="status error" role="alert">{error}</p>}
    {receipt && <p className="muted" role="status">{receipt}</p>}
  </details>;
}
