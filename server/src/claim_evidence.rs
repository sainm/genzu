//! The writer can choose a citation, but cannot assign its authority.
//! Roles are recomputed from the immutable manifest + human-frozen Run plan.
use crate::{
    Error, FileMeta, Repository, Result,
    workflow::{Side, Statement, Status},
};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceRole {
    BusinessDocument,
    ReferenceDocument,
    Implementation,
    Supporting,
    Unknown,
}

impl SourceRole {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::BusinessDocument => "業務資料（作成開始時に指定）",
            Self::ReferenceDocument => "参考資料（業務資料の指定なし）",
            Self::Implementation => "実装資料",
            Self::Supporting => "補助資料",
            Self::Unknown => "資料種別未確認",
        }
    }
    pub(crate) fn classify(file: &FileMeta) -> Self {
        let path = file.relative_path.to_lowercase();
        if path
            .split('/')
            .any(|s| matches!(s, "fixtures" | "fixture" | "testdata"))
        {
            return Self::Supporting;
        }
        match crate::project_profile::classification(&path) {
            "document" => Self::ReferenceDocument,
            "application_code" | "screen" | "ddl" | "configuration" => Self::Implementation,
            "build" | "test" => Self::Supporting,
            _ => Self::Unknown,
        }
    }
    pub fn in_plan(file: &FileMeta, plan: Option<&crate::restoration::FrozenPlan>) -> Result<Self> {
        let role = Self::classify(file);
        if plan.is_some_and(|p| {
            p.business_document_ids
                .binary_search(&file.source_id)
                .is_ok()
        }) {
            if role != Self::ReferenceDocument {
                return Err(Error::Unavailable);
            }
            return Ok(Self::BusinessDocument);
        }
        Ok(role)
    }
    fn matches_side(self, side: Side) -> bool {
        match side {
            Side::Business => matches!(self, Self::BusinessDocument | Self::ReferenceDocument),
            Side::Implementation => {
                !matches!(self, Self::BusinessDocument | Self::ReferenceDocument)
            }
        }
    }
}

pub(crate) struct ClaimPolicy {
    roles: BTreeMap<String, SourceRole>,
}
impl Repository {
    pub(crate) fn claim_policy(
        &self,
        project: &str,
        id: &str,
        snapshot: &str,
    ) -> Result<ClaimPolicy> {
        self.claim_policy_for_manifest(project, id, &self.snapshot(project, snapshot)?)
    }
    pub(crate) fn claim_policy_for_manifest(
        &self,
        project: &str,
        id: &str,
        snapshot: &crate::Snapshot,
    ) -> Result<ClaimPolicy> {
        let plan = self.frozen_plan(project, id)?;
        if plan
            .as_ref()
            .is_some_and(|p| p.snapshot_id != snapshot.snapshot_id)
        {
            return Err(Error::Conflict);
        }
        let mut roles = BTreeMap::new();
        for f in &snapshot.files {
            roles.insert(f.source_id.clone(), SourceRole::in_plan(f, plan.as_ref())?);
        }
        Ok(ClaimPolicy { roles })
    }
}

// Mandatory UC columns are always bound. More detailed claims, if supplied,
// require their own attribution as well; an empty map is not a legacy bypass.
pub const REQUIRED: &[&str] = &[
    "workflow",
    "rules",
    "exceptions",
    "entry",
    "processing",
    "data",
    "transaction",
    "failure",
];
pub const WHEN_WRITTEN: &[&str] = &[
    "preconditions",
    "postconditions",
    "readSet",
    "writeSet",
    "writeOutcome",
    "retryPolicy",
    "reconcileBy",
    "reconcileAt",
    "retryWhen",
    "normalCondition",
    "normalExpected",
    "errorCondition",
    "errorExpected",
    "boundaryCondition",
    "boundaryExpected",
];
const NO_IMPLEMENTATION: &str = "主要項目の根拠には同じ用例の実装資料の引用が必要です。参考資料・テスト・ビルド情報だけでは確認できません。";
const NO_BUSINESS: &str = "documented の業務判断には、作成開始時に指定した業務資料と実装の両方を引用してください。指定がなければ現行実装の観測として区別してください。";

impl ClaimPolicy {
    pub fn role(&self, source: &str) -> SourceRole {
        self.roles
            .get(source)
            .copied()
            .unwrap_or(SourceRole::Unknown)
    }

    pub fn validate(&self, row: &Statement) -> Result<()> {
        let is_case = row.profile_id == "use_case";
        if !is_case && !row.claim_evidence.is_empty() {
            return Err(Error::Invalid(
                "claimEvidence はユースケースにのみ指定できます",
            ));
        }
        if row
            .source_refs
            .iter()
            .any(|r| !self.role(&r.source_id).matches_side(r.side))
        {
            return Err(Error::Invalid(
                "根拠区分が固定資料の種類と一致しません。コードを資料側、文書を実装側として指定できません。",
            ));
        }
        if row.profile_id == "technical_overview"
            && row.status == Status::Observed
            && !row
                .source_refs
                .iter()
                .any(|r| self.role(&r.source_id) == SourceRole::Implementation)
        {
            return Err(Error::Invalid("システム概要には実装資料の引用が必要です。"));
        }
        if !is_case {
            return Ok(());
        }
        let populated = |k: &str| {
            row.fields
                .as_ref()
                .and_then(|f| f.get(k))
                .is_some_and(|v| !v.trim().is_empty())
        };
        let documented = row
            .fields
            .as_ref()
            .and_then(|f| f.get("businessBasis"))
            .is_some_and(|v| v == "documented");
        let observed = row.status == Status::Observed;
        if observed
            && row
                .fields
                .as_ref()
                .and_then(|f| f.get("businessBasis"))
                .is_none_or(|v| !matches!(v.as_str(), "implementation" | "documented"))
        {
            return Err(Error::Invalid("業務記述の根拠区分が必要です"));
        }
        if observed
            && REQUIRED
                .iter()
                .chain(WHEN_WRITTEN.iter().filter(|k| populated(k)))
                .any(|k| !row.claim_evidence.contains_key(*k))
        {
            return Err(Error::Invalid(
                "用例の主要項目ごとに claimEvidence で根拠を指定してください。根拠が不足する場合は理由を添えて未確認にしてください。",
            ));
        }
        for (key, ids) in &row.claim_evidence {
            if !(REQUIRED.contains(&key.as_str()) || WHEN_WRITTEN.contains(&key.as_str()))
                || !populated(key)
                || ids.is_empty()
                || ids.len() > row.source_refs.len()
                || ids.iter().collect::<BTreeSet<_>>().len() != ids.len()
            {
                return Err(Error::Invalid(
                    "claimEvidence の項目名、本文、根拠の件数または重複を確認してください。",
                ));
            }
            let mut implementation = false;
            let mut business = false;
            for id in ids {
                let r = row
                    .source_refs
                    .iter()
                    .find(|r| &r.evidence_id == id)
                    .ok_or(Error::Invalid(
                        "項目の根拠 ID が同じ用例の sourceRefs にありません。",
                    ))?;
                match self.role(&r.source_id) {
                    SourceRole::BusinessDocument => business = true,
                    SourceRole::Implementation => implementation = true,
                    _ => {}
                }
            }
            if observed && !implementation {
                return Err(Error::Invalid(NO_IMPLEMENTATION));
            }
            if key == "rules" && observed && documented && !business {
                return Err(Error::Invalid(NO_BUSINESS));
            }
        }
        Ok(())
    }
}
