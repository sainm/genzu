'use strict';

// Local preview only. No workbook code, styles, links or formulas are evaluated.
async function readXlsxSheets(file) {
  const MiB = 1024 * 1024;
  class WorkbookError extends Error {}
  const fail = (message = 'Excel ファイルを読み取れません。暗号化されていない .xlsx を指定してください。') => {
    throw new WorkbookError(message);
  };
  const tooLarge = () => fail('展開後のデータが大きすぎます。必要なシートだけを別のブックに保存してください。');
  const safeText = value => value.replace(/[\u0000-\u0008\u000b\u000c\u000e-\u001f\u007f\u202a-\u202e\u2066-\u2069]/g, '');

  try {
    if (!file || file.size < 22) fail();
    if (file.size > 20 * MiB) fail('20 MB 以下の Excel ファイルを指定してください。');
    const bytes = new Uint8Array(await file.arrayBuffer());
    if (bytes.length !== file.size) fail();
    const view = new DataView(bytes.buffer);
    const u16 = i => view.getUint16(i, true);
    const u32 = i => view.getUint32(i, true);
    const utf8 = new TextDecoder('utf-8', { fatal: true });

    // Inspect the central directory first. Only open the workbook parts we need.
    let end = bytes.length - 22;
    const minEnd = Math.max(0, end - 65535);
    for (; end >= minEnd; end--) {
      if (u32(end) === 0x06054b50 && end + 22 + u16(end + 20) === bytes.length) break;
    }
    if (end < minEnd || u16(end + 4) || u16(end + 6)) fail();
    const count = u16(end + 10);
    const directory = u32(end + 16);
    if (count !== u16(end + 8) || directory + u32(end + 12) !== end) fail();
    if (count > 2048) tooLarge();
    const entries = new Map();
    let declared = 0, offset = directory;
    for (let i = 0; i < count; i++) {
      if (offset + 46 > end || u32(offset) !== 0x02014b50 || u16(offset + 34)) fail();
      const flags = u16(offset + 8), method = u16(offset + 10);
      const length = u16(offset + 28), local = u32(offset + 42);
      const packed = u32(offset + 20), size = u32(offset + 24);
      const next = offset + 46 + length + u16(offset + 30) + u16(offset + 32);
      if (next > end || !length || length > 1024 || (flags & 0x41) || local + 30 > directory) fail();
      const name = utf8.decode(bytes.subarray(offset + 46, offset + 46 + length));
      if (entries.has(name) || /[\\:\x00-\x1f]|^\/|(?:^|\/)\.{1,2}(?:\/|$)/.test(name)) fail();
      declared += size;
      if (declared > 80 * MiB) tooLarge();
      entries.set(name, {local, flags, method, packed, size, crc: u32(offset + 16)});
      offset = next;
    }
    if (offset !== end) fail();

    const table = Uint32Array.from({ length: 256 }, (_, n) => {
      for (let i = 0; i < 8; i++) n = n & 1 ? 0xedb88320 ^ (n >>> 1) : n >>> 1;
      return n >>> 0;
    });
    let remaining = 30 * MiB;
    async function xml(name, rootName) {
      const entry = entries.get(name);
      if (!entry) fail();
      const {local, flags, method, packed, size, crc} = entry;
      if (size > 8 * MiB || size > remaining) tooLarge();
      remaining -= size;
      if (u32(local) !== 0x04034b50 || u16(local + 6) !== flags || u16(local + 8) !== method) fail();
      const nameEnd = local + 30 + u16(local + 26), start = nameEnd + u16(local + 28);
      if (start + packed > directory || utf8.decode(bytes.subarray(local + 30, nameEnd)) !== name) fail();
      const compressed = bytes.subarray(start, start + packed);
      let content;
      if (method === 0 && size === packed) {
        content = compressed;
      } else if (method === 8) {
        let inflater;
        try { inflater = new DecompressionStream('deflate-raw'); }
        catch { fail('このブラウザーでは Excel を展開できません。最新版のブラウザーをお使いください。'); }
        const reader = new Blob([compressed]).stream().pipeThrough(inflater).getReader();
        content = new Uint8Array(size);
        let written = 0;
        while (true) {
          const {done, value} = await reader.read();
          if (done) break;
          if (written + value.length > size) {
            await reader.cancel();
            fail();
          }
          content.set(value, written);
          written += value.length;
        }
        if (written !== size) fail();
      } else fail();
      let checksum = 0xffffffff;
      for (const byte of content) checksum = table[(checksum ^ byte) & 255] ^ (checksum >>> 8);
      if (((checksum ^ 0xffffffff) >>> 0) !== crc) fail();
      const text = utf8.decode(content);
      if (/<!DOCTYPE|<!ENTITY|<\?xml-stylesheet/i.test(text)) fail();
      const doc = new DOMParser().parseFromString(text, 'application/xml');
      if (doc.documentElement?.localName !== rootName || doc.getElementsByTagNameNS('*', 'parsererror').length) fail();
      return doc.documentElement;
    }

    const children = (node, name) => Array.from(node?.children || []).filter(child => child.localName === name);
    const first = (node, name) => children(node, name)[0];
    const hidden = node => ['1', 'true'].includes(node.getAttribute('hidden'));
    const richText = node => Array.from(node?.children || [], part => {
      if (part.localName === 't') return part.textContent;
      if (part.localName === 'r') return first(part, 't')?.textContent || '';
      return ''; // Do not include Japanese phonetic annotations (rPh).
    }).join('');

    const book = await xml('xl/workbook.xml', 'workbook');
    const relations = await xml('xl/_rels/workbook.xml.rels', 'Relationships');
    const targets = new Map();
    let sharedPath = 'xl/sharedStrings.xml';
    for (const rel of children(relations, 'Relationship')) {
      if ((rel.getAttribute('TargetMode') || 'Internal') !== 'Internal') continue;
      const type = rel.getAttribute('Type') || '';
      if (!/\/(worksheet|sharedStrings)$/.test(type)) continue;
      const target = rel.getAttribute('Target') || '';
      const path = target.startsWith('/') ? target.slice(1) : 'xl/' + target.replace(/^\.\//, '');
      if (!/^xl\/(?:[^/:\\?#]+\/)*[^/:\\?#]+\.xml$/.test(path) || !entries.has(path)) fail();
      if (type.endsWith('/sharedStrings')) sharedPath = path;
      else targets.set(rel.getAttribute('Id'), path);
    }

    const shared = [];
    if (entries.has(sharedPath)) {
      const strings = await xml(sharedPath, 'sst');
      for (const item of children(strings, 'si')) shared.push(richText(item));
    }
    let characters = 0;
    function valueOfCell(cell) {
      if (first(cell, 'f')) return ''; // Ignore the cached result too.
      const type = cell.getAttribute('t') || 'n';
      let value = first(cell, 'v')?.textContent || '';
      if (type === 'inlineStr') value = richText(first(cell, 'is'));
      else if (type === 's') {
        if (!/^\d+$/.test(value) || Number(value) >= shared.length) fail();
        value = shared[Number(value)];
      } else if (type === 'b') value = value === '1' ? 'TRUE' : 'FALSE';
      else if (!['n', 'str', 'd'].includes(type)) return '';
      characters += value.length;
      if (characters > 2 * MiB) tooLarge();
      return safeText(value);
    }

    const result = [];
    for (const sheet of children(first(book, 'sheets'), 'sheet')) {
      if (result.length === 8) break;
      if ((sheet.getAttribute('state') || 'visible') !== 'visible') continue;
      const id = Array.from(sheet.attributes).find(a => a.localName === 'id')?.value;
      if (!id || !targets.has(id)) continue; // Chart sheets do not have rows.
      const name = safeText(sheet.getAttribute('name') || '').trim();
      if (!name || name.length > 128) fail();
      const data = await xml(targets.get(id), 'worksheet');
      const excluded = new Set();
      for (const group of children(data, 'cols')) {
        for (const col of children(group, 'col')) {
          if (!hidden(col)) continue;
          const max = Math.min(40, Number(col.getAttribute('max')));
          for (let i = Math.max(1, Number(col.getAttribute('min'))); i <= max; i++) excluded.add(i);
        }
      }
      const rows = [];
      let rowNo = 0;
      for (const row of children(first(data, 'sheetData'), 'row')) {
        rowNo = Number(row.getAttribute('r') || rowNo + 1);
        if (!Number.isInteger(rowNo) || rowNo < 1) fail();
        if (rowNo > 120) break;
        if (hidden(row)) continue;
        while (rows.length < rowNo) rows.push([]);
        const values = rows[rowNo - 1];
        let colNo = 0;
        for (const cell of children(row, 'c')) {
          const ref = cell.getAttribute('r');
          if (ref) {
            const column = /^([A-Z]{1,3})\d+$/.exec(ref)?.[1];
            if (!column) fail();
            colNo = 0;
            for (const ch of column) colNo = colNo * 26 + ch.charCodeAt(0) - 64;
          } else colNo++;
          if (colNo > 40 || excluded.has(colNo)) continue;
          while (values.length < colNo) values.push('');
          values[colNo - 1] = valueOfCell(cell);
        }
      }
      result.push({name, rows});
    }
    if (!result.length) fail('表示されているワークシートがありません。対象シートを表示して保存してください。');
    return result;
  } catch (error) {
    if (error instanceof WorkbookError) throw error;
    fail();
  }
}
