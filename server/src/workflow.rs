//! Durable, versioned non-AI authoring and review for a fixed Run.
use crate::{
    Error, Evidence, ReadRequest, Repository, Result, digest, read_json, slug, write_json,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

mod history;

// Web and MCP clients represent revision IDs as JSON numbers.
const MAX_REV: u64 = (1 << 53) - 1;
const LEASE_SECONDS: u64 = 1200;
pub(crate) const DEFAULT_SOURCE_REFS: usize = 12;
pub(crate) const USE_CASE_SOURCE_REFS: usize = 20;

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Change {
    pub expected_revision: u64,
    pub idempotency_key: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MissingUseCase {
    pub expected_revision: u64,
    pub idempotency_key: String,
    pub use_case_id: String,
    pub reviewer: String,
    pub reason: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SourceRef {
    pub source_id: String,
    pub start_line: usize,
    pub end_line: usize,
    pub evidence_id: String,
    pub side: Side,
}
#[derive(
    Clone, Copy, Debug, Serialize, Deserialize, Eq, PartialEq, Ord, PartialOrd, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Business,
    Implementation,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, Eq, PartialEq, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Observed,
    Candidate,
    Unresolved,
    Conflict,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Statement {
    pub id: String,
    pub profile_id: String,
    pub section_id: String,
    pub text: String,
    pub status: Status,
    pub reason: Option<String>,
    pub source_refs: Vec<SourceRef>,
    /// UC field key -> evidence IDs from this statement's verified sourceRefs.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub claim_evidence: BTreeMap<String, Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fields: Option<BTreeMap<String, String>>,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Submit {
    pub expected_revision: u64,
    pub idempotency_key: String,
    pub statements: Vec<Statement>,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Human,
    Agent,
    Generated,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Draft {
    pub draft_id: String,
    pub origin: Origin,
    pub statements: Vec<Statement>,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum DecisionKind {
    Confirmed,
    Deferred,
    Rejected,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Decision {
    pub statement_id: String,
    pub decision: DecisionKind,
    pub reason: Option<String>,
    pub next_owner: Option<String>,
    pub next_action: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReviewInput {
    pub expected_revision: u64,
    pub idempotency_key: String,
    pub reviewer: String,
    pub decisions: Vec<Decision>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Review {
    pub reviewer: String,
    pub decisions: Vec<Decision>,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum State {
    ScopeFrozen,
    Investigating,
    ReviewReady,
    Reviewed,
    Cancelled,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Workflow {
    pub run_id: String,
    pub snapshot_id: String,
    pub revision: u64,
    pub state: State,
    pub lease_until: Option<u64>,
    pub draft: Option<Draft>,
    pub review: Option<Review>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery: Option<crate::generation::Recovery>,
    /// A human explicitly requested one new use case, not a general repair.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_supplement: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub file_dispositions: Vec<crate::generation::FileDisposition>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Event {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    key_index: Option<history::KeyIndex>,
    view: Workflow,
    idempotency_key: String,
    request_hash: String,
    secret: Option<String>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Claim {
    pub attempt_id: String,
    pub workflow: Workflow,
}

fn now() -> Result<u64> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| Error::Unavailable)?
        .as_secs())
}
fn check_text(text: &str, max: usize) -> Result<()> {
    if text.trim().is_empty() || text.len() > max || text.contains('\0') {
        return Err(Error::Invalid("入力の長さまたは内容が不正です"));
    }
    Ok(())
}
fn optional_text(text: &Option<String>, max: usize) -> Result<()> {
    text.as_deref().map_or(Ok(()), |s| check_text(s, max))
}
fn hash_input(tag: &str, input: &impl Serialize) -> Result<String> {
    serde_json::to_vec(&(tag, input))
        .map(digest)
        .map_err(|_| Error::Unavailable)
}

impl Workflow {
    pub fn repair_target_ids(&self) -> Vec<&str> {
        if !matches!(self.state, State::ScopeFrozen | State::Investigating)
            || self
                .draft
                .as_ref()
                .is_none_or(|d| d.origin != Origin::Generated)
        {
            return Vec::new();
        }
        let blocked: BTreeSet<_> = self
            .draft
            .iter()
            .flat_map(|d| &d.statements)
            .filter(|s| s.profile_id == "book_coverage")
            .map(|s| &s.id)
            .collect();
        self.review
            .iter()
            .flat_map(|r| &r.decisions)
            .filter(|d| {
                self.pending_supplement
                    .as_ref()
                    .is_none_or(|target| target == &d.statement_id)
            })
            .filter(|d| !blocked.contains(&d.statement_id))
            .filter(|d| matches!(d.decision, DecisionKind::Rejected | DecisionKind::Deferred))
            .map(|d| d.statement_id.as_str())
            .collect()
    }
}

fn merge_agent_repairs(view: &Workflow, edits: &[Statement]) -> Result<Vec<Statement>> {
    let old = view.draft.as_ref().ok_or(Error::Conflict)?;
    let allowed: BTreeSet<_> = view.repair_target_ids().into_iter().collect();
    if edits.is_empty() || allowed.is_empty() {
        return Err(Error::Invalid(
            "差戻し・留保された記述だけを再調査してください",
        ));
    }
    let mut changed = BTreeMap::new();
    for edit in edits {
        let prior = old
            .statements
            .iter()
            .find(|s| s.id == edit.id)
            .ok_or(Error::Invalid("再調査の対象記述が見つかりません"))?;
        let identity = |s: &Statement| {
            s.fields
                .as_ref()
                .and_then(|f| f.get("useCaseId").or_else(|| f.get("ruleId")))
                .cloned()
        };
        if !allowed.contains(edit.id.as_str())
            || prior.profile_id != edit.profile_id
            || prior.section_id != edit.section_id
            || identity(prior) != identity(edit)
            || changed.insert(edit.id.as_str(), edit).is_some()
        {
            return Err(Error::Invalid(
                "再調査は差戻し・留保の対象と同じ ID・章・用例に限定されます",
            ));
        }
    }
    Ok(old
        .statements
        .iter()
        .map(|s| changed.remove(s.id.as_str()).unwrap_or(s).clone())
        .collect())
}

fn carry_unchanged_decisions(view: &mut Workflow, next: &[Statement]) -> Result<()> {
    let (Some(prior), Some(review)) = (&view.draft, &mut view.review) else {
        view.review = None;
        return Ok(());
    };
    let previous: BTreeMap<_, _> = prior.statements.iter().map(|row| (&row.id, row)).collect();
    let mut unchanged = BTreeSet::new();
    let mut changed_rules = BTreeSet::new();
    // Carry approvals only within a closed, explicit dependency map. A renamed,
    // newly introduced or removed shared rule, changed scope or an edited
    // overview may change the meaning of every use case.
    let mut reset = false;
    let mut changed = BTreeSet::new();
    for row in next {
        if let Some(old) = previous.get(&row.id)
            && hash_input("carry-statement", old)? == hash_input("carry-statement", row)?
        {
            unchanged.insert(&row.id);
            continue;
        }
        changed.insert(&row.id);
        match row.profile_id.as_str() {
            "book_overview" | "technical_overview" => reset = true,
            "business_rule" => {
                let Some(old) = previous.get(&row.id) else {
                    reset = true;
                    continue;
                };
                if let Some(id) = crate::generation::business_rule_id(row)
                    && Some(id) == crate::generation::business_rule_id(old)
                    && row.status == Status::Observed
                    && old.status == Status::Observed
                    && row.fields.as_ref().and_then(|f| f.get("scope"))
                        == old.fields.as_ref().and_then(|f| f.get("scope"))
                {
                    changed_rules.insert(id);
                } else {
                    reset = true;
                }
            }
            _ => {}
        }
    }
    for row in &prior.statements {
        if unchanged.contains(&row.id) {
            continue;
        }
        match row.profile_id.as_str() {
            "book_overview" | "technical_overview" => reset = true,
            "business_rule"
                if !changed.contains(&row.id)
                    || crate::generation::business_rule_id(row)
                        .is_none_or(|id| !changed_rules.contains(id)) =>
            {
                reset = true
            }
            _ => {}
        }
    }
    // A manual revision can add, delete or renumber use cases just like
    // request_missing_use_case. The old overview decisions concern the old
    // roster. Text-only edits and reordering do not change the roster.
    fn roster(rows: &[Statement]) -> BTreeSet<&str> {
        rows.iter()
            .filter(|row| row.profile_id == "use_case")
            .filter_map(|row| row.fields.as_ref()?.get("useCaseId").map(String::as_str))
            .collect()
    }
    if !reset && (!changed_rules.is_empty() || roster(&prior.statements) != roster(next)) {
        for row in next {
            if matches!(
                row.profile_id.as_str(),
                "book_overview" | "technical_overview"
            ) {
                unchanged.remove(&row.id);
            }
        }
    }
    if !changed_rules.is_empty() && !reset {
        // Old books with missing/implicit mappings cannot prove independence.
        // Check both sides: a simultaneous removal of the last link is not proof
        // that all the other approved cases became independent.
        for rows in [prior.statements.as_slice(), next] {
            let mut represented = BTreeSet::new();
            for row in rows.iter().filter(|row| row.profile_id == "use_case") {
                if crate::generation::case_rule_ids(row).next().is_none() {
                    reset = true;
                }
                for rule in crate::generation::case_rule_ids(row) {
                    if changed_rules.contains(rule) {
                        represented.insert(rule);
                        unchanged.remove(&row.id);
                    }
                }
            }
            if represented != changed_rules {
                reset = true;
            }
        }
    }
    review
        .decisions
        .retain(|d| !reset && unchanged.contains(&d.statement_id));
    if review.decisions.is_empty() {
        view.review = None;
    }
    Ok(())
}

impl Repository {
    fn workflow_base(&self, project: &str, id: &str) -> Result<(PathBuf, Workflow)> {
        let run = self.run(project, id)?;
        let path = self.project(project)?.join("workflow").join(id);
        let view = Workflow {
            run_id: run.run_id,
            snapshot_id: run.input.snapshot_id,
            revision: 0,
            state: State::ScopeFrozen,
            lease_until: None,
            draft: None,
            review: None,
            recovery: None,
            pending_supplement: None,
            file_dispositions: Vec::new(),
        };
        Ok((path, view))
    }

    // A partial restore may contain the requested event but lack an earlier
    // revision. Use the same continuity check for explicit reads and appends;
    // inspect directory entries, not all the potentially large draft bodies.
    fn workflow_tip(dir: &Path) -> Result<u64> {
        let entries = match fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
            Err(_) => return Err(Error::Unavailable),
        };
        let mut highest = 0;
        let mut count = 0;
        for entry in entries {
            let entry = entry.map_err(|_| Error::Unavailable)?;
            let name = entry.file_name();
            if let Some(text) = name.to_str()
                && let Ok(n) = text.parse::<u64>()
            {
                if text.starts_with(['+', '0'])
                    || !entry.file_type().map_err(|_| Error::Unavailable)?.is_file()
                {
                    return Err(Error::Unavailable);
                }
                highest = highest.max(n);
                count += 1;
            }
        }
        if highest > MAX_REV || highest != count {
            return Err(Error::Unavailable);
        }
        Ok(highest)
    }

    fn latest_event(dir: &Path, base: &Workflow) -> Result<Option<Event>> {
        let highest = Self::workflow_tip(dir)?;
        if highest == 0 {
            return Ok(None);
        }
        Ok(Some(Self::workflow_event(dir, base, highest)?))
    }

    fn workflow_event(dir: &Path, base: &Workflow, revision: u64) -> Result<Event> {
        let event: Event = read_json(&dir.join(revision.to_string()))?;
        if event.view.revision != revision
            || event.view.run_id != base.run_id
            || event.view.snapshot_id != base.snapshot_id
        {
            return Err(Error::Unavailable);
        }
        Ok(event)
    }

    pub fn workflow(&self, project: &str, id: &str) -> Result<Workflow> {
        let (dir, base) = self.workflow_base(project, id)?;
        Ok(Self::latest_event(&dir, &base)?.map_or(base, |e| e.view))
    }

    pub fn workflow_at(&self, project: &str, id: &str, revision: u64) -> Result<Workflow> {
        let (dir, base) = self.workflow_base(project, id)?;
        if revision == 0 {
            return Ok(base);
        }
        if revision > MAX_REV || revision > Self::workflow_tip(&dir)? {
            return Err(Error::Missing);
        }
        Ok(Self::workflow_event(&dir, &base, revision)?.view)
    }

    fn append_workflow(
        &self,
        project: &str,
        id: &str,
        expected: u64,
        key: &str,
        request_hash: String,
        change: impl FnOnce(&mut Workflow, Option<&str>) -> Result<Option<String>>,
    ) -> Result<Event> {
        slug(key)?;
        let (dir, base) = self.workflow_base(project, id)?;
        let latest = Self::latest_event(&dir, &base)?;
        let revision = latest.as_ref().map_or(0, |e| e.view.revision);
        // Every write occupies an immutable revision. No lock is held during source verification.
        // The atomic create of the next revision is the compare-and-set across HTTP/MCP processes.
        let (index, found) = history::PendingIndex::lookup(&dir, &base, latest.as_ref(), key)?;
        if let Some(n) = found {
            let previous = Self::workflow_event(&dir, &base, n)?;
            if previous.idempotency_key != key {
                return Err(Error::Unavailable);
            }
            return if previous.request_hash == request_hash {
                Ok(previous)
            } else {
                Err(Error::Conflict)
            };
        }
        if revision != expected || expected >= MAX_REV {
            return Err(Error::Conflict);
        }
        let (mut view, old_secret) = latest.map_or((base, None), |e| (e.view, e.secret));
        view.revision += 1;
        let secret = change(&mut view, old_secret.as_deref())?;
        let mut event = Event {
            key_index: index.seal(&dir, &view, key),
            view,
            idempotency_key: key.to_owned(),
            request_hash,
            secret,
        };
        let path = dir.join(event.view.revision.to_string());
        match write_json(&path, &event) {
            Ok(()) => Ok(event),
            Err(Error::Conflict) => {
                let winner: Event = read_json(&path)?;
                if winner.idempotency_key == key && winner.request_hash == event.request_hash {
                    // A simultaneous replay of this exact request won.
                    event = winner;
                    Ok(event)
                } else {
                    Err(Error::Conflict)
                }
            }
            Err(e) => Err(e),
        }
    }

    /// Human decisions bind both the latest reviewed content and the exact
    /// assembly epoch. Accept an identical immediate retry, never a stale replay.
    pub(crate) fn generation_decision(
        &self,
        project: &str,
        id: &str,
        expected: u64,
        key: &str,
        input: &impl Serialize,
        apply: impl FnOnce(&mut Workflow) -> Result<()>,
    ) -> Result<()> {
        let current = self.workflow(project, id)?;
        if self.run(project, id)?.case_id.is_none()
            || !(expected..=expected.saturating_add(1)).contains(&current.revision)
        {
            return Err(Error::Conflict);
        }
        let event = self.append_workflow(
            project,
            id,
            expected,
            key,
            hash_input("generation-review", input)?,
            |view, _| {
                if !matches!(view.state, State::Reviewed | State::ReviewReady)
                    || !view
                        .draft
                        .as_ref()
                        .is_some_and(|d| d.origin == Origin::Generated)
                {
                    return Err(Error::Conflict);
                }
                apply(view)?;
                Ok(None)
            },
        )?;
        if event.view.revision != expected.saturating_add(1) {
            return Err(Error::Conflict);
        }
        Ok(())
    }

    pub fn claim(&self, project: &str, id: &str, input: Change) -> Result<Claim> {
        let managed = self.run(project, id)?.case_id.is_some();
        let generation = self.generation(project, id);
        let repair = managed
            && generation
                .as_ref()
                .is_ok_and(|g| g.workflow_revision.is_some());
        if (generation.is_ok() || managed) && !repair {
            return Err(Error::Conflict);
        }
        let request_hash = hash_input("claim", &input)?;
        let t = now()?;
        let event = self.append_workflow(
            project,
            id,
            input.expected_revision,
            &input.idempotency_key,
            request_hash,
            |view, _| {
                if repair && view.repair_target_ids().is_empty() {
                    return Err(Error::Invalid(
                        "先に差戻し・留保を保存して再調査を開始してください",
                    ));
                }
                if view.state != State::ScopeFrozen
                    && !(view.state == State::Investigating
                        && view.lease_until.is_some_and(|x| x <= t))
                {
                    return Err(Error::Conflict);
                }
                view.state = State::Investigating;
                view.lease_until = Some(t + LEASE_SECONDS);
                Ok(Some(Uuid::new_v4().to_string()))
            },
        )?;
        Ok(Claim {
            attempt_id: event.secret.ok_or(Error::Unavailable)?,
            workflow: event.view,
        })
    }

    pub fn verified_quote(
        &self,
        project: &str,
        snapshot: &str,
        reference: &SourceRef,
    ) -> Result<Evidence> {
        self.quote_batch(project, snapshot)?.verify(reference)
    }

    pub(crate) fn quote_batch<'a>(
        &'a self,
        project: &'a str,
        snapshot: &'a str,
    ) -> Result<QuoteBatch<'a>> {
        let files = self
            .snapshot(project, snapshot)?
            .files
            .into_iter()
            .map(|f| (f.source_id.clone(), f))
            .collect();
        Ok(QuoteBatch {
            repo: self,
            project,
            snapshot,
            files,
        })
    }
}

/// A single fixed manifest lookup per operation. Blob hashes and quoted lines
/// are still checked against disk, never reused across approvals or exports.
pub(crate) struct QuoteBatch<'a> {
    repo: &'a Repository,
    project: &'a str,
    snapshot: &'a str,
    files: BTreeMap<String, crate::FileMeta>,
}
impl QuoteBatch<'_> {
    pub(crate) fn verify(&self, reference: &SourceRef) -> Result<Evidence> {
        let file = self.files.get(&reference.source_id).ok_or(Error::Missing)?;
        let evidence = self.repo.evidence_file(
            self.project,
            self.snapshot,
            file.clone(),
            ReadRequest {
                source_id: reference.source_id.clone(),
                start_line: reference.start_line,
                end_line: reference.end_line,
            },
        )?;
        if evidence.evidence_id != reference.evidence_id {
            return Err(Error::Invalid("根拠 ID が固定版の原文と一致しません"));
        }
        Ok(evidence)
    }
}
impl Repository {
    pub(crate) fn validate_statements(
        &self,
        project: &str,
        snapshot: &str,
        rows: &[Statement],
    ) -> Result<()> {
        self.validate_statements_with_limits(project, snapshot, rows, 250, 500)
    }

    pub(crate) fn validate_statements_with_limits(
        &self,
        project: &str,
        snapshot: &str,
        rows: &[Statement],
        max_rows: usize,
        max_quotes: usize,
    ) -> Result<()> {
        if rows.is_empty() || rows.len() > max_rows {
            return Err(Error::Invalid("記述の件数が範囲外です"));
        }
        let mut ids = BTreeSet::new();
        let mut evidence = BTreeMap::new();
        let mut total_quotes = 0;
        let quotes = self.quote_batch(project, snapshot)?;
        for s in rows {
            slug(&s.id)?;
            slug(&s.profile_id)?;
            check_text(&s.section_id, 160)?;
            check_text(&s.text, 4000)?;
            optional_text(&s.reason, 1500)?;
            if let Some(fields) = &s.fields {
                crate::handoff::validate_template_fields(&s.profile_id, &s.section_id, fields)?;
            }
            total_quotes += s.source_refs.len();
            if !ids.insert(&s.id) {
                return Err(Error::Invalid("記述 ID が重複しています"));
            }
            if total_quotes > max_quotes {
                return Err(Error::Invalid("草案全体の根拠件数が上限を超えています"));
            }
            // A paired UC binds both books and their field-level evidence in a single row.
            let row_limit = if s.profile_id == "use_case" {
                USE_CASE_SOURCE_REFS
            } else {
                DEFAULT_SOURCE_REFS
            };
            if s.source_refs.len() > row_limit {
                return Err(Error::Invalid(
                    "根拠はユースケース 1 件につき 20 箇所、その他の記述は 1 件につき 12 箇所までです",
                ));
            }
            let mut sides = BTreeSet::new();
            let mut refs = BTreeSet::new();
            for r in &s.source_refs {
                let key = (&r.source_id, r.start_line, r.end_line, &r.evidence_id);
                if !refs.insert(&r.evidence_id) {
                    return Err(Error::Invalid("同じ原文を重複登録できません"));
                }
                if let std::collections::btree_map::Entry::Vacant(e) = evidence.entry(key) {
                    quotes.verify(r)?;
                    e.insert(());
                }
                sides.insert(r.side);
            }
            match s.status {
                Status::Observed if s.source_refs.is_empty() => {
                    return Err(Error::Invalid("観測済みの記述には根拠が必要です"));
                }
                Status::Conflict if sides.len() != 2 || s.reason.is_none() => {
                    return Err(Error::Invalid(
                        "相違には資料側と実装側の別々の根拠および理由が必要です",
                    ));
                }
                Status::Candidate | Status::Unresolved if s.reason.is_none() => {
                    return Err(Error::Invalid("候補・未確認には理由が必要です"));
                }
                _ => {}
            }
        }
        Ok(())
    }

    pub fn submit(
        &self,
        project: &str,
        id: &str,
        input: Submit,
        attempt: Option<&str>,
    ) -> Result<Workflow> {
        if self
            .generation(project, id)
            .is_ok_and(|g| g.workflow_revision.is_none())
        {
            return Err(Error::Conflict);
        }
        if let Some(a) = attempt {
            slug(a)?;
        }
        let request_hash = hash_input("submit", &(&input, attempt))?;
        let managed = self.run(project, id)?.case_id.is_some();
        let t = now()?;
        Ok(self
            .append_workflow(
                project,
                id,
                input.expected_revision,
                &input.idempotency_key,
                request_hash.clone(),
                |view, secret| {
                    if view
                        .recovery
                        .as_ref()
                        .is_some_and(|rec| rec.started_revision == input.expected_revision)
                    {
                        return Err(Error::Conflict);
                    }
                    let active = view.state == State::Investigating
                        && view.lease_until.is_some_and(|x| x > t);
                    let repair = attempt.is_some()
                        && managed
                        && view
                            .draft
                            .as_ref()
                            .is_some_and(|d| d.origin == Origin::Generated);
                    let origin = match attempt {
                        Some(token) if active && secret == Some(token) && repair => {
                            Origin::Generated
                        }
                        Some(token) if active && secret == Some(token) => Origin::Agent,
                        None if view.state == State::ScopeFrozen
                            || (view.state == State::Investigating && !active) =>
                        {
                            if view
                                .draft
                                .as_ref()
                                .is_some_and(|draft| draft.origin == Origin::Generated)
                            {
                                Origin::Generated
                            } else {
                                Origin::Human
                            }
                        }
                        _ => return Err(Error::Conflict),
                    };
                    let repaired;
                    let statements = if repair {
                        repaired = merge_agent_repairs(view, &input.statements)?;
                        &repaired
                    } else {
                        &input.statements
                    };
                    if origin == Origin::Generated
                        || statements
                            .iter()
                            .any(|s| s.profile_id == "use_case" || !s.claim_evidence.is_empty())
                    {
                        let policy = self.claim_policy(project, id, &view.snapshot_id)?;
                        for row in &input.statements {
                            policy.validate(row)?;
                        }
                    }
                    if origin == Origin::Generated {
                        self.check_book_revision_scope(project, id, &view.snapshot_id, statements)?;
                        self.validate_statements_with_limits(
                            project,
                            &view.snapshot_id,
                            statements,
                            crate::generation::MAX_BOOK_ROWS,
                            crate::generation::MAX_BOOK_QUOTES,
                        )?;
                    } else {
                        // A managed Run has a frozen scope even before the first
                        // generation plan is started. A manual draft cannot widen it.
                        if managed {
                            let allowed: BTreeSet<_> = self
                                .run_snapshot(project, id)?
                                .files
                                .into_iter()
                                .map(|f| f.source_id)
                                .collect();
                            if statements
                                .iter()
                                .flat_map(|s| &s.source_refs)
                                .any(|r| !allowed.contains(&r.source_id))
                            {
                                return Err(Error::Invalid(
                                    "指定範囲外の根拠は設計書に追加できません",
                                ));
                            }
                        }
                        self.validate_statements(project, &view.snapshot_id, statements)?;
                    }
                    if managed && origin == Origin::Generated {
                        carry_unchanged_decisions(view, statements)?;
                    } else {
                        view.review = None;
                    }
                    view.pending_supplement = None;
                    view.file_dispositions.clear();
                    view.draft = Some(Draft {
                        draft_id: digest(format!(
                            "genzu.draft.v1\0{project}\0{id}\0{}\0{request_hash}",
                            view.revision
                        )),
                        origin,
                        statements: statements.clone(),
                    });
                    view.state = State::ReviewReady;
                    view.lease_until = None;
                    Ok(None)
                },
            )?
            .view)
    }

    pub(crate) fn submit_generated(
        &self,
        project: &str,
        id: &str,
        input: Submit,
    ) -> Result<Workflow> {
        let request_hash = hash_input("generation-assembly", &input)?;
        Ok(self
            .append_workflow(
                project,
                id,
                input.expected_revision,
                &input.idempotency_key,
                request_hash.clone(),
                |view, _| {
                    if view.state != State::ScopeFrozen {
                        return Err(Error::Conflict);
                    }
                    self.validate_statements_with_limits(
                        project,
                        &view.snapshot_id,
                        &input.statements,
                        crate::generation::MAX_BOOK_ROWS,
                        crate::generation::MAX_BOOK_QUOTES,
                    )?;
                    if let Some(rec) = &view.recovery {
                        if rec.started_revision != input.expected_revision {
                            return Err(Error::Conflict);
                        }
                        let mut prior = self.workflow_at(project, id, rec.started_revision - 1)?;
                        carry_unchanged_decisions(&mut prior, &input.statements)?;
                        // Summaries and use cases are regenerated, so even an
                        // identical sentence must be checked against new details.
                        let keep: BTreeSet<_> = input
                            .statements
                            .iter()
                            .filter(|r| {
                                !crate::generation::DUAL_PROFILES.contains(&r.profile_id.as_str())
                                    && r.profile_id != "book_coverage"
                                    && !rec.unit_ids.iter().any(|u| {
                                        r.id.strip_prefix(u).is_some_and(|v| v.starts_with('-'))
                                    })
                            })
                            .map(|r| &r.id)
                            .collect();
                        if let Some(mut saved) = prior.review {
                            saved.decisions.retain(|d| keep.contains(&d.statement_id));
                            view.review = (!saved.decisions.is_empty()).then_some(saved);
                        }
                    }
                    view.draft = Some(Draft {
                        draft_id: digest(format!("genzu.book.v1\0{project}\0{id}\0{request_hash}")),
                        origin: Origin::Generated,
                        statements: input.statements.clone(),
                    });
                    view.state = State::ReviewReady;
                    view.lease_until = None;
                    Ok(None)
                },
            )?
            .view)
    }

    pub fn review(&self, project: &str, id: &str, input: ReviewInput) -> Result<Workflow> {
        self.review_with_mode(project, id, input, false)
    }

    pub fn review_increment(
        &self,
        project: &str,
        id: &str,
        input: ReviewInput,
    ) -> Result<Workflow> {
        if self.run(project, id)?.case_id.is_none() {
            return Err(Error::Invalid(
                "用例単位の照合は復元案件の Run で使ってください",
            ));
        }
        self.review_with_mode(project, id, input, true)
    }

    fn review_with_mode(
        &self,
        project: &str,
        id: &str,
        input: ReviewInput,
        incremental: bool,
    ) -> Result<Workflow> {
        let request_hash = hash_input(
            if incremental {
                "review-increment"
            } else {
                "review"
            },
            &input,
        )?;
        Ok(self
            .append_workflow(
                project,
                id,
                input.expected_revision,
                &input.idempotency_key,
                request_hash,
                |view, _| {
                    if view.state != State::ReviewReady {
                        return Err(Error::Conflict);
                    }
                    check_text(&input.reviewer, 200)?;
                    let draft = view.draft.as_ref().ok_or(Error::Unavailable)?;
                    let (max_rows, max_quotes) = if matches!(draft.origin, Origin::Generated) {
                        (
                            crate::generation::MAX_BOOK_ROWS,
                            crate::generation::MAX_BOOK_QUOTES,
                        )
                    } else {
                        (250, 500)
                    };
                    if input.decisions.is_empty()
                        || input.decisions.len() > max_rows
                        || (!incremental && input.decisions.len() != draft.statements.len())
                    {
                        return Err(Error::Invalid("対象記述の処置を指定してください"));
                    }
                    if incremental
                        && view
                            .review
                            .as_ref()
                            .is_some_and(|r| r.reviewer != input.reviewer)
                    {
                        return Err(Error::Invalid(
                            "続きの照合には保存済みの確認者名を使ってください",
                        ));
                    }
                    let rows: BTreeMap<_, _> =
                        draft.statements.iter().map(|s| (&s.id, s)).collect();
                    let mut decided = BTreeSet::new();
                    let policy = self.claim_policy(project, id, &view.snapshot_id)?;
                    for d in &input.decisions {
                        let status = rows
                            .get(&d.statement_id)
                            .ok_or(Error::Invalid("存在しない記述への処置です"))?;
                        if !decided.insert(&d.statement_id) {
                            return Err(Error::Invalid("処置が重複しています"));
                        }
                        if d.decision == DecisionKind::Confirmed
                            && (draft.origin == Origin::Generated
                                || status.profile_id == "use_case")
                        {
                            policy.validate(status)?;
                            if let Some(issue) = status.fields.as_ref().and_then(|fields| {
                                crate::quality::recovery_gap(&status.profile_id, fields)
                            }) {
                                return Err(Error::Invalid(issue.action));
                            }
                        }
                        optional_text(&d.reason, 1500)?;
                        optional_text(&d.next_owner, 200)?;
                        optional_text(&d.next_action, 1500)?;
                        match d.decision {
                            DecisionKind::Confirmed if status.status != Status::Observed => {
                                return Err(Error::Invalid("観測済み以外を確認済みにできません"));
                            }
                            DecisionKind::Confirmed
                                if status.fields.as_ref().is_some_and(|fields| {
                                    !crate::handoff::missing_template_fields(
                                        &status.profile_id,
                                        &status.section_id,
                                        fields,
                                    )
                                    .is_empty()
                                }) =>
                            {
                                return Err(Error::Invalid(
                                    "確認にはテンプレートの必須項目を入力してください",
                                ));
                            }
                            DecisionKind::Deferred
                                if d.reason.is_none()
                                    || d.next_owner.is_none()
                                    || d.next_action.is_none() =>
                            {
                                return Err(Error::Invalid(
                                    "留保には理由・次担当・次の確認が必要です",
                                ));
                            }
                            DecisionKind::Rejected if d.reason.is_none() => {
                                return Err(Error::Invalid("差戻し理由が必要です"));
                            }
                            _ => {}
                        }
                    }
                    self.validate_statements_with_limits(
                        project,
                        &view.snapshot_id,
                        &draft.statements,
                        max_rows,
                        max_quotes,
                    )?;
                    let mut merged: BTreeMap<_, _> = if incremental {
                        view.review
                            .iter()
                            .flat_map(|r| &r.decisions)
                            .map(|d| (d.statement_id.clone(), d.clone()))
                            .collect()
                    } else {
                        BTreeMap::new()
                    };
                    for d in &input.decisions {
                        merged.insert(d.statement_id.clone(), d.clone());
                    }
                    let decisions: Vec<_> = draft
                        .statements
                        .iter()
                        .filter_map(|row| merged.remove(&row.id))
                        .collect();
                    view.state = if decisions.len() == draft.statements.len() {
                        State::Reviewed
                    } else {
                        State::ReviewReady
                    };
                    let confirmed: BTreeSet<_> = decisions
                        .iter()
                        .filter(|d| d.decision == DecisionKind::Confirmed)
                        .map(|d| &d.statement_id)
                        .collect();
                    view.file_dispositions.retain(|d| {
                        d.statement_id
                            .as_ref()
                            .is_none_or(|id| confirmed.contains(id))
                    });
                    view.review = Some(Review {
                        reviewer: input.reviewer.clone(),
                        decisions,
                    });
                    Ok(None)
                },
            )?
            .view)
    }

    /// Human-authorized expansion inside the existing scope. The stub is
    /// *unresolved*: only the existing lease + repair endpoint can replace it,
    /// and a new human review is required before handoff.
    pub fn request_missing_use_case(
        &self,
        project: &str,
        id: &str,
        input: MissingUseCase,
    ) -> Result<Workflow> {
        check_text(&input.reason, 1500)?;
        check_text(&input.reviewer, 200)?;
        let request_hash = hash_input("missing-use-case", &input)?;
        let statement_id = format!("missing-{}", &request_hash[..32]);
        let placeholder = Statement {
            id: statement_id.clone(),
            profile_id: "use_case".into(),
            section_id: "main".into(),
            text: "業務一覧から追加調査を依頼。処理と根拠は未確認。".into(),
            status: Status::Unresolved,
            reason: Some(input.reason.clone()),
            source_refs: vec![],
            claim_evidence: BTreeMap::new(),
            fields: Some(BTreeMap::from([
                ("useCaseId".into(), input.use_case_id.clone()),
                ("title".into(), format!("追加調査：{}", input.use_case_id)),
            ])),
        };
        crate::generation::validate_use_cases(std::slice::from_ref(&placeholder))?;
        let plan = self.generation(project, id)?;
        if plan.workflow_revision.is_none()
            || !plan.planned_profiles.iter().any(|p| p == "use_case")
        {
            return Err(Error::Conflict);
        }
        self.generation_decision(project, id, input.expected_revision, &input.idempotency_key,
            &("missing-use-case", &input), |view| {
                if view.review.as_ref().is_some_and(|r|r.reviewer!=input.reviewer) {
                    return Err(Error::Invalid("追加調査は保存済みの確認者名で依頼してください"));
                }
                let draft = view.draft.as_mut().ok_or(Error::Conflict)?;
                draft.statements.push(placeholder);
                self.check_book_revision_scope(project, id, &view.snapshot_id, &draft.statements)?;
                self.validate_statements_with_limits(project, &view.snapshot_id,&draft.statements,
                    crate::generation::MAX_BOOK_ROWS, crate::generation::MAX_BOOK_QUOTES)?;
                draft.draft_id = digest(format!("genzu.supplement.v1\0{project}\0{id}\0{request_hash}"));
                let review = view.review.get_or_insert_with(||Review {
                    reviewer: input.reviewer.clone(), decisions: vec![]
                });
                // The old summaries described fewer use cases. Retain their text
                // but not the old approvals. Do not discard unrelated decisions.
                let overviews: BTreeSet<_>=draft.statements.iter()
                    .filter(|s|matches!(s.profile_id.as_str(),"book_overview"|"technical_overview"))
                    .map(|s|&s.id).collect();
                review.decisions.retain(|d|!overviews.contains(&d.statement_id));
                view.pending_supplement=Some(statement_id.clone());
                view.file_dispositions.clear();
                review.decisions.push(Decision {
                    statement_id,decision: DecisionKind::Deferred,reason: Some(input.reason.clone()),
                    next_owner: Some("担当 Agent".into()),next_action:Some("元の固定版で業務・技術の両面を調査し、根拠と一緒に同じ用例 ID へ提出する。".into()),
                });
                view.state = State::ScopeFrozen;
                view.lease_until = None;
                Ok(())
            })?;
        self.workflow_at(
            project,
            id,
            input
                .expected_revision
                .checked_add(1)
                .ok_or(Error::Conflict)?,
        )
    }

    pub fn end_or_reopen(
        &self,
        project: &str,
        id: &str,
        input: Change,
        reopen: bool,
    ) -> Result<Workflow> {
        let hash = hash_input(if reopen { "reopen" } else { "cancel" }, &input)?;
        let managed = self.run(project, id)?.case_id.is_some();
        Ok(self
            .append_workflow(
                project,
                id,
                input.expected_revision,
                &input.idempotency_key,
                hash,
                |view, _| {
                    if reopen {
                        if !matches!(
                            view.state,
                            State::ReviewReady | State::Reviewed | State::Cancelled
                        ) {
                            return Err(Error::Conflict);
                        }
                        view.state = State::ScopeFrozen;
                        if !view
                            .draft
                            .as_ref()
                            .is_some_and(|draft| draft.origin == Origin::Generated)
                        {
                            view.draft = None;
                        }
                        if !managed || view.draft.is_none() {
                            view.review = None;
                        }
                    } else {
                        if view
                            .recovery
                            .as_ref()
                            .is_some_and(|rec| rec.started_revision == input.expected_revision)
                        {
                            return Err(Error::Conflict);
                        }
                        if !matches!(view.state, State::ScopeFrozen | State::Investigating) {
                            return Err(Error::Conflict);
                        }
                        view.state = State::Cancelled;
                    }
                    view.lease_until = None;
                    Ok(None)
                },
            )?
            .view)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Import, InputFile};

    #[test]
    fn shared_rule_edit_uses_both_dependency_maps_and_falls_back_when_ambiguous() {
        let row = |id: &str, profile: &str, links: &[(&str, &str)]| Statement {
            id: id.into(),
            profile_id: profile.into(),
            section_id: "main".into(),
            text: "原文と照合済み".into(),
            status: Status::Observed,
            reason: None,
            source_refs: vec![],
            claim_evidence: BTreeMap::new(),
            fields: Some(links.iter().map(|&(k, v)| (k.into(), v.into())).collect()),
        };
        let rows = vec![
            row(
                "a",
                "business_rule",
                &[("ruleId", "BR-A"), ("scope", "申請")],
            ),
            row(
                "b",
                "business_rule",
                &[("ruleId", "BR-B"), ("scope", "照会")],
            ),
            row("one", "use_case", &[("ruleIds", "BR-A")]),
            row("both", "use_case", &[("ruleIds", "BR-B, BR-A")]),
            row("two", "use_case", &[("ruleIds", "BR-B")]),
            row("business", "book_overview", &[]),
            row("technical", "technical_overview", &[]),
            row("source", "implementation_map", &[]),
        ];
        let review = Review {
            reviewer: "担当者".into(),
            decisions: rows
                .iter()
                .map(|r| Decision {
                    statement_id: r.id.clone(),
                    decision: DecisionKind::Confirmed,
                    reason: None,
                    next_action: None,
                    next_owner: None,
                })
                .collect(),
        };
        let view = Workflow {
            run_id: "run".into(),
            snapshot_id: "snap".into(),
            revision: 3,
            state: State::ScopeFrozen,
            draft: Some(Draft {
                draft_id: "d".into(),
                origin: Origin::Generated,
                statements: rows.clone(),
            }),
            review: Some(review),
            lease_until: None,
            recovery: None,
            pending_supplement: None,
            file_dispositions: vec![],
        };
        let kept = |old: &Workflow, new: &[Statement]| {
            let mut copy = old.clone();
            carry_unchanged_decisions(&mut copy, new).unwrap();
            copy.review
                .into_iter()
                .flat_map(|review| review.decisions)
                .map(|d| d.statement_id)
                .collect::<Vec<_>>()
        };
        let mut revised = rows.clone();
        revised[0].text = "差戻し条件を追加".into();
        assert_eq!(kept(&view, &revised), ["b", "two", "source"]);
        let mut incomplete = revised.clone();
        incomplete[4].fields = None;
        assert!(kept(&view, &incomplete).is_empty());
        let mut legacy = view.clone();
        legacy.draft.as_mut().unwrap().statements[4].fields = None;
        assert!(kept(&legacy, &revised).is_empty());
        assert!(kept(&view, &revised[1..]).is_empty());
        revised[0]
            .fields
            .as_mut()
            .unwrap()
            .insert("scope".into(), "全業務".into());
        assert!(kept(&view, &revised).is_empty());
        let mut focused = view;
        focused.pending_supplement = Some("one".into());
        for d in &mut focused.review.as_mut().unwrap().decisions {
            d.decision = DecisionKind::Deferred;
        }
        assert_eq!(focused.repair_target_ids(), ["one"]);
        assert!(merge_agent_repairs(&focused, &[rows[4].clone()]).is_err());
    }

    #[test]
    fn only_paired_cases_expand_citations_and_all_quotes_still_require_verification() {
        let root = std::env::temp_dir().join(format!("genzu-refs-{}", Uuid::new_v4()));
        let repo = Repository::open(root.clone()).unwrap();
        let snap = repo
            .import(
                "p",
                Import {
                    files: vec![InputFile {
                        source_set_id: "source".into(),
                        relative_path: "Handler.java".into(),
                        text: "a\n".repeat(21),
                        archive_origin: None,
                    }],
                    excluded: Some(vec![]),
                    vcs_origins: vec![],
                },
            )
            .unwrap();
        let limits = crate::handoff::template_schema()["sourceRefLimits"].clone();
        assert_eq!(limits["default"], 12);
        assert_eq!(limits["use_case"], 20);
        let quote = |line| {
            let id = snap.files[0].source_id.clone();
            let e = repo
                .evidence(
                    "p",
                    &snap.snapshot_id,
                    ReadRequest {
                        source_id: id.clone(),
                        start_line: line,
                        end_line: line,
                    },
                )
                .unwrap();
            SourceRef {
                source_id: id,
                start_line: line,
                end_line: line,
                evidence_id: e.evidence_id,
                side: Side::Implementation,
            }
        };
        let mut row = Statement {
            id: "one".into(),
            profile_id: "use_case".into(),
            section_id: "main".into(),
            status: Status::Observed,
            reason: None,
            text: "受付から保存まで".into(),
            fields: None,
            claim_evidence: BTreeMap::new(),
            source_refs: (1..=20).map(quote).collect(),
        };
        let validate = |row: &Statement, total| {
            repo.validate_statements_with_limits(
                "p",
                &snap.snapshot_id,
                std::slice::from_ref(row),
                1,
                total,
            )
        };
        validate(&row, 20).unwrap();
        assert!(validate(&row, 19).is_err());
        row.source_refs.push(quote(21));
        assert!(validate(&row, 21).is_err());
        row.source_refs.pop();
        row.source_refs[19] = quote(1);
        assert!(validate(&row, 20).is_err());
        row.source_refs[19] = quote(20);
        row.source_refs[19].evidence_id = "0".repeat(64);
        assert!(validate(&row, 20).is_err());
        row.profile_id = "implementation_map".into();
        row.source_refs.truncate(13);
        assert!(validate(&row, 20).is_err());
        row.source_refs.pop();
        validate(&row, 20).unwrap();
        fs::remove_dir_all(root).unwrap();
    }
}
