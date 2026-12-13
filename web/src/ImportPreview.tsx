import {useState} from 'react';
type FileRow={sourceSetId:string;relativePath:string;text:string};
const key=(f:FileRow)=>f.sourceSetId+'/'+f.relativePath;
const size=(bytes:number)=>bytes<1024?bytes+' B':bytes<1048576?(bytes/1024).toFixed(1)+' KiB':(bytes/1048576).toFixed(1)+' MiB';
export default function ImportPreview({files,busy,locked,remove}:{files:FileRow[];busy:boolean;locked:string[];remove:(row:FileRow)=>void}){
  const [query,setQuery]=useState('');
  const [limit,setLimit]=useState(10);
  const filtered=files.filter(f=>key(f).toLowerCase().includes(query.trim().toLowerCase()));
  const bytes=new TextEncoder();
  return <section className="import-preview" aria-label="保存前の確認">
    <strong>保存するファイル　{files.length.toLocaleString('ja-JP')} 件</strong>
    <span>合計 {size(files.reduce((n,f)=>n+bytes.encode(f.text).length,0))}</span>
    {files.length>10&&<input type="search" aria-label="保存候補を検索" placeholder="ファイル名で絞り込み" value={query} onChange={e=>{setQuery(e.target.value);setLimit(10);}}/>}
    {locked.length>0&&<p>版を指定した資料群は一括で管理します。変更する場合は選択をクリアしてください。</p>}
    <ul>{filtered.slice(0,limit).map(f=><li key={key(f)}><span>{f.relativePath}<small>{f.sourceSetId} · {size(bytes.encode(f.text).length)}</small></span>
      {!locked.includes(f.sourceSetId)&&<button type="button" className="secondary" disabled={busy} aria-label={f.relativePath+' を選択から外す'} onClick={()=>remove(f)}>外す</button>}
    </li>)}</ul>
    {!filtered.length&&<p>該当するファイルがありません。</p>}
    {filtered.length>limit&&<button type="button" className="secondary" onClick={()=>setLimit(n=>n+50)}>さらに表示（残り {filtered.length-limit} 件）</button>}
  </section>;
}
