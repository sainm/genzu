use crate::{
    Error, Repository, Result,
    generation::UnitStatus,
    handoff::{
        self, CitationRow, GenerationSummary, OutputKind, Package, ReviewRow, SourceRow,
        StatementRow,
    },
    workflow::{DecisionKind, Origin, Side, State, Status},
};

impl Repository {
    pub fn delivery(
        &self,
        project: &str,
        run_id: &str,
        revision: u64,
        kind: OutputKind,
        graph_revision: Option<u64>,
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
        // Generated drafts and their manual revisions keep the same frozen
        // project-generation scope, not the potentially larger snapshot.
        let generation = if matches!(draft.origin, Origin::Generated) {
            let g = self.generation(project, run_id)?;
            if g.snapshot_id != view.snapshot_id || g.workflow_revision.is_none() {
                return Err(Error::Conflict);
            }
            Some(GenerationSummary {
                source_set_ids: g.scope.source_set_ids,
                indexed_count: g.scope.indexed_count,
                excluded_count: g.scope.excluded_count,
                unclassified_count: g.scope.unclassified_count,
                planned_profiles: g.planned_profiles,
                completed_units: g
                    .units
                    .iter()
                    .filter(|u| u.status == UnitStatus::Completed)
                    .count(),
                blocked_units: g.uncovered_count,
            })
        } else {
            None
        };
        if kind == OutputKind::Handoff
            && generation
                .as_ref()
                .is_some_and(|g| g.planned_profiles.iter().any(|p| p == "use_case"))
        {
            crate::generation::validate_dual_draft(&draft.statements)?;
            let review = view.review.as_ref().ok_or(Error::Conflict)?;
            if !crate::generation::DUAL_PROFILES.iter().all(|profile| {
                draft.statements.iter().any(|s| {
                    &s.profile_id == profile
                        && review.decisions.iter().any(|d| {
                            d.statement_id == s.id && d.decision == DecisionKind::Confirmed
                        })
                })
            }) {
                return Err(Error::Invalid(
                    "交付には両冊の概要と、確認済みの対になるユースケースが少なくとも 1 件必要です",
                ));
            }
        }
        let in_scope = |source_set_id: &str| {
            generation
                .as_ref()
                .is_none_or(|g| g.source_set_ids.iter().any(|id| id == source_set_id))
        };
        let snapshot = self.snapshot(project, &view.snapshot_id)?;
        let mut sources = Vec::with_capacity(snapshot.files.len());
        for f in snapshot
            .files
            .into_iter()
            .filter(|f| in_scope(&f.source_set_id))
        {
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
        let excluded_count = snapshot
            .excluded
            .as_ref()
            .map(|rows| rows.iter().filter(|x| in_scope(&x.source_set_id)).count());
        for x in snapshot
            .excluded
            .into_iter()
            .flatten()
            .filter(|x| in_scope(&x.source_set_id))
        {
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
                if !in_scope(&e.file.source_set_id) {
                    return Err(Error::Invalid("指定範囲外の根拠は交付できません"));
                }
                let locator = if e.document_lines.is_empty() {
                    None
                } else {
                    Some(
                        e.document_lines
                            .iter()
                            .map(|row| row.display_locator())
                            .collect::<Vec<_>>()
                            .join(" / "),
                    )
                };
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
                    locator,
                });
            }
            statements.push(StatementRow {
                id: s.id,
                profile_id: s.profile_id,
                section_id: s.section_id,
                text: s.text,
                reason: s.reason,
                fields: s.fields.unwrap_or_default(),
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
        let graph = graph_revision
            .map(|revision| {
                let graph = self.graph_at(project, run_id, revision)?;
                if graph
                    .edges
                    .iter()
                    .flat_map(|e| &e.statement_refs)
                    .any(|r| r.draft_id != draft.draft_id)
                {
                    return Err(Error::Invalid(
                        "Graph の記述参照が別の草案を指しています。対応する版を選択してください",
                    ));
                }
                for proof in graph.edges.iter().flat_map(|e| &e.evidence) {
                    let evidence = self.evidence(
                        project,
                        &view.snapshot_id,
                        crate::ReadRequest {
                            source_id: proof.source_id.clone(),
                            start_line: proof.start_line,
                            end_line: proof.end_line,
                        },
                    )?;
                    if evidence.evidence_id != proof.evidence_id
                        || !in_scope(&evidence.file.source_set_id)
                    {
                        return Err(Error::Invalid("Graph の根拠が固定版に一致しません"));
                    }
                }
                self.graph_export(project, run_id, revision)
            })
            .transpose()?;
        handoff::build(&Package {
            project_id: project.into(),
            run_id: run_id.into(),
            snapshot_id: view.snapshot_id,
            revision,
            target: run.input.target,
            kind,
            excluded_count,
            declared_vcs_origins: snapshot
                .vcs_origins
                .iter()
                .filter(|v| v.resolved_from.is_none() && in_scope(&v.source_set_id))
                .cloned()
                .collect(),
            resolved_vcs_origins: snapshot
                .vcs_origins
                .iter()
                .filter(|v| in_scope(&v.source_set_id))
                .filter_map(crate::VcsOrigin::resolved_receipt)
                .collect(),
            sources,
            statements,
            citations,
            reviews,
            reviewer,
            generation,
            graph,
        })
    }
}
