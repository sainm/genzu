//! Fixed-Snapshot literal search. SQLite is an immutable derived index, not evidence.
use crate::{
    Error, Hit, MAX_HITS, Repository, Result, Snapshot, digest, hash_id, preview, relative, slug,
};
use rusqlite::{Connection, OpenFlags, params};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};
use uuid::Uuid;

// Line IDs do not depend on which sources could be read when the index was made.
const LINE_BITS: u32 = 32;
const DB_LIMIT_PAGES: u32 = 65_536;

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct IndexedSearchRequest {
    pub query: String,
    pub limit: Option<usize>,
    pub cursor: Option<String>,
    pub source_set_id: Option<String>,
    pub path_prefix: Option<String>,
    pub extension: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexedSearchPage {
    pub snapshot_id: String,
    pub status: &'static str,
    pub hits: Vec<Hit>,
    /// Number of files in the fixed manifest, not the number searched by this request.
    pub indexed_count: usize,
    pub excluded_count: Option<usize>,
    pub excluded_in_scope_count: Option<usize>,
    pub matched_scope_count: usize,
    pub searched_count: usize,
    pub unavailable_count: usize,
    pub coverage: &'static str,
    pub truncated: bool,
    pub next_cursor: Option<String>,
}

#[derive(Serialize)]
struct Filter<'a> {
    source_set_id: Option<&'a str>,
    path_prefix: Option<&'a str>,
    extension: Option<String>,
}

impl Filter<'_> {
    fn accepts(&self, source_set_id: &str, path: &str) -> bool {
        self.source_set_id.is_none_or(|v| v == source_set_id)
            && self.path_prefix.is_none_or(|v| path.starts_with(v))
            && self.extension.as_ref().is_none_or(|v| {
                Path::new(path)
                    .extension()
                    .and_then(|x| x.to_str())
                    .is_some_and(|x| x.eq_ignore_ascii_case(v))
            })
    }
}

struct Store {
    connection: Option<Connection>,
    temporary_path: Option<PathBuf>,
}
impl Store {
    fn open(path: &Path, temporary_path: Option<PathBuf>, snapshot_id: &str) -> Result<Self> {
        let recon = (|| {
            let connection = Connection::open_with_flags(
                path,
                OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
            )
            .map_err(db_error)?;
            let id: String = connection
                .query_row("SELECT snapshot_id FROM identity", [], |r| r.get(0))
                .map_err(db_error)?;
            if id != snapshot_id {
                return Err(Error::Unavailable);
            }
            Ok(connection)
        })();
        match recon {
            Ok(connection) => Ok(Self {
                connection: Some(connection),
                temporary_path,
            }),
            Err(e) => {
                if let Some(p) = temporary_path {
                    let _ = fs::remove_file(p);
                }
                Err(e)
            }
        }
    }

    fn connection(&self) -> Result<&Connection> {
        self.connection.as_ref().ok_or(Error::Unavailable)
    }
}
impl Drop for Store {
    fn drop(&mut self) {
        drop(self.connection.take());
        if let Some(p) = self.temporary_path.take() {
            let _ = fs::remove_file(p);
        }
    }
}

fn db_error(_: rusqlite::Error) -> Error {
    Error::Unavailable
}

fn blob_signature(path: &Path, expected_len: usize) -> Option<String> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.file_type().is_file() || meta.len() != expected_len as u64 {
        return None;
    }
    let modified = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // ctime also catches same-length edits where an original mtime has been restored.
        Some(format!(
            "unix:{}:{}:{}:{}:{}",
            meta.dev(),
            meta.ino(),
            modified.as_nanos(),
            meta.ctime(),
            meta.ctime_nsec()
        ))
    }
    #[cfg(not(unix))]
    {
        Some(format!("other:{}", modified.as_nanos()))
    }
}

fn row_id(file: usize, line: usize) -> i64 {
    ((file as i64) << LINE_BITS) | line as i64
}

fn signatures(db: &Connection) -> Result<BTreeMap<i64, String>> {
    let mut s = db
        .prepare("SELECT ordinal, signature FROM indexed_file")
        .map_err(db_error)?;
    s.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .map_err(db_error)?
        .collect::<rusqlite::Result<BTreeMap<_, _>>>()
        .map_err(db_error)
}

/// Quoting FTS phrases as a value keeps a literal operator-like search literal.
fn fts_phrase(query: &str) -> String {
    format!("\"{}\"", query.replace('"', "\"\""))
}

impl Repository {
    fn derived_index(&self, snapshot: &Snapshot, root: &Path, index_id: &str) -> Result<Store> {
        let dir = root.join("search-index-v1");
        fs::create_dir_all(&dir).map_err(|_| Error::Unavailable)?;
        let index = dir.join(format!("{index_id}.sqlite"));
        match fs::symlink_metadata(&index) {
            Ok(_) => return Store::open(&index, None, index_id),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(_) => return Err(Error::Unavailable),
        }

        let tmp = dir.join(format!(".{}.sqlite", Uuid::new_v4()));
        let building = (|| {
            let mut opts = OpenOptions::new();
            opts.create_new(true).write(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            drop(opts.open(&tmp).map_err(|_| Error::Unavailable)?);
            let mut db = Connection::open_with_flags(
                &tmp,
                OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
            )
            .map_err(db_error)?;
            // The private staging file is promoted only after the transaction and flush.
            db.execute_batch(&format!(
                "PRAGMA journal_mode=OFF; PRAGMA max_page_count={DB_LIMIT_PAGES};
                 CREATE TABLE identity(snapshot_id TEXT NOT NULL);
                 CREATE TABLE indexed_file(ordinal INTEGER PRIMARY KEY, signature TEXT NOT NULL);
                 CREATE TABLE line(id INTEGER PRIMARY KEY, source INTEGER NOT NULL, body TEXT NOT NULL);
                 CREATE VIRTUAL TABLE line_fts USING fts5(body, content='line', content_rowid='id', tokenize='trigram case_sensitive 1');"
            )).map_err(db_error)?;
            let transaction = db.transaction().map_err(db_error)?;
            transaction
                .execute("INSERT INTO identity VALUES (?1)", [index_id])
                .map_err(db_error)?;
            let mut complete = true;
            {
                let mut bind_file = transaction
                    .prepare("INSERT INTO indexed_file VALUES (?1,?2)")
                    .map_err(db_error)?;
                let mut bind_line = transaction
                    .prepare("INSERT INTO line VALUES (?1,?2,?3)")
                    .map_err(db_error)?;
                let mut bind_fts = transaction
                    .prepare("INSERT INTO line_fts(rowid,body) VALUES (?1,?2)")
                    .map_err(db_error)?;
                for (ordinal, file) in snapshot.files.iter().enumerate() {
                    let blob = root.join("blobs").join(&file.content_hash);
                    let Some(sig) = blob_signature(&blob, file.bytes) else {
                        complete = false;
                        continue;
                    };
                    let body = match self.content(&snapshot.project_id, file) {
                        Ok(body) => body,
                        Err(Error::Unavailable) => {
                            complete = false;
                            continue;
                        }
                        Err(e) => return Err(e),
                    };
                    if blob_signature(&blob, file.bytes).as_ref() != Some(&sig) {
                        complete = false;
                        continue;
                    }
                    bind_file
                        .execute(params![ordinal as i64, sig])
                        .map_err(db_error)?;
                    let projected = file
                        .archive_origin
                        .as_ref()
                        .is_some_and(|x| crate::document_extract::is_projected(&x.encoding));
                    for (i, raw) in body.lines().enumerate() {
                        let line = if projected {
                            crate::document_extract::split_line(raw)
                                .map(|(_, body)| body)
                                .ok_or(Error::Unavailable)?
                        } else {
                            raw
                        };
                        let id = row_id(ordinal, i + 1);
                        bind_line
                            .execute(params![id, ordinal as i64, line])
                            .map_err(db_error)?;
                        // There cannot be a >=3 character match on a shorter line.
                        if line.chars().take(3).count() == 3 {
                            bind_fts.execute(params![id, line]).map_err(db_error)?;
                        }
                    }
                }
            }
            transaction.commit().map_err(db_error)?;
            drop(db);
            OpenOptions::new()
                .write(true)
                .open(&tmp)
                .and_then(|f| f.sync_all())
                .map_err(|_| Error::Unavailable)?;
            Ok(complete)
        })();
        match building {
            Ok(true) => {
                let linked = fs::hard_link(&tmp, &index);
                let _ = fs::remove_file(&tmp);
                if linked
                    .as_ref()
                    .is_err_and(|e| e.kind() != io::ErrorKind::AlreadyExists)
                {
                    return Err(Error::Unavailable);
                }
                Store::open(&index, None, index_id)
            }
            // Never save an incomplete index permanently. Another query can recover a restored blob.
            Ok(false) => Store::open(&tmp, Some(tmp.clone()), index_id),
            Err(e) => {
                let _ = fs::remove_file(&tmp);
                Err(e)
            }
        }
    }

    pub fn indexed_search(
        &self,
        project: &str,
        snapshot_id: &str,
        req: IndexedSearchRequest,
    ) -> Result<IndexedSearchPage> {
        self.search_index_in(project, self.snapshot(project, snapshot_id)?, req, None)
    }

    pub fn run_indexed_search(
        &self,
        project: &str,
        run_id: &str,
        req: IndexedSearchRequest,
    ) -> Result<IndexedSearchPage> {
        let snapshot = self.run_projection(project, run_id, req.source_set_id.as_deref())?;
        self.search_index_in(project, snapshot, req, Some(run_id))
    }

    fn search_index_in(
        &self,
        project: &str,
        snap: Snapshot,
        req: IndexedSearchRequest,
        run_id: Option<&str>,
    ) -> Result<IndexedSearchPage> {
        let q = req.query.trim();
        let limit = req.limit.unwrap_or(20);
        if q.is_empty()
            || q.len() > 300
            || q.chars().any(char::is_control)
            || !(1..=MAX_HITS).contains(&limit)
        {
            return Err(Error::Invalid("検索語または件数が範囲外です"));
        }
        if let Some(v) = &req.source_set_id {
            slug(v)?;
        }
        if let Some(v) = &req.path_prefix {
            relative(v.strip_suffix('/').unwrap_or(v))?;
        }
        let extension = req
            .extension
            .as_deref()
            .map(|v| v.strip_prefix('.').unwrap_or(v));
        if extension.is_some_and(|v| {
            v.is_empty() || v.len() > 16 || !v.bytes().all(|b| b.is_ascii_alphanumeric())
        }) {
            return Err(Error::Invalid("拡張子の形式が不正です"));
        }
        let filter = Filter {
            source_set_id: req.source_set_id.as_deref(),
            path_prefix: req.path_prefix.as_deref(),
            extension: extension.map(str::to_ascii_lowercase),
        };

        // Ordinals in a projected manifest may differ from whole-Snapshot
        // ordinals. Share an index only when the exact manifest matches.
        let index_id = if run_id.is_some() {
            snap.manifest_hash()?
        } else {
            snap.snapshot_id.clone()
        };
        let root = self.project(project)?;
        let store = self.derived_index(&snap, &root, &index_id)?;
        let db = store.connection()?;
        let signatures = signatures(db)?;
        let mut available = Vec::new();
        let mut matched_scope_count = 0;
        for (ordinal, file) in snap.files.iter().enumerate() {
            if !filter.accepts(&file.source_set_id, &file.relative_path) {
                continue;
            }
            matched_scope_count += 1;
            if let Some(saved) = signatures.get(&(ordinal as i64)) {
                let blob = root.join("blobs").join(&file.content_hash);
                if let Some(actual) = blob_signature(&blob, file.bytes)
                    && (&actual == saved || self.content(project, file).is_ok())
                {
                    available.push(ordinal);
                }
            }
        }
        let searched_count = available.len();
        let unavailable_count = matched_scope_count - searched_count;
        if matched_scope_count > 0 && searched_count == 0 {
            return Err(Error::Unavailable);
        }

        let excluded_count = snap.excluded.as_ref().map(Vec::len);
        let excluded_in_scope_count = snap.excluded.as_ref().map(|files| {
            files
                .iter()
                .filter(|x| filter.accepts(&x.source_set_id, &x.relative_path))
                .count()
        });
        let partial = unavailable_count > 0 || excluded_in_scope_count.unwrap_or(0) > 0;
        let coverage = if partial {
            "partial"
        } else if excluded_count.is_none() {
            "unknown"
        } else {
            "complete"
        };
        let cursor_scope = match run_id {
            Some(id) => digest(format!(
                "genzu.run.page.v1:{}:{id}:{index_id}",
                snap.snapshot_id
            )),
            None => snap.snapshot_id.clone(),
        };
        let canonical = serde_json::to_vec(&(
            "genzu.index.page.v1",
            project,
            &cursor_scope,
            q,
            filter,
            &available,
        ))
        .map_err(|_| Error::Unavailable)?;
        let cursor_key = digest(canonical);
        let after = match req.cursor.as_deref() {
            None => 0,
            Some(x) => {
                let (key, row) = x
                    .split_once(':')
                    .ok_or(Error::Invalid("検索カーソルが不正です"))?;
                if key != cursor_key || hash_id(key).is_err() || row.len() > 20 {
                    return Err(Error::Invalid(
                        "検索カーソルは現在の固定版・条件・範囲と一致しません",
                    ));
                }
                row.parse::<i64>()
                    .ok()
                    .filter(|r| *r > 0)
                    .ok_or(Error::Invalid("検索カーソルが不正です"))?
            }
        };

        db.execute_batch("CREATE TEMP TABLE eligible(source INTEGER PRIMARY KEY);")
            .map_err(db_error)?;
        {
            let mut stmt = db
                .prepare("INSERT INTO eligible VALUES (?1)")
                .map_err(db_error)?;
            for ordinal in available {
                stmt.execute([ordinal as i64]).map_err(db_error)?;
            }
        }
        let fts = q.chars().take(3).count() == 3;
        let (sql, qualifier) = if fts {
            ("SELECT l.id,l.source,l.body FROM line_fts JOIN line l ON l.id=line_fts.rowid
              JOIN eligible e ON e.source=l.source
              WHERE line_fts.rowid > ?1 AND instr(l.body,?2)>0 AND line_fts MATCH ?3 ORDER BY line_fts.rowid LIMIT ?4",
             fts_phrase(q))
        } else {
            (
                "SELECT l.id,l.source,l.body FROM line l JOIN eligible e ON e.source=l.source
              WHERE l.id > ?1 AND instr(l.body,?2)>0 AND ?3='' ORDER BY l.id LIMIT ?4",
                String::new(),
            )
        };
        let mut stmt = db.prepare(sql).map_err(db_error)?;
        let mut rows = stmt
            .query(params![after, q, qualifier, (limit + 1) as i64])
            .map_err(db_error)?;
        let mut hits = Vec::with_capacity(limit);
        let mut last = 0i64;
        let mut truncated = false;
        while let Some(row) = rows.next().map_err(db_error)? {
            if hits.len() == limit {
                truncated = true;
                break;
            }
            last = row.get(0).map_err(db_error)?;
            let ordinal = usize::try_from(row.get::<_, i64>(1).map_err(db_error)?)
                .map_err(|_| Error::Unavailable)?;
            let line = (last & 0xffff_ffff) as usize;
            let file = snap.files.get(ordinal).ok_or(Error::Unavailable)?;
            if last != row_id(ordinal, line) || !(1..=file.lines).contains(&line) {
                return Err(Error::Unavailable);
            }
            let body = row
                .get_ref(2)
                .map_err(db_error)?
                .as_str()
                .map_err(|_| Error::Unavailable)?;
            hits.push(Hit {
                file: file.clone(),
                line,
                excerpt: preview(body, q),
            });
        }
        let status = if !hits.is_empty() {
            "matched"
        } else if partial {
            "incomplete"
        } else {
            "no_match"
        };
        Ok(IndexedSearchPage {
            snapshot_id: snap.snapshot_id,
            status,
            hits,
            indexed_count: snap.files.len(),
            excluded_count,
            excluded_in_scope_count,
            matched_scope_count,
            searched_count,
            unavailable_count,
            coverage,
            truncated,
            next_cursor: truncated.then(|| format!("{cursor_key}:{last}")),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ExcludedFile, ExclusionReason, Import, InputFile};

    fn f(group: &str, path: &str, body: &str) -> InputFile {
        InputFile {
            source_set_id: group.into(),
            relative_path: path.into(),
            text: body.into(),
            archive_origin: None,
        }
    }

    fn query(q: &str) -> IndexedSearchRequest {
        IndexedSearchRequest {
            query: q.into(),
            limit: None,
            cursor: None,
            source_set_id: None,
            path_prefix: None,
            extension: None,
        }
    }

    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            Self(std::env::temp_dir().join(format!("genzu-index-{}", Uuid::new_v4())))
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn unicode_phrase_case_filters_cursor_and_restart() {
        let temp = Temp::new();
        let repo = Repository::open(temp.0.clone()).unwrap();
        let s = repo
            .import(
                "project",
                Import {
                    vcs_origins: Vec::new(),
                    files: vec![
                        f(
                            "app",
                            "src/a.java",
                            "納品未定\r\n納品 確認\nABC\nfoo \"bar\" AND tag\n",
                        ),
                        f("app", "test/b.Java", "納品\nabc\n"),
                        f("spec", "doc/a.xlsx", "納品を計上\n"),
                    ],
                    excluded: Some(vec![ExcludedFile {
                        source_set_id: "reference".into(),
                        relative_path: "unreadable.xlsx".into(),
                        reason: ExclusionReason::Unsupported,
                    }]),
                },
            )
            .unwrap();
        let id = &s.snapshot_id;
        let first = repo
            .indexed_search(
                "project",
                id,
                IndexedSearchRequest {
                    limit: Some(1),
                    ..query("納品")
                },
            )
            .unwrap();
        assert_eq!(first.hits.iter().map(|h| h.line).collect::<Vec<_>>(), [1]);
        assert_eq!(first.coverage, "partial");
        assert_eq!(first.excluded_in_scope_count, Some(1));
        let db = temp
            .0
            .join("project")
            .join("search-index-v1")
            .join(format!("{id}.sqlite"));
        assert!(db.is_file());
        let updated = fs::metadata(&db).unwrap().modified().unwrap();
        let repo = Repository::open(temp.0.clone()).unwrap();
        let next = repo
            .indexed_search(
                "project",
                id,
                IndexedSearchRequest {
                    cursor: first.next_cursor.clone(),
                    ..query("納品")
                },
            )
            .unwrap();
        assert_eq!(
            next.hits.iter().map(|h| h.line).collect::<Vec<_>>(),
            [2, 1, 1]
        );
        assert_eq!(fs::metadata(&db).unwrap().modified().unwrap(), updated);
        assert!(matches!(
            repo.indexed_search(
                "project",
                id,
                IndexedSearchRequest {
                    cursor: first.next_cursor,
                    ..query("ABC")
                }
            ),
            Err(Error::Invalid(_))
        ));
        let filtered = repo
            .indexed_search(
                "project",
                id,
                IndexedSearchRequest {
                    source_set_id: Some("app".into()),
                    path_prefix: Some("src/".into()),
                    extension: Some(".JAVA".into()),
                    ..query("納品")
                },
            )
            .unwrap();
        assert_eq!(
            (
                filtered.coverage,
                filtered.hits.len(),
                filtered.searched_count
            ),
            ("complete", 2, 1)
        );
        assert_eq!(
            repo.indexed_search("project", id, query("ABC"))
                .unwrap()
                .hits
                .len(),
            1
        );
        assert_eq!(
            repo.indexed_search("project", id, query("納品未定"))
                .unwrap()
                .hits
                .len(),
            1
        );
        assert_eq!(
            repo.indexed_search("project", id, query("\"bar\" AND"))
                .unwrap()
                .hits
                .len(),
            1
        );
        assert_eq!(
            repo.indexed_search("project", id, query("字"))
                .unwrap()
                .status,
            "incomplete"
        );
        assert!(matches!(
            repo.indexed_search("elsewhere", id, query("納品")),
            Err(Error::Missing)
        ));

        let changed = repo
            .import(
                "project",
                Import {
                    vcs_origins: Vec::new(),
                    files: vec![f("app", "src/a.java", "新しい内容")],
                    excluded: None,
                },
            )
            .unwrap();
        assert!(
            repo.indexed_search("project", &changed.snapshot_id, query("納品"))
                .unwrap()
                .hits
                .is_empty()
        );
        assert_eq!(
            repo.indexed_search("project", id, query("納品"))
                .unwrap()
                .hits
                .len(),
            4
        );
    }

    #[test]
    fn a_derived_index_cannot_hide_a_missing_or_changed_blob() {
        let temp = Temp::new();
        let repo = Repository::open(temp.0.clone()).unwrap();
        let s = repo
            .import(
                "project",
                Import {
                    vcs_origins: Vec::new(),
                    files: vec![f("source", "a.txt", "既存"), f("source", "b.txt", "別件")],
                    excluded: Some(vec![]),
                },
            )
            .unwrap();
        let id = &s.snapshot_id;
        let blob = temp
            .0
            .join("project")
            .join("blobs")
            .join(&s.files[0].content_hash);
        let path = temp
            .0
            .join("project")
            .join("search-index-v1")
            .join(format!("{id}.sqlite"));
        fs::remove_file(&blob).unwrap();
        // No index exists yet and an incomplete build is not promoted.
        let cold = repo.indexed_search("project", id, query("既存")).unwrap();
        assert_eq!((cold.status, cold.unavailable_count), ("incomplete", 1));
        assert!(!path.exists());
        fs::write(&blob, "既存").unwrap();
        assert_eq!(
            repo.indexed_search("project", id, query("既存"))
                .unwrap()
                .status,
            "matched"
        );
        assert!(path.exists());
        fs::write(&blob, "異常").unwrap(); // Same byte length; signature change triggers full hash verification.
        let warm = repo.indexed_search("project", id, query("既存")).unwrap();
        assert_eq!((warm.status, warm.unavailable_count), ("incomplete", 1));
        assert!(matches!(
            repo.indexed_search(
                "project",
                id,
                IndexedSearchRequest {
                    path_prefix: Some("a.txt".into()),
                    ..query("既存")
                }
            ),
            Err(Error::Unavailable)
        ));
    }

    #[test]
    fn projected_document_search_uses_display_text_not_locator_metadata() {
        let temp = Temp::new();
        let repo = Repository::open(temp.0.clone()).unwrap();
        let mut projected = f(
            "spec",
            "screen.xls",
            "@loc\t{\"kind\":\"cell\",\"sheet\":\"CriticalLocatorOnly\",\"cell\":\"B5\"}\t入力制御\n",
        );
        projected.archive_origin = Some(crate::ArchiveOrigin {
            encoding: "xls-cells-v1".into(),
            original_sha256: digest("synthetic original bytes"),
        });
        let s = repo
            .import(
                "project",
                Import {
                    vcs_origins: Vec::new(),
                    files: vec![projected],
                    excluded: Some(vec![]),
                },
            )
            .unwrap();
        let page = repo
            .indexed_search("project", &s.snapshot_id, query("入力制御"))
            .unwrap();
        assert_eq!(page.hits[0].excerpt, "入力制御");
        assert_eq!(page.hits[0].line, 1);
        assert_eq!(
            repo.indexed_search("project", &s.snapshot_id, query("CriticalLocatorOnly"))
                .unwrap()
                .status,
            "no_match"
        );
    }

    #[test]
    fn indexed_search_measures_a_synthetic_3200_file_snapshot() {
        let temp = Temp::new();
        let repo = Repository::open(temp.0.clone()).unwrap();
        let files = (0..3200)
            .map(|n| {
                f(
                    "application",
                    &format!("src/{n:04}.txt"),
                    &format!(
                        "module {n:04}\n common data\n処理中\n{}\n",
                        "repeat ".repeat(110)
                    ),
                )
            })
            .collect();
        let s = repo
            .import(
                "project",
                Import {
                    vcs_origins: Vec::new(),
                    files,
                    excluded: Some(vec![]),
                },
            )
            .unwrap();
        let cold = std::time::Instant::now();
        let page = repo
            .indexed_search("project", &s.snapshot_id, query("module 3199"))
            .unwrap();
        let cold_elapsed = cold.elapsed();
        assert_eq!(page.hits.len(), 1);
        assert_eq!(page.searched_count, 3200);
        let warm = std::time::Instant::now();
        let next = repo
            .indexed_search("project", &s.snapshot_id, query("処理"))
            .unwrap();
        assert!(next.truncated);
        eprintln!(
            "Indexed 3200 synthetic files: first build+search {cold_elapsed:?}; warm short-Unicode search {:?}",
            warm.elapsed()
        );
    }
}
