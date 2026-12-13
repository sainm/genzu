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
    make_fixture_with_rule(with_hold, mark, studio, None)
}
fn make_fixture_with_rule(
    with_hold: bool,
    mark: bool,
    studio: bool,
    hold_rule: Option<bool>,
) -> Fixture {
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
                    input("ReleaseService.java", "class ReleaseService { @Transactional void publish(Revision v) { if (v.hasOpenFinding()) throw new Blocked(); releases.insert(v); } }\n"),
                    input("Public.md", "承認した改訂を公開する。\n"),
                    input("Unselected.md", "別件の設計。\n"),
                    input(
                        "src/main/resources/static/site.css",
                        ".title { color: #123; }\n",
                    ),
                    input("build.gradle.kts", "plugins { java }\n"),
                    input(
                        "src/test/java/ReleaseTest.java",
                        "final class ReleaseTest {}\n",
                    ),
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
                business_document_ids: vec![],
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
    let plan = repo
        .start_generation(PROJ, &id, StartGeneration::default())
        .unwrap();
    assert_eq!(plan.scope.unclassified_count, 0);
    assert!(
        plan.units
            .iter()
            .any(|u| u.profile_id == "implementation_map"
                && u.source_paths.iter().any(|p| p.ends_with("site.css")))
    );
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
    let code = evidence("ReleaseService.java");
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
        claim_evidence: if p == "use_case" {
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
            .map(|key| (key.to_owned(), vec![code.evidence_id.clone()]))
            .collect()
        } else {
            BTreeMap::new()
        },
        source_refs: vec![SourceRef {
            source_id: if p == "business_rule" {
                public.file.source_id.clone()
            } else {
                code.file.source_id.clone()
            },
            start_line: 1,
            end_line: 1,
            evidence_id: if p == "business_rule" {
                public.evidence_id.clone()
            } else {
                code.evidence_id.clone()
            },
            side: if p == "business_rule" {
                Side::Business
            } else {
                Side::Implementation
            },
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
                    ("writeSet", "承認済みの版を公開記録へ追加する。"),
                    ("writeOutcome", "verified"),
                    ("reconcileBy", "設計書番号と対象の改訂番号"),
                    ("reconcileAt", "公開記録の対象版を照合する。"),
                    ("retryPolicy", "prohibited"),
                    (
                        "retryWhen",
                        "重複を防ぐため再送せず、記録の有無を公開担当に確認する。",
                    ),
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
        if hold_rule.is_some() && unit.profile_id == "business_rule" {
            rows = vec![observed(
                "business_rule",
                &unit.section_id,
                &[
                    ("ruleId", "BR-PUBLISH"),
                    ("title", "公開前の確認"),
                    ("scope", "公開対象の設計書"),
                    ("condition", "現行版を承認済み"),
                    ("outcome", "公開手順へ進む"),
                ],
                "現行版の公開条件",
            )];
        }
        if hold_rule.is_some() && unit.profile_id == "use_case" {
            let mut unrelated = rows[0].clone();
            unrelated.id = "unrelated".into();
            unrelated
                .fields
                .as_mut()
                .unwrap()
                .insert("useCaseId".into(), "UC-OTHER-01".into());
            unrelated
                .fields
                .as_mut()
                .unwrap()
                .insert("title".into(), "照会処理".into());
            rows[0]
                .fields
                .as_mut()
                .unwrap()
                .insert("ruleIds".into(), "BR-MISSING".into());
            let err = repo.complete_generation_unit(
                PROJ,
                &id,
                CompleteUnit {
                    unit_id: unit.unit_id.clone(),
                    lease_id: claim.lease_id.clone().unwrap(),
                    partial: false,
                    blocked_reason: None,
                    statements: rows.clone(),
                },
            );
            assert!(matches!(err, Err(Error::Invalid(_))));
            rows[0]
                .fields
                .as_mut()
                .unwrap()
                .insert("ruleIds".into(), "BR-PUBLISH".into());
            rows.push(unrelated);
        }
        if with_hold && unit.profile_id == "use_case" {
            rows.push(Statement {
                id: "hold".into(),
                claim_evidence: BTreeMap::new(),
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
                        source_id: code.file.source_id.clone(),
                        start_line: 1,
                        end_line: 1,
                        evidence_id: code.evidence_id.clone(),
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
        if unit.profile_id == "implementation_map" {
            // Supporting context belongs to its own unit when no production implementation exists.
            let f = snap
                .files
                .iter()
                .find(|f| unit.source_ids.contains(&f.source_id))
                .unwrap();
            let proof = evidence(&f.relative_path);
            rows[0].source_refs[0] = SourceRef {
                source_id: f.source_id.clone(),
                start_line: 1,
                end_line: 1,
                evidence_id: proof.evidence_id,
                side: Side::Implementation,
            };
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
                        let hold = r.status != Status::Observed
                            || (hold_rule == Some(true) && r.profile_id == "business_rule");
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
        let pending = r
            .rows
            .iter()
            .filter(|row| row.status != "confirmed")
            .count();
        assert!(pending > 1); // uninvestigated units plus a conflicting use case
        assert!(t.contains(&format!(
            "未確認・留保等の記述：{pending} 件。確認済みで交付対象外の用例：0 件。"
        )));
        assert!(!t.contains("本文への未採用事項：0 件"));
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
        .find(|file| file.relative_path == "ReleaseService.java")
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
        bindings: BTreeMap::new(),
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

#[test]
fn reviewed_case_cannot_ship_with_deferred_rule_but_another_case_can() {
    let f = make_fixture_with_rule(false, true, false, Some(true));
    let coverage = f.repo.coverage(PROJ, &f.id).unwrap();
    assert!(!coverage.formal_allowed, "{:?}", coverage.reasons);
    assert!(coverage.limited_allowed);
    let row = coverage
        .rows
        .iter()
        .find(|r| r.use_case_id.as_deref() == Some("UC-PUB-01"))
        .unwrap();
    assert_eq!(row.status, "confirmed");
    assert_eq!(row.pending_rule_ids, ["BR-PUBLISH"]);
    assert!(
        f.repo
            .delivery(PROJ, &f.id, f.reviewed, OutputKind::Handoff, None)
            .is_err()
    );
    assert!(
        f.repo
            .delivery(PROJ, &f.id, f.reviewed, OutputKind::Draft, None)
            .is_ok()
    );
    assert!(
        f.repo
            .limited_delivery(PROJ, &f.id, f.reviewed, vec!["UC-PUB-01".into()])
            .is_err()
    );
    assert!(
        f.repo
            .limited_delivery(PROJ, &f.id, f.reviewed, vec!["UC-OTHER-01".into()])
            .is_ok()
    );
}

#[test]
fn confirmed_linked_rule_is_in_both_formal_and_limited_packages() {
    let f = make_fixture_with_rule(false, true, false, Some(false));
    let coverage = f.repo.coverage(PROJ, &f.id).unwrap();
    assert!(coverage.formal_allowed, "{:?}", coverage.reasons);
    let formal = f
        .repo
        .delivery(PROJ, &f.id, f.reviewed, OutputKind::Handoff, None)
        .unwrap();
    let limited = f
        .repo
        .limited_delivery(PROJ, &f.id, f.reviewed, vec!["UC-PUB-01".into()])
        .unwrap();
    for (bytes, is_limited) in [(formal, false), (limited, true)] {
        let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
        let business = read(&mut zip, "business-spec.md");
        if is_limited {
            assert!(
                business.contains("未確認・留保等の記述：0 件。確認済みで交付対象外の用例：1 件。")
            );
        } else {
            assert!(!business.contains("確認済みで交付対象外の用例"));
        }
        assert!(business.contains("BR-PUBLISH"));
        assert!(business.contains("公開前の確認"));
        let tech = read(&mut zip, "technical-design.md");
        assert!(tech.contains("[共通ルール BR-PUBLISH](#br-publish)"));
        assert!(!tech.contains("business-spec.md#br-publish"));
        for phrase in [
            "公開前の確認",
            "公開対象の設計書",
            "現行版を承認済み",
            "公開手順へ進む",
        ] {
            assert!(tech.contains(phrase), "{phrase}");
        }
        let mut xlsx = Vec::new();
        zip.by_name("technical-design.xlsx")
            .unwrap()
            .read_to_end(&mut xlsx)
            .unwrap();
        let mut workbook = zip::ZipArchive::new(Cursor::new(xlsx)).unwrap();
        assert!(read(&mut workbook, "xl/workbook.xml").contains("業務規則"));
        assert!(read(&mut workbook, "xl/sharedStrings.xml").contains("公開手順へ進む"));
        let index = read(&mut zip, "appendix/trace-index.md");
        let (forward, reverse) = index.split_once("## 資料から用例へ").unwrap();
        for section in [forward, reverse] {
            let indirect = section
                .lines()
                .find(|line| line.contains("Public.md"))
                .unwrap();
            assert!(indirect.contains("共通ルール BR\\-PUBLISH 経由（間接）"));
            assert!(!indirect.contains("uc-other-01"));
            assert!(
                section
                    .lines()
                    .any(|line| line.contains("ReleaseService.java") && line.contains("直接"))
            );
        }
    }
    let independent = f
        .repo
        .limited_delivery(PROJ, &f.id, f.reviewed, vec!["UC-OTHER-01".into()])
        .unwrap();
    let mut zip = zip::ZipArchive::new(Cursor::new(independent)).unwrap();
    for file in [
        "technical-design.md",
        "business-spec.md",
        "appendix/trace-index.md",
        "source-register.csv",
    ] {
        let text = read(&mut zip, file);
        assert!(
            !text.contains("公開前の確認")
                && !text.contains("BR-PUBLISH")
                && !text.contains("Public.md"),
            "{file}"
        );
    }
}

#[test]
fn receipt_scope_comes_from_the_exact_package_and_v1_is_never_rewritten() {
    let f = make_fixture_with_rule(false, true, true, Some(false));
    let mut issued = Vec::new();
    for uc in ["UC-PUB-01", "UC-OTHER-01"] {
        let bytes = f
            .repo
            .limited_delivery(PROJ, &f.id, f.reviewed, vec![uc.into()])
            .unwrap();
        assert!(
            f.repo
                .retain_delivery(PROJ, &f.id, f.reviewed, "formal", &bytes)
                .is_err()
        );
        assert!(
            f.repo
                .retain_delivery(PROJ, &f.id, f.reviewed + 1, "limited", &bytes)
                .is_err()
        );
        let receipt = f
            .repo
            .retain_delivery(PROJ, &f.id, f.reviewed, "limited", &bytes)
            .unwrap()
            .unwrap();
        assert_eq!(receipt.use_case_ids.as_ref().unwrap(), &[uc]);
        let repeat = f
            .repo
            .retain_delivery(PROJ, &f.id, f.reviewed, "limited", &bytes)
            .unwrap()
            .unwrap();
        assert_eq!(repeat.delivery_id, receipt.delivery_id);
        issued.push((receipt, bytes));
    }
    assert_ne!(issued[0].0.delivery_id, issued[1].0.delivery_id);
    assert_eq!(f.repo.issued_deliveries(PROJ, &f.id).unwrap().len(), 2);
    let (first, blob) = &issued[0];
    let dir = f._dir.0.join(PROJ).join("issued-deliveries").join(&f.id);
    // Model a pre-upgrade on-disk receipt. Reading it must not migrate the bytes.
    let mut old = serde_json::to_value(first).unwrap();
    let legacy_id = genzu::digest(format!(
        "genzu.issued-delivery.v1\0{}\0{}\0limited\0{}",
        f.id, f.reviewed, first.sha256
    ));
    old.as_object_mut().unwrap().remove("useCaseIds");
    old["deliveryId"] = serde_json::json!(legacy_id);
    let original = serde_json::to_vec_pretty(&old).unwrap();
    std::fs::write(dir.join(&legacy_id), &original).unwrap();
    let (previous, download) = f.repo.download_issued(PROJ, &f.id, &legacy_id).unwrap();
    assert!(previous.use_case_ids.is_none());
    assert_eq!(&download, blob);
    assert_eq!(f.repo.issued_deliveries(PROJ, &f.id).unwrap().len(), 3);
    assert_eq!(std::fs::read(dir.join(&legacy_id)).unwrap(), original);
    let mut changed = serde_json::to_value(first).unwrap();
    changed["useCaseIds"] = serde_json::json!(["UC-OTHER-01"]);
    std::fs::write(
        dir.join(&first.delivery_id),
        serde_json::to_vec(&changed).unwrap(),
    )
    .unwrap();
    assert!(
        f.repo
            .download_issued(PROJ, &f.id, &first.delivery_id)
            .is_err()
    );
}

#[test]
fn pre_claim_review_stays_readable_but_cannot_authorize_a_new_delivery() {
    let f = make_fixture(false, false, true);
    let path = f
        ._dir
        .0
        .join(PROJ)
        .join("workflow")
        .join(&f.id)
        .join(f.reviewed.to_string());
    // Simulate a persisted pre-claim event, retaining its old human decision.
    let mut event: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let row = event["view"]["draft"]["statements"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|s| s["profileId"] == "use_case")
        .unwrap();
    assert!(
        row.as_object_mut()
            .unwrap()
            .remove("claimEvidence")
            .is_some()
    );
    std::fs::write(path, serde_json::to_vec(&event).unwrap()).unwrap();
    let reopened = Repository::open(f._dir.0.clone()).unwrap();
    let report = reopened.coverage(PROJ, &f.id).unwrap();
    assert!(!report.formal_allowed && !report.limited_allowed);
    let case = report
        .rows
        .iter()
        .find(|r| r.use_case_id.is_some())
        .unwrap();
    assert_eq!(case.status, "unresolved");
    assert!(case.claim_issue.is_some());
    assert!(
        reopened
            .limited_delivery(PROJ, &f.id, f.reviewed, vec!["UC-PUB-01".into()])
            .is_err()
    );
    assert!(
        reopened
            .delivery(PROJ, &f.id, f.reviewed, OutputKind::Handoff, None)
            .is_err()
    );
    let draft = reopened
        .delivery(PROJ, &f.id, f.reviewed, OutputKind::Draft, None)
        .unwrap();
    let mut zip = zip::ZipArchive::new(Cursor::new(draft)).unwrap();
    let business = read(&mut zip, "business-spec.md");
    assert!(business.contains("項目別根拠の再照合が必要"));
    assert!(business.contains("再送保留（安全上の注意）"));
    assert!(!business.contains("更新結果の判定方法を確認済み"));
}

#[test]
fn unsupported_retry_in_an_old_draft_is_not_offered_as_an_instruction() {
    let f = make_fixture_with_rule(false, true, false, Some(false));
    let path = f
        ._dir
        .0
        .join(PROJ)
        .join("workflow")
        .join(&f.id)
        .join(f.reviewed.to_string());
    let mut event: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let row = event["view"]["draft"]["statements"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|s| s["fields"]["useCaseId"] == "UC-PUB-01")
        .unwrap();
    row["fields"]["transaction"] = serde_json::json!("確定範囲は未確認。");
    row["fields"]["retryPolicy"] = serde_json::json!("verified");
    row["fields"]["retryWhen"] = serde_json::json!("応答途絶なら直ちに再送する。");
    let persisted = serde_json::to_vec(&event).unwrap();
    std::fs::write(&path, &persisted).unwrap();
    let repo = Repository::open(f._dir.0.clone()).unwrap();
    let coverage = repo.coverage(PROJ, &f.id).unwrap();
    assert!(!coverage.formal_allowed && coverage.limited_allowed);
    let publication = coverage
        .rows
        .iter()
        .find(|r| r.use_case_id.as_deref() == Some("UC-PUB-01"))
        .unwrap();
    assert_eq!(publication.status, "unresolved");
    assert!(
        publication
            .quality_findings
            .iter()
            .any(|issue| issue.blocking && issue.field == "transaction")
    );
    assert!(
        repo.limited_delivery(PROJ, &f.id, f.reviewed, vec!["UC-PUB-01".into()])
            .is_err()
    );
    assert!(
        repo.limited_delivery(PROJ, &f.id, f.reviewed, vec!["UC-OTHER-01".into()])
            .is_ok()
    );
    let draft = repo
        .delivery(PROJ, &f.id, f.reviewed, OutputKind::Draft, None)
        .unwrap();
    let mut zip = zip::ZipArchive::new(Cursor::new(draft)).unwrap();
    for name in ["business-spec", "technical-design"] {
        let md = read(&mut zip, &format!("{name}.md"));
        let mut xlsx = Vec::new();
        zip.by_name(&format!("{name}.xlsx"))
            .unwrap()
            .read_to_end(&mut xlsx)
            .unwrap();
        let mut workbook = zip::ZipArchive::new(Cursor::new(xlsx)).unwrap();
        let cells = read(&mut workbook, "xl/sharedStrings.xml");
        for output in [md, cells] {
            assert!(output.contains("再送保留（安全上の注意）"));
            assert!(!output.contains("直ちに再送する") && !output.contains("条件付きで再実行可"));
        }
    }
    assert_eq!(persisted, std::fs::read(path).unwrap());
}

#[test]
fn a_reference_document_cannot_be_promoted_by_revising_the_use_case() {
    let f = make_fixture(false, false, true);
    let reopened = f
        .repo
        .end_or_reopen(
            PROJ,
            &f.id,
            Change {
                expected_revision: f.reviewed,
                idempotency_key: "reopen-role-test".into(),
            },
            true,
        )
        .unwrap();
    let snap = f.repo.snapshot(PROJ, &reopened.snapshot_id).unwrap();
    let mut rows = reopened.draft.unwrap().statements;
    let index = rows
        .iter()
        .position(|s| s.profile_id == "use_case")
        .unwrap();
    let reference = |name: &str, side: Side| {
        let proof = f
            .repo
            .evidence(
                PROJ,
                &snap.snapshot_id,
                ReadRequest {
                    source_id: snap
                        .files
                        .iter()
                        .find(|f| f.relative_path == name)
                        .unwrap()
                        .source_id
                        .clone(),
                    start_line: 1,
                    end_line: 1,
                },
            )
            .unwrap();
        SourceRef {
            source_id: proof.file.source_id,
            start_line: 1,
            end_line: 1,
            side,
            evidence_id: proof.evidence_id,
        }
    };
    let update = |key: &str, statements: Vec<Statement>| {
        f.repo.submit(
            PROJ,
            &f.id,
            genzu::workflow::Submit {
                expected_revision: reopened.revision,
                idempotency_key: key.into(),
                statements,
            },
            None,
        )
    };
    let doc = reference("Public.md", Side::Business);
    let test = reference("src/test/java/ReleaseTest.java", Side::Implementation);
    let mut synthetic = rows.clone();
    synthetic[index].source_refs.push(test.clone());
    synthetic[index]
        .claim_evidence
        .insert("failure".into(), vec![test.evidence_id]);
    assert!(matches!(
        update("test-alone", synthetic),
        Err(Error::Invalid(_))
    ));
    rows[index]
        .fields
        .as_mut()
        .unwrap()
        .insert("businessBasis".into(), "documented".into());
    rows[index].source_refs.push(doc.clone());
    rows[index]
        .claim_evidence
        .get_mut("rules")
        .unwrap()
        .push(doc.evidence_id);
    assert!(matches!(
        update("reference-is-not-authority", rows.clone()),
        Err(Error::Invalid(_))
    ));
    rows[index]
        .fields
        .as_mut()
        .unwrap()
        .insert("businessBasis".into(), "implementation".into());
    let revised = update("observe-implementation", rows).unwrap();
    assert_eq!(revised.state, genzu::workflow::State::ReviewReady);
    assert!(!f.repo.coverage(PROJ, &f.id).unwrap().limited_allowed);
}

#[test]
fn source_only_shared_rule_needs_scoped_implementation_and_a_checked_identity() {
    use genzu::generation::AddGenerationChapter;
    let dir = Scratch(std::env::temp_dir().join(format!("genzu-rules-{}", uuid::Uuid::new_v4())));
    let repo = Repository::open(dir.0.clone()).unwrap();
    let files = [
        ("app", "Publish.java"),
        ("app", "pom.xml"),
        ("other", "Foreign.java"),
    ]
    .into_iter()
    .map(|(group, path)| InputFile {
        source_set_id: group.into(),
        relative_path: path.into(),
        text: if path == "pom.xml" {
            "<project/>"
        } else {
            "class Publish { boolean ready(int n) {return n==0;} }"
        }
        .into(),
        archive_origin: None,
    })
    .collect();
    let snap = repo
        .import(
            PROJ,
            Import {
                files,
                excluded: Some(vec![]),
                vcs_origins: vec![],
            },
        )
        .unwrap();
    let run = repo
        .create_studio_run(
            PROJ,
            NewRun {
                snapshot_id: snap.snapshot_id.clone(),
                target: "公開の条件".into(),
                idempotency_key: "fixture".into(),
            },
            genzu::restoration::StudioSelection {
                case_id: None,
                source_set_ids: vec!["app".into()],
                plan_revision: None,
                business_document_ids: vec![],
            },
        )
        .unwrap()
        .run_id;
    let initial = repo
        .start_generation(PROJ, &run, StartGeneration::default())
        .unwrap();
    assert!(
        !initial
            .planned_profiles
            .iter()
            .any(|p| p == "business_rule")
    );
    let quote = |name: &str| {
        let file = snap.files.iter().find(|f| f.relative_path == name).unwrap();
        let source_id = file.source_id.clone();
        let e = repo
            .evidence(
                PROJ,
                &snap.snapshot_id,
                ReadRequest {
                    source_id: source_id.clone(),
                    start_line: 1,
                    end_line: 1,
                },
            )
            .unwrap();
        SourceRef {
            source_id,
            evidence_id: e.evidence_id,
            side: Side::Implementation,
            start_line: 1,
            end_line: 1,
        }
    };
    let claim = repo.claim_generation_unit(PROJ, &run).unwrap();
    let unit_id = claim.unit.unwrap().unit_id;
    let lease_id = claim.lease_id.unwrap();
    let add = |source_refs| {
        repo.add_generation_chapter(
            PROJ,
            &run,
            AddGenerationChapter {
                expected_revision: 1,
                idempotency_key: "rule".into(),
                unit_id: unit_id.clone(),
                lease_id: lease_id.clone(),
                profile_id: "business_rule".into(),
                reason: "複数の入口に同じ判定がある".into(),
                source_refs,
            },
        )
    };
    let code = quote("Publish.java");
    for refs in [
        vec![quote("Foreign.java")],
        vec![quote("pom.xml")],
        vec![code.clone(), quote("pom.xml")],
        vec![SourceRef {
            side: Side::Business,
            ..code.clone()
        }],
    ] {
        assert!(matches!(add(refs), Err(Error::Invalid(_))));
    }
    let added = add(vec![code.clone()]).unwrap();
    assert_eq!(added.plan_revision, 2);
    assert_eq!(added.plan_additions.len(), 1);
    assert_eq!(add(vec![code]).unwrap().plan_revision, 2);
    repo.complete_generation_unit(
        PROJ,
        &run,
        CompleteUnit {
            unit_id,
            lease_id,
            statements: vec![],
            blocked_reason: Some("調査対象外".into()),
            partial: false,
        },
    )
    .unwrap();
    let next = repo.claim_generation_unit(PROJ, &run).unwrap();
    let unit = next.unit.unwrap();
    assert_eq!(unit.profile_id, "business_rule");
    let submit = |rule_id: &str| {
        repo.complete_generation_unit(
            PROJ,
            &run,
            CompleteUnit {
                unit_id: unit.unit_id.clone(),
                lease_id: next.lease_id.clone().unwrap(),
                partial: false,
                blocked_reason: None,
                statements: vec![Statement {
                    id: "rule".into(),
                    profile_id: unit.profile_id.clone(),
                    section_id: unit.section_id.clone(),
                    text: "未解消なら公開しない".into(),
                    status: Status::Observed,
                    reason: None,
                    source_refs: vec![quote("Publish.java")],
                    claim_evidence: BTreeMap::new(),
                    fields: Some(
                        [
                            ("ruleId", rule_id),
                            ("title", "公開判定"),
                            ("scope", "記事"),
                            ("condition", "未解消ゼロ"),
                            ("outcome", "公開可"),
                        ]
                        .into_iter()
                        .map(|(k, v)| (k.into(), v.into()))
                        .collect(),
                    ),
                }],
            },
        )
    };
    for bad_id in ["", "not-br"] {
        assert!(matches!(submit(bad_id), Err(Error::Invalid(_))));
    }
    submit("BR-PUB").unwrap();
}

#[test]
fn manually_changing_the_use_case_roster_reopens_both_overviews_not_independent_cases() {
    let f = make_fixture_with_rule(false, true, true, Some(false));
    assert!(f.repo.coverage(PROJ, &f.id).unwrap().limited_allowed);
    let opened = f
        .repo
        .end_or_reopen(
            PROJ,
            &f.id,
            Change {
                expected_revision: f.reviewed,
                idempotency_key: "reopen-roster".into(),
            },
            true,
        )
        .unwrap();
    let mut statements = opened.draft.unwrap().statements;
    // The normal draft editor can correct the canonical UC ID in place.
    for row in &mut statements {
        if let Some(id) = row.fields.as_mut().and_then(|f| f.get_mut("useCaseId"))
            && id == "UC-OTHER-01"
        {
            *id = "UC-INQUIRY-01".into();
        }
    }
    let changed = f
        .repo
        .submit(
            PROJ,
            &f.id,
            genzu::workflow::Submit {
                expected_revision: opened.revision,
                idempotency_key: "correct-roster".into(),
                statements,
            },
            None,
        )
        .unwrap();
    let report = f.repo.coverage(PROJ, &f.id).unwrap();
    assert!(
        !report.limited_allowed,
        "the old overviews describe another set of use cases"
    );
    assert!(
        f.repo
            .limited_delivery(PROJ, &f.id, changed.revision, vec!["UC-PUB-01".into()])
            .is_err()
    );
    let mut summaries = vec![];
    for row in report.rows {
        if matches!(
            row.profile_id.as_str(),
            "book_overview" | "technical_overview"
        ) {
            assert_eq!(row.status, "review_pending");
            summaries.push(Decision {
                statement_id: row.statement_id,
                decision: DecisionKind::Confirmed,
                reason: None,
                next_owner: None,
                next_action: None,
            });
        } else if row.use_case_id.as_deref() == Some("UC-INQUIRY-01") {
            assert_eq!(row.status, "review_pending");
        } else {
            assert_eq!(row.status, "confirmed");
        }
    }
    assert_eq!(summaries.len(), 2);
    f.repo
        .review_increment(
            PROJ,
            &f.id,
            ReviewInput {
                expected_revision: changed.revision,
                idempotency_key: "confirm-roster".into(),
                reviewer: "確認担当".into(),
                decisions: summaries,
            },
        )
        .unwrap();
    assert!(f.repo.coverage(PROJ, &f.id).unwrap().limited_allowed);
}
