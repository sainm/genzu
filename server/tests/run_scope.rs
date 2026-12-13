// Same path, class name and search string; only the selected group is evidence.
use genzu::{
    Error, ExcludedFile, ExclusionReason, Import, InputFile, NewRun, ReadRequest, Repository,
    SearchRequest, VcsOrigin, VcsSystem, business_graph::SaveGraph, generation::StartGeneration,
    restoration::StudioSelection, search_index::IndexedSearchRequest,
};
use serde_json::json;
use std::path::PathBuf;

const P: &str = "workspace";
const APP: &str = "z-current";
const OLD: &str = "a-old";

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn fixture() -> (Scratch, Repository, NewRun) {
    let dir = Scratch(std::env::temp_dir().join(format!("genzu-scope-{}", uuid::Uuid::new_v4())));
    let repo = Repository::open(dir.0.clone()).unwrap();
    let groups = [OLD, APP];
    let files = groups.map(|group| InputFile {
        source_set_id: group.into(),
        relative_path: "src/ReleaseController.java".into(),
        text: format!("@Controller\nclass ReleaseController {{\n@PostMapping(\"/{group}\")\nString publish() {{ return \"ReleaseController {group}\"; }}\n}}\n"),
        archive_origin: None,
    });
    let excluded = groups.map(|group| ExcludedFile {
        source_set_id: group.into(),
        relative_path: "diagram.bin".into(),
        reason: ExclusionReason::Binary,
    });
    let vcs_origins = groups.map(|group| VcsOrigin {
        source_set_id: group.into(),
        system: VcsSystem::Svn,
        revision: "42".into(),
        resolved_from: None,
    });
    let snap = repo
        .import(
            P,
            Import {
                files: files.into(),
                excluded: Some(excluded.into()),
                vcs_origins: vcs_origins.into(),
            },
        )
        .unwrap();
    (
        dir,
        repo,
        NewRun {
            snapshot_id: snap.snapshot_id,
            target: "設計書の公開".into(),
            idempotency_key: "publish".into(),
        },
    )
}

fn query() -> IndexedSearchRequest {
    IndexedSearchRequest {
        query: "ReleaseController".into(),
        limit: Some(1),
        cursor: None,
        source_set_id: None,
        path_prefix: None,
        extension: None,
    }
}

fn read(id: &str) -> ReadRequest {
    ReadRequest {
        source_id: id.into(),
        start_line: 3,
        end_line: 3,
    }
}

fn graph(e: &genzu::Evidence) -> SaveGraph {
    serde_json::from_value(json!({
        "expectedRevision":0,
        "nodes":[{"id":"action","kind":"implementation","label":"公開処理"},{"id":"release","kind":"process","label":"公開"}],
        "edges":[{"id":"link","from":"action","to":"release","relation":"implements","status":"observed",
            "evidence":[{"sourceId":e.file.source_id,"evidenceId":e.evidence_id,"startLine":3,"endLine":3,"side":"implementation"}]}]
    })).unwrap()
}

#[test]
fn managed_reads_use_frozen_groups_before_generation_and_before_pagination() {
    let (_dir, repo, input) = fixture();
    let snapshot = &input.snapshot_id;
    let selection = || StudioSelection {
        case_id: None,
        source_set_ids: vec![APP.into()],
        plan_revision: None,
        business_document_ids: vec![],
    };
    let run = repo
        .create_studio_run(P, input.clone(), selection())
        .unwrap();
    let id = &run.run_id;
    let whole = repo.indexed_search(P, snapshot, query()).unwrap();
    assert_eq!(whole.hits[0].file.source_set_id, OLD);
    assert_eq!(whole.indexed_count, 2);
    let scope = repo.run_snapshot(P, id).unwrap();
    assert_eq!(&scope.snapshot_id, snapshot);
    assert_eq!(scope.files.len(), 1);
    assert_eq!(scope.files[0].source_set_id, APP);
    let excluded = scope.excluded.unwrap();
    assert_eq!(excluded.len(), 1);
    assert_eq!(excluded[0].source_set_id, APP);
    assert_eq!(scope.vcs_origins.len(), 1);
    assert_eq!(scope.vcs_origins[0].source_set_id, APP);
    let app = &scope.files[0].source_id;
    let old = &whole.hits[0].file.source_id;
    assert!(matches!(
        repo.run_evidence(P, id, read(old)),
        Err(Error::Missing)
    ));
    let proof = repo.run_evidence(P, id, read(app)).unwrap();
    assert_eq!(
        proof.evidence_id,
        repo.evidence(P, snapshot, read(app)).unwrap().evidence_id
    );
    assert!(proof.excerpt.contains(APP));
    let other = repo.evidence(P, snapshot, read(old)).unwrap();
    assert!(matches!(
        repo.save_graph(P, id, graph(&other)),
        Err(Error::Invalid(_))
    ));
    repo.save_graph(P, id, graph(&proof)).unwrap();
    let submit = |e: &genzu::Evidence| {
        let draft = serde_json::from_value(json!({
            "expectedRevision":0, "idempotencyKey":"manual",
            "statements":[{"id":"pub","profileId":"implementation_map","sectionId":"構成",
                "text":"公開処理の入口","status":"observed",
                "sourceRefs":[{"sourceId":e.file.source_id,"evidenceId":e.evidence_id,
                    "startLine":3,"endLine":3,"side":"implementation"}]}]
        }))
        .unwrap();
        repo.submit(P, id, draft, None)
    };
    assert!(matches!(submit(&other), Err(Error::Invalid(_))));
    submit(&proof).unwrap();
    let structure = repo.structure(P, id).unwrap();
    assert!(!structure.anchors.is_empty());
    assert!(structure.anchors.iter().all(|a| &a.source_id == app));
    let found = repo
        .run_search(
            P,
            id,
            SearchRequest {
                query: query().query,
                limit: Some(1),
            },
        )
        .unwrap();
    assert_eq!(found.hits[0].file.source_set_id, APP);
    assert_eq!(found.indexed_count, 1);
    assert_eq!(found.excluded_count, Some(1));
    let first = repo.run_indexed_search(P, id, query()).unwrap();
    assert_eq!(first.hits[0].file.source_set_id, APP);
    assert_eq!(
        (
            first.indexed_count,
            first.searched_count,
            first.excluded_count
        ),
        (1, 1, Some(1))
    );
    let next = IndexedSearchRequest {
        cursor: Some(first.next_cursor.unwrap()),
        ..query()
    };
    let last = repo.run_indexed_search(P, id, next.clone()).unwrap();
    assert!(last.hits[0].excerpt.contains(APP));
    assert!(last.next_cursor.is_none());
    let another = repo
        .create_studio_run(
            P,
            NewRun {
                idempotency_key: "another".into(),
                ..input.clone()
            },
            selection(),
        )
        .unwrap();
    assert!(matches!(
        repo.run_indexed_search(P, &another.run_id, next),
        Err(Error::Invalid(_))
    ));
    for invalid in [
        IndexedSearchRequest {
            cursor: whole.next_cursor,
            ..query()
        },
        IndexedSearchRequest {
            source_set_id: Some(OLD.into()),
            ..query()
        },
    ] {
        assert!(matches!(
            repo.run_indexed_search(P, id, invalid),
            Err(Error::Invalid(_))
        ));
    }
    assert_eq!(
        repo.indexed_search(P, snapshot, query()).unwrap().hits[0]
            .file
            .source_set_id,
        OLD
    );
}

#[test]
fn legacy_unplanned_snapshot_stays_readable_until_a_narrower_plan_replaces_it() {
    let (_dir, repo, input) = fixture();
    let run = repo.create_run(P, input).unwrap();
    let id = &run.run_id;
    let first = repo.run_indexed_search(P, id, query()).unwrap();
    let old = &first.hits[0].file.source_id;
    let old_proof = repo.run_evidence(P, id, read(old)).unwrap();
    repo.save_graph(P, id, graph(&old_proof)).unwrap();
    let before = repo.structure(P, id).unwrap();
    assert!(before.anchors.iter().any(|a| &a.source_id == old));
    let plan = repo
        .start_generation(
            P,
            id,
            StartGeneration {
                source_set_ids: vec![APP.into()],
            },
        )
        .unwrap();
    assert_eq!(plan.next_action, "claim_next");
    let after = repo.structure(P, id).unwrap();
    assert!(!after.anchors.is_empty());
    assert!(after.anchors.iter().all(|a| a.source_set_id == APP));
    assert!(matches!(
        repo.run_evidence(P, id, read(old)),
        Err(Error::Missing)
    ));
    assert!(matches!(
        repo.query_graph(P, id, serde_json::from_value(json!({})).unwrap()),
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        repo.run_indexed_search(
            P,
            id,
            IndexedSearchRequest {
                cursor: first.next_cursor,
                ..query()
            }
        ),
        Err(Error::Invalid(_))
    ));
    assert_eq!(
        repo.run_indexed_search(P, id, query()).unwrap().hits[0]
            .file
            .source_set_id,
        APP
    );
}

#[test]
fn unreadable_plan_is_not_treated_as_an_unscoped_legacy_run() {
    let (dir, repo, input) = fixture();
    let run = repo.create_run(P, input).unwrap();
    let store = dir
        .0
        .join(P)
        .join("generation")
        .join(format!("{}.sqlite3", run.run_id));
    std::fs::create_dir_all(store).unwrap();
    assert!(matches!(
        repo.run_snapshot(P, &run.run_id),
        Err(Error::Unavailable)
    ));
}
