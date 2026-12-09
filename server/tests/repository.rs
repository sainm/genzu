use genzu::{Error, Import, InputFile, ReadRequest, Repository};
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
