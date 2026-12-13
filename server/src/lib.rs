pub mod archive;
pub mod business_graph;
pub mod claim_evidence;
pub mod coverage;
mod delivery;
pub mod discovery;
pub mod document_extract;
pub mod evaluation;
pub mod generation;
pub mod handoff;
pub mod investigation;
pub mod project_profile;
mod quality;
pub mod restoration;
pub mod search_index;
pub mod structure;
pub mod vcs;
pub mod workflow;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

pub const MAX_FILES: usize = 8_000;
pub const MAX_FILE_BYTES: usize = 1024 * 1024;
pub const MAX_SOURCE_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_LINES: usize = 100;
pub const MAX_HITS: usize = 50;

pub fn digest(data: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(data.as_ref()))
}

#[derive(Debug)]
pub enum Error {
    Invalid(&'static str),
    Missing,
    Conflict,
    Unavailable,
}
pub type Result<T> = std::result::Result<T, Error>;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Import {
    pub files: Vec<InputFile>,
    #[serde(default)]
    pub excluded: Option<Vec<ExcludedFile>>,
    #[serde(default)]
    pub vcs_origins: Vec<VcsOrigin>,
}
/// A user-declared revision of the imported files, not a remote attestation.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VcsOrigin {
    pub source_set_id: String,
    pub system: VcsSystem,
    pub revision: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_from: Option<vcs::ResolvedFrom>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum VcsSystem {
    Git,
    Svn,
}

impl VcsOrigin {
    /// Branch and revision can be exported; the repository URL stays local.
    pub fn resolved_receipt(&self) -> Option<serde_json::Value> {
        self.resolved_from.as_ref().map(|origin| {
            serde_json::json!({
                "sourceSetId":self.source_set_id, "system":self.system,
                "revision":self.revision, "branch":origin.branch,
            })
        })
    }

    pub(crate) fn normalize(&mut self) -> Result<()> {
        slug(&self.source_set_id)?;
        match self.system {
            VcsSystem::Git
                if matches!(self.revision.len(), 40 | 64)
                    && self.revision.bytes().all(|b| b.is_ascii_hexdigit()) =>
            {
                self.revision.make_ascii_lowercase();
            }
            VcsSystem::Svn
                if self.revision.len() <= 19
                    && !self.revision.is_empty()
                    && self.revision.bytes().all(|b| b.is_ascii_digit()) =>
            {
                self.revision = self
                    .revision
                    .parse::<i64>()
                    .map_err(|_| Error::Invalid("SVN リビジョンが範囲外です"))?
                    .to_string();
            }
            _ => {
                return Err(Error::Invalid(
                    "Git の完全なコミット ID、または SVN の数値リビジョンを指定してください",
                ));
            }
        }
        Ok(())
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, Eq, PartialEq, Ord, PartialOrd)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExcludedFile {
    pub source_set_id: String,
    pub relative_path: String,
    pub reason: ExclusionReason,
}
#[derive(Clone, Debug, Serialize, Deserialize, Eq, PartialEq, Ord, PartialOrd)]
#[serde(rename_all = "snake_case")]
pub enum ExclusionReason {
    Unsupported,
    NonUtf8OrUnreadable,
    TooLarge,
    Binary,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InputFile {
    pub source_set_id: String,
    pub relative_path: String,
    pub text: String,
    #[serde(default)]
    pub archive_origin: Option<ArchiveOrigin>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArchiveOrigin {
    pub encoding: String,
    pub original_sha256: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileMeta {
    pub source_id: String,
    pub source_set_id: String,
    pub relative_path: String,
    pub content_hash: String,
    pub bytes: usize,
    pub lines: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archive_origin: Option<ArchiveOrigin>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub snapshot_id: String,
    pub project_id: String,
    pub files: Vec<FileMeta>,
    // Absent for pre-receipt imports, not evidence that every selection was indexed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub excluded: Option<Vec<ExcludedFile>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub vcs_origins: Vec<VcsOrigin>,
}
impl Snapshot {
    fn manifest_hash(&self) -> Result<String> {
        if !self.vcs_origins.is_empty() {
            let canonical = serde_json::to_vec(&(
                "genzu.snapshot.v3",
                &self.project_id,
                &self.files,
                &self.excluded,
                &self.vcs_origins,
            ))
            .map_err(|_| Error::Unavailable)?;
            return Ok(digest(canonical));
        }
        let canonical = match &self.excluded {
            None => serde_json::to_vec(&("genzu.snapshot.v1", &self.project_id, &self.files)),
            Some(excluded) => {
                serde_json::to_vec(&("genzu.snapshot.v2", &self.project_id, &self.files, excluded))
            }
        }
        .map_err(|_| Error::Unavailable)?;
        Ok(digest(canonical))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReadRequest {
    pub source_id: String,
    pub start_line: usize,
    pub end_line: usize,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Evidence {
    pub evidence_id: String,
    pub snapshot_id: String,
    pub file: FileMeta,
    pub start_line: usize,
    pub end_line: usize,
    pub excerpt_hash: String,
    pub excerpt: String,
    /// Only present for server-extracted document inputs.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub document_lines: Vec<DocumentLine>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentLine {
    pub line: usize,
    pub locator: serde_json::Value,
    pub text: String,
}
impl DocumentLine {
    pub fn display_locator(&self) -> String {
        let l = &self.locator;
        match l.get("kind").and_then(|x| x.as_str()) {
            Some("cell") => format!(
                "{}!{}",
                l["sheet"].as_str().unwrap_or(""),
                l["cell"].as_str().unwrap_or("")
            ),
            Some("paragraph") => format!("段落 {}", l["paragraph"]),
            Some("page") => format!("ページ {}", l["page"]),
            _ => format!("抽出行 {}", self.line),
        }
    }
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SearchRequest {
    pub query: String,
    pub limit: Option<usize>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hit {
    pub file: FileMeta,
    pub line: usize,
    pub excerpt: String,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Search {
    pub snapshot_id: String,
    pub status: &'static str,
    pub hits: Vec<Hit>,
    pub indexed_count: usize,
    pub excluded_count: Option<usize>,
    pub truncated: bool,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewRun {
    pub snapshot_id: String,
    pub target: String,
    pub idempotency_key: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    pub run_id: String,
    pub project_id: String,
    pub state: String,
    pub input: NewRun,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub case_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub book_plan_revision: Option<String>,
}

#[derive(Clone)]
pub struct Repository {
    root: PathBuf,
    structure_cache: structure::Cache,
    logic_cache: investigation::Cache,
}
impl Repository {
    pub fn open(root: PathBuf) -> Result<Self> {
        fs::create_dir_all(&root).map_err(|_| Error::Unavailable)?;
        Ok(Self {
            root,
            structure_cache: Default::default(),
            logic_cache: Default::default(),
        })
    }

    fn project(&self, project: &str) -> Result<PathBuf> {
        slug(project)?;
        Ok(self.root.join(project))
    }

    pub fn import(&self, project: &str, input: Import) -> Result<Snapshot> {
        self.import_into(project, input, None)
    }

    fn import_into(
        &self,
        project: &str,
        input: Import,
        prior: Option<Snapshot>,
    ) -> Result<Snapshot> {
        let root = self.project(project)?;
        let (mut files, mut prior_excluded, mut vcs_origins) =
            prior.map_or_else(Default::default, |s| (s.files, s.excluded, s.vcs_origins));
        if input.files.is_empty() || input.files.len().saturating_add(files.len()) > MAX_FILES {
            return Err(Error::Invalid("ファイル数が範囲外です"));
        }
        let mut inventory = Vec::with_capacity(input.files.len());
        let mut keys: BTreeSet<_> = files
            .iter()
            .map(|f| (f.source_set_id.clone(), f.relative_path.clone()))
            .collect();
        let mut size = files.iter().map(|f| f.bytes).sum::<usize>();
        for f in input.files {
            slug(&f.source_set_id)?;
            relative(&f.relative_path)?;
            if f.text.len() > MAX_FILE_BYTES || f.text.contains('\0') {
                return Err(Error::Invalid("テキストの形式またはサイズが範囲外です"));
            }
            size += f.text.len();
            if size > MAX_SOURCE_BYTES {
                return Err(Error::Invalid("資料の合計サイズが上限を超えています"));
            }
            if !keys.insert((f.source_set_id.clone(), f.relative_path.clone())) {
                return Err(Error::Invalid("同一ソース群に同じパスがあります"));
            }
            if let Some(origin) = &f.archive_origin {
                hash_id(&origin.original_sha256)?;
                if !matches!(
                    origin.encoding.as_str(),
                    "utf-8"
                        | "windows-31j"
                        | "xls-cells-v1"
                        | "xlsx-cells-v1"
                        | "docx-paragraphs-v1"
                        | "rtf-paragraphs-v1"
                        | "doc-paragraphs-v1"
                        | "pdf-pages-v1"
                ) || (origin.encoding == "utf-8" && digest(&f.text) != origin.original_sha256)
                {
                    return Err(Error::Invalid(
                        "取込時の文字コードまたは原本ハッシュが不正です",
                    ));
                }
            }
            let meta = FileMeta {
                source_id: digest(format!("{}\0{}", f.source_set_id, f.relative_path)),
                source_set_id: f.source_set_id,
                relative_path: f.relative_path,
                content_hash: digest(&f.text),
                bytes: f.text.len(),
                lines: f.text.lines().count(),
                archive_origin: f.archive_origin,
            };
            inventory.push((meta, f.text));
        }
        let added_groups: BTreeSet<_> = inventory
            .iter()
            .map(|(f, _)| f.source_set_id.as_str())
            .collect();
        let mut tagged: BTreeSet<_> = vcs_origins
            .iter()
            .map(|v| v.source_set_id.clone())
            .collect();
        if input.vcs_origins.len() > added_groups.len() {
            return Err(Error::Invalid("バージョン管理情報が取込対象と一致しません"));
        }
        for mut origin in input.vcs_origins {
            origin.normalize()?;
            if !added_groups.contains(origin.source_set_id.as_str())
                || !tagged.insert(origin.source_set_id.clone())
            {
                return Err(Error::Invalid(
                    "バージョン管理情報のソース群が重複、または未取込です",
                ));
            }
            vcs_origins.push(origin);
        }
        vcs_origins.sort_unstable_by(|a, b| a.source_set_id.cmp(&b.source_set_id));
        files.extend(inventory.iter().map(|(f, _)| f.clone()));
        files.sort_unstable_by(|a, b| {
            (&a.source_set_id, &a.relative_path).cmp(&(&b.source_set_id, &b.relative_path))
        });
        let combined = if let Some(mut previous) = prior_excluded.take() {
            previous.extend(input.excluded.unwrap_or_default());
            Some(previous)
        } else {
            input.excluded
        };
        let excluded = if let Some(mut excluded) = combined {
            if excluded.len() > MAX_FILES {
                return Err(Error::Invalid("除外ファイル数が上限を超えています"));
            }
            let mut exclusion_keys = BTreeSet::new();
            for entry in &excluded {
                slug(&entry.source_set_id)?;
                relative(&entry.relative_path)?;
                let key = (entry.source_set_id.clone(), entry.relative_path.clone());
                if keys.contains(&key) || !exclusion_keys.insert(key) {
                    return Err(Error::Invalid("取込ファイルと除外記録が重複しています"));
                }
            }
            excluded.sort_unstable();
            Some(excluded)
        } else {
            None
        };
        let mut snapshot = Snapshot {
            snapshot_id: String::new(),
            project_id: project.to_owned(),
            files,
            excluded,
            vcs_origins,
        };
        snapshot.snapshot_id = snapshot.manifest_hash()?;
        // A snapshot is visible only after every content blob has been committed.
        for (meta, source) in inventory {
            write_once(
                &root.join("blobs").join(meta.content_hash),
                source.as_bytes(),
            )?;
        }
        write_json(
            &root.join("snapshots").join(&snapshot.snapshot_id),
            &snapshot,
        )?;
        Ok(snapshot)
    }

    pub fn extend_snapshot(
        &self,
        project: &str,
        id: &str,
        group: &str,
        added: Import,
    ) -> Result<Snapshot> {
        slug(group)?;
        let prior = self.snapshot(project, id)?;
        let exclusions = prior.excluded.as_ref().ok_or(Error::Invalid(
            "取込範囲の記録がない旧版には追加できません。元資料を再取込してください",
        ))?;
        if prior.files.iter().any(|f| f.source_set_id == group)
            || exclusions.iter().any(|f| f.source_set_id == group)
            || added.files.iter().any(|f| f.source_set_id != group)
            || added
                .excluded
                .iter()
                .flatten()
                .any(|f| f.source_set_id != group)
        {
            return Err(Error::Invalid(
                "ソース群を上書きしたり混在させたりできません",
            ));
        }
        self.import_into(project, added, Some(prior))
    }

    pub fn snapshot(&self, project: &str, id: &str) -> Result<Snapshot> {
        hash_id(id)?;
        let snap: Snapshot = read_json(&self.project(project)?.join("snapshots").join(id))?;
        if snap.project_id != project || snap.snapshot_id != id || snap.manifest_hash()? != id {
            return Err(Error::Unavailable);
        }
        Ok(snap)
    }

    pub fn snapshots(&self, project: &str) -> Result<Vec<String>> {
        let dir = self.project(project)?.join("snapshots");
        let entries = match fs::read_dir(dir) {
            Ok(x) => x,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(_) => return Err(Error::Unavailable),
        };
        let mut ids = Vec::new();
        for entry in entries {
            let f = entry.map_err(|_| Error::Unavailable)?;
            if let Ok(n) = f.file_name().into_string()
                && hash_id(&n).is_ok()
            {
                ids.push(n);
            }
        }
        ids.sort_unstable();
        Ok(ids)
    }

    fn content(&self, project: &str, f: &FileMeta) -> Result<String> {
        hash_id(&f.content_hash).map_err(|_| Error::Unavailable)?;
        let body = fs::read_to_string(self.project(project)?.join("blobs").join(&f.content_hash))
            .map_err(|_| Error::Unavailable)?;
        if body.len() != f.bytes || digest(&body) != f.content_hash {
            return Err(Error::Unavailable);
        }
        Ok(body)
    }

    /// Read-only projection. Keep the original Snapshot ID for evidence; never
    /// persist a projected manifest as an independent fixed version.
    pub fn run_snapshot(&self, project: &str, run_id: &str) -> Result<Snapshot> {
        self.run_projection(project, run_id, None)
    }

    fn run_projection(
        &self,
        project: &str,
        run_id: &str,
        requested_group: Option<&str>,
    ) -> Result<Snapshot> {
        let run = self.run(project, run_id)?;
        let mut snapshot = self.snapshot(project, &run.input.snapshot_id)?;
        if let Some(groups) = self.run_source_sets(project, run_id)? {
            if requested_group.is_some_and(|id| !groups.contains(id)) {
                return Err(Error::Invalid("この Run の対象資料群を指定してください"));
            }
            snapshot.files.retain(|f| groups.contains(&f.source_set_id));
            if let Some(excluded) = &mut snapshot.excluded {
                excluded.retain(|f| groups.contains(&f.source_set_id));
            }
            snapshot
                .vcs_origins
                .retain(|v| groups.contains(&v.source_set_id));
        }
        Ok(snapshot)
    }

    pub fn run_evidence(&self, project: &str, run_id: &str, req: ReadRequest) -> Result<Evidence> {
        self.quote_from(project, self.run_snapshot(project, run_id)?, req)
    }

    pub fn evidence(&self, project: &str, id: &str, req: ReadRequest) -> Result<Evidence> {
        self.quote_from(project, self.snapshot(project, id)?, req)
    }

    fn quote_from(&self, project: &str, snap: Snapshot, req: ReadRequest) -> Result<Evidence> {
        let file = snap
            .files
            .into_iter()
            .find(|f| f.source_id == req.source_id)
            .ok_or(Error::Missing)?;
        self.evidence_file(project, &snap.snapshot_id, file, req)
    }

    pub(crate) fn evidence_file(
        &self,
        project: &str,
        id: &str,
        file: FileMeta,
        req: ReadRequest,
    ) -> Result<Evidence> {
        hash_id(&req.source_id)?;
        if req.source_id != file.source_id
            || req.start_line == 0
            || req.end_line < req.start_line
            || req.end_line - req.start_line >= MAX_LINES
        {
            return Err(Error::Invalid("引用行の範囲が不正です"));
        }
        if req.end_line > file.lines {
            return Err(Error::Invalid("存在しない行が指定されています"));
        }
        let source = self.content(project, &file)?;
        let excerpt = source
            .lines()
            .skip(req.start_line - 1)
            .take(req.end_line - req.start_line + 1)
            .collect::<Vec<_>>()
            .join("\n");
        let excerpt_hash = digest(&excerpt);
        let evidence_id = digest(format!(
            "genzu.evidence.v1\0{id}\0{}\0{}\0{}\0{excerpt_hash}",
            file.source_id, req.start_line, req.end_line
        ));
        let document_lines = if file
            .archive_origin
            .as_ref()
            .is_some_and(|x| document_extract::is_projected(&x.encoding))
        {
            excerpt
                .lines()
                .enumerate()
                .filter_map(|(i, s)| {
                    let (raw, text) = document_extract::split_line(s)?;
                    Some(DocumentLine {
                        line: req.start_line + i,
                        locator: serde_json::from_str(raw).ok()?,
                        text: text.to_owned(),
                    })
                })
                .collect()
        } else {
            Vec::new()
        };
        Ok(Evidence {
            evidence_id,
            snapshot_id: id.into(),
            file,
            start_line: req.start_line,
            end_line: req.end_line,
            excerpt_hash,
            excerpt,
            document_lines,
        })
    }

    pub fn run_search(&self, project: &str, run_id: &str, req: SearchRequest) -> Result<Search> {
        self.search_in(project, self.run_snapshot(project, run_id)?, req)
    }

    pub fn search(&self, project: &str, id: &str, req: SearchRequest) -> Result<Search> {
        self.search_in(project, self.snapshot(project, id)?, req)
    }

    fn search_in(&self, project: &str, snap: Snapshot, req: SearchRequest) -> Result<Search> {
        let query = req.query.trim();
        let limit = req.limit.unwrap_or(20);
        if query.is_empty() || query.len() > 300 || !(1..=MAX_HITS).contains(&limit) {
            return Err(Error::Invalid("検索語または件数が範囲外です"));
        }
        let mut hits = Vec::new();
        let mut truncated = false;
        let indexed_count = snap.files.len();
        let excluded_count = snap.excluded.as_ref().map(Vec::len);
        'files: for file in snap.files {
            let body = self.content(project, &file)?;
            let projected = file
                .archive_origin
                .as_ref()
                .is_some_and(|o| document_extract::is_projected(&o.encoding));
            for (i, raw_line) in body.lines().enumerate() {
                let line = if projected {
                    document_extract::split_line(raw_line).map_or("", |(_, text)| text)
                } else {
                    raw_line
                };
                if line.contains(query) {
                    if hits.len() == limit {
                        truncated = true;
                        break 'files;
                    }
                    // Search is just a locator. Evidence comes from the separate full-line read.
                    hits.push(Hit {
                        file: file.clone(),
                        line: i + 1,
                        excerpt: preview(line, query),
                    });
                }
            }
        }
        Ok(Search {
            snapshot_id: snap.snapshot_id,
            status: if hits.is_empty() {
                "no_match"
            } else {
                "matched"
            },
            hits,
            indexed_count,
            excluded_count,
            truncated,
        })
    }

    pub fn create_run(&self, project: &str, input: NewRun) -> Result<Run> {
        slug(&input.idempotency_key)?;
        if input.target.trim().is_empty() || input.target.len() > 500 {
            return Err(Error::Invalid("調査対象が範囲外です"));
        }
        self.snapshot(project, &input.snapshot_id)?;
        let run_id = digest(format!(
            "genzu.run.v1\0{project}\0{}",
            input.idempotency_key
        ));
        let path = self.project(project)?.join("runs").join(&run_id);
        let run = Run {
            run_id,
            project_id: project.into(),
            state: "scope_frozen".into(),
            input,
            case_id: None,
            book_plan_revision: None,
        };
        write_json(&path, &run)?;
        Ok(run)
    }

    pub fn run(&self, project: &str, id: &str) -> Result<Run> {
        hash_id(id)?;
        let run: Run = read_json(&self.project(project)?.join("runs").join(id))?;
        if run.project_id != project || run.run_id != id {
            return Err(Error::Unavailable);
        }
        Ok(run)
    }
}

fn preview(line: &str, query: &str) -> String {
    let start = line.find(query).unwrap_or(0);
    let kept: String = line[start..].chars().take(280).collect();
    format!(
        "{}{}{}",
        if start > 0 { "…" } else { "" },
        kept,
        if kept.len() < line.len() - start {
            "…"
        } else {
            ""
        }
    )
}

fn slug(val: &str) -> Result<()> {
    if val.is_empty()
        || val.len() > 64
        || !val
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(Error::Invalid("識別子の形式が不正です"));
    }
    Ok(())
}
fn hash_id(val: &str) -> Result<()> {
    if val.len() != 64
        || !val
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(Error::Invalid("識別子の形式が不正です"));
    }
    Ok(())
}
fn relative(val: &str) -> Result<()> {
    if val.is_empty()
        || val.len() > 640
        || val.contains(['\\', ':'])
        || val.chars().any(char::is_control)
        || val
            .split('/')
            .any(|c| c.is_empty() || c == "." || c == ".." || c == ".git")
    {
        return Err(Error::Invalid("相対パスの形式が不正です"));
    }
    Ok(())
}
fn read_json<T: DeserializeOwned>(p: &Path) -> Result<T> {
    let b = fs::read(p).map_err(|e| {
        if e.kind() == io::ErrorKind::NotFound {
            Error::Missing
        } else {
            Error::Unavailable
        }
    })?;
    serde_json::from_slice(&b).map_err(|_| Error::Unavailable)
}
fn write_json(p: &Path, v: &impl Serialize) -> Result<()> {
    write_once(p, &serde_json::to_vec(v).map_err(|_| Error::Unavailable)?)
}
static TEMP: AtomicU64 = AtomicU64::new(0);
fn write_once(p: &Path, b: &[u8]) -> Result<()> {
    let dir = p.parent().ok_or(Error::Unavailable)?;
    fs::create_dir_all(dir).map_err(|_| Error::Unavailable)?;
    let tmp = dir.join(format!(
        ".tmp-{}-{}",
        std::process::id(),
        TEMP.fetch_add(1, Ordering::Relaxed)
    ));
    let res = (|| {
        let mut options = OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&tmp).map_err(|_| Error::Unavailable)?;
        file.write_all(b)
            .and_then(|_| file.sync_all())
            .map_err(|_| Error::Unavailable)?;
        drop(file);
        match fs::hard_link(&tmp, p) {
            Ok(_) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                let prior = fs::read(p).map_err(|_| Error::Unavailable)?;
                if prior == b {
                    Ok(())
                } else {
                    Err(Error::Conflict)
                }
            }
            Err(_) => Err(Error::Unavailable),
        }
    })();
    let _ = fs::remove_file(tmp);
    res
}
