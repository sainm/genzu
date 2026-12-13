//! Bounded, memory-only intake of ordinary ZIP exports. Never extracts to a filesystem.
use crate::document_extract::{self, supports_document};
use crate::{
    ArchiveOrigin, Error, ExcludedFile, ExclusionReason, Import, InputFile, MAX_FILE_BYTES,
    MAX_FILES, MAX_SOURCE_BYTES, Result, digest, relative, slug,
};
use encoding_rs::SHIFT_JIS;
use std::{
    collections::BTreeSet,
    io::{Cursor, Read},
};
use zip::{CompressionMethod, ZipArchive};

pub const MAX_ARCHIVE_BYTES: usize = 16 * 1024 * 1024;
const MAX_ENTRIES: usize = MAX_FILES * 2;
const CORRUPT: Error = Error::Invalid("ZIP の形式が不正か、読み取れません");
const TOO_MUCH: Error = Error::Invalid("ZIP の取込上限を超えています");

/// Small single-volume archives only. Using the independent central directory count
/// detects ambiguous duplicate filenames (ZipArchive otherwise indexes by name).
fn declared_file_count(bytes: &[u8]) -> Result<usize> {
    const EOCD: usize = 22;
    let search = bytes.len().saturating_sub(EOCD + u16::MAX as usize);
    let last = bytes.len().checked_sub(EOCD).ok_or(CORRUPT)?;
    let start = (search..=last)
        .rev()
        .find(|&i| {
            bytes[i..].starts_with(b"PK\x05\x06")
                && bytes.len() - (i + EOCD)
                    == u16::from_le_bytes([bytes[i + 20], bytes[i + 21]]) as usize
        })
        .ok_or(CORRUPT)?;
    let disk_entries = u16::from_le_bytes([bytes[start + 8], bytes[start + 9]]);
    let entries = u16::from_le_bytes([bytes[start + 10], bytes[start + 11]]);
    let dir_size = u32::from_le_bytes(bytes[start + 12..start + 16].try_into().unwrap()) as usize;
    let dir_offset = u32::from_le_bytes(bytes[start + 16..start + 20].try_into().unwrap()) as usize;
    if bytes[start + 4..start + 8] != [0; 4]
        || disk_entries != entries
        || entries == u16::MAX
        || dir_offset.checked_add(dir_size) != Some(start)
    {
        return Err(Error::Invalid("分割 ZIP・ZIP64 は取込対象外です"));
    }
    let entries = usize::from(entries);
    if entries > MAX_ENTRIES {
        return Err(TOO_MUCH);
    }
    Ok(entries)
}

fn path_info(name: &str, directory: bool) -> Result<(&str, bool)> {
    let path = if directory {
        name.strip_suffix('/').ok_or(CORRUPT)?
    } else {
        name
    };
    // Validate even ignored files. Reserved directories are valid names, but must not
    // enter the regular manifest, whose relative() additionally forbids .git.
    if path.is_empty()
        || path.len() > 640
        || path.contains(['\\', ':', '\u{fffd}'])
        || path.chars().any(char::is_control)
        || path
            .split('/')
            .any(|p| p.is_empty() || p == "." || p == "..")
    {
        return Err(Error::Invalid("ZIP 内の相対パスが不正です"));
    }
    let ignored = path.split('/').any(|p| {
        [
            ".git",
            ".svn",
            ".genzu",
            "node_modules",
            "target",
            "__macosx",
            ".ds_store",
        ]
        .iter()
        .any(|x| p.eq_ignore_ascii_case(x))
    });
    if !ignored {
        relative(path)?;
    }
    Ok((path, ignored))
}

fn supports_text(path: &str) -> bool {
    let basename = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    if matches!(
        basename.as_str(),
        "dockerfile"
            | "makefile"
            | "gemfile"
            | "rakefile"
            | "jenkinsfile"
            | "procfile"
            | "go.mod"
            | "go.work"
    ) || basename.starts_with("dockerfile.")
    {
        return true;
    }
    path.rsplit('/')
        .next()
        .and_then(|base| base.rsplit_once('.'))
        .is_some_and(|(_, ext)| {
            [
                "java",
                "cs",
                "ts",
                "tsx",
                "js",
                "mjs",
                "cjs",
                "jsx",
                "vue",
                "jsp",
                "jspx",
                "xml",
                "html",
                "json",
                "yaml",
                "yml",
                "properties",
                "sql",
                "ddl",
                "md",
                "txt",
                "rs",
                "go",
                "py",
                "rb",
                "php",
                "kt",
                "scala",
                "groovy",
                "sh",
                "ksh",
                "job",
                "bat",
                "ps1",
                "toml",
                "ini",
                "cfg",
                "vb",
                "c",
                "cpp",
                "h",
                "hpp",
                "css",
                "gradle",
                "kts",
                "mod",
                "sln",
                "csproj",
                "fsproj",
                "vbproj",
                "tf",
                "graphql",
                "proto",
            ]
            .iter()
            .any(|allowed| ext.eq_ignore_ascii_case(allowed))
        })
}

pub fn decode_zip(source_set_id: &str, bytes: &[u8], cp932: bool) -> Result<Import> {
    slug(source_set_id)?;
    if bytes.len() > MAX_ARCHIVE_BYTES {
        return Err(TOO_MUCH);
    }
    if !bytes.starts_with(b"PK\x03\x04") {
        // Reject executable/self-extracting and empty archives; never run archive content.
        return Err(CORRUPT);
    }
    let count = declared_file_count(bytes)?;
    let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(|_| CORRUPT)?;
    if archive.offset() != 0 || archive.len() != count {
        return Err(Error::Invalid(
            "ZIP 内のファイル名または構造が重複しています",
        ));
    }

    let mut files = Vec::new();
    let mut excluded = Vec::new();
    let mut names = BTreeSet::new();
    let mut expanded_bytes = 0usize;
    let mut indexed_bytes = 0usize;
    let mut external_documents = 0usize;

    for i in 0..archive.len() {
        let raw = archive.by_index_raw(i).map_err(|_| CORRUPT)?;
        let directory = raw.is_dir();
        // Honor standard UTF-8/Unicode metadata. An unflagged legacy non-ASCII
        // filename must be explicitly decoded (or rejected), never displayed as mojibake.
        let legacy;
        let name = if std::str::from_utf8(raw.name_raw()).ok() == Some(raw.name()) {
            raw.name()
        } else if cp932 {
            legacy = SHIFT_JIS
                .decode_without_bom_handling_and_without_replacement(raw.name_raw())
                .ok_or(Error::Invalid(
                    "ZIP 内のファイル名が Windows-31J として読み取れません",
                ))?;
            legacy.as_ref()
        } else {
            return Err(Error::Invalid("ZIP 内に UTF-8 でないファイル名があります"));
        };
        let (path, ignored) = path_info(name, directory)?;
        let relative_path = path.to_owned();
        if !names.insert(relative_path.clone()) {
            return Err(Error::Invalid("ZIP 内に同じ相対パスがあります"));
        }
        if raw.encrypted() {
            return Err(Error::Invalid("暗号化された ZIP は取込対象外です"));
        }
        if raw.is_symlink()
            || raw.unix_mode().is_some_and(|m| {
                !matches!(m & 0o170000, 0 | 0o100000 | 0o040000)
                    || (m & 0o170000 == 0o040000 && !directory)
            })
        {
            return Err(Error::Invalid(
                "ZIP 内のリンク・特殊ファイルは取込対象外です",
            ));
        }
        if ignored || directory {
            continue;
        }

        let mut skip = |reason| -> Result<()> {
            if excluded.len() >= MAX_FILES {
                return Err(TOO_MUCH);
            }
            excluded.push(ExcludedFile {
                source_set_id: source_set_id.to_owned(),
                relative_path: relative_path.clone(),
                reason,
            });
            Ok(())
        };
        let is_document = supports_document(&relative_path);
        if (!supports_text(&relative_path) && !is_document)
            || !matches!(
                raw.compression(),
                CompressionMethod::Stored | CompressionMethod::Deflated
            )
        {
            skip(ExclusionReason::Unsupported)?;
            continue;
        }
        if raw.size() > MAX_FILE_BYTES as u64 {
            skip(ExclusionReason::TooLarge)?;
            continue;
        }
        let size = raw.size() as usize;
        drop(raw);
        let remaining = MAX_SOURCE_BYTES - expanded_bytes;
        if size > remaining {
            return Err(TOO_MUCH);
        }
        // Do not trust the central-directory size. Read through the decoder with an
        // absolute output bound; read_to_end also checks ZIP integrity at EOF.
        let limit = remaining.min(MAX_FILE_BYTES);
        let mut entry = archive
            .by_index(i)
            .map_err(|_| CORRUPT)?
            .take(limit as u64 + 1);
        let mut original = Vec::with_capacity(size);
        entry.read_to_end(&mut original).map_err(|_| CORRUPT)?;
        if original.len() > limit || original.len() != size {
            return Err(CORRUPT);
        }
        expanded_bytes += original.len();
        if is_document {
            let suffix = relative_path.rsplit_once('.').map_or("", |(_, ext)| ext);
            if suffix.eq_ignore_ascii_case("pdf")
                || suffix.eq_ignore_ascii_case("doc") && original.starts_with(b"\xd0\xcf")
            {
                external_documents += 1;
                if external_documents > 16 {
                    skip(ExclusionReason::TooLarge)?;
                    continue;
                }
            }
            match document_extract::extract_for_import(source_set_id, &relative_path, &original) {
                Ok(file) => {
                    indexed_bytes += file.text.len();
                    if indexed_bytes > MAX_SOURCE_BYTES || files.len() >= MAX_FILES {
                        return Err(TOO_MUCH);
                    }
                    files.push(file);
                }
                Err(error) => skip(document_extract::exclusion_reason(error))?,
            }
            continue;
        }
        if original.contains(&0) {
            skip(ExclusionReason::Binary)?;
            continue;
        }
        let (text, encoding) = match std::str::from_utf8(&original) {
            Ok(text) => (text.to_owned(), "utf-8"),
            Err(_) if cp932 => {
                match SHIFT_JIS.decode_without_bom_handling_and_without_replacement(&original) {
                    Some(text) => (text.into_owned(), "windows-31j"),
                    None => {
                        skip(ExclusionReason::NonUtf8OrUnreadable)?;
                        continue;
                    }
                }
            }
            Err(_) => {
                skip(ExclusionReason::NonUtf8OrUnreadable)?;
                continue;
            }
        };
        if text.len() > MAX_FILE_BYTES {
            skip(ExclusionReason::TooLarge)?;
            continue;
        }
        indexed_bytes += text.len();
        if indexed_bytes > MAX_SOURCE_BYTES || files.len() >= MAX_FILES {
            return Err(TOO_MUCH);
        }
        files.push(InputFile {
            source_set_id: source_set_id.to_owned(),
            relative_path,
            text,
            archive_origin: Some(ArchiveOrigin {
                encoding: encoding.to_owned(),
                original_sha256: digest(&original),
            }),
        });
    }
    if files.is_empty() {
        return Err(Error::Invalid("索引できる資料が ZIP 内にありません"));
    }
    Ok(Import {
        files,
        excluded: Some(excluded),
        vcs_origins: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::{ZipWriter, write::SimpleFileOptions};

    #[test]
    fn verify_encoding_and_original_hash() {
        let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        archive.start_file("app/main.rs", options).unwrap();
        archive.write_all(b"fn main() {}\n").unwrap();
        archive.start_file("仕様/東京.txt", options).unwrap();
        let (raw, _, had_errors) = SHIFT_JIS.encode("出荷保留\r\n");
        assert!(!had_errors);
        archive.write_all(raw.as_ref()).unwrap();
        let bytes = archive.finish().unwrap().into_inner();

        let utf8 = decode_zip("mixed", &bytes, false).unwrap();
        assert_eq!(utf8.files.len(), 1);
        let excluded = utf8.excluded.unwrap();
        assert_eq!(excluded[0].relative_path, "仕様/東京.txt");
        assert_eq!(excluded[0].reason, ExclusionReason::NonUtf8OrUnreadable);
        let cp932 = decode_zip("mixed", &bytes, true).unwrap();
        assert!(cp932.excluded.unwrap().is_empty());
        let source = cp932
            .files
            .iter()
            .find(|x| x.relative_path == "仕様/東京.txt")
            .unwrap();
        assert_eq!(source.text, "出荷保留\r\n");
        let origin = source.archive_origin.as_ref().unwrap();
        assert_eq!(origin.encoding, "windows-31j");
        assert_eq!(origin.original_sha256, digest(raw.as_ref()));
    }

    #[test]
    fn bounded_relative_paths_and_intake_filters() {
        assert_eq!(
            path_info("src/main.rs", false).unwrap(),
            ("src/main.rs", false)
        );
        assert_eq!(path_info("source/", true).unwrap(), ("source", false));
        assert_eq!(
            path_info("source/.git/config", false).unwrap(),
            ("source/.git/config", true)
        );
        assert!(path_info("/source.txt", false).is_err());
        assert!(path_info("folder//source.txt", false).is_err());
        assert!(supports_text("source/注文.JAVA"));
        for ext in ["mjs", "cjs", "ksh", "job", "ddl"] {
            assert!(supports_text(&format!("source/target.{ext}")));
        }
        assert!(!supports_text("source/帳票.xlsx"));
    }
}
