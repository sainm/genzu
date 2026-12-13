//! Durable orchestration for one project design-book request. It never runs a model.
use crate::workflow::{Side, SourceRef, State, Statement, Status, Submit, Workflow};
use crate::{Error, FileMeta, Repository, Result, digest, slug};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

mod recovery;
pub use recovery::{FileDisposition, GenerationReview, RecoverUnits, Recovery, ResolveSources};

const FILES_PER_UNIT: usize = 24;
// Keep leases small even for full 8,000-source projects. The plan may assign
// one file to several chapters, with room for the closing units and amendments.
const MAX_UNITS: usize = 4096;
const MAX_UNIT_ROWS: usize = 48;
const MAX_ATTEMPTS: u32 = 8;
const LEASE: u64 = 20 * 60;
pub(crate) const MAX_BOOK_ROWS: usize = 10_000;
pub(crate) const MAX_BOOK_QUOTES: usize = 30_000;

#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StartGeneration {
    #[serde(default)]
    pub source_set_ids: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CompleteUnit {
    pub unit_id: String,
    pub lease_id: String,
    /// Supply either evidence-backed statements or a reason why work is blocked, never both.
    #[serde(default)]
    pub statements: Vec<Statement>,
    pub blocked_reason: Option<String>,
    /// Persist these rows without finishing the unit; the same lease can submit the next page.
    #[serde(default)]
    pub partial: bool,
}

/// Add a supported detail chapter inside an already authorized managed Run.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AddGenerationChapter {
    pub expected_revision: usize,
    pub idempotency_key: String,
    pub unit_id: String,
    pub lease_id: String,
    pub profile_id: String,
    pub reason: String,
    pub source_refs: Vec<SourceRef>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanAddition {
    pub revision: usize,
    pub discovered_in_unit_id: String,
    pub unit_id: String,
    pub profile_id: String,
    pub title: String,
    pub reason: String,
    pub source_refs: Vec<SourceRef>,
}

#[derive(Serialize, Deserialize)]
struct AdditionRecord {
    key: String,
    digest: String,
    addition: PlanAddition,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum UnitStatus {
    Pending,
    Leased,
    Completed,
    Blocked,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Planned,
    InProgress,
    ReadyToAssemble,
    Assembled,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Scope {
    pub source_set_ids: Vec<String>,
    pub indexed_count: usize,
    pub excluded_count: Option<usize>,
    pub unclassified_count: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Increment {
    pub base_run_id: String,
    pub base_revision: u64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IncrementResult {
    pub base_run_id: String,
    pub base_revision: u64,
    pub affected_files: usize,
    pub reused_units: usize,
    pub partial: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerationUnit {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub increment_kind: Option<String>,
    pub unit_id: String,
    pub title: String,
    pub profile_id: String,
    /// '*' means all applicable sections of the profile, not one row per template field.
    pub section_id: String,
    pub status: UnitStatus,
    pub source_ids: Vec<String>,
    pub source_paths: Vec<String>,
    pub attempts: u32,
    /// Explicit restarts survive resetting the per-lease attempt budget.
    #[serde(default)]
    pub retry_count: u32,
    pub statement_count: usize,
    pub reason: Option<String>,
    pub lease_until: Option<u64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerationView {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub increment: Option<IncrementResult>,
    pub run_id: String,
    pub snapshot_id: String,
    pub phase: Phase,
    /// Evaluated against the complete queue before MCP pagination.
    pub next_action: &'static str,
    pub units: Vec<GenerationUnit>,
    pub scope: Scope,
    pub planned_profiles: Vec<String>,
    pub plan_revision: usize,
    pub plan_additions: Vec<PlanAddition>,
    pub start_revision: u64,
    pub workflow_revision: Option<u64>,
    pub uncovered_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review_control: Option<GenerationReview>,
}

/// A single decision table for Web progress and MCP resume. A closing chapter
/// may be blocked even while later chapters remain pending and the phase
/// still reads "in_progress". Never infer claimability from that phase alone.
fn queue_action(phase: Phase, units: &[GenerationUnit]) -> &'static str {
    match phase {
        Phase::Assembled => "return_to_web",
        Phase::ReadyToAssemble => "assemble",
        _ if units.iter().any(|u| u.status == UnitStatus::Leased) => "wait_for_lease",
        _ if claimable_unit(units.iter()).is_some() => "claim_next",
        _ => "resolve_blocked_in_web",
    }
}

pub fn resume_action(w: &Workflow, plan: Option<&GenerationView>) -> Result<&'static str> {
    let t = now()?;
    Ok(match w.state {
        State::Cancelled => "stop_cancelled",
        State::Reviewed | State::ReviewReady => "return_to_web",
        _ if w.lease_until.is_some_and(|until| until > t)
            || plan.is_some_and(|g| g.units.iter().any(|u| u.status == UnitStatus::Leased)) =>
        {
            "wait_for_lease"
        }
        _ if !w.repair_target_ids().is_empty() => "repair_only",
        _ => plan.map_or("check_plan_in_web", |g| queue_action(g.phase, &g.units)),
    })
}

impl GenerationView {
    pub fn can_claim_next(&self) -> bool {
        !matches!(self.phase, Phase::Assembled) && claimable_unit(self.units.iter()).is_some()
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnitClaim {
    pub unit: Option<GenerationUnit>,
    pub lease_id: Option<String>,
    pub generation: GenerationView,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnitRows {
    pub unit: GenerationUnit,
    pub rows: Vec<Statement>,
    pub next_offset: Option<usize>,
}

#[derive(Serialize, Deserialize)]
struct UnitRecord {
    view: GenerationUnit,
    rows: Vec<Statement>,
    secret: Option<String>,
    accepted_digest: Option<String>,
    #[serde(default)]
    partial_receipts: Vec<String>,
}
#[derive(Serialize, Deserialize)]
struct Book {
    #[serde(default)]
    increment: Option<IncrementResult>,
    run_id: String,
    snapshot_id: String,
    scope: Scope,
    units: Vec<UnitRecord>,
    #[serde(default)]
    additions: Vec<AdditionRecord>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    additional_details: Vec<Statement>,
    start_revision: u64,
    workflow_revision: Option<u64>,
}

fn now() -> Result<u64> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| Error::Unavailable)?
        .as_secs())
}
fn encode(v: &impl Serialize) -> Result<String> {
    serde_json::to_string(v).map_err(|_| Error::Unavailable)
}
fn db_error(err: rusqlite::Error) -> Error {
    match &err {
        rusqlite::Error::SqliteFailure(c, _)
            if matches!(
                c.code,
                rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked
            ) =>
        {
            Error::Conflict
        }
        _ => Error::Unavailable,
    }
}

pub(crate) const DUAL_PROFILES: [&str; 3] = ["book_overview", "technical_overview", "use_case"];

fn closing_unit(profile: &str) -> Option<usize> {
    DUAL_PROFILES.iter().position(|p| *p == profile)
}

fn claimable_unit<'a>(units: impl Iterator<Item = &'a GenerationUnit> + Clone) -> Option<usize> {
    let ordinary_active = units.clone().any(|u| {
        closing_unit(&u.profile_id).is_none()
            && matches!(u.status, UnitStatus::Pending | UnitStatus::Leased)
    });
    let first_closing = units
        .clone()
        .position(|u| closing_unit(&u.profile_id).is_some() && u.status != UnitStatus::Completed);
    units
        .enumerate()
        .filter(|(i, u)| {
            u.status == UnitStatus::Pending
                && (closing_unit(&u.profile_id).is_none()
                    || (!ordinary_active && first_closing == Some(*i)))
        })
        .min_by_key(|(_, u)| u.increment_kind.as_deref() != Some("affected"))
        .map(|(i, _)| i)
}

pub(crate) fn validate_use_cases(rows: &[Statement]) -> Result<()> {
    let mut ids = BTreeSet::new();
    for s in rows.iter().filter(|s| s.profile_id == "use_case") {
        let fields = s
            .fields
            .as_ref()
            .ok_or(Error::Invalid("ユースケース ID と名称が必要です"))?;
        let id = fields.get("useCaseId").map(String::as_str).unwrap_or("");
        if s.section_id != "main"
            || id.len() > 40
            || !id.strip_prefix("UC-").is_some_and(|suffix| {
                suffix.split('-').all(|part| {
                    !part.is_empty()
                        && part
                            .bytes()
                            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
                })
            })
            || !ids.insert(id)
            || fields.get("title").is_none_or(|s| s.trim().is_empty())
        {
            return Err(Error::Invalid(
                "ユースケースには重複のない UC- 形式の ID と名称が必要です",
            ));
        }
        if s.status == Status::Observed {
            crate::quality::validate("use_case", fields)?;
            let basis = fields.get("businessBasis").map(String::as_str);
            if !crate::handoff::missing_template_fields("use_case", "main", fields).is_empty()
                || !s.source_refs.iter().any(|r| r.side == Side::Implementation)
                || !match basis {
                    Some("implementation") => true,
                    Some("documented") => s.source_refs.iter().any(|r| r.side == Side::Business),
                    _ => false,
                }
            {
                return Err(Error::Invalid(
                    "観測済みユースケースには両冊の必須項目と根拠区分に対応する原文が必要です",
                ));
            }
        }
    }
    Ok(())
}

pub(crate) fn case_rule_ids(row: &Statement) -> impl Iterator<Item = &str> {
    row.fields
        .as_ref()
        .and_then(|fields| fields.get("ruleIds"))
        .into_iter()
        .flat_map(|value| value.split(','))
        .map(str::trim)
        .filter(|id| !id.is_empty())
}
pub(crate) fn business_rule_id(row: &Statement) -> Option<&str> {
    (row.profile_id == "business_rule")
        .then(|| row.fields.as_ref()?.get("ruleId").map(String::as_str))?
        .map(str::trim)
        .filter(|id| !id.is_empty())
}
fn canonical_rule_id(id: &str) -> bool {
    id.len() <= 40
        && id.strip_prefix("BR-").is_some_and(|v| {
            v.split('-').all(|s| {
                !s.is_empty()
                    && s.bytes()
                        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
            })
        })
}
fn validate_rule_links<'a>(rows: impl Iterator<Item = &'a Statement> + Clone) -> Result<()> {
    let mut rules = BTreeMap::new();
    for row in rows.clone() {
        if let Some(id) = business_rule_id(row) {
            if !canonical_rule_id(id) || rules.insert(id, row).is_some() {
                return Err(Error::Invalid(
                    "共通ルール ID は重複しない BR- 形式にしてください",
                ));
            }
            if row.status == Status::Observed
                && (row.source_refs.is_empty()
                    || row.fields.as_ref().is_none_or(|f| {
                        ["title", "scope", "condition", "outcome"]
                            .iter()
                            .any(|field| f.get(*field).is_none_or(|v| v.trim().is_empty()))
                    }))
            {
                return Err(Error::Invalid(
                    "観測済みの共通ルールには名称・範囲・条件・結果・根拠が必要です",
                ));
            }
        }
    }
    for row in rows.filter(|r| r.profile_id == "use_case") {
        let mut seen = BTreeSet::new();
        for id in case_rule_ids(row) {
            if !seen.insert(id)
                || seen.len() > 30
                || rules.get(id).is_none_or(|rule| {
                    row.status == Status::Observed && rule.status != Status::Observed
                })
            {
                return Err(Error::Invalid(
                    "用例の共通ルール参照が重複、存在しない、または未確認です",
                ));
            }
        }
    }
    Ok(())
}

pub(crate) fn validate_dual_draft(rows: &[Statement]) -> Result<()> {
    validate_use_cases(rows)?;
    validate_rule_links(rows.iter())?;
    for profile in ["book_overview", "technical_overview"] {
        let matches = rows
            .iter()
            .filter(|row| row.profile_id == profile)
            .collect::<Vec<_>>();
        for s in &matches {
            if let Some(fields) = &s.fields {
                crate::quality::validate(profile, fields)?;
            }
        }
        if matches.len() != 1
            || matches.iter().any(|s| {
                s.section_id != "main"
                    || s.status != Status::Observed
                    || s.fields.as_ref().is_none_or(|f| {
                        !crate::handoff::missing_template_fields(profile, "main", f).is_empty()
                    })
                    || (profile == "technical_overview"
                        && !s.source_refs.iter().any(|r| r.side == Side::Implementation))
            })
        {
            return Err(Error::Invalid(
                "業務概要とシステム概要は根拠付きの観測記述が各 1 件必要です",
            ));
        }
    }
    if !rows.iter().any(|s| s.profile_id == "use_case") {
        return Err(Error::Invalid(
            "業務と技術を対応づけたユースケースが必要です",
        ));
    }
    Ok(())
}

impl Book {
    fn ready(&self) -> bool {
        self.units.iter().all(|u| match u.view.status {
            UnitStatus::Completed => true,
            UnitStatus::Blocked => closing_unit(&u.view.profile_id).is_none(),
            UnitStatus::Pending | UnitStatus::Leased => false,
        })
    }

    fn normalized_unit(u: &UnitRecord, t: u64) -> GenerationUnit {
        let mut view = u.view.clone();
        if view.status == UnitStatus::Leased && view.lease_until.is_some_and(|v| v <= t) {
            view.lease_until = None;
            if view.attempts >= MAX_ATTEMPTS {
                view.status = UnitStatus::Blocked;
                view.reason =
                    Some("処理が繰り返し中断されました。担当者による確認が必要です。".into());
            } else {
                view.status = UnitStatus::Pending;
                view.reason = Some("接続が中断しました。続行するとこの範囲を再処理します。".into());
            }
        }
        view
    }

    fn view(&self, t: u64) -> GenerationView {
        let units: Vec<_> = self
            .units
            .iter()
            .map(|u| Self::normalized_unit(u, t))
            .collect();
        let phase = if self.workflow_revision.is_some() {
            Phase::Assembled
        } else if units.iter().all(|u| {
            u.status == UnitStatus::Completed
                || (u.status == UnitStatus::Blocked && closing_unit(&u.profile_id).is_none())
        }) {
            Phase::ReadyToAssemble
        } else if units.iter().any(|u| u.attempts != 0) {
            Phase::InProgress
        } else {
            Phase::Planned
        };
        let planned_profiles = units
            .iter()
            .map(|u| u.profile_id.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let uncovered_count = units
            .iter()
            .filter(|u| u.status == UnitStatus::Blocked)
            .count();
        GenerationView {
            increment: self.increment.clone(),
            run_id: self.run_id.clone(),
            snapshot_id: self.snapshot_id.clone(),
            phase,
            next_action: queue_action(phase, &units),
            units,
            scope: self.scope.clone(),
            planned_profiles,
            plan_revision: 1 + self.additions.len(),
            plan_additions: self.additions.iter().map(|r| r.addition.clone()).collect(),
            start_revision: self.start_revision,
            workflow_revision: self.workflow_revision,
            uncovered_count,
            review_control: None,
        }
    }

    fn expire(&mut self, t: u64) {
        for record in &mut self.units {
            let view = Self::normalized_unit(record, t);
            if view.status != record.view.status {
                record.view = view;
                record.secret = None;
                record.accepted_digest = None;
            }
        }
    }
}

struct Profile {
    id: &'static str,
    title: &'static str,
    section: &'static str,
}
const PROFILES: &[Profile] = &[
    Profile {
        id: "screen_spec",
        title: "画面・入力・イベント",
        section: "*",
    },
    Profile {
        id: "screen_transition",
        title: "画面遷移",
        section: "main",
    },
    Profile {
        id: "api_spec",
        title: "API・処理入口",
        section: "main",
    },
    Profile {
        id: "database",
        title: "テーブル・列・制約",
        section: "main",
    },
    Profile {
        id: "er",
        title: "データの関係",
        section: "main",
    },
    Profile {
        id: "batch",
        title: "バッチ・ジョブ",
        section: "main",
    },
    Profile {
        id: "report",
        title: "帳票",
        section: "main",
    },
    Profile {
        id: "interface",
        title: "外部インターフェース",
        section: "main",
    },
    Profile {
        id: "business_rule",
        title: "業務規則と例外",
        section: "主処理",
    },
    Profile {
        id: "implementation_map",
        title: "実装・障害・運用境界",
        section: "構成",
    },
];

fn classify(file: &FileMeta, source: &str) -> Vec<&'static str> {
    let path = file.relative_path.to_lowercase();
    let ext = path.rsplit('.').next().unwrap_or("");
    let upper = source.to_ascii_uppercase();
    let mut out = Vec::new();
    let test = path
        .split('/')
        .any(|v| matches!(v, "test" | "tests" | "fixtures"));
    if !test {
        let web_view = matches!(
            ext,
            "htm" | "html" | "jsp" | "jspx" | "vue" | "svelte" | "tsx"
        ) && (path.contains("/templates/")
            || path.starts_with("templates/")
            || path.contains("/pages/")
            || path.starts_with("pages/")
            || matches!(ext, "jsp" | "jspx" | "vue" | "svelte" | "tsx")
            || source.contains("th:")
            || source.contains("<form"));
        if web_view {
            out.extend(["screen_spec", "screen_transition"]);
        }
        if matches!(
            ext,
            "java" | "kt" | "js" | "ts" | "tsx" | "py" | "go" | "rs"
        ) && (source.contains("Mapping(")
            || source.contains("@GetMapping")
            || source.contains("@PostMapping")
            || source.contains("router.get(")
            || source.contains("app.get(")
            || source.contains("@app.")
            || source.contains("axum::") && source.contains(".route("))
        {
            out.push("api_spec");
        }
        if (ext == "xml" && source.contains("<mapper") && source.contains("namespace"))
            || (ext == "java"
                && !source.contains("import org.mapstruct.Mapper;")
                && !source.contains("@org.mapstruct.Mapper")
                && [
                    "@Entity",
                    "JpaRepository<",
                    "CrudRepository<",
                    "org.springframework.data.jpa.",
                    "org.apache.ibatis.annotations.",
                    "@Mapper",
                    "@Table(",
                ]
                .iter()
                .any(|marker| source.contains(marker)))
        {
            out.push("database");
        }
        if ext == "sql" && upper.contains("CREATE TABLE") {
            out.push("database");
            if upper.contains("REFERENCES") || upper.contains("FOREIGN KEY") {
                out.push("er");
            }
        }
        if source.contains("@Scheduled")
            || source.contains("JobBuilder(")
            || path.contains("/batch/") && !matches!(ext, "md" | "txt")
        {
            out.push("batch");
        }
        if matches!(ext, "jrxml" | "rpt") || source.contains("JasperFillManager") {
            out.push("report");
        }
        if (path.contains("/external/")
            || path.contains("/integrations/")
            || [
                "@KafkaListener",
                "@JmsListener",
                "@RabbitListener",
                "@EventListener",
            ]
            .iter()
            .any(|attr| source.contains(attr)))
            && matches!(
                ext,
                "java" | "kt" | "js" | "ts" | "py" | "go" | "rs" | "yaml" | "yml"
            )
        {
            out.push("interface");
        }
    }
    if matches!(
        ext,
        "md" | "txt" | "xls" | "xlsx" | "doc" | "docx" | "pdf" | "rtf"
    ) && !test
    {
        out.push("business_rule");
    }
    if matches!(
        ext,
        "java"
            | "kt"
            | "go"
            | "py"
            | "rs"
            | "ts"
            | "tsx"
            | "js"
            | "jsx"
            | "properties"
            | "yaml"
            | "yml"
            | "xml"
            | "toml"
    ) && !test
    {
        out.push("implementation_map");
    }
    // Known support inputs do not create a business chapter on their own.
    // Keep them visible as technical context without treating every unknown
    // asset or configuration as classified.
    if out.is_empty()
        && (matches!(
            crate::project_profile::classification(&path),
            "build" | "test"
        ) || ext == "css")
    {
        out.push("implementation_map");
    }
    out
}

fn make_unit(index: usize, profile: &Profile, files: &[&FileMeta], title: String) -> UnitRecord {
    UnitRecord {
        view: GenerationUnit {
            increment_kind: None,
            unit_id: format!("piece-{index:04}"),
            title,
            profile_id: profile.id.into(),
            section_id: profile.section.into(),
            status: UnitStatus::Pending,
            source_ids: files.iter().map(|f| f.source_id.clone()).collect(),
            source_paths: files
                .iter()
                .map(|f| format!("{}/{}", f.source_set_id, f.relative_path))
                .collect(),
            attempts: 0,
            retry_count: 0,
            statement_count: 0,
            reason: None,
            lease_until: None,
        },
        rows: Vec::new(),
        secret: None,
        accepted_digest: None,
        partial_receipts: Vec::new(),
    }
}

impl Repository {
    fn generation_db(&self, project: &str, id: &str, create: bool) -> Result<Connection> {
        self.run(project, id)?;
        let dir = self.project(project)?.join("generation");
        let path = dir.join(format!("{id}.sqlite3"));
        if !create {
            // Only a genuinely absent book means "legacy, unplanned".
            // An unreadable or invalid store must not widen a Run's scope.
            match fs::symlink_metadata(&path) {
                Ok(metadata) if metadata.is_file() => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(Error::Missing),
                _ => return Err(Error::Unavailable),
            }
        }
        if create {
            fs::create_dir_all(&dir).map_err(|_| Error::Unavailable)?;
        }
        let conn = Connection::open(&path).map_err(db_error)?;
        conn.busy_timeout(Duration::from_secs(3))
            .map_err(db_error)?;
        if create {
            conn.execute_batch("CREATE TABLE IF NOT EXISTS book_state(singleton INTEGER PRIMARY KEY CHECK(singleton=1), payload TEXT NOT NULL);").map_err(db_error)?;
        }
        Ok(conn)
    }

    fn read_book(&self, conn: &Connection, project: &str, id: &str) -> Result<Book> {
        let json: String = conn
            .query_row(
                "SELECT payload FROM book_state WHERE singleton=1",
                [],
                |row| row.get(0),
            )
            .optional()
            .map_err(db_error)?
            .ok_or(Error::Missing)?;
        let mut b: Book = serde_json::from_str(&json).map_err(|_| Error::Unavailable)?;
        let run = self.run(project, id)?;
        if b.run_id != id || b.snapshot_id != run.input.snapshot_id {
            return Err(Error::Unavailable);
        }
        self.sync_epoch(project, &mut b)?;
        Ok(b)
    }

    fn write_book(conn: &Connection, book: &Book) -> Result<()> {
        conn.execute(
            "UPDATE book_state SET payload=?1 WHERE singleton=1",
            [encode(book)?],
        )
        .map(|_| ())
        .map_err(db_error)
    }

    /// A managed plan freezes scope even *before* generation starts. Only a
    /// legacy Run without a generation book may default to the whole Snapshot.
    pub(crate) fn run_source_sets(
        &self,
        project: &str,
        id: &str,
    ) -> Result<Option<BTreeSet<String>>> {
        if let Some(plan) = self.frozen_plan(project, id)? {
            return Ok(Some(plan.source_set_ids.into_iter().collect()));
        }
        let run = self.run(project, id)?;
        if run.case_id.is_some() || run.book_plan_revision.is_some() {
            return Err(Error::Unavailable);
        }
        let conn = match self.generation_db(project, id, false) {
            Ok(conn) => conn,
            Err(Error::Missing) => return Ok(None),
            Err(e) => return Err(e),
        };
        let book = self.read_book(&conn, project, id)?;
        Ok(Some(book.scope.source_set_ids.into_iter().collect()))
    }

    pub fn generation(&self, project: &str, id: &str) -> Result<GenerationView> {
        let conn = self.generation_db(project, id, false)?;
        let book = self.read_book(&conn, project, id)?;
        let mut view = book.view(now()?);
        self.attach_review(project, &book, &mut view)?;
        Ok(view)
    }

    pub fn start_generation(
        &self,
        project: &str,
        id: &str,
        input: StartGeneration,
    ) -> Result<GenerationView> {
        let base = self.workflow(project, id)?;
        let snap = self.snapshot(project, &base.snapshot_id)?;
        let available: BTreeSet<_> = snap
            .files
            .iter()
            .map(|f| f.source_set_id.clone())
            .chain(
                snap.excluded
                    .iter()
                    .flatten()
                    .map(|f| f.source_set_id.clone()),
            )
            .collect();
        let frozen_plan = self.frozen_plan(project, id)?;
        let requested: BTreeSet<_> = if input.source_set_ids.is_empty() {
            frozen_plan.as_ref().map_or_else(
                || available.clone(),
                |plan| plan.source_set_ids.iter().cloned().collect(),
            )
        } else {
            input.source_set_ids.into_iter().collect()
        };
        if frozen_plan
            .as_ref()
            .is_some_and(|plan| !plan.source_set_ids.iter().eq(requested.iter()))
        {
            return Err(Error::Conflict);
        }
        if !requested.is_subset(&available) || requested.is_empty() {
            return Err(Error::Invalid("固定版に存在するソース群を指定してください"));
        }
        if let Ok(current) = self.generation(project, id) {
            return if current.scope.source_set_ids.iter().eq(requested.iter()) {
                Ok(current)
            } else {
                Err(Error::Conflict)
            };
        }
        if base.state != State::ScopeFrozen {
            return Err(Error::Conflict);
        }
        let selected: Vec<_> = snap
            .files
            .iter()
            .filter(|f| requested.contains(&f.source_set_id))
            .collect();
        if selected.is_empty() {
            return Err(Error::Invalid("索引済みのソースがない範囲は開始できません"));
        }
        let mut groups: BTreeMap<_, Vec<&FileMeta>> = BTreeMap::new();
        let mut unclassified = Vec::new();
        // Managed Runs use the same catalog that the user saw. Lexical discoveries
        // outside that catalog still go to internal analysis, not an unapproved book.
        let adopted = frozen_plan.as_ref().map(|plan| {
            plan.catalog["entries"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|row| row["status"].as_str() == Some("adopted"))
                .filter_map(|row| row["catalogId"].as_str().map(|id| (id, row)))
                .collect::<BTreeMap<_, _>>()
        });
        let catalog_profile = |profile| match profile {
            "screen_spec" | "screen_transition" => Some("screen"),
            "api_spec" => Some("api"),
            "database" | "er" => Some("data"),
            "batch" => Some("batch"),
            "report" => Some("report"),
            "interface" => Some("external_interface"),
            _ => None,
        };
        for f in &selected {
            let text = self.content(project, f)?;
            let mut profiles = classify(f, &text);
            if let Some(adopted) = &adopted {
                let initial = profiles.len();
                profiles.retain(|id| {
                    catalog_profile(id).is_none_or(|catalog_id| adopted.contains_key(catalog_id))
                });
                if profiles.len() < initial && !profiles.contains(&"implementation_map") {
                    profiles.push("implementation_map");
                }
            }
            if profiles.is_empty() {
                unclassified.push(*f);
            } else {
                for profile in profiles {
                    groups.entry(profile).or_default().push(*f);
                }
            }
        }
        if let Some(adopted) = &adopted {
            let by_id: BTreeMap<_, _> = selected
                .iter()
                .map(|f| (f.source_id.as_str(), *f))
                .collect();
            for (catalog_id, template) in [
                ("screen", "screen_spec"),
                ("event", "screen_spec"),
                ("api", "api_spec"),
                ("data", "database"),
                ("batch", "batch"),
                ("report", "report"),
                ("external_interface", "interface"),
                ("important_class", "implementation_map"),
            ] {
                let Some(item) = adopted.get(catalog_id) else {
                    continue;
                };
                let target = groups.entry(template).or_default();
                for source in item["evidence"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|r| r["sourceId"].as_str().and_then(|id| by_id.get(id)))
                {
                    if !target.iter().any(|f| f.source_id == source.source_id) {
                        target.push(source);
                    }
                }
                target.sort_unstable_by(|a, b| {
                    (&a.source_set_id, &a.relative_path).cmp(&(&b.source_set_id, &b.relative_path))
                });
            }
        }
        // An unrecognized file is visible and gets its own triage unit, never dropped.
        let unclassified_count = unclassified.len();
        groups
            .entry("triage")
            .or_default()
            .append(&mut unclassified);
        let triage = Profile {
            id: "implementation_map",
            title: "未分類資料の適用確認",
            section: "対象範囲",
        };
        let overview = Profile {
            id: "book_overview",
            title: "業務全体の読み物",
            section: "main",
        };
        let mut units = Vec::new();
        let modules = crate::project_profile::module_paths(selected.iter().copied());
        // Reserve each remaining profile's minimum batch count plus the three
        // closing units. Only fold neighbouring modules when strict separation
        // would actually exceed the bounded work plan, not the UI display limit.
        let minimum: usize = groups
            .values()
            .map(|g| g.len().div_ceil(FILES_PER_UNIT))
            .sum();
        let mut spare = MAX_UNITS.saturating_sub(minimum + DUAL_PROFILES.len());
        for (key, profile) in PROFILES
            .iter()
            .map(|p| (p.id, p))
            .chain(std::iter::once(("triage", &triage)))
        {
            let Some(files) = groups.get(key) else {
                continue;
            };
            let mut buckets = BTreeMap::<&str, Vec<&FileMeta>>::new();
            for f in files {
                buckets.entry(&modules[&f.source_id]).or_default().push(f);
            }
            let count: usize = buckets
                .values()
                .map(|b| b.len().div_ceil(FILES_PER_UNIT))
                .sum();
            let extra = count - files.len().div_ceil(FILES_PER_UNIT);
            if extra > spare {
                let ordered = buckets.into_values().flatten().collect::<Vec<_>>();
                for (i, part) in ordered.chunks(FILES_PER_UNIT).enumerate() {
                    let first = &modules[&part[0].source_id];
                    let last = &modules[&part[part.len() - 1].source_id];
                    let label = if first == last {
                        first.to_owned()
                    } else {
                        format!("複数モジュール（{first} ～ {last}）")
                    };
                    units.push(make_unit(
                        units.len() + 1,
                        profile,
                        part,
                        format!("{label} · {} · {}", profile.title, i + 1),
                    ));
                }
                continue;
            }
            spare -= extra;
            for (module, items) in buckets {
                for (i, part) in items.chunks(FILES_PER_UNIT).enumerate() {
                    units.push(make_unit(
                        units.len() + 1,
                        profile,
                        part,
                        format!("{module} · {} · {}", profile.title, i + 1),
                    ));
                }
            }
        }
        units.push(make_unit(
            units.len() + 1,
            &overview,
            &[],
            overview.title.into(),
        ));
        for (id, title) in [
            ("technical_overview", "システム構成と共通処理"),
            ("use_case", "業務・技術の対応づけ（ユースケース）"),
        ] {
            let profile = Profile {
                id,
                title,
                section: "main",
            };
            units.push(make_unit(units.len() + 1, &profile, &[], title.into()));
        }
        if units.len() > MAX_UNITS {
            return Err(Error::Invalid(
                "作業範囲が上限を超えています。ソース群で範囲を指定してください",
            ));
        }
        let next = Book {
            increment: None,
            run_id: id.into(),
            snapshot_id: base.snapshot_id,
            additions: Vec::new(),
            additional_details: Vec::new(),
            start_revision: base.revision,
            workflow_revision: None,
            scope: Scope {
                source_set_ids: requested.into_iter().collect(),
                indexed_count: selected.len(),
                excluded_count: None,
                unclassified_count,
            },
            units,
        };
        // Count the entire selected scope, including groups that have only exclusions.
        let mut next = next;
        next.scope.excluded_count = snap.excluded.as_ref().map(|rows| {
            rows.iter()
                .filter(|row| next.scope.source_set_ids.contains(&row.source_set_id))
                .count()
        });
        let conn = self.generation_db(project, id, true)?;
        conn.execute(
            "INSERT OR IGNORE INTO book_state(singleton,payload) VALUES(1,?1)",
            [encode(&next)?],
        )
        .map_err(db_error)?;
        let stored = self.read_book(&conn, project, id)?;
        if stored.scope.source_set_ids != next.scope.source_set_ids {
            return Err(Error::Conflict);
        }
        Ok(stored.view(now()?))
    }

    fn check_generation_active(&self, project: &str, book: &Book) -> Result<()> {
        let state = self.workflow(project, &book.run_id)?;
        if book.workflow_revision.is_some()
            || state.state != State::ScopeFrozen
            || state.revision != book.start_revision
        {
            return Err(Error::Conflict);
        }
        Ok(())
    }

    pub fn add_generation_chapter(
        &self,
        project: &str,
        id: &str,
        input: AddGenerationChapter,
    ) -> Result<GenerationView> {
        slug(&input.idempotency_key)?;
        slug(&input.unit_id)?;
        slug(&input.lease_id)?;
        let time = now()?;
        let signature = digest(encode(&input)?);
        let mut conn = self.generation_db(project, id, false)?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(db_error)?;
        let mut book = self.read_book(&tx, project, id)?;
        // Exact replay does not create another work unit, even if the lease expired.
        if let Some(prior) = book
            .additions
            .iter()
            .find(|r| r.key == input.idempotency_key)
        {
            return if prior.digest == signature {
                Ok(book.view(time))
            } else {
                Err(Error::Conflict)
            };
        }
        self.check_generation_active(project, &book)?;
        let frozen = self.frozen_plan(project, id)?.ok_or(Error::Invalid(
            "調査中の章追加は復元スタジオの作業でのみ利用できます",
        ))?;
        if frozen.source_set_ids != book.scope.source_set_ids
            || input.expected_revision != 1 + book.additions.len()
        {
            return Err(Error::Conflict);
        }
        // A live lease proves that the Agent is already investigating this same Run.
        if !book.units.iter().any(|u| {
            u.view.unit_id == input.unit_id
                && u.view.status == UnitStatus::Leased
                && u.secret.as_deref() == Some(input.lease_id.as_str())
                && u.view.lease_until.is_some_and(|until| until > time)
        }) {
            return Err(Error::Conflict);
        }
        let profile = PROFILES
            .iter()
            .find(|p| p.id == input.profile_id && p.id != "implementation_map")
            .ok_or(Error::Invalid("追加できるのは登録済みの明細章だけです"))?;
        let reason = input.reason.trim();
        if reason.is_empty()
            || reason.len() > 1200
            || reason.chars().any(char::is_control)
            || input.source_refs.is_empty()
            || input.source_refs.len() > FILES_PER_UNIT
            || !input
                .source_refs
                .iter()
                .any(|r| r.side == Side::Implementation)
        {
            return Err(Error::Invalid(
                "追加理由と固定版の実装側の根拠を指定してください",
            ));
        }

        let snap = self.snapshot(project, &book.snapshot_id)?;
        let mut files = BTreeMap::new();
        let mut refs = BTreeSet::new();
        for reference in &input.source_refs {
            if !refs.insert(&reference.evidence_id) {
                return Err(Error::Invalid("同じ根拠を重複して指定できません"));
            }
            let f = snap
                .files
                .iter()
                .find(|f| {
                    f.source_id == reference.source_id
                        && book.scope.source_set_ids.contains(&f.source_set_id)
                })
                .ok_or(Error::Invalid(
                    "対象資料群に含まれない根拠は章追加に使用できません",
                ))?;
            // The normal rule queue is document-driven. A code-only Run can
            // discover a shared rule, but a label on a build/test file, unknown
            // input or reference document cannot turn it into implementation.
            if profile.id == "business_rule"
                && (reference.side != Side::Implementation
                    || crate::claim_evidence::SourceRole::in_plan(f, Some(&frozen))?
                        != crate::claim_evidence::SourceRole::Implementation)
            {
                return Err(Error::Invalid(
                    "共通ルールの追加には固定範囲内の実装資料を指定してください",
                ));
            }
            self.verified_quote(project, &book.snapshot_id, reference)?;
            files.insert(&f.source_id, f);
        }

        // If this source already has work in the same registered chapter, use that
        // work instead. Supporting references can still be cited when writing rows.
        if book.units.iter().any(|u| {
            u.view.profile_id == profile.id
                && u.view.source_ids.iter().any(|s| files.contains_key(s))
        }) {
            return Err(Error::Invalid("既に同じ章の作業がある根拠は追加できません"));
        }
        if book.units.len() >= MAX_UNITS {
            return Err(Error::Invalid("作業単位の上限に達しました"));
        }
        let revision = input.expected_revision + 1;
        let title = format!("{}（調査中に追加）", profile.title);
        let selected: Vec<_> = files.into_values().collect();
        let added = make_unit(book.units.len() + 1, profile, &selected, title.clone());
        let addition = PlanAddition {
            revision,
            discovered_in_unit_id: input.unit_id,
            unit_id: added.view.unit_id.clone(),
            profile_id: profile.id.into(),
            title,
            reason: reason.into(),
            source_refs: input.source_refs,
        };
        // Detail units are immutable here. Only summaries depend on the complete
        // detail set, so invalidate their old rows and leases if synthesis began.
        for u in &mut book.units {
            if closing_unit(&u.view.profile_id).is_some() && u.view.attempts > 0 {
                u.reset_synthesis();
            }
        }
        book.units.push(added);
        book.additions.push(AdditionRecord {
            key: input.idempotency_key,
            digest: signature,
            addition,
        });
        Self::write_book(&tx, &book)?;
        tx.commit().map_err(db_error)?;
        Ok(book.view(time))
    }

    /// Apply once before the first lease. A reused chapter becomes an unreviewed
    /// draft on the new snapshot. Never copy the previous approval or lease.
    pub fn apply_increment(&self, p: &str, id: &str, input: Increment) -> Result<GenerationView> {
        use crate::workflow::{DecisionKind, Origin};
        let previous = self.workflow(p, &input.base_run_id)?;
        if previous.revision != input.base_revision
            || !matches!(previous.state, State::Reviewed | State::ReviewReady)
        {
            return Err(Error::Conflict);
        }
        let draft = previous
            .draft
            .as_ref()
            .filter(|d| d.origin == Origin::Generated)
            .ok_or(Error::Conflict)?;
        let delta = self.impact(p, id, Some(&input.base_run_id))?;
        let prior = self.read_book(
            &self.generation_db(p, &input.base_run_id, false)?,
            p,
            &input.base_run_id,
        )?;
        let prior_units: BTreeMap<_, _> = prior
            .units
            .iter()
            .filter(|u| {
                u.view.status == UnitStatus::Completed
                    && !u.rows.is_empty()
                    && closing_unit(&u.view.profile_id).is_none()
            })
            .map(|u| {
                (
                    (&u.view.profile_id, &u.view.section_id, &u.view.source_ids),
                    u,
                )
            })
            .collect();
        let confirmations: BTreeSet<_> = previous
            .review
            .iter()
            .flat_map(|r| &r.decisions)
            .filter(|d| d.decision == DecisionKind::Confirmed)
            .map(|d| &d.statement_id)
            .collect();
        let approved: BTreeMap<_, _> = draft
            .statements
            .iter()
            .filter(|r| r.status == Status::Observed && confirmations.contains(&r.id))
            .map(|r| (&r.id, r))
            .collect();
        let mut conn = self.generation_db(p, id, false)?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(db_error)?;
        let mut book = self.read_book(&tx, p, id)?;
        if let Some(existing) = &book.increment {
            return if existing.base_run_id == input.base_run_id
                && existing.base_revision == input.base_revision
            {
                Ok(book.view(now()?))
            } else {
                Err(Error::Conflict)
            };
        }
        self.check_generation_active(p, &book)?;
        if book.start_revision != 0
            || book.scope.source_set_ids != prior.scope.source_set_ids
            || book
                .units
                .iter()
                .any(|u| u.view.attempts != 0 || u.view.status != UnitStatus::Pending)
            || !book.additions.is_empty()
        {
            return Err(Error::Conflict);
        }
        let snapshot = self.snapshot(p, &book.snapshot_id)?;
        let files: BTreeMap<_, _> = snapshot.files.iter().map(|f| (&f.source_id, f)).collect();
        let quotes = self.quote_batch(p, &prior.snapshot_id)?;
        let mut stats = IncrementResult {
            base_run_id: input.base_run_id,
            base_revision: input.base_revision,
            affected_files: delta.changes.len(),
            reused_units: 0,
            partial: delta.partial(),
        };
        let mut total = 0;
        let mut refs = 0;
        for u in &mut book.units {
            if closing_unit(&u.view.profile_id).is_some() {
                continue;
            }
            if u.view
                .source_ids
                .iter()
                .any(|k| delta.changes.contains_key(k))
            {
                u.view.increment_kind = Some("affected".into());
                continue;
            }
            if stats.partial {
                continue;
            }
            let Some(prior_unit) =
                prior_units.get(&(&u.view.profile_id, &u.view.section_id, &u.view.source_ids))
            else {
                continue;
            };
            let mut rows = vec![];
            for (i, row) in prior_unit.rows.iter().enumerate() {
                let old_id = format!("{}-{:02}", prior_unit.view.unit_id, i + 1);
                let Some(confirmed) = approved.get(&old_id) else {
                    break;
                };
                let mut old = row.clone();
                old.id = old_id;
                if encode(&old)? != encode(*confirmed)?
                    || row.source_refs.is_empty()
                    || row
                        .source_refs
                        .iter()
                        .any(|r| delta.changes.contains_key(&r.source_id))
                {
                    break;
                }
                let mut next = row.clone();
                for r in &mut next.source_refs {
                    let proof = quotes.verify(r)?;
                    let f = files.get(&r.source_id).ok_or(Error::Conflict)?;
                    if f.content_hash != proof.file.content_hash
                        || !book.scope.source_set_ids.contains(&f.source_set_id)
                    {
                        return Err(Error::Conflict);
                    }
                    let fresh = self.evidence_file(
                        p,
                        &book.snapshot_id,
                        (*f).clone(),
                        crate::ReadRequest {
                            source_id: r.source_id.clone(),
                            start_line: r.start_line,
                            end_line: r.end_line,
                        },
                    )?;
                    if fresh.excerpt_hash != proof.excerpt_hash {
                        return Err(Error::Conflict);
                    }
                    r.evidence_id = fresh.evidence_id;
                }
                rows.push(next);
            }
            if rows.len() == prior_unit.rows.len() {
                total += rows.len();
                refs += rows.iter().map(|r| r.source_refs.len()).sum::<usize>();
                u.rows = rows;
                u.view.statement_count = u.rows.len();
                u.view.status = UnitStatus::Completed;
                u.view.increment_kind = Some("reused".into());
                stats.reused_units += 1;
            }
        }
        if total > MAX_BOOK_ROWS
            || refs > MAX_BOOK_QUOTES
            || self.workflow(p, &stats.base_run_id)?.revision != stats.base_revision
        {
            return Err(Error::Conflict);
        }
        book.increment = Some(stats);
        Self::write_book(&tx, &book)?;
        tx.commit().map_err(db_error)?;
        Ok(book.view(now()?))
    }
    pub fn claim_generation_unit(&self, project: &str, id: &str) -> Result<UnitClaim> {
        let time = now()?;
        let mut conn = self.generation_db(project, id, false)?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(db_error)?;
        let mut book = self.read_book(&tx, project, id)?;
        if book.workflow_revision.is_some() {
            return Ok(UnitClaim {
                unit: None,
                lease_id: None,
                generation: book.view(time),
            });
        }
        self.check_generation_active(project, &book)?;
        book.expire(time);
        let mut unit = None;
        let mut lease_id = None;
        if let Some(i) = claimable_unit(book.units.iter().map(|u| &u.view)) {
            let u = &mut book.units[i];
            let secret = Uuid::new_v4().to_string();
            u.view.attempts += 1;
            u.view.status = UnitStatus::Leased;
            u.view.reason = None;
            u.view.lease_until = Some(time + LEASE);
            u.secret = Some(secret.clone());
            unit = Some(u.view.clone());
            lease_id = Some(secret);
        }
        Self::write_book(&tx, &book)?;
        tx.commit().map_err(db_error)?;
        Ok(UnitClaim {
            unit,
            lease_id,
            generation: book.view(time),
        })
    }

    pub fn complete_generation_unit(
        &self,
        project: &str,
        id: &str,
        input: CompleteUnit,
    ) -> Result<GenerationView> {
        slug(&input.unit_id)?;
        slug(&input.lease_id)?;
        let time = now()?;
        let signature = digest(encode(&input)?);
        let mut conn = self.generation_db(project, id, false)?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(db_error)?;
        let mut book = self.read_book(&tx, project, id)?;
        let index = book
            .units
            .iter()
            .position(|u| u.view.unit_id == input.unit_id)
            .ok_or(Error::Missing)?;
        let unit = &book.units[index];
        if unit.accepted_digest.as_deref() == Some(&signature)
            || unit.partial_receipts.contains(&signature)
        {
            return Ok(book.view(time));
        }
        self.check_generation_active(project, &book)?;
        if unit.view.status != UnitStatus::Leased
            || unit.secret.as_deref() != Some(&input.lease_id)
            || unit.view.lease_until.is_none_or(|lease| lease <= time)
        {
            return Err(Error::Conflict);
        }
        if let Some(reason) = &input.blocked_reason {
            if reason.trim().is_empty()
                || reason.len() > 1200
                || reason.contains('\0')
                || !input.statements.is_empty()
                || input.partial
            {
                return Err(Error::Invalid("作業不可の理由と記述は併記できません"));
            }
        } else {
            if input.statements.len() > MAX_UNIT_ROWS
                || input.statements.is_empty() && (unit.rows.is_empty() || input.partial)
            {
                return Err(Error::Invalid(
                    "作業単位の記述件数が範囲外です。作業不可なら理由を記録してください",
                ));
            }
            if matches!(
                unit.view.profile_id.as_str(),
                "book_overview" | "technical_overview"
            ) && (input.partial
                || input.statements.len() != 1
                || input.statements[0].status != Status::Observed)
            {
                return Err(Error::Invalid(
                    "業務概要・システム概要には根拠のある記述 1 件が必要です",
                ));
            }
            let snap = self.snapshot(project, &book.snapshot_id)?;
            let eligible: BTreeSet<_> = snap
                .files
                .iter()
                .filter(|f| book.scope.source_set_ids.contains(&f.source_set_id))
                .map(|f| f.source_id.as_str())
                .collect();
            let policy = self.claim_policy_for_manifest(project, id, &snap)?;
            for s in &input.statements {
                policy.validate(s)?;
                if s.profile_id != unit.view.profile_id
                    || unit.view.section_id != "*" && s.section_id != unit.view.section_id
                {
                    return Err(Error::Invalid("記述の文書種別・章が作業単位と一致しません"));
                }
                if s.source_refs
                    .iter()
                    .any(|r| !eligible.contains(r.source_id.as_str()))
                {
                    return Err(Error::Invalid("指定範囲外の根拠は整稿に使用できません"));
                }
                if s.profile_id == "screen_spec"
                    && !matches!(
                        s.section_id.as_str(),
                        "image" | "io" | "items" | "events" | "db"
                    )
                {
                    return Err(Error::Invalid(
                        "画面設計の章が登録済みテンプレートにありません",
                    ));
                }
                if matches!(
                    unit.view.profile_id.as_str(),
                    "book_overview" | "technical_overview"
                ) || s.status == Status::Observed
                    && matches!(
                        s.profile_id.as_str(),
                        "screen_spec"
                            | "api_spec"
                            | "database"
                            | "er"
                            | "screen_transition"
                            | "batch"
                            | "report"
                            | "interface"
                    )
                {
                    let fields = s
                        .fields
                        .as_ref()
                        .ok_or(Error::Invalid("設計書の必須項目を入力してください"))?;
                    if !crate::handoff::missing_template_fields(
                        &s.profile_id,
                        &s.section_id,
                        fields,
                    )
                    .is_empty()
                    {
                        return Err(Error::Invalid("設計書の必須項目を入力してください"));
                    }
                    crate::quality::validate(&s.profile_id, fields)?;
                    if s.profile_id == "technical_overview"
                        && !s.source_refs.iter().any(|r| r.side == Side::Implementation)
                    {
                        return Err(Error::Invalid("システム概要には実装側の原文が必要です"));
                    }
                }
                if closing_unit(&unit.view.profile_id).is_none()
                    && s.status == Status::Observed
                    && !s
                        .source_refs
                        .iter()
                        .any(|r| unit.view.source_ids.contains(&r.source_id))
                {
                    return Err(Error::Invalid(
                        "観測した記述には作業対象の原文を少なくとも一つ付けてください",
                    ));
                }
            }
        }
        let mut combined = unit.rows.clone();
        let mut ids: BTreeMap<_, _> = combined
            .iter()
            .map(|row| Ok((row.id.clone(), encode(row)?)))
            .collect::<Result<_>>()?;
        for row in input.statements {
            let json = encode(&row)?;
            if let Some(previous) = ids.get(&row.id) {
                if previous != &json {
                    return Err(Error::Invalid(
                        "提出済みの記述 ID は別内容で上書きできません",
                    ));
                }
            } else {
                ids.insert(row.id.clone(), json);
                combined.push(row);
            }
        }
        if input.partial && combined.len() == unit.rows.len() {
            return Err(Error::Invalid("続きの記述を少なくとも一件指定してください"));
        }
        let profile = unit.view.profile_id.as_str();
        if profile == "use_case" {
            validate_use_cases(&combined)?;
        }
        if profile == "business_rule"
            && book
                .additions
                .iter()
                .any(|a| a.addition.unit_id == input.unit_id)
            && combined
                .iter()
                .any(|r| r.status == Status::Observed && business_rule_id(r).is_none())
        {
            return Err(Error::Invalid(
                "追加した共通ルールには BR- 形式の ID が必要です",
            ));
        }
        if matches!(profile, "business_rule" | "use_case") {
            // Check a rule before consuming its lease, not just when a later
            // use case tries to reference it. A sealed bad ID cannot be edited.
            validate_rule_links(
                book.units
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| *i != index)
                    .flat_map(|(_, u)| u.rows.iter())
                    .chain(&book.additional_details)
                    .chain(combined.iter()),
            )?;
        }
        if !combined.is_empty() {
            self.validate_statements_with_limits(
                project,
                &book.snapshot_id,
                &combined,
                MAX_BOOK_ROWS,
                MAX_BOOK_QUOTES,
            )?;
        }
        {
            let unit = &mut book.units[index];
            unit.rows = combined;
            unit.view.statement_count = unit.rows.len();
            if input.partial {
                unit.view.lease_until = Some(time + LEASE);
                unit.partial_receipts.push(signature);
            } else {
                unit.view.status = if input.blocked_reason.is_some() {
                    UnitStatus::Blocked
                } else {
                    UnitStatus::Completed
                };
                unit.view.reason = input.blocked_reason;
                unit.view.lease_until = None;
                unit.secret = None;
                unit.accepted_digest = Some(signature);
            }
        }
        if book
            .units
            .iter()
            .map(|u| u.rows.len() + usize::from(u.view.status == UnitStatus::Blocked))
            .sum::<usize>()
            + book.additional_details.len()
            > MAX_BOOK_ROWS
            || book
                .units
                .iter()
                .flat_map(|u| &u.rows)
                .chain(&book.additional_details)
                .map(|r| r.source_refs.len())
                .sum::<usize>()
                > MAX_BOOK_QUOTES
        {
            return Err(Error::Invalid(
                "設計書セットの上限を超えます。範囲を分けるか記述をまとめてください",
            ));
        }
        Self::write_book(&tx, &book)?;
        tx.commit().map_err(db_error)?;
        Ok(book.view(time))
    }

    pub fn retry_generation_unit(
        &self,
        project: &str,
        id: &str,
        unit_id: &str,
    ) -> Result<GenerationView> {
        self.retry_generation_unit_at(project, id, unit_id, 0)
    }

    pub fn retry_generation_unit_at(
        &self,
        project: &str,
        id: &str,
        unit_id: &str,
        expected_revision: u64,
    ) -> Result<GenerationView> {
        slug(unit_id)?;
        let time = now()?;
        let mut conn = self.generation_db(project, id, false)?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(db_error)?;
        let mut book = self.read_book(&tx, project, id)?;
        self.check_generation_active(project, &book)?;
        if expected_revision != book.start_revision {
            return Err(Error::Conflict);
        }
        book.expire(time);
        let unit = book
            .units
            .iter_mut()
            .find(|u| u.view.unit_id == unit_id)
            .ok_or(Error::Missing)?;
        if unit.view.status != UnitStatus::Blocked {
            return Err(Error::Conflict);
        }
        let detail = closing_unit(&unit.view.profile_id).is_none();
        unit.retry_detail();
        // A detail may be reopened after synthesis started, even before assembly.
        if detail {
            for closing in &mut book.units {
                if closing_unit(&closing.view.profile_id).is_some() && closing.view.attempts > 0 {
                    closing.reset_synthesis();
                }
            }
        }
        Self::write_book(&tx, &book)?;
        tx.commit().map_err(db_error)?;
        Ok(book.view(time))
    }

    pub fn generation_unit_rows(
        &self,
        project: &str,
        id: &str,
        unit_id: &str,
        offset: usize,
    ) -> Result<UnitRows> {
        slug(unit_id)?;
        let conn = self.generation_db(project, id, false)?;
        let book = self.read_book(&conn, project, id)?;
        let u = book
            .units
            .iter()
            .find(|u| u.view.unit_id == unit_id)
            .ok_or(Error::Missing)?;
        let rows: Vec<_> = u.rows.iter().skip(offset).take(8).cloned().collect();
        let count = offset.saturating_add(rows.len());
        Ok(UnitRows {
            unit: Book::normalized_unit(u, now()?),
            rows,
            next_offset: (count < u.rows.len()).then_some(count),
        })
    }

    pub(crate) fn check_book_revision_scope(
        &self,
        project: &str,
        id: &str,
        snapshot: &str,
        rows: &[Statement],
    ) -> Result<()> {
        let plan = self.generation(project, id)?;
        let snap = self.snapshot(project, snapshot)?;
        let sources: BTreeSet<_> = snap
            .files
            .iter()
            .filter(|f| plan.scope.source_set_ids.contains(&f.source_set_id))
            .map(|f| f.source_id.as_str())
            .collect();
        if rows
            .iter()
            .flat_map(|row| &row.source_refs)
            .any(|r| !sources.contains(r.source_id.as_str()))
        {
            return Err(Error::Invalid("指定範囲外の根拠は設計書に追加できません"));
        }
        for u in plan
            .units
            .iter()
            .filter(|u| u.status == UnitStatus::Blocked)
        {
            let missing = format!("{}-missing", u.unit_id);
            if !rows.iter().any(|r| {
                r.id == missing && r.profile_id == "book_coverage" && r.status == Status::Unresolved
            }) {
                return Err(Error::Invalid(
                    "未確認の作業範囲は改訂後も残課題として残してください",
                ));
            }
        }
        if plan.planned_profiles.iter().any(|p| p == "use_case") {
            return validate_dual_draft(rows);
        }
        let over: Vec<_> = rows
            .iter()
            .filter(|r| r.profile_id == "book_overview")
            .collect();
        if over.len() != 1
            || over[0].section_id != "main"
            || over[0].status != Status::Observed
            || !over[0].fields.as_ref().is_some_and(|fields| {
                ["purpose", "actors", "workflow", "rules", "exceptions"]
                    .iter()
                    .all(|f| fields.get(*f).is_some_and(|value| !value.trim().is_empty()))
            })
        {
            return Err(Error::Invalid(
                "修訂でも根拠のある業務概要の必須項目を省略できません",
            ));
        }
        Ok(())
    }

    pub fn assemble_generation(&self, project: &str, id: &str) -> Result<Workflow> {
        let time = now()?;
        let mut conn = self.generation_db(project, id, false)?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(db_error)?;
        let mut book = self.read_book(&tx, project, id)?;
        if let Some(revision) = book.workflow_revision {
            return self.workflow_at(project, id, revision);
        }
        book.expire(time);
        if !book.ready() {
            return Err(Error::Conflict);
        }
        let mut rows = Vec::new();
        let mut exact = BTreeSet::new();
        // The overview is researched last but read first by a person.
        let ordered = book
            .units
            .iter()
            .filter(|u| u.view.profile_id == "book_overview")
            .chain(
                book.units
                    .iter()
                    .filter(|u| u.view.profile_id != "book_overview"),
            );
        for u in ordered {
            for (i, row) in u.rows.iter().enumerate() {
                let mut row = row.clone();
                row.id.clear();
                if exact.insert(digest(encode(&row)?)) {
                    row.id = format!("{}-{:02}", u.view.unit_id, i + 1);
                    rows.push(row);
                }
            }
            if u.view.status == UnitStatus::Blocked {
                rows.push(Statement {
                    id: format!("{}-missing", u.view.unit_id),
                    profile_id: "book_coverage".into(),
                    section_id: "main".into(),
                    text: format!(
                        "{}（{} 資料）を未調査として引き継ぐ",
                        u.view.title,
                        u.view.source_paths.len()
                    ),
                    status: Status::Unresolved,
                    reason: u.view.reason.clone(),
                    source_refs: Vec::new(),
                    claim_evidence: BTreeMap::new(),
                    fields: None,
                });
            }
        }
        rows.extend(book.additional_details.iter().cloned());
        mark_possible_disagreement(&mut rows);
        if book.units.iter().any(|u| u.view.profile_id == "use_case") {
            validate_dual_draft(&rows)?;
        }
        // The workflow key/content is stable. If the process dies after creating the
        // immutable draft but before recording the book pointer, a retry links it.
        let result = self.submit_generated(
            project,
            id,
            Submit {
                expected_revision: book.start_revision,
                idempotency_key: if book.start_revision == 0 {
                    format!("book-{}", &digest(id.as_bytes())[..32])
                } else {
                    format!(
                        "book-{}-{}",
                        &digest(id.as_bytes())[..32],
                        book.start_revision
                    )
                },
                statements: rows,
            },
        )?;
        book.workflow_revision = Some(result.revision);
        Self::write_book(&tx, &book)?;
        tx.commit().map_err(db_error)?;
        Ok(result)
    }
}

fn mark_possible_disagreement(rows: &mut [Statement]) {
    let mut claims: BTreeMap<Vec<String>, Vec<usize>> = BTreeMap::new();
    for (i, row) in rows.iter().enumerate() {
        if row.status != Status::Observed {
            continue;
        }
        let Some(fields) = &row.fields else {
            continue;
        };
        let keys: &[&str] = match (row.profile_id.as_str(), row.section_id.as_str()) {
            ("screen_spec", "items") => &["screenId", "itemId"],
            ("screen_spec", "events") => &["screenId", "eventId"],
            ("screen_spec", "db") => &["screenId", "operationId"],
            ("api_spec", _) => &["method", "route"],
            ("database", _) => &["tableName", "columnName"],
            _ => continue,
        };
        let Some(values) = keys
            .iter()
            .map(|k| {
                fields
                    .get(*k)
                    .map(|f| f.trim().to_ascii_lowercase())
                    .filter(|v| !v.is_empty())
            })
            .collect::<Option<Vec<_>>>()
        else {
            continue;
        };
        let id = std::iter::once(row.profile_id.clone())
            .chain(std::iter::once(row.section_id.clone()))
            .chain(values)
            .collect();
        claims.entry(id).or_default().push(i);
    }
    for positions in claims.values() {
        let different = positions.iter().any(|i| {
            let a = &rows[positions[0]];
            let b = &rows[*i];
            a.fields != b.fields
                || (a
                    .source_refs
                    .iter()
                    .map(|r| &r.evidence_id)
                    .collect::<BTreeSet<_>>()
                    != b.source_refs
                        .iter()
                        .map(|r| &r.evidence_id)
                        .collect::<BTreeSet<_>>()
                    && a.text != b.text)
        });
        if different {
            for i in positions {
                rows[*i].status = Status::Candidate;
                rows[*i].reason=Some("同じ識別子の記述が複数あり、値または根拠が異なります。原文で照合してください。".into());
            }
        }
    }
}

#[cfg(test)]
mod claim_queue_tests {
    use super::*;

    fn unit(profile_id: &str, status: UnitStatus) -> GenerationUnit {
        GenerationUnit {
            increment_kind: None,
            unit_id: profile_id.into(),
            title: profile_id.into(),
            profile_id: profile_id.into(),
            section_id: "main".into(),
            status,
            source_ids: vec![],
            source_paths: vec![],
            attempts: 0,
            retry_count: 0,
            statement_count: 0,
            reason: None,
            lease_until: None,
        }
    }

    #[test]
    fn later_synthesis_is_not_claimable_until_first_blocked_synthesis_is_retried() {
        let mut units = [
            unit("screen_spec", UnitStatus::Completed),
            unit("book_overview", UnitStatus::Blocked),
            unit("technical_overview", UnitStatus::Pending),
            unit("use_case", UnitStatus::Pending),
        ];
        assert_eq!(claimable_unit(units.iter()), None);
        assert_eq!(
            queue_action(Phase::InProgress, &units),
            "resolve_blocked_in_web"
        );
        units[1].status = UnitStatus::Pending;
        assert_eq!(queue_action(Phase::InProgress, &units), "claim_next");
        assert_eq!(claimable_unit(units.iter()), Some(1));
        units[1].status = UnitStatus::Completed;
        assert_eq!(claimable_unit(units.iter()), Some(2));
        units[0].status = UnitStatus::Pending;
        assert_eq!(claimable_unit(units.iter()), Some(0));
    }
}
