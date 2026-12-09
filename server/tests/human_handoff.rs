use genzu::{
    ExcludedFile, ExclusionReason, Import, InputFile, NewRun, ReadRequest, Repository,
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
                files: vec![
                    InputFile {
                        source_set_id: "chosen".into(),
                        relative_path: "chapter.md".into(),
                        text: "担当が確認し、指摘を閉じてから公開する。\n".into(),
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
        .find(|x| x.source_set_id == "chosen")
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
        let fields = (unit.profile_id == "book_overview").then(|| {
            BTreeMap::from([
                ("purpose".into(), "承認対象の文書を公開する。".into()),
                ("actors".into(), "担当が文書を確認する。".into()),
                ("workflow".into(), "指摘を閉じてから公開する。".into()),
                ("rules".into(), "指摘が残る場合は公開しない。".into()),
                ("exceptions".into(), "指摘が残れば確認担当に戻す。".into()),
            ])
        });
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
                        side: Side::Business,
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
    assert_eq!(manifest["scope"]["indexedCount"], 1);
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
    zip.by_name("design-book.md")
        .unwrap()
        .read_to_string(&mut book)
        .unwrap();
    let (head, appendix) = book.split_once("## 付録：").unwrap();
    assert!(head.contains("担当が文書を確認する。"));
    assert!(head.contains("自動分類できなかった対象ファイル 0 件。"));
    assert!(!head.contains("chapter.md"));
    assert!(appendix.contains("chapter"));
}
