//! Evaluate the original assembled draft. Labels supplied by a client are
//! declarations, not proof that a model authored a submission.
mod blind;

use crate::{
    Error, Repository, Result, digest,
    workflow::{Origin, Status},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Rubric {
    name: String,
    checks: Vec<Check>,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Check {
    id: String,
    label: String,
    fields: Vec<String>,
    all_of: Vec<Vec<String>>,
    #[serde(default)]
    forbidden: Vec<String>,
    proofs: Vec<Proof>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Proof {
    path: String,
    contains: String,
}
#[derive(Deserialize)]
#[serde(untagged)]
pub enum Request {
    Single(Single),
    Blind(blind::Attempt),
    Record(Record),
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Record {
    record_id: String,
    revision: u64,
    review: Review,
    reading: Option<blind::Reading>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Single {
    revision: u64,
    use_case_id: String,
    client: String,
    model: String,
    mode: String,
    trace_sha256: Option<String>,
    rubric: Rubric,
    review: Option<Review>,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Review {
    evaluation_id: String,
    reviewer: String,
    trace_verified: bool,
    decisions: BTreeMap<String, Decision>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Decision {
    accepted: bool,
    reason: String,
}

fn valid(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= 512 && !s.contains('\0')
}
fn check_rubric(r: &Rubric) -> Result<()> {
    let mut ids = BTreeSet::new();
    let schema = crate::handoff::author_fields("use_case");
    if !valid(&r.name)
        || r.checks.is_empty()
        || r.checks.len() > 100
        || r.checks.iter().any(|c| {
            crate::slug(&c.id).is_err()
                || !ids.insert(&c.id)
                || !valid(&c.label)
                || c.fields.is_empty()
                || c.fields.len() > 24
                || c.fields
                    .iter()
                    .any(|key| !schema.iter().any(|f| f.key == key))
                || c.all_of.is_empty()
                || c.all_of.len() > 30
                || c.all_of
                    .iter()
                    .any(|g| g.is_empty() || g.len() > 20 || g.iter().any(|word| !valid(word)))
                || c.forbidden.len() > 30
                || c.forbidden.iter().any(|word| !valid(word))
                || c.proofs.is_empty()
                || c.proofs.len() > 12
                || c.proofs
                    .iter()
                    .any(|f| !valid(&f.path) || !valid(&f.contains))
        })
    {
        return Err(Error::Invalid(
            "評価基準の ID・対象項目・必須語・根拠を確認してください",
        ));
    }
    Ok(())
}
pub fn sample() -> Result<Rubric> {
    serde_json::from_str(include_str!("../../eval/shirube-publication.json"))
        .map_err(|_| Error::Unavailable)
}
fn match_quotes<'a>(
    targets: &'a [Proof],
    proofs: &[crate::Evidence],
) -> Result<(Vec<Value>, Vec<&'a Proof>)> {
    let mut hits = vec![];
    let mut absent = vec![];
    for target in targets {
        if let Some(e) = proofs.iter().find(|e| {
            (e.file.relative_path == target.path
                || e.file.relative_path.ends_with(&format!("/{}", target.path)))
                && e.excerpt.contains(&target.contains)
        }) {
            let start = e.excerpt.find(&target.contains).ok_or(Error::Unavailable)?;
            let matched_line = e.start_line + e.excerpt[..start].matches('\n').count();
            hits.push(json!({"matchLine":matched_line,"evidenceId":e.evidence_id,"sourceId":e.file.source_id,"path":e.file.relative_path,"startLine":e.start_line,"endLine":e.end_line}));
        } else {
            absent.push(target)
        }
    }
    Ok((hits, absent))
}
impl Repository {
    pub fn evaluate(&self, p: &str, id: &str, req: Request) -> Result<Value> {
        match req {
            Request::Single(input) => self.single(p, id, input),
            Request::Blind(input) => self.blind(p, id, input),
            Request::Record(input) => self.record_evaluation(p, id, input),
        }
    }
    fn single(&self, p: &str, id: &str, req: Single) -> Result<Value> {
        check_rubric(&req.rubric)?;
        let live = req.mode == "live";
        if !matches!(req.mode.as_str(), "fixture" | "live")
            || !valid(&req.client)
            || !valid(&req.model)
            || !valid(&req.use_case_id)
            || (live
                && req
                    .trace_sha256
                    .as_deref()
                    .is_none_or(|s| crate::hash_id(s).is_err()))
            || (!live && req.trace_sha256.is_some())
        {
            return Err(Error::Invalid(
                "試験区分・クライアント・モデル・実行記録を確認してください",
            ));
        }
        let generation = self.generation(p, id)?;
        let revision = generation.workflow_revision.ok_or(Error::Conflict)?;
        if self.workflow(p, id)?.revision != req.revision {
            return Err(Error::Conflict);
        }
        let flow = self.workflow_at(p, id, revision)?;
        let draft = flow
            .draft
            .filter(|d| d.origin == Origin::Generated)
            .ok_or(Error::Conflict)?;
        let row = draft
            .statements
            .iter()
            .find(|s| {
                s.profile_id == "use_case"
                    && s.fields.as_ref().and_then(|f| f.get("useCaseId")) == Some(&req.use_case_id)
            })
            .ok_or(Error::Invalid("初回統合時の草案に対象の用例がありません"))?;
        let fields = row.fields.as_ref().ok_or(Error::Unavailable)?;
        let batch = self.quote_batch(p, &flow.snapshot_id)?;
        let proofs = row
            .source_refs
            .iter()
            .map(|r| batch.verify(r))
            .collect::<Result<Vec<_>>>()?;
        let hash = |v: Value| digest(v.to_string());
        let rubric_hash = hash(json!(req.rubric));
        let draft_hash = hash(json!(draft));
        let fingerprint = hash(json!([
            "genzu.evaluation.1",
            id,
            flow.snapshot_id,
            revision,
            req.revision,
            req.use_case_id,
            draft_hash,
            rubric_hash,
            req.client,
            req.model,
            req.mode,
            req.trace_sha256
        ]));
        let mut passed = 0;
        let mut rows = vec![];
        for c in &req.rubric.checks {
            let texts: Vec<_> = c.fields.iter().filter_map(|k| fields.get(k)).collect();
            let contains = |word: &str| texts.iter().any(|s| s.contains(word));
            let missing: Vec<_> = c
                .all_of
                .iter()
                .filter(|g| !g.iter().any(|s| contains(s)))
                .collect();
            let forbidden: Vec<_> = c.forbidden.iter().filter(|s| contains(s)).collect();
            let missing_fields: Vec<_> = c
                .fields
                .iter()
                .filter(|k| fields.get(*k).is_none_or(|s| s.trim().is_empty()))
                .collect();
            let (hits, absent) = match_quotes(&c.proofs, &proofs)?;
            let ok = row.status == Status::Observed
                && missing.is_empty()
                && missing_fields.is_empty()
                && absent.is_empty()
                && forbidden.is_empty();
            passed += usize::from(ok);
            rows.push(json!({"id":c.id,"label":c.label,"passed":ok,"missingTerms":missing,"missingFields":missing_fields,"forbidden":forbidden,"missingProofs":absent,"proofs":hits,"fields":c.fields}));
        }
        let all = passed == rows.len();
        let status = if let Some(review) = &req.review {
            if !live || review.evaluation_id != fingerprint {
                return Err(Error::Conflict);
            }
            if !valid(&review.reviewer)
                || !review.trace_verified
                || review.decisions.len() != rows.len()
                || req.rubric.checks.iter().any(|c| {
                    review
                        .decisions
                        .get(&c.id)
                        .is_none_or(|d| !valid(&d.reason))
                })
            {
                return Err(Error::Invalid(
                    "実行記録を照合し、全評価項目に判定と理由を記録してください",
                ));
            }
            if all && review.decisions.values().all(|d| d.accepted) {
                "accepted"
            } else {
                "rejected"
            }
        } else if live {
            "pending_review"
        } else {
            "fixture_only"
        };
        let mut report = json!({"evaluationId":fingerprint,"runId":id,"snapshotId":flow.snapshot_id,"revision":req.revision,"initialRevision":revision,
            "draftId":draft.draft_id,"draftSha256":draft_hash,"statementId":row.id,"useCaseId":req.use_case_id,
            "client":req.client,"model":req.model,"mode":req.mode,"traceSha256":req.trace_sha256,"rubricSha256":rubric_hash,
            "rubric":req.rubric,"checks":rows,"passed":passed,"total":rows.len(),"mechanicalPass":all,
            "semanticAcceptance":status,"review":req.review,"observed":row.status==Status::Observed});
        report["evaluatedFields"] = json!(fields);
        self.persist_evaluation(p, id, req.revision, report)
    }

    fn persist_evaluation(
        &self,
        p: &str,
        id: &str,
        revision: u64,
        mut report: Value,
    ) -> Result<Value> {
        let record = digest(report.to_string());
        report["recordId"] = json!(record);
        if self.workflow(p, id)?.revision != revision {
            return Err(Error::Conflict);
        }
        crate::write_json(
            &self.project(p)?.join("evaluations").join(id).join(&record),
            &report,
        )?;
        Ok(report)
    }

    fn load_evaluation(&self, p: &str, id: &str, record: &str) -> Result<Value> {
        crate::hash_id(record)?;
        let mut r: Value =
            crate::read_json(&self.project(p)?.join("evaluations").join(id).join(record))?;
        if r["runId"] != id || r["recordId"] != record {
            return Err(Error::Unavailable);
        }
        r.as_object_mut()
            .ok_or(Error::Unavailable)?
            .remove("recordId");
        if digest(r.to_string()) != record {
            return Err(Error::Unavailable);
        }
        r["recordId"] = json!(record);
        Ok(r)
    }

    // Review an immutable server record; a near-limit rubric must not displace
    // human decisions in the POST body. Never accept client-reported scores.
    fn record_evaluation(&self, p: &str, id: &str, input: Record) -> Result<Value> {
        if self.workflow(p, id)?.revision != input.revision {
            return Err(Error::Conflict);
        }
        let mut r = self.load_evaluation(p, id, &input.record_id)?;
        let review = &input.review;
        if r["revision"] != input.revision
            || r["mode"] != "live"
            || r["semanticAcceptance"] != "pending_review"
            || r["evaluationId"] != review.evaluation_id
        {
            return Err(Error::Conflict);
        }
        let checks = r["checks"].as_array().ok_or(Error::Unavailable)?;
        if !review.trace_verified
            || !valid(&review.reviewer)
            || review.decisions.len() != checks.len()
            || checks.iter().any(|c| {
                c["id"]
                    .as_str()
                    .and_then(|key| review.decisions.get(key))
                    .is_none_or(|d| !valid(&d.reason))
            })
        {
            return Err(Error::Invalid(
                "実行記録を照合し、全項目に判定と理由を記録してください",
            ));
        }
        let mut accepted =
            r["mechanicalPass"] == true && review.decisions.values().all(|d| d.accepted);
        match (r.get("suiteId"), input.reading) {
            (Some(_), Some(reading)) => {
                accepted &= reading.accepted(&r)?;
                r["reading"] = json!(reading);
            }
            (None, None) => {}
            _ => {
                return Err(Error::Invalid(
                    "双冊評価では業務・技術それぞれの読解結果が必要です",
                ));
            }
        }
        r["semanticAcceptance"] = json!(if accepted { "accepted" } else { "rejected" });
        r["review"] = json!(review);
        r["gradedRecordId"] = json!(input.record_id);
        r.as_object_mut()
            .ok_or(Error::Unavailable)?
            .remove("recordId");
        self.persist_evaluation(p, id, input.revision, r)
    }

    pub fn evaluations(&self, p: &str, id: &str) -> Result<Value> {
        let run = self.run(p, id)?;
        let root = self.project(p)?.join("evaluations").join(id);
        let mut history = Vec::new();
        if root.is_dir() {
            for item in std::fs::read_dir(root).map_err(|_| Error::Unavailable)? {
                let file = item.map_err(|_| Error::Unavailable)?;
                let name = file.file_name().to_string_lossy().to_string();
                if crate::hash_id(&name).is_err() {
                    continue;
                }
                history.push(self.load_evaluation(p, id, &name)?);
            }
        }
        let blind = blind::eligible(&self.snapshot(p, &run.input.snapshot_id)?)?;
        Ok(json!({"example":sample()?,"history":history,"blindSuite":blind}))
    }
}
