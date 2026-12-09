use crate::{
    Error, Repository, Result,
    handoff::{self, CitationRow, OutputKind, Package, ReviewRow, SourceRow, StatementRow},
    workflow::{DecisionKind, Side, State, Status},
};

impl Repository {
    pub fn delivery(
        &self,
        project: &str,
        run_id: &str,
        revision: u64,
        kind: OutputKind,
    ) -> Result<Vec<u8>> {
        let view = self.workflow_at(project, run_id, revision)?;
        let draft = view.draft.ok_or(Error::Conflict)?;
        let run = self.run(project, run_id)?;
        if matches!(kind, OutputKind::Handoff)
            && (view.state != State::Reviewed
                || view.review.as_ref().is_none_or(|r| {
                    r.decisions.len() != draft.statements.len()
                        || r.decisions
                            .iter()
                            .any(|x| x.decision == DecisionKind::Rejected)
                }))
        {
            return Err(Error::Conflict);
        }
        let snapshot = self.snapshot(project, &view.snapshot_id)?;
        let mut sources = Vec::with_capacity(snapshot.files.len());
        for f in snapshot.files {
            let origin = f.archive_origin;
            sources.push(SourceRow {
                source_id: Some(f.source_id),
                source_set_id: f.source_set_id,
                relative_path: f.relative_path,
                sha256: Some(f.content_hash),
                status: "indexed".into(),
                reason: None,
                origin_encoding: origin.as_ref().map(|x| x.encoding.clone()),
                original_sha256: origin.map(|x| x.original_sha256),
            });
        }
        let excluded_count = snapshot.excluded.as_ref().map(Vec::len);
        for x in snapshot.excluded.into_iter().flatten() {
            sources.push(SourceRow {
                source_id: None,
                source_set_id: x.source_set_id,
                relative_path: x.relative_path,
                sha256: None,
                status: "excluded".into(),
                reason: Some(
                    match x.reason {
                        crate::ExclusionReason::Unsupported => "対象外の形式",
                        crate::ExclusionReason::NonUtf8OrUnreadable => {
                            "文字コード未対応または読取不可"
                        }
                        crate::ExclusionReason::TooLarge => "サイズ上限",
                        crate::ExclusionReason::Binary => "バイナリ",
                    }
                    .into(),
                ),
                origin_encoding: None,
                original_sha256: None,
            });
        }
        let mut statements = Vec::new();
        let mut citations = Vec::new();
        for s in draft.statements {
            for r in &s.source_refs {
                let e = self.verified_quote(project, &view.snapshot_id, r)?;
                citations.push(CitationRow {
                    evidence_id: e.evidence_id,
                    statement_id: s.id.clone(),
                    side: match r.side {
                        Side::Business => "business",
                        Side::Implementation => "implementation",
                    }
                    .into(),
                    source_id: e.file.source_id,
                    source_set_id: e.file.source_set_id,
                    relative_path: e.file.relative_path,
                    start_line: e.start_line,
                    end_line: e.end_line,
                    excerpt_sha256: e.excerpt_hash,
                });
            }
            statements.push(StatementRow {
                id: s.id,
                profile_id: s.profile_id,
                section_id: s.section_id,
                text: s.text,
                reason: s.reason,
                status: match s.status {
                    Status::Observed => "observed",
                    Status::Candidate => "candidate",
                    Status::Unresolved => "unresolved",
                    Status::Conflict => "conflict",
                }
                .into(),
            });
        }
        let reviewer = view.review.as_ref().map(|r| r.reviewer.clone());
        let reviews = view
            .review
            .into_iter()
            .flat_map(|x| x.decisions)
            .map(|d| ReviewRow {
                statement_id: d.statement_id,
                reason: d.reason,
                next_owner: d.next_owner,
                next_action: d.next_action,
                decision: match d.decision {
                    DecisionKind::Confirmed => "confirmed",
                    DecisionKind::Deferred => "deferred",
                    DecisionKind::Rejected => "rejected",
                }
                .into(),
            })
            .collect();
        handoff::build(&Package {
            project_id: project.into(),
            run_id: run_id.into(),
            snapshot_id: view.snapshot_id,
            revision,
            target: run.input.target,
            kind,
            excluded_count,
            sources,
            statements,
            citations,
            reviews,
            reviewer,
        })
    }
}
