use genzu::{
    Error, Import, InputFile, NewRun, ReadRequest, Repository,
    generation::{CompleteUnit, StartGeneration},
    handoff::OutputKind,
    workflow::{Change, Decision, DecisionKind, ReviewInput, Side, SourceRef, Statement, Status},
};
use std::{
    collections::BTreeMap,
    io::{Cursor, Read},
    path::PathBuf,
};
const PROJ: &str = "workspace";
struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Fixture {
    _dir: Scratch,
    repo: Repository,
    id: String,
    draft: u64,
    reviewed: u64,
}

fn build_fixture(with_hold: bool, mark: bool) -> Fixture {
    make_fixture(with_hold, mark, false)
}
fn make_fixture(with_hold: bool, mark: bool, studio: bool) -> Fixture {
    let dir = Scratch(std::env::temp_dir().join(format!("genzu-managed-{}", uuid::Uuid::new_v4())));
    let repo = Repository::open(dir.0.clone()).unwrap();
    let input = |p: &str, text: &str| InputFile {
        source_set_id: "scope".into(),
        relative_path: p.into(),
        text: text.into(),
        archive_origin: None,
    };
    let snap = repo
        .import(
            PROJ,
            Import {
                vcs_origins: vec![],
                excluded: Some(vec![]),
                files: vec![
                    input("Public.md", "承認した改訂を公開する。\n"),
                    input("Unselected.md", "別件の設計。\n"),
                ],
            },
        )
        .unwrap();
    let input = NewRun {
        snapshot_id: snap.snapshot_id.clone(),
        target: "設計書を公開する".into(),
        idempotency_key: "managed-one".into(),
    };
    let run = if studio {
        repo.create_studio_run(
            PROJ,
            input,
            genzu::restoration::StudioSelection {
                case_id: None,
                source_set_ids: vec![],
                plan_revision: None,
            },
        )
    } else {
        repo.create_run(PROJ, input)
    }
    .unwrap();
    let id = run.run_id;
    if mark {
        repo.mark_managed_delivery(PROJ, &id).unwrap();
        repo.mark_managed_delivery(PROJ, &id).unwrap();
    }
    assert!(!repo.coverage(PROJ, &id).unwrap().formal_allowed);
    repo.start_generation(PROJ, &id, StartGeneration::default())
        .unwrap();
    let evidence = |name| {
        let file = snap.files.iter().find(|f| f.relative_path == name).unwrap();
        repo.evidence(
            PROJ,
            &snap.snapshot_id,
            ReadRequest {
                source_id: file.source_id.clone(),
                start_line: 1,
                end_line: 1,
            },
        )
        .unwrap()
    };
    let public = evidence("Public.md");
    let held = evidence("Unselected.md");
    let observed = |p: &str, s: &str, fields: &[(&str, &str)], text: &str| Statement {
        id: "fixture".into(),
        profile_id: p.into(),
        section_id: s.into(),
        text: text.into(),
        status: Status::Observed,
        reason: None,
        fields: (!fields.is_empty()).then(|| {
            BTreeMap::from_iter(fields.iter().map(|(a, b)| (a.to_string(), b.to_string())))
        }),
        source_refs: vec![SourceRef {
            source_id: public.file.source_id.clone(),
            start_line: 1,
            end_line: 1,
            evidence_id: public.evidence_id.clone(),
            side: Side::Implementation,
        }],
    };
    for _ in 0..30 {
        let claim = repo.claim_generation_unit(PROJ, &id).unwrap();
        let Some(unit) = claim.unit else { break };
        let mut rows = vec![match unit.profile_id.as_str() {
            "book_overview" => observed(
                "book_overview",
                "main",
                &[
                    ("purpose", "公開承認"),
                    ("actors", "担当者"),
                    ("workflow", "承認後に公開する"),
                    ("rules", "指摘未解消は不可"),
                    ("exceptions", "担当者が再試験"),
                ],
                "公開承認",
            ),
            "technical_overview" => observed(
                "technical_overview",
                "main",
                &[
                    ("architecture", "Web と DB"),
                    ("components", "公開サービス"),
                    ("sharedServices", "版管理"),
                    ("boundaries", "試験環境"),
                ],
                "技術概要",
            ),
            "use_case" => observed(
                "use_case",
                "main",
                &[
                    ("useCaseId", "UC-PUB-01"),
                    ("title", "承認済み改訂を公開"),
                    ("businessBasis", "implementation"),
                    ("actors", "担当者"),
                    ("workflow", "承認後に公開する"),
                    ("rules", "指摘未解消は不可"),
                    ("exceptions", "担当者が再試験する"),
                    ("entry", "POST /release"),
                    ("processing", "判定して公開する"),
                    ("data", "change_release"),
                    ("transaction", "公開処理で更新"),
                    ("failure", "拒否時は行を作らない"),
                    ("regression", "再試験後 1 件"),
                ],
                "公開処理の実装",
            ),
            _ => observed(&unit.profile_id, &unit.section_id, &[], "実装の根拠"),
        }];
        if with_hold && unit.profile_id == "use_case" {
            rows.push(Statement {
                id: "hold".into(),
                profile_id: "use_case".into(),
                section_id: "main".into(),
                text: "UNSELECTED_PRIVATE_NARRATIVE".into(),
                status: Status::Conflict,
                reason: Some("業務と実装が不一致".into()),
                fields: Some(BTreeMap::from([
                    ("useCaseId".into(), "UC-HOLD-01".into()),
                    ("title".into(), "UNSELECTED_PRIVATE_TITLE".into()),
                ])),
                source_refs: vec![
                    SourceRef {
                        source_id: held.file.source_id.clone(),
                        start_line: 1,
                        end_line: 1,
                        evidence_id: held.evidence_id.clone(),
                        side: Side::Implementation,
                    },
                    SourceRef {
                        source_id: public.file.source_id.clone(),
                        start_line: 1,
                        end_line: 1,
                        evidence_id: public.evidence_id.clone(),
                        side: Side::Business,
                    },
                ],
            });
        }
        let blocked = with_hold
            && !matches!(
                unit.profile_id.as_str(),
                "book_overview" | "technical_overview" | "use_case"
            );
        repo.complete_generation_unit(
            PROJ,
            &id,
            CompleteUnit {
                unit_id: unit.unit_id,
                lease_id: claim.lease_id.unwrap(),
                blocked_reason: blocked.then(|| "別の根拠が必要".into()),
                partial: false,
                statements: if blocked { vec![] } else { rows },
            },
        )
        .unwrap();
    }
    let draft = repo.assemble_generation(PROJ, &id).unwrap();
    let reviewed = repo
        .review(
            PROJ,
            &id,
            ReviewInput {
                expected_revision: draft.revision,
                idempotency_key: "review-one".into(),
                reviewer: "確認担当".into(),
                decisions: draft
                    .draft
                    .as_ref()
                    .unwrap()
                    .statements
                    .iter()
                    .map(|r| {
                        let hold = r.status != Status::Observed;
                        Decision {
                            statement_id: r.id.clone(),
                            decision: if hold {
                                DecisionKind::Deferred
                            } else {
                                DecisionKind::Confirmed
                            },
                            reason: hold.then(|| "根拠不足".into()),
                            next_owner: hold.then(|| "保守担当".into()),
                            next_action: hold.then(|| "資料を再確認".into()),
                        }
                    })
                    .collect(),
            },
        )
        .unwrap();
    Fixture {
        _dir: dir,
        repo,
        id,
        draft: draft.revision,
        reviewed: reviewed.revision,
    }
}
fn read(zip: &mut zip::ZipArchive<Cursor<Vec<u8>>>, name: &str) -> String {
    let mut text = String::new();
    zip.by_name(name)
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    text
}

#[test]
fn rejects_managed_formal_holes_and_limits_both_books_and_source_register() {
    let f = build_fixture(true, true);
    let r = f.repo.coverage(PROJ, &f.id).unwrap();
    assert_eq!(r.revision, f.reviewed);
    assert!(!r.formal_allowed);
    assert!(r.limited_allowed);
    assert!(!r.discovery_complete);
    assert!(r.rows.iter().any(|x| x.status == "conflict"));
    assert!(
        f.repo
            .delivery(PROJ, &f.id, f.reviewed, OutputKind::Handoff, None)
            .is_err()
    );
    assert!(
        f.repo
            .delivery(PROJ, &f.id, f.draft, OutputKind::Draft, None)
            .is_ok()
    );
    for selection in [
        vec![],
        vec!["UC-HOLD-01".into()],
        vec!["UC-PUB-01".into(), "UC-PUB-01".into()],
    ] {
        assert!(
            f.repo
                .limited_delivery(PROJ, &f.id, f.reviewed, selection)
                .is_err()
        );
    }
    let mut zip = zip::ZipArchive::new(Cursor::new(
        f.repo
            .limited_delivery(PROJ, &f.id, f.reviewed, vec!["UC-PUB-01".into()])
            .unwrap(),
    ))
    .unwrap();
    let manifest: serde_json::Value =
        serde_json::from_str(&read(&mut zip, "delivery-manifest.json")).unwrap();
    assert_eq!(manifest["outputKind"], "limited");
    assert_eq!(
        manifest["deliveryScope"]["useCaseIds"],
        serde_json::json!(["UC-PUB-01"])
    );
    assert!(
        manifest["deliveryScope"]["residuals"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["useCaseId"] == "UC-HOLD-01")
    );
    for book in ["business-spec.md", "technical-design.md"] {
        let t = read(&mut zip, book);
        assert!(t.contains("限定交付"));
        assert!(!t.contains("UC\\-HOLD"));
        assert!(!t.contains("UNSELECTED_PRIVATE_"));
        assert!(t.contains("UC\\-PUB"));
    }
    let t = read(&mut zip, "appendix/trace-index.md");
    assert!(t.contains("## 資料から用例へ"));
    assert!(t.contains("technical-design.md#uc-pub-01"));
    assert!(t.contains("business-spec.md#uc-pub-01"));
    assert!(!t.contains("Unselected.md"));
    assert!(!read(&mut zip, "source-register.csv").contains("Unselected.md"));
    assert!(!read(&mut zip, "appendix/residuals.csv").contains("UNSELECTED_PRIVATE_"));
}
#[test]
fn full_package_is_scoped_and_stale_reviews_cannot_be_exported() {
    let f = build_fixture(false, true);
    let r = f.repo.coverage(PROJ, &f.id).unwrap();
    assert!(r.formal_allowed, "{:?}", r.reasons);
    let bytes = f
        .repo
        .delivery(PROJ, &f.id, f.reviewed, OutputKind::Handoff, None)
        .unwrap();
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    assert!(read(&mut zip, "delivery-manifest.json").contains("\"outputKind\": \"formal\""));
    f.repo
        .end_or_reopen(
            PROJ,
            &f.id,
            Change {
                expected_revision: f.reviewed,
                idempotency_key: "reopen-work".into(),
            },
            true,
        )
        .unwrap();
    assert!(matches!(
        f.repo
            .delivery(PROJ, &f.id, f.reviewed, OutputKind::Handoff, None),
        Err(Error::Conflict)
    ));
    assert!(matches!(
        f.repo
            .limited_delivery(PROJ, &f.id, f.reviewed, vec!["UC-PUB-01".into()]),
        Err(Error::Conflict)
    ));
}
#[test]
fn legacy_handoff_keeps_prior_behavior() {
    let f = build_fixture(true, false);
    // Legacy may carry the optional held case but still cannot relabel it confirmed.
    let mut zip = zip::ZipArchive::new(Cursor::new(
        f.repo
            .delivery(PROJ, &f.id, f.reviewed, OutputKind::Handoff, None)
            .unwrap(),
    ))
    .unwrap();
    assert!(read(&mut zip, "delivery-manifest.json").contains("\"outputKind\": \"handoff\""));
    assert!(zip.by_name("appendix/trace-index.md").is_err());
}

#[test]
fn deleted_immutable_evidence_disables_delivery_in_ui_and_api() {
    let f = build_fixture(false, true);
    let workflow = f.repo.workflow(PROJ, &f.id).unwrap();
    let snapshot = f.repo.snapshot(PROJ, &workflow.snapshot_id).unwrap();
    let public = snapshot
        .files
        .iter()
        .find(|file| file.relative_path == "Public.md")
        .unwrap();
    std::fs::remove_file(f._dir.0.join(PROJ).join("blobs").join(&public.content_hash)).unwrap();
    let report = f.repo.coverage(PROJ, &f.id).unwrap();
    assert!(!report.formal_allowed);
    assert!(!report.limited_allowed);
    assert!(report.reasons.iter().any(|r| r.contains("固定根拠")));
    assert!(
        f.repo
            .delivery(PROJ, &f.id, f.reviewed, OutputKind::Handoff, None)
            .is_err()
    );
    assert!(
        f.repo
            .limited_delivery(PROJ, &f.id, f.reviewed, vec!["UC-PUB-01".into()])
            .is_err()
    );
}

#[test]
fn studio_requires_independent_inventory_before_formal_issue() {
    let f = make_fixture(false, false, true);
    let r = f.repo.coverage(PROJ, &f.id).unwrap();
    assert!(!r.formal_allowed);
    assert!(r.limited_allowed);
    assert!(
        f.repo
            .delivery(PROJ, &f.id, f.reviewed, OutputKind::Handoff, None)
            .is_err()
    );
    let audit = r.discovery.unwrap();
    assert!(audit.eligible, "{:?}", r.reasons);
    let mut check = genzu::discovery::Check {
        inventory_hash: audit.inventory_hash,
        revision: f.reviewed,
        expected: vec!["UC-PUB-01".into(), "MISSING".into()],
        reviewer: "確認担当".into(),
        basis: "業務一覧 2026".into(),
        exclusions: BTreeMap::new(),
    };
    assert!(f.repo.attest_discovery(PROJ, &f.id, check.clone()).is_err());
    check.expected.pop();
    let mut stale = check.clone();
    stale.revision -= 1;
    assert!(f.repo.attest_discovery(PROJ, &f.id, stale).is_err());
    assert!(
        f.repo
            .attest_discovery(PROJ, &f.id, check.clone())
            .unwrap()
            .formal_allowed
    );
    let bytes = f
        .repo
        .delivery(PROJ, &f.id, f.reviewed, OutputKind::Handoff, None)
        .unwrap();
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    assert!(read(&mut zip, "delivery-manifest.json").contains("業務一覧 2026"));
    check.basis = "差替".into();
    assert!(f.repo.attest_discovery(PROJ, &f.id, check).is_err());
}
