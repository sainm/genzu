use genzu::{
    ExcludedFile, ExclusionReason, Import, InputFile, NewRun, ReadRequest, Repository, VcsOrigin,
    VcsSystem,
    generation::{CompleteUnit, StartGeneration},
    handoff::OutputKind,
    workflow::{Decision, DecisionKind, ReviewInput, Side, SourceRef, Statement, Status},
};
use std::{collections::BTreeMap, io::Cursor, io::Read, path::PathBuf};

#[test]
fn generated_handoff_uses_frozen_selection_not_every_snapshot_source() {
    struct Scratch(PathBuf);
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let temp = Scratch(std::env::temp_dir().join(format!("genzu-human-{}", uuid::Uuid::new_v4())));
    let repo = Repository::open(temp.0.clone()).unwrap();
    let project = "workspace";
    let snapshot = repo
        .import(
            project,
            Import {
                vcs_origins: vec![
                    VcsOrigin {
                        resolved_from: None,
                        source_set_id: "chosen".into(),
                        system: VcsSystem::Git,
                        revision: "a".repeat(40),
                    },
                    VcsOrigin {
                        resolved_from: None,
                        source_set_id: "other".into(),
                        system: VcsSystem::Svn,
                        revision: "999".into(),
                    },
                ],
                files: vec![
                    InputFile {
                        source_set_id: "chosen".into(),
                        relative_path: "chapter.md".into(),
                        text: "担当が確認し、指摘を閉じてから公開する。\n".into(),
                        archive_origin: None,
                    },
                    InputFile {
                        source_set_id: "chosen".into(),
                        relative_path: "Release.java".into(),
                        text: "class Release { void publish() { if(!hasFindings()) releases.insert(); } }\n".into(),
                        archive_origin: None,
                    },
                    InputFile {
                        source_set_id: "other".into(),
                        relative_path: "outside-scope.md".into(),
                        text: "別チームの仕様。\n".into(),
                        archive_origin: None,
                    },
                ],
                excluded: Some(vec![
                    ExcludedFile {
                        source_set_id: "chosen".into(),
                        relative_path: "in-scope-hold.bin".into(),
                        reason: ExclusionReason::Unsupported,
                    },
                    ExcludedFile {
                        source_set_id: "other".into(),
                        relative_path: "outside-scope-hold.bin".into(),
                        reason: ExclusionReason::Unsupported,
                    },
                ]),
            },
        )
        .unwrap();
    let run = repo
        .create_run(
            project,
            NewRun {
                snapshot_id: snapshot.snapshot_id.clone(),
                target: "対象文書の公開".into(),
                idempotency_key: "book-fixture".into(),
            },
        )
        .unwrap();
    let id = &run.run_id;
    repo.start_generation(
        project,
        id,
        StartGeneration {
            source_set_ids: vec!["chosen".into()],
        },
    )
    .unwrap();
    let selected = snapshot
        .files
        .iter()
        .find(|x| x.relative_path == "chapter.md")
        .unwrap();
    let evidence = repo
        .evidence(
            project,
            &snapshot.snapshot_id,
            ReadRequest {
                source_id: selected.source_id.clone(),
                start_line: 1,
                end_line: 1,
            },
        )
        .unwrap();
    for _ in 0..12 {
        let claim = repo.claim_generation_unit(project, id).unwrap();
        let Some(unit) = claim.unit else { break };
        let pairs: &[(&str, &str)] = match unit.profile_id.as_str() {
            "book_overview" => &[
                ("purpose", "承認対象の文書を公開する。"),
                ("actors", "担当が文書を確認する。"),
                ("workflow", "指摘を閉じてから公開する。"),
                ("rules", "指摘が残る場合は公開しない。"),
                ("exceptions", "指摘が残れば確認担当に戻す。"),
            ],
            "technical_overview" => &[
                ("architecture", "Web と DB"),
                ("components", "画面・公開サービス"),
                ("sharedServices", "版管理"),
                ("boundaries", "稼働時の構成は未確認"),
            ],
            "use_case" => &[
                ("useCaseId", "UC-PUB-01"),
                ("title", "版の公開"),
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
                ("workflow", "審査後に公開する。"),
                ("rules", "未完了の指摘が残ると拒否する。"),
                ("exceptions", "担当が改修し再試験する。"),
                ("entry", "POST /release"),
                ("processing", "判定後に INSERT する。"),
                ("data", "release テーブル"),
                ("transaction", "指摘がなければ公開記録を 1 件追加する。"),
                ("failure", "拒否時は書き込まない。"),
                ("regression", "指摘が残るケースを再試験する。"),
            ],
            _ => &[],
        };
        let fields = (!pairs.is_empty())
            .then(|| BTreeMap::from_iter(pairs.iter().map(|&(k, v)| (k.into(), v.into()))));
        let code = snapshot
            .files
            .iter()
            .find(|x| x.relative_path == "Release.java")
            .unwrap();
        let impl_ref = repo
            .evidence(
                project,
                &snapshot.snapshot_id,
                ReadRequest {
                    source_id: code.source_id.clone(),
                    start_line: 1,
                    end_line: 1,
                },
            )
            .unwrap();
        let (side, selected, evidence) = if matches!(
            unit.profile_id.as_str(),
            "technical_overview" | "use_case" | "implementation_map"
        ) {
            (Side::Implementation, code, &impl_ref)
        } else {
            (Side::Business, selected, &evidence)
        };
        repo.complete_generation_unit(
            project,
            id,
            CompleteUnit {
                unit_id: unit.unit_id,
                lease_id: claim.lease_id.unwrap(),
                partial: false,
                blocked_reason: None,
                statements: vec![Statement {
                    id: "test-statement".into(),
                    claim_evidence: if unit.profile_id == "use_case" {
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
                        .map(|key| (key.to_owned(), vec![evidence.evidence_id.clone()]))
                        .collect()
                    } else {
                        BTreeMap::new()
                    },
                    profile_id: unit.profile_id,
                    section_id: unit.section_id,
                    text: "公開前に指摘を閉じる。".into(),
                    status: Status::Observed,
                    reason: None,
                    fields,
                    source_refs: vec![SourceRef {
                        source_id: selected.source_id.clone(),
                        start_line: 1,
                        end_line: 1,
                        side,
                        evidence_id: evidence.evidence_id.clone(),
                    }],
                }],
            },
        )
        .unwrap();
    }
    let draft = repo.assemble_generation(project, id).unwrap();
    let reviewed = repo
        .review(
            project,
            id,
            ReviewInput {
                expected_revision: draft.revision,
                idempotency_key: "book-review".into(),
                reviewer: "確認担当".into(),
                decisions: draft
                    .draft
                    .unwrap()
                    .statements
                    .into_iter()
                    .map(|s| Decision {
                        statement_id: s.id,
                        decision: DecisionKind::Confirmed,
                        reason: None,
                        next_owner: None,
                        next_action: None,
                    })
                    .collect(),
            },
        )
        .unwrap();
    let export = repo
        .delivery(project, id, reviewed.revision, OutputKind::Handoff, None)
        .unwrap();
    let mut zip = zip::ZipArchive::new(Cursor::new(export)).unwrap();
    let manifest: serde_json::Value =
        serde_json::from_reader(zip.by_name("delivery-manifest.json").unwrap()).unwrap();
    assert_eq!(manifest["scope"]["indexedCount"], 2);
    assert_eq!(
        manifest["scope"]["declaredVcsOrigins"],
        serde_json::json!([
            {"sourceSetId":"chosen", "system":"git", "revision":"a".repeat(40)}
        ])
    );
    assert_eq!(manifest["scope"]["excludedCount"], 1);
    assert_eq!(
        manifest["generationCoverage"]["sourceSetIds"],
        serde_json::json!(["chosen"])
    );
    assert_eq!(manifest["generationCoverage"]["blockedUnits"], 0);
    let mut register = String::new();
    zip.by_name("source-register.csv")
        .unwrap()
        .read_to_string(&mut register)
        .unwrap();
    assert!(register.contains("chapter.md"));
    assert!(register.contains("in-scope-hold.bin"));
    assert!(!register.contains("outside-scope"));
    let mut book = String::new();
    zip.by_name("business-spec.md")
        .unwrap()
        .read_to_string(&mut book)
        .unwrap();
    let (head, appendix) = book.split_once("## 付録：").unwrap();
    assert!(head.contains("担当が文書を確認する。"));
    assert!(head.contains("自動分類できなかった対象ファイル 0 件。"));
    assert!(!head.contains("chapter.md"));
    assert!(appendix.contains("chapter"));
    assert!(head.contains("UC\\-PUB\\-01"));
    assert!(head.contains("technical-design.md#uc-pub-01"));
    assert!(!head.contains("POST /release"));
    let mut technical = String::new();
    zip.by_name("technical-design.md")
        .unwrap()
        .read_to_string(&mut technical)
        .unwrap();
    let (body, _) = technical.split_once("## 付録：").unwrap();
    assert!(body.contains("POST /release"));
    assert!(body.contains("business-spec.md#uc-pub-01"));
    assert!(!body.contains("担当が文書を確認する。"));
    assert_eq!(manifest["books"].as_array().unwrap().len(), 2);
}
