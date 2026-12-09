//! Deterministic text projections for design documents. These are not a rendering
//! engine: formulas, scripts, macros, embedded files, OCR and external links are not run.
use crate::{ArchiveOrigin, Error, InputFile, MAX_FILE_BYTES, Result, digest, relative, slug};
use calamine::{Data, Reader, Xls, Xlsx};
use quick_xml::{
    Reader as XmlReader,
    events::{BytesStart, Event},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs::{self, OpenOptions},
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    time::Duration,
};
use zip::{CompressionMethod, ZipArchive};

const UNREADABLE: Error = Error::Invalid("文書の形式が不正か、抽出可能な本文がありません");
const UNSUPPORTED: Error = Error::Invalid("文書形式またはローカル文書変換器が未対応です");
const TOO_LARGE: Error = Error::Invalid("文書の文字量または展開上限を超えています");
const MAX_UNPACKED: usize = 16 * 1024 * 1024;
const MAX_XML_ENTRY: usize = 8 * 1024 * 1024;
const MAX_ENTRIES: usize = 1024;
const MAX_SHEETS: usize = 96;
const MAX_ROWS: u32 = 12_000;
const MAX_COLS: u32 = 512;
const MAX_AREA: u64 = 300_000;
const MAX_BOOK_AREA: u64 = 800_000;
const MAX_ITEMS: usize = 30_000;
const MAX_ENTRY_TEXT: usize = 8_192;
const MAX_PAGES: usize = 100;

fn extension(path: &str) -> String {
    path.rsplit('/')
        .next()
        .and_then(|x| x.rsplit_once('.'))
        .map_or_else(String::new, |(_, e)| e.to_ascii_lowercase())
}

pub fn supports_document(path: &str) -> bool {
    matches!(
        extension(path).as_str(),
        "xls" | "xlsx" | "doc" | "docx" | "rtf" | "pdf"
    )
}

pub fn is_projected(encoding: &str) -> bool {
    matches!(
        encoding,
        "xls-cells-v1"
            | "xlsx-cells-v1"
            | "docx-paragraphs-v1"
            | "rtf-paragraphs-v1"
            | "doc-paragraphs-v1"
            | "pdf-pages-v1"
    )
}

pub fn split_line(line: &str) -> Option<(&str, &str)> {
    line.strip_prefix("@loc\t")?.split_once('\t')
}

#[derive(Default)]
struct Projection {
    text: String,
    rows: usize,
}

impl Projection {
    fn row(&mut self, locator: Value, text: &str) -> Result<()> {
        let display: String = text
            .chars()
            .map(|c| {
                if c.is_control() || matches!(c, '\u{0085}' | '\u{2028}' | '\u{2029}') {
                    ' '
                } else {
                    c
                }
            })
            .collect();
        if display.trim().is_empty() {
            return Ok(());
        }
        let header = locator.to_string();
        if self.rows >= MAX_ITEMS
            || display.len() > MAX_ENTRY_TEXT
            || self.text.len() + header.len() + display.len() + 8 > MAX_FILE_BYTES
        {
            return Err(TOO_LARGE);
        }
        self.rows += 1;
        self.text.push_str("@loc\t");
        self.text.push_str(&header);
        self.text.push('\t');
        self.text.push_str(&display);
        self.text.push('\n');
        Ok(())
    }

    fn finish(self) -> Result<String> {
        if self.rows == 0 {
            Err(UNREADABLE)
        } else {
            Ok(self.text)
        }
    }
}

fn bounded_dimensions(row: u32, col: u32) -> Result<()> {
    if row == 0
        || col == 0
        || row > MAX_ROWS
        || col > MAX_COLS
        || u64::from(row) * u64::from(col) > MAX_AREA
    {
        Err(TOO_LARGE)
    } else {
        Ok(())
    }
}

fn coordinates(name: &[u8]) -> Result<(u32, u32)> {
    let mut col = 0u32;
    let mut pos = 0;
    for &b in name {
        if !b.is_ascii_uppercase() {
            break;
        }
        col = col
            .checked_mul(26)
            .and_then(|v| v.checked_add(u32::from(b - b'A' + 1)))
            .ok_or(TOO_LARGE)?;
        pos += 1;
    }
    let row: u32 = std::str::from_utf8(&name[pos..])
        .map_err(|_| UNREADABLE)?
        .parse()
        .map_err(|_| UNREADABLE)?;
    bounded_dimensions(row, col)?;
    Ok((row, col))
}

fn attrs(event: &BytesStart<'_>, key: &[u8]) -> Result<Option<Vec<u8>>> {
    for attr in event.attributes() {
        let attr = attr.map_err(|_| UNREADABLE)?;
        if attr.key.local_name().as_ref() == key {
            return Ok(Some(attr.value.into_owned()));
        }
    }
    Ok(None)
}

fn scan_excel_xml(bytes: &[u8]) -> Result<u64> {
    let mut reader = XmlReader::from_reader(bytes);
    let mut row = 1;
    let mut col = 1;
    let mut max_row = 1;
    let mut max_col = 1;
    let mut depth = 0usize;
    let mut sheet_data = false;
    let mut cells = 0usize;
    let mut grid = false;
    loop {
        let event = reader.read_event().map_err(|_| UNREADABLE)?;
        match event {
            Event::Start(ref e) | Event::Empty(ref e) => {
                if matches!(event, Event::Start(_)) {
                    depth += 1;
                }
                if depth > 96 {
                    return Err(TOO_LARGE);
                }
                let q = e.local_name();
                match q.as_ref() {
                    b"sheetData" => {
                        grid = true;
                        sheet_data = matches!(event, Event::Start(_));
                    }
                    b"dimension" => {
                        if let Some(reference) = attrs(e, b"ref")? {
                            let mut points = reference.split(|b| *b == b':');
                            let first = coordinates(points.next().ok_or(UNREADABLE)?)?;
                            let last = points.next().map(coordinates).transpose()?.unwrap_or(first);
                            if points.next().is_some() || last.0 < first.0 || last.1 < first.1 {
                                return Err(UNREADABLE);
                            }
                            max_row = max_row.max(last.0);
                            max_col = max_col.max(last.1);
                        }
                    }
                    b"row" if sheet_data => {
                        col = 1;
                        if let Some(n) = attrs(e, b"r")? {
                            row = std::str::from_utf8(&n)
                                .map_err(|_| UNREADABLE)?
                                .parse()
                                .map_err(|_| UNREADABLE)?;
                            bounded_dimensions(row, 1)?;
                        }
                    }
                    b"c" if sheet_data => {
                        cells += 1;
                        if cells > MAX_ITEMS {
                            return Err(TOO_LARGE);
                        }
                        let (r, c) = attrs(e, b"r")?.map_or(Ok((row, col)), |x| coordinates(&x))?;
                        max_row = max_row.max(r);
                        max_col = max_col.max(c);
                        col = c.checked_add(1).ok_or(TOO_LARGE)?;
                    }
                    _ => {}
                }
                bounded_dimensions(max_row, max_col)?;
            }
            Event::End(e) => {
                depth = depth.checked_sub(1).ok_or(UNREADABLE)?;
                match e.local_name().as_ref() {
                    b"row" if sheet_data => {
                        row += 1;
                        bounded_dimensions(row.saturating_sub(1), 1)?;
                    }
                    b"sheetData" => sheet_data = false,
                    _ => {}
                }
            }
            Event::DocType(_) => return Err(UNREADABLE),
            Event::Eof if depth == 0 => {
                return Ok(if grid {
                    u64::from(max_row) * u64::from(max_col)
                } else {
                    0
                });
            }
            Event::Eof => return Err(UNREADABLE),
            _ => {}
        }
    }
}

fn unpack_ooxml(bytes: &[u8], spreadsheet: bool) -> Result<Option<Vec<u8>>> {
    if !bytes.starts_with(b"PK\x03\x04") {
        return Err(UNREADABLE);
    }
    let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(|_| UNREADABLE)?;
    if archive.offset() != 0 || archive.len() > MAX_ENTRIES {
        return Err(TOO_LARGE);
    }
    let mut total = 0;
    let mut main_doc = None;
    let mut book_area = 0;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|_| UNREADABLE)?;
        if entry.encrypted()
            || entry.is_symlink()
            || !matches!(
                entry.compression(),
                CompressionMethod::Stored | CompressionMethod::Deflated
            )
        {
            return Err(UNREADABLE);
        }
        let size = usize::try_from(entry.size()).map_err(|_| TOO_LARGE)?;
        if size > MAX_XML_ENTRY || size > MAX_UNPACKED - total {
            return Err(TOO_LARGE);
        }
        let name = entry.name().to_owned();
        let mut raw = Vec::with_capacity(size);
        (&mut entry)
            .take(size as u64 + 1)
            .read_to_end(&mut raw)
            .map_err(|_| UNREADABLE)?;
        if raw.len() != size {
            return Err(UNREADABLE);
        }
        total += raw.len();
        if spreadsheet && name.ends_with(".xml") {
            book_area += scan_excel_xml(&raw)?;
            if book_area > MAX_BOOK_AREA {
                return Err(TOO_LARGE);
            }
        } else if name == "word/document.xml" {
            if main_doc.replace(raw).is_some() {
                return Err(UNREADABLE);
            }
        }
    }
    Ok(main_doc)
}

fn preflight_biff(bytes: &[u8]) -> Result<()> {
    let mut cfb = cfb::CompoundFile::open(Cursor::new(bytes)).map_err(|_| UNREADABLE)?;
    let workbook = if cfb.is_stream("/Workbook") {
        "/Workbook"
    } else {
        "/Book"
    };
    let stream = cfb.open_stream(workbook).map_err(|_| UNREADABLE)?;
    let mut raw = Vec::new();
    stream
        .take(MAX_UNPACKED as u64 + 1)
        .read_to_end(&mut raw)
        .map_err(|_| UNREADABLE)?;
    if raw.len() > MAX_UNPACKED {
        return Err(TOO_LARGE);
    }
    let mut cur = 0usize;
    let mut max_row = 1;
    let mut max_col = 1;
    let mut count = 0usize;
    let mut book_area = 0;
    let mut offsets = BTreeSet::new();
    let mut sheet_offsets = BTreeSet::new();
    let u16at = |v: &[u8], i: usize| {
        v.get(i..i + 2)
            .map(|x| u16::from_le_bytes([x[0], x[1]]) as u32)
            .ok_or(UNREADABLE)
    };
    while cur + 4 <= raw.len() {
        let record_offset = cur;
        let id = u16at(&raw, cur)?;
        let len = u16at(&raw, cur + 2)? as usize;
        cur += 4;
        let data = raw.get(cur..cur + len).ok_or(UNREADABLE)?;
        cur += len;
        match id {
            0x002f => return Err(UNREADABLE), // FILEPASS: encrypted BIFF
            0x0809 | 0x0409 | 0x0209 | 0x0009 => {
                offsets.insert(record_offset);
                book_area += u64::from(max_row) * u64::from(max_col);
                max_row = 1;
                max_col = 1;
            }
            0x0085 => {
                let pos = u32::from_le_bytes(data.get(..4).ok_or(UNREADABLE)?.try_into().unwrap())
                    as usize;
                if !sheet_offsets.insert(pos) || sheet_offsets.len() > MAX_SHEETS {
                    return Err(UNREADABLE);
                }
            }
            0x0200 if data.len() == 10 || data.len() == 14 => {
                let (r0, r1, c0, c1) = if data.len() == 14 {
                    (
                        u32::from_le_bytes(data[0..4].try_into().unwrap()),
                        u32::from_le_bytes(data[4..8].try_into().unwrap()),
                        u16at(data, 8)?,
                        u16at(data, 10)?,
                    )
                } else {
                    (
                        u16at(data, 0)?,
                        u16at(data, 2)?,
                        u16at(data, 4)?,
                        u16at(data, 6)?,
                    )
                };
                if (r1 > 0 && r0 >= r1) || (c1 > 0 && c0 >= c1) {
                    return Err(UNREADABLE);
                }
                max_row = max_row.max(r1).max(r0.checked_add(1).ok_or(TOO_LARGE)?);
                max_col = max_col.max(c1).max(c0 + 1);
            }
            // BIFF cell records read by the XLS adapter (incl. compound MULRK/MULBLANK).
            0x0002
            | 0x0003
            | 0x0004
            | 0x0005
            | 0x0006
            | 0x0201..=0x0206
            | 0x0406
            | 0x00bd
            | 0x00be
            | 0x00d6
            | 0x00fd
            | 0x027e => {
                count += 1;
                if count > MAX_ITEMS {
                    return Err(TOO_LARGE);
                }
                max_row = max_row.max(u16at(data, 0)? + 1);
                let col = if matches!(id, 0x00bd | 0x00be) {
                    u16at(data, data.len().checked_sub(2).ok_or(UNREADABLE)?)?
                } else {
                    u16at(data, 2)?
                };
                max_col = max_col.max(col + 1);
            }
            _ => {}
        }
        bounded_dimensions(max_row, max_col)?;
        if book_area + u64::from(max_row) * u64::from(max_col) > MAX_BOOK_AREA {
            return Err(TOO_LARGE);
        }
    }
    if !sheet_offsets.is_subset(&offsets) {
        return Err(UNREADABLE);
    }
    Ok(())
}

fn cell_name(mut column: u32, row: u32) -> String {
    let mut chars = Vec::new();
    column += 1;
    while column > 0 {
        column -= 1;
        chars.push(char::from(b'A' + (column % 26) as u8));
        column /= 26;
    }
    format!("{}{}", chars.into_iter().rev().collect::<String>(), row + 1)
}

fn spreadsheet<R, T>(mut workbook: R) -> Result<String>
where
    R: Reader<T>,
    T: Read + std::io::Seek,
{
    let sheets = workbook.sheet_names();
    if sheets.len() > MAX_SHEETS {
        return Err(TOO_LARGE);
    }
    let mut projection = Projection::default();
    let mut names = BTreeSet::new();
    for sheet in &sheets {
        if !names.insert(sheet.to_lowercase())
            || sheet.len() > 256
            || sheet.chars().any(char::is_control)
        {
            return Err(UNREADABLE);
        }
        let values = workbook.worksheet_range(sheet).map_err(|_| UNREADABLE)?;
        let Some((base_row, base_col)) = values.start() else {
            continue;
        };
        for (row, col, value) in values.used_cells() {
            let row = base_row.checked_add(row as u32).ok_or(TOO_LARGE)?;
            let col = base_col.checked_add(col as u32).ok_or(TOO_LARGE)?;
            bounded_dimensions(row + 1, col + 1)?;
            if matches!(value, Data::Empty) {
                continue;
            }
            projection.row(
                json!({"kind":"cell","sheet":sheet,"cell":cell_name(col,row)}),
                &value.to_string(),
            )?;
        }
    }
    projection.finish()
}

fn entity(name: &str) -> Result<char> {
    Ok(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "apos" => '\'',
        "quot" => '"',
        x if x.starts_with("#x") => {
            char::from_u32(u32::from_str_radix(&x[2..], 16).map_err(|_| UNREADABLE)?)
                .ok_or(UNREADABLE)?
        }
        x if x.starts_with('#') => {
            char::from_u32(x[1..].parse().map_err(|_| UNREADABLE)?).ok_or(UNREADABLE)?
        }
        _ => return Err(UNREADABLE),
    })
}

fn docx(bytes: &[u8]) -> Result<String> {
    let xml = unpack_ooxml(bytes, false)?.ok_or(UNREADABLE)?;
    let mut reader = XmlReader::from_reader(xml.as_slice());
    let mut depth = 0usize;
    let mut body = None;
    let mut active_p = None;
    let mut active_text = None;
    let mut number = 0;
    let mut text = String::new();
    let mut projection = Projection::default();
    loop {
        match reader.read_event().map_err(|_| UNREADABLE)? {
            Event::Start(x) => {
                depth += 1;
                if depth > 96 {
                    return Err(TOO_LARGE);
                }
                match x.local_name().as_ref() {
                    b"body" if body.is_none() && depth == 2 => body = Some(depth),
                    b"p" if body.is_some() && active_p.is_none() => {
                        active_p = Some(depth);
                        number += 1;
                    }
                    b"t" if active_p.is_some() && active_text.is_none() => {
                        active_text = Some(depth)
                    }
                    _ => {}
                }
            }
            Event::Empty(x)
                if body.is_some() && active_p.is_none() && x.local_name().as_ref() == b"p" =>
            {
                number += 1;
            }
            Event::Empty(x)
                if active_p.is_some()
                    && matches!(x.local_name().as_ref(), b"tab" | b"br" | b"cr") =>
            {
                text.push(' ')
            }
            Event::Text(x) if active_text.is_some() => {
                text.push_str(&x.xml10_content().map_err(|_| UNREADABLE)?);
            }
            Event::GeneralRef(x) if active_text.is_some() => {
                text.push(entity(&x.decode().map_err(|_| UNREADABLE)?)?);
            }
            Event::End(_) => {
                if active_text == Some(depth) {
                    active_text = None;
                }
                if active_p == Some(depth) {
                    active_p = None;
                    projection.row(json!({"kind":"paragraph","paragraph":number}), &text)?;
                    text.clear();
                }
                if body == Some(depth) {
                    body = None;
                }
                depth = depth.checked_sub(1).ok_or(UNREADABLE)?;
            }
            Event::DocType(_) => return Err(UNREADABLE),
            Event::Eof if depth == 0 => break,
            Event::Eof => return Err(UNREADABLE),
            _ => {}
        }
        if text.len() > MAX_ENTRY_TEXT {
            return Err(TOO_LARGE);
        }
    }
    projection.finish()
}

#[derive(Clone, Copy)]
struct RtfGroup {
    ignored: bool,
    uc: usize,
    cp932: bool,
}

fn rtf(bytes: &[u8]) -> Result<String> {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    if !bytes.starts_with(b"{\\rtf") {
        return Err(UNREADABLE);
    }
    let mut stack = Vec::new();
    let mut state = RtfGroup {
        ignored: false,
        uc: 1,
        cp932: false,
    };
    let mut i = 0;
    let mut discard = 0usize;
    let mut out: Vec<u16> = Vec::new();
    let mut projection = Projection::default();
    let mut number = 0;
    let flush = |out: &mut Vec<u16>, projection: &mut Projection, number: &mut usize| {
        *number += 1;
        let text = String::from_utf16(out).map_err(|_| UNREADABLE)?;
        out.clear();
        projection.row(json!({"kind":"paragraph","paragraph":number}), &text)
    };
    let append_bytes = |raw: &[u8], out: &mut Vec<u16>, state: RtfGroup| -> Result<()> {
        let enc = if state.cp932 {
            encoding_rs::SHIFT_JIS
        } else {
            encoding_rs::WINDOWS_1252
        };
        let value = enc
            .decode_without_bom_handling_and_without_replacement(raw)
            .ok_or(UNREADABLE)?;
        out.extend(value.encode_utf16());
        Ok(())
    };
    while i < bytes.len() {
        let b = bytes[i];
        i += 1;
        match b {
            b'{' => {
                if stack.len() >= 96 {
                    return Err(TOO_LARGE);
                }
                stack.push(state);
            }
            b'}' => {
                state = stack.pop().ok_or(UNREADABLE)?;
                if stack.is_empty() {
                    if bytes[i..].iter().any(|b| !b.is_ascii_whitespace()) {
                        return Err(UNREADABLE);
                    }
                    break;
                }
            }
            b'\r' | b'\n' => {}
            b'\\' => {
                let next = *bytes.get(i).ok_or(UNREADABLE)?;
                i += 1;
                match next {
                    b'*' => state.ignored = true,
                    b'\\' | b'{' | b'}' | b'~' | b'-' | b'_' => {
                        if !state.ignored {
                            if discard > 0 {
                                discard -= 1;
                            } else {
                                out.push(match next {
                                    b'~' => 0xa0,
                                    b'-' => 0xad,
                                    b'_' => 0x2011,
                                    _ => u16::from(next),
                                });
                            }
                        }
                    }
                    b'\'' => {
                        let mut raw = Vec::new();
                        loop {
                            let hex = bytes.get(i..i + 2).ok_or(UNREADABLE)?;
                            let value = u8::from_str_radix(
                                std::str::from_utf8(hex).map_err(|_| UNREADABLE)?,
                                16,
                            )
                            .map_err(|_| UNREADABLE)?;
                            i += 2;
                            if !state.ignored {
                                if discard > 0 {
                                    discard -= 1;
                                } else {
                                    raw.push(value);
                                }
                            }
                            if !bytes[i..].starts_with(b"\\'") {
                                break;
                            }
                            i += 2;
                        }
                        append_bytes(&raw, &mut out, state)?;
                    }
                    x if x.is_ascii_alphabetic() => {
                        let start = i - 1;
                        while bytes.get(i).is_some_and(u8::is_ascii_alphabetic) {
                            i += 1;
                        }
                        let word = &bytes[start..i];
                        let start_n = i;
                        if bytes.get(i) == Some(&b'-') {
                            i += 1;
                        }
                        while bytes.get(i).is_some_and(u8::is_ascii_digit) {
                            i += 1;
                        }
                        let param = std::str::from_utf8(&bytes[start_n..i])
                            .ok()
                            .and_then(|x| x.parse::<i32>().ok());
                        if bytes.get(i) == Some(&b' ') {
                            i += 1;
                        }
                        if word == b"bin" {
                            let count = usize::try_from(param.ok_or(UNREADABLE)?)
                                .map_err(|_| UNREADABLE)?;
                            i = i
                                .checked_add(count)
                                .filter(|n| *n <= bytes.len())
                                .ok_or(UNREADABLE)?;
                            continue;
                        }
                        if matches!(
                            word,
                            b"fonttbl"
                                | b"colortbl"
                                | b"filetbl"
                                | b"stylesheet"
                                | b"info"
                                | b"pict"
                                | b"object"
                                | b"header"
                                | b"footer"
                                | b"footnote"
                                | b"field"
                                | b"annotation"
                                | b"datastore"
                                | b"themedata"
                        ) {
                            state.ignored = true;
                        }
                        if state.ignored {
                            continue;
                        }
                        match word {
                            b"ansicpg" if param == Some(932) => state.cp932 = true,
                            b"ansicpg" if param == Some(1252) => state.cp932 = false,
                            b"ansicpg" => return Err(UNSUPPORTED),
                            b"uc" => {
                                state.uc = usize::try_from(param.ok_or(UNREADABLE)?)
                                    .ok()
                                    .filter(|n| *n <= 16)
                                    .ok_or(UNREADABLE)?
                            }
                            b"u" => {
                                let code = param
                                    .filter(|n| (-32768..=65535).contains(n))
                                    .ok_or(UNREADABLE)?;
                                out.push(code as u16);
                                discard = state.uc;
                            }
                            b"par" | b"sect" | b"page" | b"row" => {
                                flush(&mut out, &mut projection, &mut number)?;
                                discard = 0;
                            }
                            b"line" | b"tab" | b"cell" => {
                                if discard > 0 {
                                    discard -= 1;
                                } else {
                                    out.push(32);
                                }
                            }
                            _ => {}
                        }
                    }
                    _ => {}
                }
            }
            _ if state.ignored => {}
            _ => {
                let start = i - 1;
                while bytes
                    .get(i)
                    .is_some_and(|c| !matches!(*c, b'\\' | b'{' | b'}' | b'\r' | b'\n'))
                {
                    i += 1;
                }
                let raw = &bytes[start..i];
                let skipped = raw.len().min(discard);
                discard -= skipped;
                append_bytes(&raw[skipped..], &mut out, state)?;
            }
        }
        if out.len() > MAX_ENTRY_TEXT {
            return Err(TOO_LARGE);
        }
    }
    if !stack.is_empty() {
        return Err(UNREADABLE);
    }
    if !out.is_empty() {
        flush(&mut out, &mut projection, &mut number)?;
    }
    projection.finish()
}

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn private_dir() -> Result<Scratch> {
    let directory = std::env::temp_dir().join(format!("genzu-extract-{}", uuid::Uuid::new_v4()));
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(&directory).map_err(|_| Error::Unavailable)?;
    Ok(Scratch(directory))
}

fn converter(
    program: &str,
    args: &[&str],
    input_name: &str,
    original: &[u8],
    finish: &[&str],
) -> Result<String> {
    let directory = private_dir()?;
    write_scratch(&directory.0.join(input_name), original)?;
    let mut child = Command::new(program)
        .args(args)
        .arg(input_name)
        .args(finish)
        .current_dir(&directory.0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                UNSUPPORTED
            } else {
                Error::Unavailable
            }
        })?;
    let mut output = child
        .stdout
        .take()
        .ok_or(Error::Unavailable)?
        .take(MAX_FILE_BYTES as u64 + 1);
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let res = output.read_to_end(&mut bytes).map(|_| bytes);
        let _ = tx.send(res);
    });
    let bytes = match rx.recv_timeout(Duration::from_secs(5)) {
        Ok(Ok(bytes)) if bytes.len() <= MAX_FILE_BYTES => bytes,
        Ok(Ok(_)) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(TOO_LARGE);
        }
        _ => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(UNREADABLE);
        }
    };
    // Even after EOF, do not wait forever on a faulty local converter.
    let started = std::time::Instant::now();
    let success = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if started.elapsed() < Duration::from_secs(1) => {
                std::thread::sleep(Duration::from_millis(10))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
        }
    };
    if !success {
        return Err(UNREADABLE);
    }
    String::from_utf8(bytes).map_err(|_| UNREADABLE)
}

fn write_scratch(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
        .open(path)
        .and_then(|mut file| file.write_all(bytes))
        .map_err(|_| Error::Unavailable)
}

fn pdf(bytes: &[u8]) -> Result<String> {
    if !bytes.starts_with(b"%PDF-") {
        return Err(UNREADABLE);
    }
    let page_limit = (MAX_PAGES + 1).to_string();
    let text = converter(
        "pdftotext",
        &[
            "-q",
            "-enc",
            "UTF-8",
            "-layout",
            "-f",
            "1",
            "-l",
            &page_limit,
        ],
        "input.pdf",
        bytes,
        &["-"],
    )?;
    let mut projection = Projection::default();
    for (index, page) in text.split_terminator('\u{000c}').enumerate() {
        if index >= MAX_PAGES {
            return Err(TOO_LARGE);
        }
        for (line_index, line) in page.lines().enumerate() {
            // This is the order in the fixed text projection, not a physical PDF line number.
            projection.row(
                json!({"kind":"page","page":index+1,"textLine":line_index+1}),
                line,
            )?;
        }
    }
    projection.finish()
}

fn legacy_doc(bytes: &[u8]) -> Result<String> {
    if !bytes.starts_with(b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1") {
        return Err(UNREADABLE);
    }
    let text = converter(
        "antiword",
        &["-m", "UTF-8.txt", "-w", "0"],
        "input.doc",
        bytes,
        &[],
    )?;
    let mut projection = Projection::default();
    for (index, paragraph) in text.lines().filter(|x| !x.trim().is_empty()).enumerate() {
        projection.row(json!({"kind":"paragraph","paragraph":index+1}), paragraph)?;
    }
    projection.finish()
}

fn text_for(ext: &str, bytes: &[u8]) -> Result<(String, &'static str)> {
    let result = match ext {
        "xls" => {
            preflight_biff(bytes)?;
            let book = Xls::new(Cursor::new(bytes)).map_err(|_| UNREADABLE)?;
            (spreadsheet(book)?, "xls-cells-v1")
        }
        "xlsx" => {
            unpack_ooxml(bytes, true)?;
            let book = Xlsx::new(Cursor::new(bytes)).map_err(|_| UNREADABLE)?;
            (spreadsheet(book)?, "xlsx-cells-v1")
        }
        "docx" => (docx(bytes)?, "docx-paragraphs-v1"),
        "rtf" => (rtf(bytes)?, "rtf-paragraphs-v1"),
        "doc"
            if bytes
                .strip_prefix(b"\xef\xbb\xbf")
                .unwrap_or(bytes)
                .starts_with(b"{\\rtf") =>
        {
            (rtf(bytes)?, "rtf-paragraphs-v1")
        }
        "doc" => (legacy_doc(bytes)?, "doc-paragraphs-v1"),
        "pdf" => (pdf(bytes)?, "pdf-pages-v1"),
        _ => return Err(UNSUPPORTED),
    };
    Ok(result)
}

pub fn extract_for_import(
    source_set_id: &str,
    relative_path: &str,
    bytes: &[u8],
) -> Result<InputFile> {
    slug(source_set_id)?;
    relative(relative_path)?;
    if bytes.len() > MAX_FILE_BYTES {
        return Err(TOO_LARGE);
    }
    let ext = extension(relative_path);
    // Library parsers may reject unexpectedly malformed legacy documents by panicking;
    // surface these as exclusions without aborting the web request or accepting a false locator.
    let (text, encoding) =
        std::panic::catch_unwind(|| text_for(&ext, bytes)).map_err(|_| UNREADABLE)??;
    Ok(InputFile {
        source_set_id: source_set_id.to_owned(),
        relative_path: relative_path.to_owned(),
        text,
        archive_origin: Some(ArchiveOrigin {
            encoding: encoding.into(),
            original_sha256: digest(bytes),
        }),
    })
}

pub(crate) fn exclusion_reason(error: Error) -> crate::ExclusionReason {
    match error {
        Error::Invalid(x) if matches!(TOO_LARGE,Error::Invalid(message) if message==x) => {
            crate::ExclusionReason::TooLarge
        }
        Error::Invalid(x) if matches!(UNSUPPORTED,Error::Invalid(message) if message==x) => {
            crate::ExclusionReason::Unsupported
        }
        _ => crate::ExclusionReason::NonUtf8OrUnreadable,
    }
}
