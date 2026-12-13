use crate::{
    Error, Repository, Result, coverage,
    generation::UnitStatus,
    handoff::{
        self, CitationRow, DeliveryScope, GenerationSummary, OutputKind, Package, ResidualScopeRow,
        ReviewRow, SourceRow, StatementRow,
    },
    workflow::{DecisionKind, Origin, Side, State, Status},
};
use std::collections::BTreeSet;

impl Repository {
    pub fn delivery(
        &self,
        project: &str,
        run_id: &str,
        revision: u64,
        kind: OutputKind,
        graph_revision: Option<u64>,
    ) -> Result<Vec<u8>> {
        self.delivery_with_scope(project, run_id, revision, kind, graph_revision, None)
    }

    pub fn limited_delivery(
        &self,
        project: &str,
        run_id: &str,
        revision: u64,
        use_case_ids: Vec<String>,
    ) -> Result<Vec<u8>> {
        if use_case_ids.is_empty() || use_case_ids.len() > crate::generation::MAX_BOOK_ROWS {
            return Err(Error::Invalid(
                "限定交付には確認済みのユースケースを指定してください",
            ));
        }
        let selected = use_case_ids.iter().cloned().collect::<BTreeSet<_>>();
        if selected.len() != use_case_ids.len() {
            return Err(Error::Invalid("ユースケースの指定が重複しています"));
        }
        self.delivery_with_scope(
            project,
            run_id,
            revision,
            OutputKind::Handoff,
            None,
            Some(selected),
        )
    }

    fn delivery_with_scope(
        &self,
        project: &str,
        run_id: &str,
        revision: u64,
        kind: OutputKind,
        graph_revision: Option<u64>,
        selected: Option<BTreeSet<String>>,
    ) -> Result<Vec<u8>> {
        let view = self.workflow_at(project, run_id, revision)?;
        let managed = self.managed_delivery(project, &view)?;
        let verify_latest = managed && kind == OutputKind::Handoff;
        if verify_latest && self.workflow(project, run_id)?.revision != revision {
            return Err(Error::Conflict);
        }
        if selected.is_some() && !managed {
            return Err(Error::Invalid("この Run では限定交付を利用できません"));
        }
        let plan = if view
            .draft
            .as_ref()
            .is_some_and(|d| d.origin == Origin::Generated)
        {
            let g = self.generation(project, run_id)?;
            if g.snapshot_id != view.snapshot_id
                || g.workflow_revision.is_none_or(|issued| issued > revision)
            {
                return Err(Error::Conflict);
            }
            Some(g)
        } else {
            None
        };
        let policy = self.claim_policy(project, run_id, &view.snapshot_id)?;
        let scope_report = if !managed {
            None
        } else if kind == OutputKind::Handoff {
            let current = self.coverage(project, run_id)?;
            if current.revision != revision {
                return Err(Error::Conflict);
            }
            Some(current)
        } else {
            Some(coverage::report(&view, plan.as_ref(), true, &policy))
        };
        let delivery_scope = if let Some(report) = &scope_report {
            if kind == OutputKind::Handoff && selected.is_none() && !report.formal_allowed {
                return Err(Error::Invalid(
                    "主要な未確認・不一致、または調査範囲の留保が残っているため正式交付できません",
                ));
            }
            let cases = report
                .rows
                .iter()
                .filter(|r| r.use_case_id.is_some())
                .collect::<Vec<_>>();
            let included = if let Some(ids) = &selected {
                if !report.limited_allowed
                    || ids.iter().any(|id| {
                        !cases.iter().any(|r| {
                            r.use_case_id.as_ref() == Some(id)
                                && r.status == "confirmed"
                                && r.pending_rule_ids.is_empty()
                        })
                    })
                {
                    return Err(Error::Invalid(
                        "限定交付は現在の版で確認済みの用例のみ指定できます",
                    ));
                }
                ids.iter().cloned().collect()
            } else {
                cases
                    .iter()
                    .filter(|r| kind == OutputKind::Draft || r.status == "confirmed")
                    .filter_map(|r| r.use_case_id.clone())
                    .collect()
            };
            let residuals = report
                .rows
                .iter()
                .filter(|r| {
                    r.status != "confirmed"
                        || selected.as_ref().is_some_and(|ids| {
                            r.use_case_id.as_ref().is_some_and(|id| !ids.contains(id))
                        })
                })
                .map(|r| ResidualScopeRow {
                    statement_id: r.statement_id.clone(),
                    use_case_id: r.use_case_id.clone(),
                    profile_id: r.profile_id.clone(),
                    status: if r.status == "confirmed" {
                        "outside_scope"
                    } else {
                        r.status
                    }
                    .into(),
                })
                .collect();
            Some(DeliveryScope {
                mode: if selected.is_some() {
                    "limited"
                } else if kind == OutputKind::Handoff {
                    "formal"
                } else {
                    "draft"
                },
                use_case_ids: included,
                discovery_complete: selected.is_none() && report.discovery_complete,
                discovery_entries: if selected.is_none() && report.discovery_complete {
                    report.discovery.as_ref().map(|a| a.entries.clone())
                } else {
                    None
                },
                discovery_check: if selected.is_none() {
                    report.discovery.as_ref().and_then(|a| a.check.clone())
                } else {
                    None
                },
                residuals,
                reasons: report.reasons.clone(),
            })
        } else {
            None
        };
        let draft = view.draft.ok_or(Error::Conflict)?;
        let quotes = self.quote_batch(project, &view.snapshot_id)?;
        if selected.is_some() {
            let plan = plan.as_ref().ok_or(Error::Conflict)?;
            for row in draft.statements.iter().filter(|s| {
                matches!(
                    s.profile_id.as_str(),
                    "book_overview" | "technical_overview"
                )
            }) {
                for quote in &row.source_refs {
                    let e = quotes.verify(quote)?;
                    if !plan.scope.source_set_ids.contains(&e.file.source_set_id) {
                        return Err(Error::Invalid("限定交付の概要根拠が指定範囲にありません"));
                    }
                }
            }
        }

        let run = self.run(project, run_id)?;
        if selected.is_none()
            && matches!(kind, OutputKind::Handoff)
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
        // Generated drafts and their manual revisions keep the original frozen scope.
        let generation = plan.map(|g| GenerationSummary {
            plan_revision: (!g.plan_additions.is_empty()).then_some(g.plan_revision),
            source_set_ids: g.scope.source_set_ids,
            indexed_count: g.scope.indexed_count,
            excluded_count: g.scope.excluded_count,
            // A historical draft may predate file decisions in the same epoch.
            unclassified_count: g.review_control.as_ref().map_or(
                g.scope.unclassified_count,
                |status| {
                    status
                        .sources
                        .len()
                        .saturating_sub(view.file_dispositions.len())
                },
            ),
            file_dispositions: view.file_dispositions.clone(),
            planned_profiles: g.planned_profiles,
            completed_units: g
                .units
                .iter()
                .filter(|u| u.status == UnitStatus::Completed)
                .count(),
            blocked_units: g.uncovered_count,
        });
        if !managed
            && kind == OutputKind::Handoff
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
        let is_selected = |s: &crate::workflow::Statement, ids: &BTreeSet<String>| {
            s.profile_id == "use_case"
                && s.fields
                    .as_ref()
                    .and_then(|f| f.get("useCaseId"))
                    .is_some_and(|id| ids.contains(id))
        };
        let relevant_rules: BTreeSet<String> = selected
            .as_ref()
            .into_iter()
            .flat_map(|ids| draft.statements.iter().filter(move |s| is_selected(s, ids)))
            .flat_map(crate::generation::case_rule_ids)
            .map(str::to_owned)
            .collect();
        // Only eligible use cases may ship, even on the legacy export route.
        // The coverage endpoint uses this same rule-review predicate.
        if kind == OutputKind::Handoff {
            let confirmed_rules =
                coverage::confirmed_rule_ids(&draft.statements, view.review.as_ref());
            let confirmed_statements = view
                .review
                .iter()
                .flat_map(|r| &r.decisions)
                .filter(|d| d.decision == DecisionKind::Confirmed)
                .map(|d| d.statement_id.as_str())
                .collect::<BTreeSet<_>>();
            for s in &draft.statements {
                if confirmed_statements.contains(s.id.as_str())
                    && (managed || s.profile_id == "use_case")
                    && selected.as_ref().is_none_or(|ids| {
                        is_selected(s, ids)
                            || matches!(
                                s.profile_id.as_str(),
                                "technical_overview" | "book_overview"
                            )
                            || crate::generation::business_rule_id(s)
                                .is_some_and(|id| relevant_rules.contains(id))
                    })
                {
                    policy.validate(s)?;
                    if let Some(issue) = s
                        .fields
                        .as_ref()
                        .and_then(|fields| crate::quality::recovery_gap(&s.profile_id, fields))
                    {
                        return Err(Error::Invalid(issue.action));
                    }
                }
            }
            if draft
                .statements
                .iter()
                .filter(|s| {
                    s.profile_id == "use_case"
                        && confirmed_statements.contains(s.id.as_str())
                        && selected.as_ref().is_none_or(|ids| is_selected(s, ids))
                })
                .any(|s| !coverage::pending_rule_ids(s, &confirmed_rules).is_empty())
            {
                return Err(Error::Invalid(
                    "交付対象の用例に必要な共通ルールを確認してください",
                ));
            }
        }
        let mut statements = Vec::new();
        let mut citations = Vec::new();
        for s in draft.statements.into_iter().filter(|s| {
            selected.as_ref().is_none_or(|ids| {
                is_selected(s, ids)
                    || crate::generation::business_rule_id(s)
                        .is_some_and(|id| relevant_rules.contains(id))
            })
        }) {
            for r in &s.source_refs {
                let e = quotes.verify(r)?;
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
                    source_role: policy.role(&e.file.source_id).label(),
                    claim_fields: s
                        .claim_evidence
                        .iter()
                        .filter(|(_, ids)| ids.contains(&r.evidence_id))
                        .map(|(field, _)| field.clone())
                        .collect(),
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
            let mut fields = s.fields.clone().unwrap_or_default();
            // An old draft may contain an unchecked documented assertion. It
            // remains readable, without turning that label into a verified fact.
            if s.profile_id == "use_case"
                && (policy.validate(&s).is_err() || s.status != Status::Observed)
            {
                fields.insert(
                    "businessBasis".into(),
                    "未確認（資料区分または項目別根拠の再照合が必要）".into(),
                );
                // Old, unbound claims are not an operating instruction. Only
                // the draft projection changes; the saved event stays intact.
                if kind == OutputKind::Draft {
                    fields.insert("writeOutcome".into(), "unknown".into());
                }
            }
            statements.push(StatementRow {
                id: s.id,
                profile_id: s.profile_id,
                section_id: s.section_id,
                text: s.text,
                reason: s.reason,
                fields,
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
        let scope_statement_ids = statements
            .iter()
            .map(|s| s.id.as_str())
            .collect::<BTreeSet<_>>();
        if selected.is_some() {
            let cited = citations
                .iter()
                .map(|c| c.source_id.as_str())
                .collect::<BTreeSet<_>>();
            sources.retain(|s| s.source_id.as_deref().is_some_and(|id| cited.contains(id)));
        }
        let included_source_sets = sources
            .iter()
            .map(|s| s.source_set_id.as_str())
            .collect::<BTreeSet<_>>();
        let export_source_set =
            |id: &str| in_scope(id) && (selected.is_none() || included_source_sets.contains(id));
        let reviews = view
            .review
            .into_iter()
            .flat_map(|x| x.decisions)
            .filter(|d| scope_statement_ids.contains(d.statement_id.as_str()))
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
        let bytes = handoff::build(&Package {
            project_id: project.into(),
            run_id: run_id.into(),
            snapshot_id: view.snapshot_id,
            revision,
            target: if let Some(ids) = &selected {
                format!(
                    "対象ユースケース（確認済み）：{}",
                    ids.iter().cloned().collect::<Vec<_>>().join("、")
                )
            } else {
                run.input.target
            },
            delivery_scope,
            kind,
            excluded_count: if selected.is_some() {
                Some(0)
            } else {
                excluded_count
            },
            declared_vcs_origins: snapshot
                .vcs_origins
                .iter()
                .filter(|v| v.resolved_from.is_none() && export_source_set(&v.source_set_id))
                .cloned()
                .collect(),
            resolved_vcs_origins: snapshot
                .vcs_origins
                .iter()
                .filter(|v| export_source_set(&v.source_set_id))
                .filter_map(crate::VcsOrigin::resolved_receipt)
                .collect(),
            sources,
            statements,
            citations,
            reviews,
            reviewer,
            generation: if selected.is_some() { None } else { generation },
            graph,
        })?;
        // Recheck just before returning the ZIP; do not hand back a stale review revision.
        if verify_latest && self.workflow(project, run_id)?.revision != revision {
            return Err(Error::Conflict);
        }
        Ok(bytes)
    }
}
