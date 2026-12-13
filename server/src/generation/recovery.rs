//! Human-only changes to a generated book. The immutable workflow revision is the
//! authority. The generation SQLite book is a replayable projection, not an
//! independent approval: a crash after the CAS must never reopen an old gate.
use super::*;
use crate::workflow::{DecisionKind, Origin};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Recovery {
    pub assembly_revision: u64,
    pub started_revision: u64,
    pub unit_ids: Vec<String>,
    pub reviewer: String,
    pub reason: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RecoverUnits {
    pub snapshot_id: String,
    pub expected_revision: u64,
    pub assembly_revision: u64,
    pub idempotency_key: String,
    pub unit_ids: Vec<String>,
    pub reviewer: String,
    pub reason: String,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Treatment {
    Included,
    OutOfScope,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FileDecision {
    pub source_id: String,
    pub treatment: Treatment,
    pub reason: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ResolveSources {
    pub snapshot_id: String,
    pub expected_revision: u64,
    pub assembly_revision: u64,
    pub idempotency_key: String,
    pub reviewer: String,
    pub decisions: Vec<FileDecision>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileDisposition {
    pub revision: u64,
    pub source_id: String,
    pub treatment: Treatment,
    pub reason: String,
    pub reviewer: String,
    pub statement_id: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerationReview {
    pub revision: u64,
    pub editable: bool,
    pub sources: Vec<ReviewSource>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewSource {
    pub source_id: String,
    pub cited: bool,
    pub confirmed_statement: Option<String>,
    pub disposition: Option<FileDisposition>,
}

impl Book {
    // The triage section is unique to the frozen queue, including books created
    // before this feature. Never infer membership from an editable row or filename.
    fn triage_sources(&self) -> Result<BTreeSet<&str>> {
        let ids: BTreeSet<_> = self
            .units
            .iter()
            .filter(|u| {
                u.view.profile_id == "implementation_map" && u.view.section_id == "対象範囲"
            })
            .flat_map(|u| u.view.source_ids.iter().map(String::as_str))
            .collect();
        if ids.len() != self.scope.unclassified_count {
            return Err(Error::Unavailable);
        }
        Ok(ids)
    }

    fn review_status(&self, w: &Workflow) -> Result<GenerationReview> {
        let confirmed: BTreeSet<_> = w
            .review
            .iter()
            .flat_map(|r| &r.decisions)
            .filter(|d| d.decision == DecisionKind::Confirmed)
            .map(|d| &d.statement_id)
            .collect();
        let mut cited = BTreeSet::new();
        let mut included = BTreeMap::new();
        for row in w.draft.iter().flat_map(|d| &d.statements) {
            for r in &row.source_refs {
                cited.insert(r.source_id.as_str());
                if row.status == Status::Observed && confirmed.contains(&row.id) {
                    included
                        .entry(r.source_id.as_str())
                        .or_insert_with(BTreeSet::new)
                        .insert(row.id.as_str());
                }
            }
        }
        let dispositions: BTreeMap<_, _> = w
            .file_dispositions
            .iter()
            .map(|d| (d.source_id.as_str(), d))
            .collect();
        let sources = self
            .triage_sources()?
            .into_iter()
            .map(|id| {
                let cited = cited.contains(id);
                let matching = included.get(id);
                let disposition = dispositions
                    .get(id)
                    .copied()
                    .filter(|d| match d.treatment {
                        Treatment::Included => d.statement_id.as_deref().is_some_and(|statement| {
                            matching.is_some_and(|s| s.contains(statement))
                        }),
                        Treatment::OutOfScope => !cited,
                    })
                    .cloned();
                let confirmed_statement = disposition
                    .as_ref()
                    .and_then(|d| d.statement_id.clone())
                    .or_else(|| matching.and_then(|ids| ids.first().map(|s| (*s).to_owned())));
                ReviewSource {
                    source_id: id.into(),
                    cited,
                    confirmed_statement,
                    disposition,
                }
            })
            .collect();
        Ok(GenerationReview {
            revision: w.revision,
            editable: self.workflow_revision.is_some()
                && matches!(w.state, State::ReviewReady | State::Reviewed)
                && w.draft
                    .as_ref()
                    .is_some_and(|d| d.origin == Origin::Generated),
            sources,
        })
    }

    fn check_targets(&self, ids: &[String]) -> Result<()> {
        let selected: BTreeSet<_> = ids.iter().collect();
        if ids.is_empty()
            || selected.len() != ids.len()
            || self
                .units
                .iter()
                .filter(|u| {
                    selected.contains(&u.view.unit_id)
                        && u.view.status == UnitStatus::Blocked
                        && closing_unit(&u.view.profile_id).is_none()
                })
                .count()
                != ids.len()
        {
            return Err(Error::Invalid("停止中の明細を重複なく選択してください"));
        }
        Ok(())
    }

    fn resume_details(&mut self, recovery: &Recovery, prior: &Workflow) -> Result<()> {
        self.check_targets(&recovery.unit_ids)?;
        let draft = prior.draft.as_ref().ok_or(Error::Unavailable)?;
        // Preserve the *latest* human/agent edits, not the rows of the original
        // assembly. A manually added row need not have a piece-... identifier.
        let mut rows = BTreeMap::<&str, Vec<Statement>>::new();
        for row in &draft.statements {
            if closing_unit(&row.profile_id).is_none() && row.profile_id != "book_coverage" {
                let piece = row.id.rsplit_once('-').map_or("", |(p, _)| p);
                rows.entry(piece).or_default().push(row.clone());
            }
        }
        let targets: BTreeSet<_> = recovery.unit_ids.iter().collect();
        for unit in &mut self.units {
            if closing_unit(&unit.view.profile_id).is_some() {
                unit.reset_synthesis();
            } else {
                unit.rows = rows.remove(unit.view.unit_id.as_str()).unwrap_or_default();
                unit.view.statement_count = unit.rows.len();
                if targets.contains(&unit.view.unit_id) {
                    unit.retry_detail();
                }
            }
        }
        self.additional_details = rows.into_values().flatten().collect();
        self.start_revision = recovery.started_revision;
        self.workflow_revision = None;
        Ok(())
    }
}

impl UnitRecord {
    pub(super) fn retry_detail(&mut self) {
        self.view.status = UnitStatus::Pending;
        self.view.lease_until = None;
        self.view.retry_count = self.view.retry_count.saturating_add(1);
        self.view.attempts = 0;
        self.secret = None;
        self.accepted_digest = None;
        self.partial_receipts.clear();
    }

    pub(super) fn reset_synthesis(&mut self) {
        self.retry_detail();
        self.view.reason = Some("明細の更新に合わせて概要・用例を再作成します。".into());
        self.view.statement_count = 0;
        self.rows.clear();
    }
}

fn require_note(value: &str, limit: usize) -> Result<()> {
    if value.trim().is_empty() || value.len() > limit || value.contains('\0') {
        return Err(Error::Invalid("確認者と具体的な理由を記入してください"));
    }
    Ok(())
}

impl Repository {
    pub(super) fn sync_epoch(&self, project: &str, book: &mut Book) -> Result<()> {
        if !book.ready() {
            return Ok(());
        }
        let w = self.workflow(project, &book.run_id)?;
        // Assembly may have won its compare-and-set without flushing the pointer.
        if book.workflow_revision.is_none() && w.revision > book.start_revision {
            let first = self.workflow_at(project, &book.run_id, book.start_revision + 1)?;
            if first.state == State::ReviewReady
                && first.draft.is_some_and(|d| d.origin == Origin::Generated)
            {
                book.workflow_revision = Some(first.revision);
            }
        }
        if let Some(rec) = w.recovery.as_ref()
            && book.workflow_revision == Some(rec.assembly_revision)
        {
            let prior = self.workflow_at(project, &book.run_id, rec.started_revision - 1)?;
            book.resume_details(rec, &prior)?;
        }
        Ok(())
    }

    pub(super) fn attach_review(
        &self,
        project: &str,
        book: &Book,
        view: &mut GenerationView,
    ) -> Result<()> {
        let current = self.workflow(project, &book.run_id)?;
        view.next_action = resume_action(&current, Some(view))?;
        if book.workflow_revision.is_none() || self.run(project, &book.run_id)?.case_id.is_none() {
            return Ok(());
        }
        if current
            .recovery
            .as_ref()
            .is_some_and(|rec| book.workflow_revision == Some(rec.assembly_revision))
        {
            return Err(Error::Conflict);
        }
        let status = book.review_status(&current)?;
        view.scope.unclassified_count = status
            .sources
            .iter()
            .filter(|s| s.disposition.is_none())
            .count();
        view.review_control = Some(status);
        Ok(())
    }

    pub fn recover_generation(
        &self,
        project: &str,
        id: &str,
        input: RecoverUnits,
    ) -> Result<GenerationView> {
        require_note(&input.reviewer, 200)?;
        require_note(&input.reason, 1500)?;
        let mut conn = self.generation_db(project, id, false)?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(db_error)?;
        let mut book = self.read_book(&tx, project, id)?;
        self.generation_decision(
            project,
            id,
            input.expected_revision,
            &input.idempotency_key,
            &("recover-units", &input),
            |view| {
                if input.snapshot_id != book.snapshot_id
                    || book.workflow_revision != Some(input.assembly_revision)
                {
                    return Err(Error::Conflict);
                }
                let recovery = Recovery {
                    assembly_revision: input.assembly_revision,
                    started_revision: view.revision,
                    unit_ids: input.unit_ids.clone(),
                    reviewer: input.reviewer.trim().into(),
                    reason: input.reason.trim().into(),
                };
                book.resume_details(&recovery, view)?;
                view.recovery = Some(recovery);
                view.file_dispositions.clear();
                view.draft = None;
                view.review = None;
                view.lease_until = None;
                view.state = State::ScopeFrozen;
                Ok(())
            },
        )?;
        Self::write_book(&tx, &book)?;
        tx.commit().map_err(db_error)?;
        self.generation(project, id)
    }

    pub fn resolve_generation_sources(
        &self,
        project: &str,
        id: &str,
        input: ResolveSources,
    ) -> Result<GenerationView> {
        require_note(&input.reviewer, 200)?;
        if input.decisions.is_empty() || input.decisions.len() > crate::MAX_FILES {
            return Err(Error::Invalid("未分類資料を指定してください"));
        }
        let book = self.read_book(&self.generation_db(project, id, false)?, project, id)?;
        self.generation_decision(
            project,
            id,
            input.expected_revision,
            &input.idempotency_key,
            &("resolve-sources", &input),
            |view| {
                if input.snapshot_id != book.snapshot_id
                    || book.workflow_revision != Some(input.assembly_revision)
                {
                    return Err(Error::Conflict);
                }
                let snap = self.snapshot(project, &book.snapshot_id)?;
                let files: BTreeMap<_, _> = snap
                    .files
                    .iter()
                    .filter(|f| book.scope.source_set_ids.contains(&f.source_set_id))
                    .map(|f| (f.source_id.as_str(), f))
                    .collect();
                let mut candidates: BTreeMap<_, _> = book
                    .review_status(view)?
                    .sources
                    .into_iter()
                    .map(|s| (s.source_id.clone(), s))
                    .collect();
                let mut saved: BTreeMap<_, _> = view
                    .file_dispositions
                    .iter()
                    .cloned()
                    .map(|d| (d.source_id.clone(), d))
                    .collect();
                for row in &input.decisions {
                    let source = candidates
                        .remove(&row.source_id)
                        .ok_or(Error::Invalid("対象外または重複した資料です"))?;
                    let file = files
                        .get(row.source_id.as_str())
                        .ok_or(Error::Unavailable)?;
                    self.content(project, file)?;
                    require_note(&row.reason, 1500)?;
                    match row.treatment {
                        Treatment::Included if source.confirmed_statement.is_none() => {
                            return Err(Error::Invalid("根拠を引用した記述を先に確認してください"));
                        }
                        Treatment::OutOfScope if source.cited => {
                            return Err(Error::Invalid("草案に引用された資料は対象外にできません"));
                        }
                        _ => (),
                    }
                    saved.insert(
                        row.source_id.clone(),
                        FileDisposition {
                            revision: view.revision,
                            source_id: row.source_id.clone(),
                            reviewer: input.reviewer.trim().into(),
                            treatment: row.treatment,
                            statement_id: source.confirmed_statement,
                            reason: row.reason.trim().into(),
                        },
                    );
                }
                view.file_dispositions = saved.into_values().collect();
                Ok(())
            },
        )?;
        self.generation(project, id)
    }
}
