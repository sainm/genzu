use genzu::{Error, Import, InputFile, ReadRequest, Repository, VcsOrigin, VcsSystem};
use std::{
    fs,
    time::{SystemTime, UNIX_EPOCH},
};

#[test]
fn immutable_snapshot_is_content_addressed_and_project_scoped() {
    let root = std::env::temp_dir().join(format!(
        "genzu-test-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let repo = Repository::open(root.clone()).unwrap();
    let input = |body: &str| Import {
        vcs_origins: Vec::new(),
        excluded: None,
        files: vec![InputFile {
            source_set_id: "spec".into(),
            relative_path: "出荷.md".into(),
            text: body.into(),
            archive_origin: None,
        }],
    };
    let original = repo.import("one", input("規則\r\n旧版\r\n")).unwrap();
    let replacement = repo.import("one", input("規則\n新版\n")).unwrap();
    assert_ne!(original.snapshot_id, replacement.snapshot_id);
    let file = original.files[0].source_id.clone();
    let read = || ReadRequest {
        source_id: file.clone(),
        start_line: 2,
        end_line: 2,
    };
    let evidence = repo.evidence("one", &original.snapshot_id, read()).unwrap();
    assert_eq!(evidence.excerpt, "旧版");
    assert_eq!(
        repo.evidence("one", &original.snapshot_id, read())
            .unwrap()
            .evidence_id,
        evidence.evidence_id
    );
    assert!(matches!(
        repo.evidence("other", &original.snapshot_id, read()),
        Err(Error::Missing)
    ));
    assert!(matches!(
        repo.snapshot("../one", &original.snapshot_id),
        Err(Error::Invalid(_))
    ));
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn versions_are_optional_validated_canonical_and_immutable_per_source_set() {
    let root = std::env::temp_dir().join(format!(
        "genzu-vcs-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let repo = Repository::open(root.clone()).unwrap();
    let input = |group: &str, vcs_origins: Vec<VcsOrigin>| Import {
        vcs_origins,
        excluded: Some(vec![]),
        files: vec![InputFile {
            source_set_id: group.into(),
            relative_path: "source.rs".into(),
            text: "fn main() {}\n".into(),
            archive_origin: None,
        }],
    };
    let git = |revision: String| VcsOrigin {
        resolved_from: None,
        source_set_id: "app".into(),
        system: VcsSystem::Git,
        revision,
    };
    let clean = repo.import("p", input("app", vec![])).unwrap();
    let first = repo
        .import("p", input("app", vec![git("A".repeat(40))]))
        .unwrap();
    let second = repo
        .import("p", input("app", vec![git("b".repeat(40))]))
        .unwrap();
    assert_ne!(first.snapshot_id, clean.snapshot_id);
    assert_ne!(first.snapshot_id, second.snapshot_id);
    assert_eq!(
        first.snapshot_id,
        repo.import("p", input("app", vec![git("a".repeat(40))]))
            .unwrap()
            .snapshot_id
    );
    assert_eq!(first.files[0].content_hash, second.files[0].content_hash);
    for invalid in [
        input("app", vec![git("main".into())]),
        input("app", vec![git("a".repeat(40)), git("b".repeat(40))]),
        input("other", vec![git("a".repeat(40))]),
        input(
            "db",
            vec![VcsOrigin {
                resolved_from: None,
                source_set_id: "db".into(),
                system: VcsSystem::Svn,
                revision: "9223372036854775808".into(),
            }],
        ),
    ] {
        assert!(matches!(repo.import("p", invalid), Err(Error::Invalid(_))));
    }
    let merged = repo
        .extend_snapshot(
            "p",
            &first.snapshot_id,
            "db",
            input(
                "db",
                vec![VcsOrigin {
                    resolved_from: None,
                    source_set_id: "db".into(),
                    system: VcsSystem::Svn,
                    revision: "00123".into(),
                }],
            ),
        )
        .unwrap();
    assert_eq!(merged.vcs_origins[0], git("a".repeat(40)));
    assert_eq!(merged.vcs_origins[1].revision, "123");
    assert_eq!(
        repo.snapshot("p", &first.snapshot_id).unwrap().vcs_origins,
        first.vcs_origins
    );
    assert_eq!(
        repo.snapshot("p", &merged.snapshot_id).unwrap().vcs_origins,
        merged.vcs_origins
    );
    assert!(
        repo.snapshot("p", &clean.snapshot_id)
            .unwrap()
            .vcs_origins
            .is_empty()
    );
    fs::remove_dir_all(root).unwrap();
}
