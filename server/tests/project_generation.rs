use genzu::{
    Error, Import, InputFile, NewRun, ReadRequest, Repository,
    generation::{CompleteUnit, Phase, StartGeneration, UnitStatus},
    handoff::OutputKind,
    workflow::{
        Change, Decision, DecisionKind, Origin, ReviewInput, Side, SourceRef, State, Statement,
        Status, Submit,
    },
};
use std::{collections::BTreeMap, fs, io::Cursor};
use uuid::Uuid;

#[test]
fn one_run_resumes_validates_scope_merges_and_requires_human_approval() {
    let root = std::env::temp_dir().join(format!("genzu-book-test-{}", Uuid::new_v4()));
    let project = "book";
    let mut repo = Repository::open(root.clone()).unwrap();
    let input = |set: &str, name: &str, text: &str| InputFile {
        source_set_id: set.into(),
        relative_path: name.into(),
        text: text.into(),
        archive_origin: None,
    };
    let snap=repo.import(project,Import{vcs_origins:vec![],files:vec![
        input("subject","docs/rules.md","承認済みで指摘がない版だけ公開する"),
        input("subject","web/templates/release.html","<form method=\"post\" th:action=\"@{/release}\"><button>公開</button></form>"),
        input("subject","app/ReleaseController.java","@Controller\nclass ReleaseController { @PostMapping(\"/release\") public String publish() { return \"release\"; } }"),
        input("subject","db/schema.sql","CREATE TABLE release (id BIGINT PRIMARY KEY, version BIGINT NOT NULL);"),
        input("subject","notes/settings.ini","Which system serves this file is unknown."),
        input("other","other.md","別の設計書"),
    ],excluded:Some(vec![])}).unwrap();
    let run = repo
        .create_run(
            project,
            NewRun {
                snapshot_id: snap.snapshot_id.clone(),
                target: "公開審査".into(),
                idempotency_key: "book-run".into(),
            },
        )
        .unwrap();
    let id = &run.run_id;
    assert!(matches!(repo.generation(project, id), Err(Error::Missing)));
    let plan = repo
        .start_generation(
            project,
            id,
            StartGeneration {
                source_set_ids: vec!["subject".into()],
            },
        )
        .unwrap();
    assert!(matches!(plan.phase, Phase::Planned));
    assert_eq!(plan.scope.indexed_count, 5);
    assert_eq!(plan.scope.unclassified_count, 1);
    assert!(plan.planned_profiles.iter().any(|p| p == "screen_spec"));
    assert!(plan.planned_profiles.iter().any(|p| p == "database"));
    assert!(matches!(
        repo.start_generation(project, id, StartGeneration::default()),
        Err(Error::Conflict)
    ));
    assert!(matches!(
        repo.assemble_generation(project, id),
        Err(Error::Conflict)
    ));
    assert!(matches!(
        repo.claim(
            project,
            id,
            Change {
                expected_revision: 0,
                idempotency_key: "legacy".into()
            }
        ),
        Err(Error::Conflict)
    ));

    let quote = |r: &Repository, source_id: &str| {
        let e = r
            .evidence(
                project,
                &snap.snapshot_id,
                ReadRequest {
                    source_id: source_id.into(),
                    start_line: 1,
                    end_line: 1,
                },
            )
            .unwrap();
        SourceRef {
            source_id: source_id.into(),
            start_line: 1,
            end_line: 1,
            evidence_id: e.evidence_id,
            side: if e.file.relative_path.ends_with(".md") {
                Side::Business
            } else {
                Side::Implementation
            },
        }
    };
    let overview_source = snap
        .files
        .iter()
        .find(|f| f.relative_path == "app/ReleaseController.java")
        .unwrap();
    let foreign = snap
        .files
        .iter()
        .find(|f| f.source_set_id == "other")
        .unwrap();
    let mut first = true;
    let mut retried = false;
    while let Some(unit) = {
        let claim = repo.claim_generation_unit(project, id).unwrap();
        claim.unit.map(|u| (u, claim.lease_id.unwrap()))
    } {
        let (u, lease) = unit;
        let visible = serde_json::to_string(&repo.generation(project, id).unwrap()).unwrap();
        assert!(!visible.contains(&lease));
        if u.profile_id == "screen_transition" {
            let closed = CompleteUnit {
                partial: false,
                unit_id: u.unit_id.clone(),
                lease_id: lease,
                statements: vec![],
                blocked_reason: Some("画面遷移の戻り先が動的で確認できない".into()),
            };
            let view = repo
                .complete_generation_unit(project, id, closed.clone())
                .unwrap();
            assert!(
                view.units
                    .iter()
                    .any(|v| v.unit_id == u.unit_id && v.status == UnitStatus::Blocked)
            );
            assert!(repo.complete_generation_unit(project, id, closed).is_ok());
            if !retried {
                let view = repo.retry_generation_unit(project, id, &u.unit_id).unwrap();
                assert!(
                    view.units
                        .iter()
                        .any(|v| v.unit_id == u.unit_id && v.status == UnitStatus::Pending)
                );
                retried = true;
            }
            continue;
        }
        let (section, values): (&str, &[(&str, &str)]) = match u.profile_id.as_str() {
            "screen_spec" => (
                "events",
                &[
                    ("screenId", "release-screen"),
                    ("eventId", "publish"),
                    ("trigger", "公開"),
                ],
            ),
            "api_spec" => ("main", &[("method", "POST"), ("route", "/release")]),
            "database" => (
                "main",
                &[
                    ("tableName", "release"),
                    ("columnName", "version"),
                    ("dataType", "BIGINT"),
                ],
            ),
            "book_overview" => (
                "main",
                &[
                    ("purpose", "承認済みの版を公開する"),
                    ("actors", "設計担当と確認者"),
                    ("workflow", "設計担当が起案し、確認者の承認後に公開する"),
                    ("rules", "未解決の指摘があると公開不可"),
                    ("exceptions", "配付先は未確認"),
                ],
            ),
            "technical_overview" => (
                "main",
                &[
                    ("architecture", "Web と DB の二層"),
                    ("components", "公開受付と判定"),
                    ("sharedServices", "版の確認を共用する"),
                    ("boundaries", "配備設定は未確認"),
                ],
            ),
            "use_case" => (
                "main",
                &[
                    ("useCaseId", "UC-PUB-01"),
                    ("title", "公開判定"),
                    ("businessBasis", "implementation"),
                    ("writeSet", "承認済みの版を公開記録へ追加する。"),
                    ("writeOutcome", "verified"),
                    ("reconcileBy", "設計書番号と対象の改訂番号"),
                    ("reconcileAt", "公開記録の対象版を照合する。"),
                    ("retryPolicy", "prohibited"),
                    (
                        "retryWhen",
                        "重複を防ぐため再送せず、記録の有無を公開担当に確認する。",
                    ),
                    ("actors", "公開担当"),
                    ("workflow", "確認して公開"),
                    ("rules", "指摘が残ると止める"),
                    ("exceptions", "担当者へ戻す"),
                    ("entry", "POST /release"),
                    ("processing", "受付後に公開条件を再照合"),
                    ("data", "release を更新"),
                    ("transaction", "指摘がなければ公開記録を 1 件追加する。"),
                    ("failure", "拒否時は公開記録を追加しない。"),
                    ("regression", "許可・拒否の両分岐を比べる"),
                ],
            ),
            _ => (&u.section_id, &[]),
        };
        // Losing the MCP process after claiming does not lose the plan or lease.
        if first {
            repo = Repository::open(root.clone()).unwrap();
        }
        let source = u
            .source_ids
            .first()
            .map(String::as_str)
            .unwrap_or(&overview_source.source_id);
        let mut outcome = CompleteUnit {
            partial: false,
            unit_id: u.unit_id.clone(),
            lease_id: lease,
            blocked_reason: None,
            statements: vec![Statement {
                id: "line".into(),
                profile_id: u.profile_id.clone(),
                section_id: section.into(),
                text: u.title.clone(),
                status: Status::Observed,
                reason: None,
                source_refs: vec![quote(&repo, source)],
                claim_evidence: if u.profile_id == "use_case" {
                    [
                        "workflow",
                        "rules",
                        "exceptions",
                        "entry",
                        "processing",
                        "data",
                        "transaction",
                        "failure",
                        "writeSet",
                        "writeOutcome",
                        "retryPolicy",
                        "reconcileBy",
                        "reconcileAt",
                        "retryWhen",
                    ]
                    .into_iter()
                    .map(|key| (key.to_owned(), vec![quote(&repo, source).evidence_id]))
                    .collect()
                } else {
                    BTreeMap::new()
                },
                fields: (!values.is_empty()).then(|| {
                    values
                        .iter()
                        .map(|(k, v)| (k.to_string(), v.to_string()))
                        .collect::<BTreeMap<_, _>>()
                }),
            }],
        };
        if first {
            let real = outcome.statements[0].source_refs.clone();
            outcome.statements[0].source_refs = vec![quote(&repo, &foreign.source_id)];
            assert!(matches!(
                repo.complete_generation_unit(project, id, outcome.clone()),
                Err(Error::Invalid(_))
            ));
            outcome.statements[0].source_refs = real;
            first = false;
        }
        if u.profile_id == "use_case" {
            assert!(matches!(
                repo.assemble_generation(project, id),
                Err(Error::Conflict)
            ));
            let partial = repo.claim_generation_unit(project, id).unwrap();
            assert!(partial.unit.is_none());
            let mut wrong = outcome.clone();
            wrong.statements[0]
                .fields
                .as_mut()
                .unwrap()
                .insert("businessBasis".into(), "documented".into());
            assert!(matches!(
                repo.complete_generation_unit(project, id, wrong),
                Err(Error::Invalid(_))
            ));
            let mut duplicate = outcome.clone();
            let mut repeated = duplicate.statements[0].clone();
            repeated.id = "second-row".into();
            duplicate.statements.push(repeated);
            assert!(matches!(
                repo.complete_generation_unit(project, id, duplicate),
                Err(Error::Invalid(_))
            ));
            let mut incomplete = outcome.clone();
            incomplete.statements[0]
                .fields
                .as_mut()
                .unwrap()
                .remove("transaction");
            assert!(matches!(
                repo.complete_generation_unit(project, id, incomplete),
                Err(Error::Invalid(_))
            ));
        }
        if u.profile_id == "screen_spec" {
            let mut page = outcome.clone();
            page.partial = true;
            let next = repo
                .complete_generation_unit(project, id, page.clone())
                .unwrap();
            assert!(next.units.iter().any(|x| x.unit_id == u.unit_id
                && x.status == UnitStatus::Leased
                && x.statement_count == 1));
            assert!(repo.complete_generation_unit(project, id, page).is_ok());
            outcome.statements.clear();
        }
        assert!(
            repo.complete_generation_unit(project, id, outcome.clone())
                .is_ok()
        );
        assert!(repo.complete_generation_unit(project, id, outcome).is_ok());
        assert_eq!(
            repo.generation_unit_rows(project, id, &u.unit_id, 0)
                .unwrap()
                .rows
                .len(),
            1
        );
    }
    assert!(retried);
    let draft = repo.assemble_generation(project, id).unwrap();
    assert_eq!(draft.state, State::ReviewReady);
    assert_eq!(
        repo.assemble_generation(project, id).unwrap().revision,
        draft.revision
    );
    let statements = draft.draft.as_ref().unwrap();
    assert_eq!(statements.origin, Origin::Generated);
    assert_eq!(statements.statements[0].profile_id, "book_overview");
    assert!(
        statements
            .statements
            .iter()
            .any(|s| s.profile_id == "book_coverage" && s.status == Status::Unresolved)
    );
    let mut decisions: Vec<_> = statements
        .statements
        .iter()
        .map(|s| Decision {
            statement_id: s.id.clone(),
            decision: DecisionKind::Confirmed,
            reason: None,
            next_owner: None,
            next_action: None,
        })
        .collect();
    let review = |ds: Vec<Decision>| ReviewInput {
        expected_revision: draft.revision,
        idempotency_key: "check-book".into(),
        reviewer: "品質担当".into(),
        decisions: ds,
    };
    assert!(matches!(
        repo.review(project, id, review(decisions.clone())),
        Err(Error::Invalid(_))
    ));
    for row in &mut decisions {
        if statements
            .statements
            .iter()
            .any(|s| s.id == row.statement_id && s.status == Status::Unresolved)
        {
            row.decision = DecisionKind::Deferred;
            row.reason = Some("配備設定未提供".into());
            row.next_owner = Some("設計担当".into());
            row.next_action = Some("リダイレクト設定を確認する".into());
        }
    }
    let reviewed = repo.review(project, id, review(decisions)).unwrap();
    let zip = repo
        .delivery(project, id, reviewed.revision, OutputKind::Handoff, None)
        .unwrap();
    let workbook = zip::ZipArchive::new(Cursor::new(zip)).unwrap();
    for file in [
        "business-spec.md",
        "technical-design.md",
        "business-spec.xlsx",
        "technical-design.xlsx",
    ] {
        assert!(workbook.file_names().any(|name| name == file), "{file}");
    }
    assert!(!workbook.file_names().any(|name| name == "design-book.md"));
    let reopened = repo
        .end_or_reopen(
            project,
            id,
            Change {
                expected_revision: reviewed.revision,
                idempotency_key: "reopen-book".into(),
            },
            true,
        )
        .unwrap();
    assert_eq!(reopened.state, State::ScopeFrozen);
    let mut rows = reopened.draft.unwrap().statements;
    rows[0].text = "業務概要を人が改訂".into();
    let trimmed = rows
        .iter()
        .filter(|r| r.profile_id != "technical_overview")
        .cloned()
        .collect();
    assert!(matches!(
        repo.submit(
            project,
            id,
            Submit {
                expected_revision: reopened.revision,
                idempotency_key: "missing-technical".into(),
                statements: trimmed,
            },
            None
        ),
        Err(Error::Invalid(_))
    ));
    let corrected = repo
        .submit(
            project,
            id,
            Submit {
                expected_revision: reopened.revision,
                idempotency_key: "revise-book".into(),
                statements: rows,
            },
            None,
        )
        .unwrap();
    let corrected_draft = corrected.draft.as_ref().unwrap();
    assert_eq!(corrected_draft.origin, Origin::Generated);
    let held = corrected_draft
        .statements
        .iter()
        .map(|row| {
            let defer = row.profile_id == "use_case" || row.status != Status::Observed;
            Decision {
                statement_id: row.id.clone(),
                decision: if defer {
                    DecisionKind::Deferred
                } else {
                    DecisionKind::Confirmed
                },
                reason: defer.then(|| "原文の追確認が必要".into()),
                next_owner: defer.then(|| "設計担当".into()),
                next_action: defer.then(|| "照合する".into()),
            }
        })
        .collect();
    let all_held = repo
        .review(
            project,
            id,
            ReviewInput {
                expected_revision: corrected.revision,
                idempotency_key: "held-cases".into(),
                reviewer: "品質担当".into(),
                decisions: held,
            },
        )
        .unwrap();
    assert!(
        repo.delivery(project, id, all_held.revision, OutputKind::Draft, None)
            .is_ok()
    );
    assert!(matches!(
        repo.delivery(project, id, all_held.revision, OutputKind::Handoff, None),
        Err(Error::Invalid(_))
    ));
    assert_eq!(
        repo.workflow_at(project, id, reviewed.revision)
            .unwrap()
            .state,
        State::Reviewed
    );
    fs::remove_dir_all(root).unwrap();
}
