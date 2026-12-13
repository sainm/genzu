//! Reviewer-only benchmark. The denominator and the input fingerprint ship
//! together, independently of the generated UC IDs. Not exposed to MCP.
use super::{Decision, Proof, additional_inputs, draft_hash, match_quotes, valid, valid_trace};
use crate::{
    Error, Evidence, Repository, Result, Snapshot, digest,
    workflow::{Draft, Statement, Status},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

const SUITE: &str = include_str!("../../../eval/shirube-blind.json");
const BUSINESS: &[&str] = &[
    "actors",
    "preconditions",
    "workflow",
    "rules",
    "exceptions",
    "postconditions",
];
const TECHNICAL: &[&str] = &[
    "entry",
    "processing",
    "data",
    "readSet",
    "writeSet",
    "transaction",
    "failure",
    "regression",
    "normalCondition",
    "normalExpected",
    "errorCondition",
    "errorExpected",
    "boundaryCondition",
    "boundaryExpected",
];

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Suite {
    name: String,
    source_manifest_sha256: String,
    sample_commit: String,
    scenarios: Vec<Scenario>,
}
#[derive(Serialize, Deserialize)]
struct Scenario {
    id: String,
    label: String,
    business: String,
    technical: String,
    checks: Vec<Branch>,
}
#[derive(Serialize, Deserialize)]
struct Branch {
    id: String,
    label: String,
    business: Vec<Vec<String>>,
    technical: Vec<Vec<String>>,
    proofs: Vec<Proof>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Attempt {
    suite_id: String,
    revision: u64,
    // A caller cannot supply a trimmed rubric, a custom denominator, or a draft.
    mode: String,
    client: String,
    model: String,
    trace_sha256: Option<String>,
    execution: Option<Execution>,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Execution {
    client_version: String,
    launch: String,
    prompt_count: u16,
    resume_count: u16,
    elapsed_seconds: u32,
    note: String,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Reading {
    business: Reader,
    technical: Reader,
    blind_verified: bool,
    critical_errors: u32,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Reader {
    reviewer: String,
    minutes: u32,
    decisions: BTreeMap<String, Decision>,
}

impl Reading {
    pub(super) fn accepted(&self, report: &Value) -> Result<bool> {
        // Use the pinned report even after Genzu upgrades the benchmark.
        let scenarios = report["scenarios"].as_array().ok_or(Error::Unavailable)?;
        if self
            .business
            .reviewer
            .trim()
            .eq_ignore_ascii_case(self.technical.reviewer.trim())
            || [&self.business, &self.technical].iter().any(|r| {
                !valid(&r.reviewer)
                    || r.minutes == 0
                    || r.decisions.len() != scenarios.len()
                    || scenarios.iter().any(|s| {
                        s["id"]
                            .as_str()
                            .and_then(|k| r.decisions.get(k))
                            .is_none_or(|d| !valid(&d.reason))
                    })
            })
        {
            return Err(Error::Invalid(
                "別々の読者・所要分数・全業務の読解結果を記録してください",
            ));
        }
        Ok(self.blind_verified
            && self.critical_errors == 0
            && report["onePrompt"] == true
            && self
                .business
                .decisions
                .values()
                .chain(self.technical.decisions.values())
                .all(|d| d.accepted))
    }
}

fn suite() -> Result<Suite> {
    serde_json::from_str(SUITE).map_err(|_| Error::Unavailable)
}

// Bind to every uncompressed path + original SHA-256, not ZIP timestamps or
// a user-supplied VCS label. Reject extra documents and partial receipts.
pub(super) fn eligible(snapshot: &Snapshot) -> Result<Option<String>> {
    if snapshot.files.len() != 109 || snapshot.excluded.as_ref().is_none_or(|v| !v.is_empty()) {
        return Ok(None);
    }
    let mut lines: Vec<_> = snapshot
        .files
        .iter()
        .map(|f| {
            format!(
                "{}\0{}\n",
                f.relative_path,
                f.archive_origin
                    .as_ref()
                    .map_or(&f.content_hash, |a| &a.original_sha256)
            )
        })
        .collect();
    lines.sort_unstable();
    Ok((digest(lines.concat()) == suite()?.source_manifest_sha256)
        .then(|| digest(SUITE.replace("\r\n", "\n"))))
}

fn missing<'a>(
    terms: &'a [Vec<String>],
    fields: &BTreeMap<String, String>,
    names: &[&str],
) -> Vec<&'a Vec<String>> {
    terms
        .iter()
        .filter(|group| {
            !names
                .iter()
                .filter_map(|k| fields.get(*k))
                .any(|v| group.iter().any(|w| v.contains(w)))
        })
        .collect()
}

// Each branch must be supported by a single original UC (both books and the
// citations on that UC). Different branches may have different UC IDs.
fn grade(suite: &Suite, rows: &[(&Statement, Vec<Evidence>)]) -> Result<(Vec<Value>, Vec<Value>)> {
    let mut scenarios = Vec::new();
    let mut checks = Vec::new();
    for scenario in &suite.scenarios {
        let mut passed = 0;
        let mut located = 0;
        for branch in &scenario.checks {
            let mut best = None;
            for (row, refs) in rows {
                let Some(fields) = &row.fields else { continue };
                let Some(id) = fields.get("useCaseId") else {
                    continue;
                };
                let (hits, absent) = match_quotes(&branch.proofs, refs)?;
                // Avoid assigning generic words in unrelated UCs to a missing branch.
                if hits.is_empty() {
                    continue;
                }
                let business = missing(&branch.business, fields, BUSINESS);
                let technical = missing(&branch.technical, fields, TECHNICAL);
                let observed = row.status == Status::Observed
                    && fields
                        .get("businessBasis")
                        .is_some_and(|s| s == "implementation");
                let score = (
                    !observed,
                    absent.len() + business.len() + technical.len(),
                    absent.len(),
                    id,
                );
                if best.as_ref().is_some_and(|(old, _)| score >= *old) {
                    continue;
                }
                let passed = observed && score.1 == 0;
                let evaluated: BTreeMap<_, _> = BUSINESS
                    .iter()
                    .chain(TECHNICAL)
                    .filter_map(|k| fields.get(*k).map(|v| (*k, v)))
                    .collect();
                best = Some((
                    score,
                    json!({"useCaseId":id,"statementId":row.id,"observed":observed,
                    "passed":passed,"missingBusiness":business,"missingTechnical":technical,
                    "missingProofs":absent,"proofs":hits,"evaluatedFields":evaluated}),
                ));
            }
            let mut check = if let Some((_, selected)) = best {
                located += 1;
                selected
            } else {
                json!({"useCaseId":null,"observed":false,"passed":false,"missingBusiness":branch.business,
                    "missingTechnical":branch.technical,"missingProofs":branch.proofs,"proofs":[],"evaluatedFields":{}})
            };
            passed += usize::from(check["passed"] == true);
            check["id"] = json!(branch.id);
            check["label"] = json!(branch.label);
            check["scenarioId"] = json!(scenario.id);
            checks.push(check);
        }
        scenarios.push(json!({"id":scenario.id,"label":scenario.label,"business":scenario.business,"technical":scenario.technical,
            "located":located,"passed":passed,"total":scenario.checks.len(),"complete":passed==scenario.checks.len()}));
    }
    Ok((scenarios, checks))
}

impl Repository {
    pub(super) fn blind(&self, p: &str, id: &str, input: Attempt) -> Result<Value> {
        let generation = self.generation(p, id)?;
        let snapshot = self.snapshot(p, &generation.snapshot_id)?;
        if eligible(&snapshot)?.as_deref() != Some(&input.suite_id)
            || generation.increment.is_some()
            || generation.scope.indexed_count != snapshot.files.len()
        {
            return Err(Error::Invalid(
                "基準と一致するコード限定の全資料を、新規 Run で評価してください",
            ));
        }
        let current = self.workflow(p, id)?;
        if current.revision != input.revision {
            return Err(Error::Conflict);
        }
        let first = self.first_assembly(p, id, &generation, &current)?;
        let initial_revision = first.as_ref().map(|(rev, _)| *rev);
        let draft = first.as_ref().map(|(_, d)| d);
        let aborted = input.mode == "aborted";
        let live = input.mode == "live";
        let fixture = input.mode == "fixture";
        if (!live && !fixture && !aborted)
            || !valid(&input.client)
            || !valid(&input.model)
            || (aborted != draft.is_none())
            || (fixture && (input.execution.is_some() || input.trace_sha256.is_some()))
            || (live && input.trace_sha256.is_none())
            || input
                .trace_sha256
                .as_deref()
                .is_some_and(|s| !valid_trace(s))
            || (!fixture
                && input.execution.as_ref().is_none_or(|e| {
                    !valid(&e.client_version)
                        || !valid(&e.launch)
                        || !valid(&e.note)
                        || (live && (e.prompt_count == 0 || e.elapsed_seconds == 0))
                }))
        {
            return Err(Error::Invalid(
                "試行の区分・版・実行記録・入力回数・所要秒数と中断理由を確認してください",
            ));
        }
        let batch = self.quote_batch(p, &generation.snapshot_id)?;
        let suite = suite()?;
        let score = |draft: Option<&Draft>| -> Result<_> {
            let mut rows = Vec::new();
            if let Some(d) = &draft {
                for row in d.statements.iter().filter(|s| s.profile_id == "use_case") {
                    rows.push((
                        row,
                        row.source_refs
                            .iter()
                            .map(|r| batch.verify(r))
                            .collect::<Result<Vec<_>>>()?,
                    ));
                }
            }
            let (scenarios, checks) = grade(&suite, &rows)?;
            Ok((scenarios, checks, rows.len()))
        };
        let (scenarios, checks, generated) = score(draft)?;
        let mut latest = None;
        if let Some(updated) = current
            .draft
            .as_ref()
            .filter(|d| draft.is_some_and(|initial| initial.draft_id != d.draft_id))
        {
            let (new_scenarios, new_checks, uc_count) = score(Some(updated))?;
            latest = Some(
                json!({"revision":current.revision,"draftId":updated.draft_id,"draftSha256":draft_hash(updated),
                "passed":new_checks.iter().filter(|c|c["passed"]==true).count(),"total":new_checks.len(),
                "scenariosPassed":new_scenarios.iter().filter(|c|c["complete"]==true).count(),
                "scenariosTotal":new_scenarios.len(),"generatedUseCases":uc_count}),
            );
        }
        let passed = checks.iter().filter(|c| c["passed"] == true).count();
        let complete = scenarios.iter().filter(|s| s["complete"] == true).count();
        let unlocated = checks.iter().filter(|c| c["useCaseId"].is_null()).count();
        let hash = draft.map(draft_hash);
        let key = digest(
            json!([
                "genzu.blind.1",
                id,
                generation.snapshot_id,
                initial_revision,
                hash,
                input
            ])
            .to_string(),
        );
        let status = if fixture {
            "fixture_only"
        } else if live {
            "pending_review"
        } else {
            "aborted"
        };
        // A retry after a recorded failure is never a first-pass success, even
        // if its operator only counted prompts in the new client session.
        let prior_abort = live
            && self.evaluations(p, id)?["history"]
                .as_array()
                .ok_or(Error::Unavailable)?
                .iter()
                .any(|r| r["semanticAcceptance"] == "aborted");
        let mut extra = additional_inputs(&generation, &current, draft);
        if prior_abort {
            extra.push("prior_abort");
        }
        if input
            .execution
            .as_ref()
            .is_some_and(|e| e.resume_count > 0 || e.prompt_count > 1)
        {
            extra.push("reported_continuation");
        }
        let one_prompt = live
            && extra.is_empty()
            && input
                .execution
                .as_ref()
                .is_some_and(|e| e.prompt_count == 1 && e.resume_count == 0);
        let blocked_now = generation
            .units
            .iter()
            .filter(|u| u.status == crate::generation::UnitStatus::Blocked)
            .count();
        // One immutable book_coverage marker is generated per blocked original unit.
        let blocked_first = draft.map_or(blocked_now, |d| {
            d.statements
                .iter()
                .filter(|s| s.profile_id == "book_coverage")
                .count()
        });
        let report = json!({"evaluationId":key,"runId":id,"snapshotId":generation.snapshot_id,"initialRevision":initial_revision,
            "revision":input.revision,"draftId":draft.map(|d|&d.draft_id),"draftSha256":hash,"suiteId":input.suite_id,
            "client":input.client,"model":input.model,"mode":input.mode,"traceSha256":input.trace_sha256,
            "rubric":suite,"rubricSha256":input.suite_id,"execution":input.execution,"onePrompt":one_prompt,"priorAbort":prior_abort,
            "scenarios":scenarios,"scenariosPassed":complete,"scenariosTotal":scenarios.len(),
            "unlocated":unlocated,"checks":checks,"passed":passed,"total":checks.len(),"mechanicalPass":passed==checks.len(),
            "semanticAcceptance":status,"generatedUseCases":generated,"latestDraft":latest,"additionalInputs":extra,"units":generation.units.len(),
            "blockedUnits":blocked_first,"currentBlockedUnits":blocked_now});
        self.persist_evaluation(p, id, input.revision, report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn incomplete_draft_does_not_erase_denominator() {
        let rubric = suite().unwrap();
        let (scenarios, checks) = grade(&rubric, &[]).unwrap();
        assert_eq!(scenarios.len(), 5);
        assert_eq!(checks.len(), 11);
        assert!(
            checks
                .iter()
                .all(|c| c["passed"] == false && c["useCaseId"].is_null())
        );
        assert!(scenarios.iter().all(|s| s["complete"] == false));
    }
    #[test]
    fn two_readers_and_a_first_pass_are_required() {
        let report = json!({"scenarios":[{"id":"draft"}],"onePrompt":true});
        let decision = json!({"accepted":true,"reason":"該当箇所を照合"});
        let mut result: Reading = serde_json::from_value(json!({
            "blindVerified":true,"criticalErrors":0,
            "business":{"reviewer":"業務","minutes":2,"decisions":{"draft":decision}},
            "technical":{"reviewer":"保守","minutes":4,"decisions":{"draft":decision}}
        }))
        .unwrap();
        assert!(result.accepted(&report).unwrap());
        let mut resumed = report.clone();
        resumed["onePrompt"] = json!(false);
        assert!(!result.accepted(&resumed).unwrap());
        result.critical_errors = 1;
        assert!(!result.accepted(&report).unwrap());
        result.critical_errors = 0;
        result.business.decisions.get_mut("draft").unwrap().accepted = false;
        assert!(!result.accepted(&report).unwrap());
        result.business.decisions.clear();
        assert!(result.accepted(&report).is_err());
    }
}
