//! Human attestation against an independent, revision-bound business inventory.
use crate::{
    Error, Repository, Result, coverage::Coverage, digest, generation::GenerationView, read_json,
    workflow::Workflow, write_json,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    id: String,
    source_id: String,
    path: String,
    line: usize,
    kind: String,
    label: String,
    linked: BTreeSet<String>,
}
#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Check {
    pub revision: u64,
    pub inventory_hash: String,
    pub reviewer: String,
    pub basis: String,
    pub expected: Vec<String>,
    pub exclusions: BTreeMap<String, String>,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Discovery {
    pub eligible: bool,
    pub inventory_hash: String,
    pub entries: Vec<Entry>,
    pub check: Option<Check>,
    pub incomplete: bool,
    pub duplicates: Vec<String>,
    pub confirmed: BTreeSet<String>,
}
impl Discovery {
    fn validate(&self, c: &Check, revision: u64) -> Result<()> {
        if c.revision != revision || c.inventory_hash != self.inventory_hash {
            return Err(Error::Conflict);
        }
        let valid = |s: &str, n| !s.trim().is_empty() && s.len() <= n && !s.contains('\0');
        if self.incomplete
            || !self.duplicates.is_empty()
            || !valid(&c.reviewer, 200)
            || !valid(&c.basis, 1500)
        {
            return Err(Error::Invalid(
                "確認者・業務一覧の出典、重複、走査上限を確認してください",
            ));
        }
        let ids: BTreeSet<_> = c.expected.iter().cloned().collect();
        if ids.is_empty() || ids.len() != c.expected.len() || ids != self.confirmed {
            return Err(Error::Invalid(
                "業務一覧と確認済み用例が一致しません。欠落・重複・範囲外を確認してください",
            ));
        }
        let missing: BTreeSet<_> = self
            .entries
            .iter()
            .filter(|e| e.linked.is_empty())
            .map(|e| &e.id)
            .collect();
        if missing != c.exclusions.keys().collect()
            || c.exclusions.values().any(|s| !valid(s, 1000))
        {
            return Err(Error::Invalid(
                "未対応の入口を再調査するか、対象外の理由を個別に記入してください",
            ));
        }
        Ok(())
    }
}
impl Repository {
    pub(crate) fn check_discovery(
        &self,
        p: &str,
        w: &Workflow,
        g: Option<&GenerationView>,
        report: &mut Coverage,
    ) -> Result<()> {
        if self.run(p, &w.run_id)?.case_id.is_none() {
            return Ok(());
        }
        let eligible = report.formal_allowed;
        report.formal_allowed = false;
        let (Some(g), Some(draft)) = (g, &w.draft) else {
            return Ok(());
        };
        let mut refs: BTreeMap<&str, Vec<_>> = BTreeMap::new();
        let mut seen = BTreeSet::new();
        let mut duplicates = vec![];
        let mut confirmed = BTreeSet::new();
        let approved: BTreeSet<_> = report
            .rows
            .iter()
            .filter(|r| r.status == "confirmed")
            .map(|r| &r.statement_id)
            .collect();
        for row in draft
            .statements
            .iter()
            .filter(|s| s.profile_id == "use_case")
        {
            if let Some(id) = row.fields.as_ref().and_then(|f| f.get("useCaseId")) {
                if !seen.insert(id) {
                    duplicates.push(id.clone())
                }
                if approved.contains(&row.id) {
                    confirmed.insert(id.clone());
                    for r in &row.source_refs {
                        refs.entry(&r.source_id)
                            .or_default()
                            .push((r.start_line, r.end_line, id));
                    }
                }
            }
        }
        let mut entries = vec![];
        let mut incomplete = false;
        let groups: BTreeSet<_> = g.scope.source_set_ids.iter().collect();
        for f in self
            .snapshot(p, &w.snapshot_id)?
            .files
            .iter()
            .filter(|f| groups.contains(&f.source_set_id))
        {
            let Ok(src) = self.content(p, f) else {
                incomplete = true;
                continue;
            };
            crate::structure::entry_lines(&f.relative_path, &src, |line, end, kind, label| {
                if entries.len() >= 5000 {
                    incomplete = true;
                    return;
                }
                let linked = refs
                    .get(f.source_id.as_str())
                    .into_iter()
                    .flatten()
                    .filter(|(a, b, _)| *a <= end && *b >= line)
                    .map(|(_, _, id)| (*id).clone())
                    .collect();
                entries.push(Entry {
                    id: digest(format!("{}:{line}:{kind}:{}", f.source_id, entries.len())),
                    source_id: f.source_id.clone(),
                    path: format!("{}/{}", f.source_set_id, f.relative_path),
                    line,
                    kind: kind.into(),
                    label: label.into(),
                    linked,
                });
            });
        }
        let hash = digest(
            serde_json::to_vec(&(
                "discovery-v1",
                &w.run_id,
                &w.snapshot_id,
                w.revision,
                &entries,
                &confirmed,
            ))
            .map_err(|_| Error::Unavailable)?,
        );
        let path = self
            .project(p)?
            .join("discovery")
            .join(&w.run_id)
            .join(&hash);
        let check = match read_json::<Check>(&path) {
            Ok(c) => Some(c),
            Err(Error::Missing) => None,
            Err(e) => return Err(e),
        };
        let audit = Discovery {
            eligible,
            inventory_hash: hash,
            entries,
            check,
            incomplete,
            duplicates,
            confirmed,
        };
        if let Some(c) = &audit.check {
            if audit.validate(c, w.revision).is_ok() {
                report.discovery_complete = true;
                report.formal_allowed = eligible;
            }
        }
        if !report.discovery_complete {
            report.reasons.push(
                "業務一覧と実装入口の照合が未完了です。レビュー画面で確認してください".into(),
            );
        }
        report.discovery = Some(audit);
        Ok(())
    }
    pub fn attest_discovery(&self, p: &str, id: &str, c: Check) -> Result<Coverage> {
        let r = self.coverage(p, id)?;
        let a = r.discovery.as_ref().ok_or(Error::Conflict)?;
        a.validate(&c, r.revision)?;
        if self.workflow(p, id)?.state != crate::workflow::State::Reviewed || !a.eligible {
            return Err(Error::Invalid("他の正式交付条件を先に解決してください"));
        }
        write_json(
            &self
                .project(p)?
                .join("discovery")
                .join(id)
                .join(&a.inventory_hash),
            &c,
        )?;
        let result = self.coverage(p, id)?;
        if result.revision != c.revision {
            return Err(Error::Conflict);
        }
        Ok(result)
    }
}
