// Deliberately separate from the persisted studio state and from the AI prompt.
const referenceInput = (() => {
  const limit = 6;
  const maxMiB = 5;
  const kinds = {md:'既存設計書', xlsx:'既存設計書', sql:'DDL・SQL', txt:'参考メモ'};
  let docs = [];

  function panel() {
    const count = docs.length;
    return '<section class="panel card" style="margin-top:14px;display:flex;align-items:center;justify-content:space-between;flex-wrap:wrap;gap:10px">' +
      '<div style="flex:1 1 250px;min-width:0"><h3 style="margin:0">既存設計書・参考資料　<span class="tag">' +
      (count ? count+' 件' : '任意') + '</span></h3><p class="hint" style="margin:4px 0 0;overflow-wrap:anywhere">' +
      (count ? esc(docs[0].name) + (count > 1 ? '　ほか '+(count-1)+' 件' : '') + ' ｜ 参照のみ' :
        '手元の設計書や DDL を、生成結果と見比べるために追加できます。') + '</p></div>' +
      act(count ? '資料を確認・追加' : '資料を追加','support-manage','secondary') + '</section>';
  }

  function manage(errors = [], added = 0) {
    dialogView = 'support';
    const listing = docs.map((doc, i) =>
      '<li style="align-items:center;flex-wrap:wrap;padding:7px 0"><div style="flex:1 1 190px;min-width:0;overflow-wrap:anywhere">' +
      '<b>'+esc(doc.name)+'</b><div class="hint">'+doc.kind+' ・ '+doc.info+'</div></div><div class="row-actions">' +
      act('プレビュー','support-view-'+i+'-0','secondary') + act('外す','support-remove-'+i,'ghost') + '</div></li>'
    ).join('');
    openModal('既存設計書・参考資料','任意の入力',
      '<p>既存の記載と生成した設計書を、人が見比べるための資料です。書式に使う場合は、生成計画の「設計書の書式」で指定します。</p>' +
      '<div class="modal-note">このタブ内でのみ読み込み、再読み込みで消去します。AI やサーバーには送信せず、仕様の根拠にも自動採用しません。出力ファイルには含めません。</div>' +
      '<div id="support-files"><div class="row-actions" style="margin:14px 0 4px;justify-content:space-between"><h3 style="margin:0">参考資料　'+docs.length+' / '+limit+' 件</h3>' +
      (docs.length < limit ? '<input id="support-picker" type="file" aria-label="参考資料" multiple accept=".xlsx,.md,.txt,.sql" hidden>' +
        '<button type="button" class="primary" data-act="support-choose" data-initial>ファイルを選ぶ</button>' : '<span class="hint">追加するには資料を外してください</span>') + '</div>' +
      '<p class="hint">Excel（.xlsx）または UTF-8 の .md・.txt・.sql ／ 1 件 '+maxMiB+' MB まで</p>' +
      '<div id="support-status" class="hint" role="status">'+(added ? added+' 件追加しました。' : '')+'</div>' +
      (errors.length ? '<div role="alert" class="error" style="overflow-wrap:anywhere">'+errors.map(esc).join('<br>')+'</div>' : '') +
      (listing ? '<ul class="line-list">'+listing+'</ul>' : '')+'</div>', act('閉じる','close','secondary'));
    const input = document.getElementById('support-picker');
    if (input) input.onchange = () => add(input);
  }

  async function read(file, existing) {
    const name = file.name.normalize('NFC');
    const ext = /\.(xlsx|md|txt|sql)$/i.exec(name)?.[1].toLowerCase();
    if (!ext) throw Error('対応していない形式です。');
    if (/[\u0000-\u001f\u007f\u202a-\u202e\u2066-\u2069]/.test(name)) throw Error('ファイル名の制御文字を削除してください。');
    if (existing.some(doc => doc.name.toLowerCase() === name.toLowerCase())) throw Error('同名の資料を先に外してください。');
    if (file.size > maxMiB * 1024 * 1024) throw Error(maxMiB+' MB を超えています。');
    if (!file.size) throw Error('ファイルが空です。');
    const kind = kinds[ext];
    if (ext === 'xlsx') {
      const sheets = await readXlsxSheets(file);
      if (!sheets.some(s => s.rows.some(r => r.some(v => String(v ?? '').trim())))) throw Error('先頭の表示 8 シート（A1:AN120）に、数式以外の表示できる値がありません。');
      return {name, kind, sheets, info:sheets.length+' シート'};
    }
    let text;
    try { text = new TextDecoder('utf-8',{fatal:true}).decode(await file.arrayBuffer()); }
    catch { throw Error('UTF-8 のテキストを選択してください。'); }
    if (text.includes('\0')) throw Error('UTF-8 のテキストを選択してください。');
    if (!text.trim()) throw Error('本文が空です。');
    return {name, kind, text, info:Math.ceil(file.size/1024)+' KB'};
  }

  async function add(input) {
    const files = Array.from(input.files);
    if (!files.length || input.disabled) return;
    const original = docs, next = docs.slice(), errors = [];
    const active = () => docs === original && input.isConnected && input.closest('dialog')?.open;
    const room = limit - docs.length;
    if (files.length > room) errors.push('上限は '+limit+' 件です。選択した先頭の '+room+' 件だけを読み込みます。');
    input.disabled = true;
    document.querySelectorAll('#support-files button').forEach(b => b.disabled = true);
    document.getElementById('support-status').textContent = '読み込み中…';
    for (const file of files.slice(0,room)) {
      try { next.push(await read(file,next)); }
      catch (err) { errors.push(file.name+'：'+(err?.message || '読み込めませんでした。')); }
      // Closing or replacing the dialog cancels this batch, including a slow Excel read.
      if (!active()) return;
    }
    docs = next;
    if (next.length !== original.length) render();
    manage(errors, next.length-original.length);
  }

  function preview(index, page) {
    const doc = docs[index];
    if (!doc) return manage();
    dialogView = 'support-preview';
    let body = '<p style="overflow-wrap:anywhere"><b>'+esc(doc.name)+'</b> ・ '+doc.kind+'</p>';
    const scroll = 'max-height:45vh;overflow:auto;overscroll-behavior:contain';
    if (doc.sheets) {
      const sheet = doc.sheets[page];
      if (!sheet) return manage();
      const move = (label,n) => act(label,'support-view-'+index+'-'+n,'secondary');
      body += '<div class="row-actions" style="margin-bottom:8px">'+(page ? move('前のシート',page-1) : '') +
        '<b style="overflow-wrap:anywhere">'+esc(sheet.name)+'</b> '+(page+1)+' / '+doc.sheets.length+
        (page+1 < doc.sheets.length ? move('次のシート',page+1) : '') + '</div>' +
        '<p class="hint">表示シートの先頭 8 枚の A1:AN120 を対象に、各セル 300 文字まで表示します。非表示の行・列、数式、書式は除きます。</p>' +
        '<div tabindex="0" class="path" style="'+scroll+'"><table aria-label="シートの値" style="border-collapse:collapse;min-width:100%"><tbody>' +
        sheet.rows.map(row => '<tr>'+row.map(cell => {
          const value = String(cell ?? '');
          return '<td style="border:1px solid var(--line);background:white;padding:4px 7px;min-width:7em;white-space:pre-wrap;overflow-wrap:anywhere">'+
            esc(value.slice(0,300))+(value.length > 300 ? '…' : '')+'</td>';
        }).join('')+'</tr>').join('')+'</tbody></table></div>';
    } else {
      body += (doc.text.length > 8000 ? '<p class="hint">先頭 8,000 文字を表示しています。</p>' : '') +
        '<pre tabindex="0" class="path" style="'+scroll+';white-space:pre-wrap">'+esc(doc.text.slice(0,8000))+'</pre>';
    }
    openModal('参考資料のプレビュー','参照のみ', body, act('資料一覧に戻る','support-back'), true);
  }

  async function handle(action) {
    if (action === 'support-reset') { docs = []; return; }
    if (action === 'support-manage' || action === 'support-back') return manage();
    if (action === 'support-choose') return document.getElementById('support-picker')?.click();
    const view = /^support-view-(\d+)-(\d+)$/.exec(action);
    if (view) return preview(+view[1],+view[2]);
    const remove = /^support-remove-(\d+)$/.exec(action);
    if (remove && docs[+remove[1]]) {
      docs = docs.filter((_, i) => i !== +remove[1]);
      render();
      manage();
      toast('参考資料を外しました。');
    }
  }
  return {panel, handle, summary:() => docs.map(({name,kind}) => ({name,kind}))};
})();

function referencePanel() { return referenceInput.panel(); }
async function referenceHandle(a) { return referenceInput.handle(a); }
function referenceSummary() { return referenceInput.summary(); }
