// A tab can lose a response after the server has already created the case or Run.
// Keep the original key and the minimal form inputs, never source text or documents.
export type StartIntent={
  snapshotId:string;
  caseId?:string;
  title:string;
  target:string;
  groups:string[];
  documents:string[];
  revision?:string;
  key:string;
};
const storageKey=(snapshotId:string,caseId?:string)=>`genzu.start.v1:${snapshotId}:${caseId??'new'}`;
const id=(x:unknown)=>typeof x==='string'&&/^[a-f0-9]{64}$/.test(x);
export function readIntent(snapshotId:string,caseId?:string):StartIntent|null{
  try{
    const raw=sessionStorage.getItem(storageKey(snapshotId,caseId));
    if(!raw)return null;
    const item=JSON.parse(raw);
    if(item?.snapshotId!==snapshotId||item.caseId!==caseId||
       typeof item.title!=='string'||typeof item.target!=='string'||
       typeof item.key!=='string'||!/^[0-9a-f-]{36}$/.test(item.key)||
       !Array.isArray(item.groups)||!item.groups.every((g:unknown)=>typeof g==='string'&&/^[a-zA-Z0-9_-]{1,64}$/.test(g))||
       !Array.isArray(item.documents)||!item.documents.every(id)||
       (item.revision!==undefined&&!id(item.revision)))return null;
    return item;
  }catch{return null;}
}
export function saveIntent(intent:StartIntent){
  try{
    sessionStorage.setItem(storageKey(intent.snapshotId,intent.caseId),JSON.stringify(intent));
  }catch{
    throw Error('このタブに再開情報を保存できません。ブラウザーのセッション保存を有効にしてから開始してください。作成依頼はまだ送信していません。');
  }
}
export function clearIntent(intent:StartIntent){
  if(readIntent(intent.snapshotId,intent.caseId)?.key===intent.key){
    sessionStorage.removeItem(storageKey(intent.snapshotId,intent.caseId));
  }
}
