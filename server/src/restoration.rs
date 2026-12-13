//! Stable case identity and frozen, versioned authoring plans for the restoration studio.
use crate::{
    Error, NewRun, Repository, Result, Run, digest, hash_id, read_json, slug, write_json,
    write_once,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::BTreeSet, fs, path::Path};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewCase {
    pub title: String,
    pub snapshot_id: String,
    pub idempotency_key: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Case {
    pub case_id: String,
    pub project_id: String,
    pub title: String,
    pub initial_snapshot_id: String,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CaseView {
    #[serde(flatten)]
    pub case: Case,
    pub snapshot_ids: Vec<String>,
    pub run_ids: Vec<String>,
}
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StudioSelection {
    pub case_id: Option<String>,
    #[serde(default)]
    pub source_set_ids: Vec<String>,
    pub plan_revision: Option<String>,
    #[serde(default)]
    pub business_document_ids: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrozenPlan {
    pub case_id: String,
    pub run_id: String,
    pub snapshot_id: String,
    pub plan_revision: String,
    pub source_set_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub business_document_ids: Vec<String>,
    pub catalog: Value,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AddSnapshot {
    pub snapshot_id: String,
}

fn ids(dir: &Path) -> Result<Vec<String>> {
    let entries = match fs::read_dir(dir) {
        Ok(rows) => rows,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err(Error::Unavailable),
    };
    let mut found = Vec::new();
    for node in entries {
        if let Ok(n) = node
            .map_err(|_| Error::Unavailable)?
            .file_name()
            .into_string()
            && hash_id(&n).is_ok()
        {
            found.push(n);
        }
    }
    found.sort_unstable();
    Ok(found)
}

impl Repository {
    pub fn create_case(&self, project: &str, input: NewCase) -> Result<Case> {
        slug(&input.idempotency_key)?;
        let title = input.title.trim();
        if title.is_empty() || title.len() > 500 || title.chars().any(char::is_control) {
            return Err(Error::Invalid("復元案件の名称が不正です"));
        }
        self.snapshot(project, &input.snapshot_id)?;
        let case_id = digest(format!(
            "genzu.case.v1\0{project}\0{}",
            input.idempotency_key
        ));
        let record = Case {
            case_id: case_id.clone(),
            project_id: project.into(),
            title: title.into(),
            initial_snapshot_id: input.snapshot_id,
        };
        write_json(
            &self
                .project(project)?
                .join("cases")
                .join(&case_id)
                .join("case.json"),
            &record,
        )?;
        Ok(record)
    }

    fn case_record(&self, project: &str, case_id: &str) -> Result<Case> {
        hash_id(case_id)?;
        let case: Case = read_json(
            &self
                .project(project)?
                .join("cases")
                .join(case_id)
                .join("case.json"),
        )?;
        if case.case_id != case_id || case.project_id != project {
            return Err(Error::Unavailable);
        }
        Ok(case)
    }

    pub fn list_cases(&self, project: &str) -> Result<Vec<Case>> {
        let list = ids(&self.project(project)?.join("cases"))?;
        list.into_iter()
            .map(|id| self.case_record(project, &id))
            .collect()
    }

    pub fn case_view(&self, project: &str, case_id: &str) -> Result<CaseView> {
        let case = self.case_record(project, case_id)?;
        let path = self.project(project)?.join("cases").join(case_id);
        let mut snapshot_ids = ids(&path.join("snapshots"))?;
        if !snapshot_ids.contains(&case.initial_snapshot_id) {
            snapshot_ids.insert(0, case.initial_snapshot_id.clone());
        }
        let run_ids = ids(&path.join("runs"))?
            .into_iter()
            .filter_map(|id| {
                self.run(project, &id)
                    .ok()
                    .filter(|r| r.case_id.as_deref() == Some(case_id))
                    .map(|_| id)
            })
            .collect();
        Ok(CaseView {
            case,
            snapshot_ids,
            run_ids,
        })
    }

    pub fn add_case_snapshot(
        &self,
        project: &str,
        case_id: &str,
        snapshot_id: &str,
    ) -> Result<CaseView> {
        self.case_record(project, case_id)?;
        self.snapshot(project, snapshot_id)?;
        write_json(
            &self
                .project(project)?
                .join("cases")
                .join(case_id)
                .join("snapshots")
                .join(snapshot_id),
            &snapshot_id,
        )?;
        self.case_view(project, case_id)
    }

    pub fn frozen_plan(&self, project: &str, id: &str) -> Result<Option<FrozenPlan>> {
        let run = self.run(project, id)?;
        let (Some(case_id), Some(revision)) = (&run.case_id, &run.book_plan_revision) else {
            return Ok(None);
        };
        let stored: FrozenPlan = read_json(&self.project(project)?.join("book-plans").join(id))?;
        if &stored.case_id != case_id
            || &stored.plan_revision != revision
            || stored.run_id != id
            || stored.snapshot_id != run.input.snapshot_id
            || stored.plan_revision
                != signed_plan_hash(
                    &stored.snapshot_id,
                    &stored.source_set_ids,
                    &stored.catalog,
                    &stored.business_document_ids,
                )?
        {
            return Err(Error::Unavailable);
        }
        Ok(Some(stored))
    }

    pub fn create_studio_run(
        &self,
        project: &str,
        input: NewRun,
        selection: StudioSelection,
    ) -> Result<Run> {
        slug(&input.idempotency_key)?;
        if input.target.trim().is_empty() || input.target.len() > 500 {
            return Err(Error::Invalid("調査対象が範囲外です"));
        }
        let id = digest(format!(
            "genzu.run.v1\0{project}\0{}",
            input.idempotency_key
        ));
        let case = if let Some(id) = &selection.case_id {
            let case = self.case_view(project, id)?;
            if !case.snapshot_ids.contains(&input.snapshot_id) {
                return Err(Error::Invalid("固定資料はこの復元案件に登録されていません"));
            }
            case.case
        } else {
            let snap = self.snapshot(project, &input.snapshot_id)?;
            let title = snap
                .vcs_origins
                .iter()
                .find_map(|o| o.resolved_from.as_ref())
                .and_then(|o| o.url.trim_end_matches('/').rsplit('/').next())
                .map(|s| s.trim_end_matches(".git"))
                .filter(|s| !s.is_empty() && s.len() <= 300)
                .map(str::to_owned)
                .unwrap_or_else(|| format!("復元案件 {}", &snap.snapshot_id[..12]));
            // Any ad-hoc, unnamed start on the same snapshot returns to the same case.
            self.create_case(
                project,
                NewCase {
                    title,
                    snapshot_id: input.snapshot_id.clone(),
                    idempotency_key: input.snapshot_id.clone(),
                },
            )?
        };
        let snap = self.snapshot(project, &input.snapshot_id)?;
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
        let requested: BTreeSet<_> = if selection.source_set_ids.is_empty() {
            available.clone()
        } else {
            selection.source_set_ids.into_iter().collect()
        };
        if !requested.is_subset(&available)
            || !snap
                .files
                .iter()
                .any(|f| requested.contains(&f.source_set_id))
        {
            return Err(Error::Invalid(
                "固定資料に存在する索引済みの範囲を選んでください",
            ));
        }
        // Only the human-selected files in this fixed scope can acquire
        // business-document authority. A source-set name is never authority.
        let mut docs = selection.business_document_ids;
        docs.sort();
        let eligible = snap
            .files
            .iter()
            .filter(|f| {
                requested.contains(&f.source_set_id)
                    && crate::claim_evidence::SourceRole::classify(f)
                        == crate::claim_evidence::SourceRole::ReferenceDocument
            })
            .map(|f| f.source_id.as_str())
            .collect::<BTreeSet<_>>();
        if docs.windows(2).any(|w| w[0] == w[1])
            || docs.iter().any(|id| !eligible.contains(id.as_str()))
        {
            return Err(Error::Invalid(
                "業務資料は対象範囲内の文書から重複なく指定してください。コード・テスト・対象外の資料は指定できません。",
            ));
        }
        let groups: Vec<_> = requested.into_iter().collect();
        if let Ok(prior) = self.run(project, &id) {
            let plan = self.frozen_plan(project, &id)?.ok_or(Error::Conflict)?;
            if prior.input != input
                || plan.case_id != case.case_id
                || plan.source_set_ids != groups
                || plan.business_document_ids != docs
                || selection
                    .plan_revision
                    .as_ref()
                    .is_some_and(|r| r != &plan.plan_revision)
            {
                return Err(Error::Conflict);
            }
            return Ok(prior);
        }
        let profile = self.project_profile_for_groups(project, &input.snapshot_id, &groups)?;
        let serialized = serde_json::to_value(profile).map_err(|_| Error::Unavailable)?;
        let catalog = serialized
            .get("plan")
            .filter(|p| p.is_object())
            .cloned()
            .ok_or(Error::Unavailable)?;
        let revision = signed_plan_hash(&input.snapshot_id, &groups, &catalog, &docs)?;
        if selection
            .plan_revision
            .as_ref()
            .is_some_and(|r| r != &revision)
        {
            return Err(Error::Conflict);
        }
        let plan = FrozenPlan {
            case_id: case.case_id.clone(),
            run_id: id.clone(),
            snapshot_id: input.snapshot_id.clone(),
            plan_revision: revision.clone(),
            source_set_ids: groups,
            business_document_ids: docs,
            catalog,
        };
        let root = self.project(project)?;
        write_json(&root.join("book-plans").join(&id), &plan)?;
        write_json(
            &root
                .join("cases")
                .join(&case.case_id)
                .join("runs")
                .join(&id),
            &id,
        )?;
        let run = Run {
            run_id: id.clone(),
            project_id: project.into(),
            input,
            state: "scope_frozen".into(),
            case_id: Some(case.case_id),
            book_plan_revision: Some(revision),
        };
        // Publish the Run only after its scope, plan and case index are durable.
        write_json(&root.join("runs").join(&id), &run)?;
        Ok(run)
    }
}

fn signed_plan_hash(
    snapshot: &str,
    groups: &[String],
    catalog: &Value,
    docs: &[String],
) -> Result<String> {
    // Preserve the exact hash of pre-role plans. No designation means no
    // document may establish a documented business basis.
    if docs.is_empty() {
        return plan_hash(snapshot, groups, catalog);
    }
    Ok(digest(
        serde_json::to_vec(&("genzu.book-plan.v2", snapshot, groups, catalog, docs))
            .map_err(|_| Error::Unavailable)?,
    ))
}

pub fn plan_hash(snapshot: &str, groups: &[String], catalog: &Value) -> Result<String> {
    Ok(digest(
        serde_json::to_vec(&("genzu.book-plan.v1", snapshot, groups, catalog))
            .map_err(|_| Error::Unavailable)?,
    ))
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssuedDelivery {
    pub delivery_id: String,
    pub run_id: String,
    pub snapshot_id: String,
    pub revision: u64,
    pub mode: String,
    pub issued_at: u64,
    pub sha256: String,
    pub bytes: usize,
    /// v1 has no persisted slice; never infer it from the current draft.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub use_case_ids: Option<Vec<String>>,
}
impl IssuedDelivery {
    fn expected_id(&self) -> Result<String> {
        match &self.use_case_ids {
            Some(ids) => Ok(digest(
                serde_json::to_vec(&(
                    "genzu.issued-delivery.v2",
                    &self.run_id,
                    &self.snapshot_id,
                    self.revision,
                    &self.mode,
                    &self.sha256,
                    self.bytes,
                    ids,
                ))
                .map_err(|_| Error::Unavailable)?,
            )),
            None => Ok(digest(format!(
                "genzu.issued-delivery.v1\0{}\0{}\0{}\0{}",
                self.run_id, self.revision, self.mode, self.sha256
            ))),
        }
    }
}

/// Source the receipt from the immutable bytes actually issued, never from
/// the latest draft (which may already have been reopened or rescoped).
fn issued_scope(
    bytes: &[u8],
    run_id: &str,
    snapshot_id: &str,
    revision: u64,
    mode: &str,
) -> Result<Vec<String>> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Scope {
        mode: String,
        use_case_ids: Vec<String>,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Manifest {
        run_id: String,
        snapshot_id: String,
        document_version: u64,
        output_kind: String,
        delivery_scope: Scope,
    }
    let mut zip =
        zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|_| Error::Unavailable)?;
    let manifest = zip
        .by_name("delivery-manifest.json")
        .map_err(|_| Error::Unavailable)?;
    if manifest.size() > bytes.len() as u64 {
        return Err(Error::Unavailable);
    }
    let m: Manifest = serde_json::from_reader(std::io::BufReader::new(manifest))
        .map_err(|_| Error::Unavailable)?;
    let ids = m.delivery_scope.use_case_ids;
    if m.run_id != run_id
        || m.snapshot_id != snapshot_id
        || m.document_version != revision
        || m.output_kind != mode
        || m.delivery_scope.mode != mode
        || ids.is_empty()
        || ids.iter().collect::<BTreeSet<_>>().len() != ids.len()
        || ids
            .iter()
            .any(|id| !crate::handoff::canonical_use_case_id(id))
    {
        return Err(Error::Invalid(
            "交付対象・固定版または文書版が交付 ZIP と一致しません",
        ));
    }
    Ok(ids)
}

impl Repository {
    fn delivery_directory(&self, project: &str, run_id: &str) -> Result<std::path::PathBuf> {
        hash_id(run_id)?;
        Ok(self
            .project(project)?
            .join("issued-deliveries")
            .join(run_id))
    }
    pub fn retain_delivery(
        &self,
        project: &str,
        run_id: &str,
        revision: u64,
        mode: &str,
        bytes: &[u8],
    ) -> Result<Option<IssuedDelivery>> {
        let run = self.run(project, run_id)?;
        if run.case_id.is_none() {
            return Ok(None);
        }
        if !matches!(mode, "formal" | "limited")
            || bytes.is_empty()
            || bytes.len() > 256 * 1024 * 1024
        {
            return Err(Error::Invalid("交付パッケージの種類または容量が不正です"));
        }
        let dir = self.delivery_directory(project, run_id)?;
        let sha256 = digest(bytes);
        let ids = issued_scope(bytes, run_id, &run.input.snapshot_id, revision, mode)?;
        let mut receipt = IssuedDelivery {
            delivery_id: String::new(),
            use_case_ids: Some(ids),
            run_id: run_id.into(),
            snapshot_id: run.input.snapshot_id,
            revision,
            mode: mode.into(),
            issued_at: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|_| Error::Unavailable)?
                .as_secs(),
            sha256,
            bytes: bytes.len(),
        };
        let delivery_id = receipt.expected_id()?;
        receipt.delivery_id.clone_from(&delivery_id);
        let receipt_path = dir.join(&delivery_id);
        // Only a receipt makes a package visible; bytes are published first.
        write_once(&dir.join("blobs").join(&receipt.sha256), bytes)?;
        match write_json(&receipt_path, &receipt) {
            Ok(()) => Ok(Some(receipt)),
            Err(Error::Conflict) => Ok(Some(self.issued_receipt(project, run_id, &delivery_id)?)),
            Err(e) => Err(e),
        }
    }

    fn issued_receipt(
        &self,
        project: &str,
        run_id: &str,
        delivery_id: &str,
    ) -> Result<IssuedDelivery> {
        hash_id(delivery_id)?;
        let r: IssuedDelivery =
            read_json(&self.delivery_directory(project, run_id)?.join(delivery_id))?;
        hash_id(&r.sha256).map_err(|_| Error::Unavailable)?;
        if r.run_id != run_id
            || r.delivery_id != delivery_id
            || !matches!(r.mode.as_str(), "formal" | "limited")
            || r.delivery_id != r.expected_id()?
        {
            return Err(Error::Unavailable);
        }
        Ok(r)
    }
    pub fn issued_deliveries(&self, project: &str, run_id: &str) -> Result<Vec<IssuedDelivery>> {
        self.run(project, run_id)?;
        let mut rows = ids(&self.delivery_directory(project, run_id)?)?
            .iter()
            .map(|id| self.issued_receipt(project, run_id, id))
            .collect::<Result<Vec<_>>>()?;
        rows.sort_unstable_by(|a, b| {
            (b.issued_at, &b.delivery_id).cmp(&(a.issued_at, &a.delivery_id))
        });
        rows.truncate(100);
        Ok(rows)
    }
    pub fn download_issued(
        &self,
        project: &str,
        run_id: &str,
        delivery_id: &str,
    ) -> Result<(IssuedDelivery, Vec<u8>)> {
        let run = self.run(project, run_id)?;
        let receipt = self.issued_receipt(project, run_id, delivery_id)?;
        if run.input.snapshot_id != receipt.snapshot_id {
            return Err(Error::Unavailable);
        }
        let bytes = fs::read(
            self.delivery_directory(project, run_id)?
                .join("blobs")
                .join(&receipt.sha256),
        )
        .map_err(|_| Error::Unavailable)?;
        if bytes.len() != receipt.bytes || digest(&bytes) != receipt.sha256 {
            return Err(Error::Unavailable);
        }
        Ok((receipt, bytes))
    }
}
