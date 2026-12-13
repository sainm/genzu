//! Scope- and revision-bound delivery checks for managed restoration Runs.
use crate::{
    Error, Repository, Result,
    generation::{GenerationView, UnitStatus},
    read_json,
    workflow::{DecisionKind, Origin, Review, State, Statement, Status, Workflow},
    write_json,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Coverage {
    pub run_id: String,
    pub snapshot_id: String,
    pub revision: u64,
    pub managed: bool,
    pub studio_required: bool,
    /// A complete job is not proof that discovery found every use case.
    pub discovery_complete: bool,
    pub discovery: Option<crate::discovery::Discovery>,
    pub rows: Vec<CoverageRow>,
    pub gaps: Vec<CoverageGap>,
    pub formal_allowed: bool,
    pub limited_allowed: bool,
    pub reasons: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CoverageRow {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub quality_findings: Vec<crate::quality::Finding>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pending_rule_ids: Vec<String>,
    /// Role labels are computed from the frozen plan, never supplied by the writer.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub source_roles: BTreeMap<String, crate::claim_evidence::SourceRole>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub claim_issue: Option<&'static str>,
    pub use_case_id: Option<String>,
    pub title: String,
    /// confirmed, review_pending, deferred, rejected, candidate, unresolved, conflict
    pub status: &'static str,
    pub evidence_count: usize,
    pub profile_id: String,
    pub statement_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub facets: Option<BTreeMap<&'static str, &'static str>>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CoverageGap {
    pub gap_id: String,
    pub reason: String,
    pub next_action: Option<String>,
    pub statement_ids: Vec<String>,
    pub use_case_ids: Vec<String>,
    pub blocking: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Managed {
    version: u32,
    run_id: String,
    snapshot_id: String,
}

impl Repository {
    fn delivery_marker(&self, project: &str, run_id: &str) -> Result<PathBuf> {
        crate::hash_id(run_id)?;
        Ok(self.project(project)?.join("managed-delivery").join(run_id))
    }

    pub fn mark_managed_delivery(&self, project: &str, run_id: &str) -> Result<()> {
        let run = self.run(project, run_id)?;
        let marker = Managed {
            version: 1,
            run_id: run.run_id,
            snapshot_id: run.input.snapshot_id,
        };
        write_json(&self.delivery_marker(project, run_id)?, &marker)
    }

    pub(crate) fn managed_delivery(&self, project: &str, view: &Workflow) -> Result<bool> {
        // The regular studio route marks the immutable Run itself. Auxiliary
        // markers allow fixture/administrative management of already saved Runs.
        if self.run(project, &view.run_id)?.case_id.is_some() {
            self.frozen_plan(project, &view.run_id)?
                .ok_or(Error::Unavailable)?;
            return Ok(true);
        }
        match read_json::<Managed>(&self.delivery_marker(project, &view.run_id)?) {
            Ok(m)
                if m.version == 1
                    && m.run_id == view.run_id
                    && m.snapshot_id == view.snapshot_id =>
            {
                Ok(true)
            }
            Ok(_) => Err(Error::Unavailable),
            Err(Error::Missing) => Ok(false),
            Err(e) => Err(e),
        }
    }

    pub fn coverage(&self, project: &str, run_id: &str) -> Result<Coverage> {
        let view = self.workflow(project, run_id)?;
        let managed = self.managed_delivery(project, &view)?;
        let generation = match self.generation(project, run_id) {
            Ok(g) if g.snapshot_id == view.snapshot_id => Some(g),
            Ok(_) => return Err(Error::Unavailable),
            Err(Error::Missing) => None,
            Err(e) => return Err(e),
        };
        let policy = self.claim_policy(project, run_id, &view.snapshot_id)?;
        let mut result = report(&view, generation.as_ref(), managed, &policy);
        // Never tell the UI to enable a gate for evidence that no longer exists.
        // Import storage is immutable, but files can be lost or damaged on disk.
        if result.formal_allowed || result.limited_allowed {
            let mut damaged = BTreeSet::new();
            let verify_all = result.formal_allowed;
            if let Some(draft) = &view.draft {
                let in_scope = |source_set: &str| {
                    generation
                        .as_ref()
                        .is_some_and(|g| g.scope.source_set_ids.iter().any(|s| s == source_set))
                };
                let confirmed = result
                    .rows
                    .iter()
                    .filter(|r| r.status == "confirmed")
                    .map(|r| r.statement_id.as_str())
                    .collect::<BTreeSet<_>>();
                // Repeated evidence has the same immutable evidence ID; verify once.
                let mut checked = BTreeMap::new();
                let quotes = self.quote_batch(project, &view.snapshot_id)?;
                for row in draft
                    .statements
                    .iter()
                    .filter(|r| verify_all || confirmed.contains(r.id.as_str()))
                {
                    for r in &row.source_refs {
                        let key = (&r.evidence_id, &r.source_id, r.start_line, r.end_line);
                        let ok = *checked.entry(key).or_insert_with(|| {
                            quotes
                                .verify(r)
                                .is_ok_and(|e| in_scope(&e.file.source_set_id))
                        });
                        if !ok {
                            damaged.insert(row.id.as_str());
                        }
                    }
                }
            }
            if !damaged.is_empty() {
                result.formal_allowed = false;
                result.reasons.push(format!(
                    "固定根拠を再取得できない確認済み記述が {} 件あります",
                    damaged.len()
                ));
                let draft_rows = view
                    .draft
                    .as_ref()
                    .map(|d| d.statements.as_slice())
                    .unwrap_or_default();
                let mut rules = confirmed_rule_ids(draft_rows, view.review.as_ref());
                for row in draft_rows.iter().filter(|s| policy.validate(s).is_err()) {
                    if let Some(id) = crate::generation::business_rule_id(row) {
                        rules.remove(id);
                    }
                }
                let statements = draft_rows
                    .iter()
                    .map(|s| (s.id.as_str(), s))
                    .collect::<BTreeMap<_, _>>();
                for id in &damaged {
                    if let Some(rule_id) = statements
                        .get(id)
                        .and_then(|r| crate::generation::business_rule_id(r))
                    {
                        rules.remove(rule_id);
                    }
                }
                for row in &mut result.rows {
                    if damaged.contains(row.statement_id.as_str()) {
                        row.status = "unresolved";
                    }
                    if let Some(statement) = statements.get(row.statement_id.as_str()) {
                        row.pending_rule_ids = pending_rule_ids(statement, &rules)
                            .into_iter()
                            .map(str::to_owned)
                            .collect();
                    }
                }
                result.limited_allowed = result.limited_allowed
                    && overviews_confirmed(&result.rows)
                    && result.rows.iter().any(|r| {
                        r.use_case_id.is_some()
                            && r.status == "confirmed"
                            && r.pending_rule_ids.is_empty()
                    });
            }
        }
        self.check_discovery(project, &view, generation.as_ref(), &mut result)?;
        Ok(result)
    }
}

fn collect_gaps(view: &Workflow, rows: &[CoverageRow]) -> Vec<CoverageGap> {
    let decisions: BTreeMap<_, _> = view
        .review
        .iter()
        .flat_map(|r| &r.decisions)
        .map(|d| (d.statement_id.as_str(), d))
        .collect();
    let statements: BTreeMap<_, _> = view
        .draft
        .iter()
        .flat_map(|d| &d.statements)
        .map(|s| (s.id.as_str(), s))
        .collect();
    let mut gaps = BTreeMap::new();
    for row in rows.iter().filter(|r| {
        matches!(
            r.status,
            "unresolved" | "candidate" | "conflict" | "rejected" | "deferred"
        )
    }) {
        let Some(statement) = statements.get(row.statement_id.as_str()) else {
            continue;
        };
        let decision = decisions.get(row.statement_id.as_str());
        let reason = decision
            .and_then(|d| d.reason.as_deref())
            .or(statement.reason.as_deref())
            .unwrap_or("根拠または処置を確認してください")
            .trim();
        let next = decision
            .and_then(|d| d.next_action.as_deref())
            .map(str::trim)
            .filter(|v| !v.is_empty());
        let owner = decision
            .and_then(|d| d.next_owner.as_deref())
            .map(str::trim)
            .unwrap_or("");
        // Group only a human-specified common reason, owner and next step.
        // Generic "not known" without a demonstrated next step is not shared evidence.
        let singleton = if owner.is_empty() || next.is_none() {
            row.statement_id.as_str()
        } else {
            ""
        };
        let id = crate::digest(format!(
            "genzu.gap.v1\0{}\0{}\0{}\0{}\0{}",
            view.snapshot_id,
            row.status,
            reason,
            next.unwrap_or(""),
            format_args!("{owner}\0{singleton}")
        ));
        let gap = gaps.entry(id.clone()).or_insert_with(|| CoverageGap {
            gap_id: id,
            reason: reason.into(),
            next_action: next.map(str::to_owned),
            statement_ids: Vec::new(),
            use_case_ids: Vec::new(),
            blocking: false,
        });
        gap.statement_ids.push(row.statement_id.clone());
        if let Some(id) = &row.use_case_id
            && !gap.use_case_ids.contains(id)
        {
            gap.use_case_ids.push(id.clone());
        }
        gap.blocking |= row.use_case_id.is_some()
            || matches!(row.status, "conflict" | "rejected")
            || row.profile_id == "book_coverage";
    }
    let mut result: Vec<_> = gaps.into_values().collect();
    result.sort_by_key(|g| (!g.blocking, g.gap_id.clone()));
    result
}

pub(crate) fn confirmed_rule_ids<'a>(
    statements: &'a [Statement],
    review: Option<&Review>,
) -> BTreeSet<&'a str> {
    let confirmed = review
        .iter()
        .flat_map(|r| &r.decisions)
        .filter(|d| d.decision == DecisionKind::Confirmed)
        .map(|d| d.statement_id.as_str())
        .collect::<BTreeSet<_>>();
    statements
        .iter()
        .filter(|s| {
            s.status == Status::Observed
                && !s.source_refs.is_empty()
                && confirmed.contains(s.id.as_str())
        })
        .filter_map(crate::generation::business_rule_id)
        .collect()
}

pub(crate) fn pending_rule_ids<'a>(
    case: &'a Statement,
    confirmed: &BTreeSet<&str>,
) -> Vec<&'a str> {
    if case.profile_id != "use_case" {
        return vec![];
    }
    crate::generation::case_rule_ids(case)
        .filter(|id| !confirmed.contains(id))
        .collect()
}

pub(crate) fn report(
    view: &Workflow,
    generation: Option<&GenerationView>,
    managed: bool,
    policy: &crate::claim_evidence::ClaimPolicy,
) -> Coverage {
    let decisions = view
        .review
        .as_ref()
        .into_iter()
        .flat_map(|r| r.decisions.iter())
        .map(|d| (d.statement_id.as_str(), d.decision))
        .collect::<BTreeMap<_, _>>();
    let mut rules = confirmed_rule_ids(
        view.draft
            .as_ref()
            .map(|d| d.statements.as_slice())
            .unwrap_or_default(),
        view.review.as_ref(),
    );
    let mut issues = BTreeMap::new();
    for row in view.draft.iter().flat_map(|d| &d.statements) {
        if (managed || row.profile_id == "use_case")
            && let Err(Error::Invalid(issue)) = policy.validate(row)
        {
            issues.insert(row.id.as_str(), issue);
            if let Some(id) = crate::generation::business_rule_id(row) {
                rules.remove(id);
            }
        }
    }
    let mut rows = view
        .draft
        .as_ref()
        .into_iter()
        .flat_map(|d| &d.statements)
        .map(|row| {
            let field = |name| row.fields.as_ref().and_then(|f| f.get(name)).cloned();
            let decision = decisions.get(row.id.as_str());
            let claim_issue = issues.get(row.id.as_str()).copied();
            let recovery = row
                .fields
                .as_ref()
                .filter(|_| managed && row.status == Status::Observed)
                .and_then(|fields| crate::quality::recovery_gap(&row.profile_id, fields));
            let status = if decision == Some(&DecisionKind::Confirmed)
                && (claim_issue.is_some() || recovery.is_some())
            {
                "unresolved"
            } else if decision == Some(&DecisionKind::Rejected) {
                "rejected"
            } else {
                match row.status {
                    Status::Conflict => "conflict",
                    Status::Unresolved => "unresolved",
                    Status::Candidate => "candidate",
                    Status::Observed => match decision {
                        Some(DecisionKind::Confirmed) if !row.source_refs.is_empty() => "confirmed",
                        Some(DecisionKind::Confirmed) => "unresolved",
                        Some(DecisionKind::Deferred) => "deferred",
                        _ => "review_pending",
                    },
                }
            };
            CoverageRow {
                claim_issue,
                source_roles: row
                    .source_refs
                    .iter()
                    .map(|r| (r.evidence_id.clone(), policy.role(&r.source_id)))
                    .collect(),
                pending_rule_ids: pending_rule_ids(row, &rules)
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
                quality_findings: row
                    .fields
                    .as_ref()
                    .filter(|_| row.status == Status::Observed)
                    .map(|fields| crate::quality::inspect(&row.profile_id, fields))
                    .unwrap_or_default()
                    .into_iter()
                    .chain(recovery)
                    .collect(),
                use_case_id: (row.profile_id == "use_case")
                    .then(|| field("useCaseId"))
                    .flatten(),
                title: field("title").unwrap_or_else(|| row.text.chars().take(160).collect()),
                status,
                evidence_count: row
                    .source_refs
                    .iter()
                    .map(|r| &r.evidence_id)
                    .collect::<BTreeSet<_>>()
                    .len(),
                profile_id: row.profile_id.clone(),
                statement_id: row.id.clone(),
                facets: (row.profile_id == "use_case").then(|| {
                    let present = |required: &[&str]| {
                        let values = required
                            .iter()
                            .filter_map(|key| row.fields.as_ref()?.get(*key))
                            .map(|v| v.trim())
                            .filter(|s| !s.is_empty())
                            .collect::<Vec<_>>();
                        if values.len() != required.len() {
                            "missing"
                        } else if values.iter().any(|v| {
                            ["未確認", "不明", "未調査"]
                                .iter()
                                .any(|token| v.contains(token))
                        }) {
                            "open"
                        } else {
                            "written"
                        }
                    };
                    [
                        (
                            "business",
                            present(&["actors", "workflow", "rules", "exceptions"]),
                        ),
                        ("entry", present(&["entry"])),
                        ("implementation", present(&["processing"])),
                        ("dataFailure", present(&["data", "transaction", "failure"])),
                        (
                            "regression",
                            present(&[
                                "regression",
                                "normalCondition",
                                "normalExpected",
                                "errorCondition",
                                "errorExpected",
                            ]),
                        ),
                    ]
                    .into_iter()
                    .collect()
                }),
            }
        })
        .collect::<Vec<_>>();
    rows.sort_by_key(|r| {
        (
            r.use_case_id.is_none(),
            r.use_case_id.clone(),
            r.statement_id.clone(),
        )
    });

    let mut reasons = Vec::new();
    let mut formal = managed;
    if !issues.is_empty() {
        formal = false;
        reasons.push(format!("根拠の種別または項目別の引用に不足がある記述が {} 件あります。該当する用例を差し戻し、固定版の原文を照合してください。",issues.len()));
    }
    if !managed {
        reasons.push("この Run は旧形式です。従来の交付条件を適用します".into());
    }
    let generated = view.draft.as_ref().is_some_and(|d| {
        d.origin == Origin::Generated
            && crate::generation::validate_dual_draft(&d.statements).is_ok()
    });
    if rows
        .iter()
        .any(|r| r.quality_findings.iter().any(|f| f.blocking))
    {
        reasons.push("文書品質の指摘に未修正の項目があります。更新結果の照合・再実行条件、仮記載・重複・試験条件と期待結果の対応を確認してください。".into());
        formal = false;
    }
    let reviewed = view.state == State::Reviewed && view.review.is_some();
    let assembled = generation
        .is_some_and(|g| g.snapshot_id == view.snapshot_id && g.workflow_revision.is_some());
    if !assembled || !generated {
        formal = false;
        reasons.push("この固定版の業務仕様書・システム詳細設計書を組み立ててください".into());
    }
    if !reviewed {
        formal = false;
        reasons.push("現在の文書版に対する人の照合が必要です".into());
    }
    let overview_ready = overviews_confirmed(&rows);
    if !overview_ready {
        formal = false;
        reasons.push("根拠付きの両冊の概要を確認してください".into());
    }
    let cases: Vec<_> = rows.iter().filter(|r| r.profile_id == "use_case").collect();
    let any_confirmed = cases
        .iter()
        .any(|r| r.status == "confirmed" && r.use_case_id.is_some());
    let any_deliverable = cases.iter().any(|r| {
        r.status == "confirmed" && r.use_case_id.is_some() && r.pending_rule_ids.is_empty()
    });
    let case_open = cases
        .iter()
        .filter(|r| r.status != "confirmed" || r.use_case_id.is_none())
        .count();
    if !any_confirmed || case_open != 0 {
        formal = false;
        reasons.push(if cases.is_empty() {
            "ユースケースを確認できません".into()
        } else {
            format!("主要なユースケースの未確認が {case_open} 件あります")
        });
    }
    if cases
        .iter()
        .any(|r| r.status == "confirmed" && !r.pending_rule_ids.is_empty())
    {
        formal = false;
        reasons.push("確認済み用例が参照する共通ルールに未確認の項目があります。用例別の照合状況から確認してください。".into());
    }
    let detailed_open = rows
        .iter()
        .filter(|r| {
            !crate::generation::DUAL_PROFILES.contains(&r.profile_id.as_str())
                && (matches!(
                    r.status,
                    "conflict" | "unresolved" | "rejected" | "candidate" | "review_pending"
                ) || r.profile_id == "book_coverage")
        })
        .count();
    if detailed_open > 0 {
        formal = false;
        reasons.push(format!(
            "明細または調査範囲に未解決の項目が {detailed_open} 件あります"
        ));
    }
    if let Some(g) = generation {
        if g.uncovered_count > 0 || g.units.iter().any(|u| u.status != UnitStatus::Completed) {
            formal = false;
            reasons.push("未完了または停止中の調査単位があります".into());
        }
        if g.scope.unclassified_count > 0 || g.scope.excluded_count.is_none() {
            formal = false;
            reasons.push("未分類資料または除外履歴の不明が残っています".into());
        }
    }
    Coverage {
        run_id: view.run_id.clone(),
        snapshot_id: view.snapshot_id.clone(),
        revision: view.revision,
        managed,
        studio_required: false,
        discovery_complete: false,
        discovery: None,
        gaps: collect_gaps(view, &rows),
        rows,
        formal_allowed: formal,
        limited_allowed: managed
            && assembled
            && generated
            && overview_ready
            && view.review.is_some()
            && matches!(view.state, State::ReviewReady | State::Reviewed)
            && any_deliverable,
        reasons,
    }
}

fn overviews_confirmed(rows: &[CoverageRow]) -> bool {
    ["book_overview", "technical_overview"].iter().all(|p| {
        rows.iter()
            .any(|r| r.profile_id == *p && r.status == "confirmed")
    })
}
