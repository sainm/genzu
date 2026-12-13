use genzu::{
    Error, Import, InputFile, NewRun, Repository,
    generation::StartGeneration,
    restoration::{NewCase, StudioSelection},
};
use std::path::PathBuf;

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn fixture() -> (Scratch, Repository) {
    let scratch =
        Scratch(std::env::temp_dir().join(format!("genzu-studio-{}", uuid::Uuid::new_v4())));
    let repo = Repository::open(scratch.0.clone()).unwrap();
    (scratch, repo)
}
fn file(group: &str, path: &str, body: &str) -> InputFile {
    InputFile {
        source_set_id: group.into(),
        relative_path: path.into(),
        text: body.into(),
        archive_origin: None,
    }
}

#[test]
fn case_and_run_keep_scope_catalog_and_snapshots_immutable() {
    let (_dir, repo) = fixture();
    let p = "workspace";
    let snap=repo.import(p,Import {
        files:vec![
            file("app", "pom.xml", "<project><modelVersion>4.0.0</modelVersion><artifactId>demo</artifactId></project>\n"),
            file("app", "src/main/resources/templates/home.html", "<html><form th:action=\"@{/orders}\" method=\"post\"></form></html>\n"),
            file("app", "src/main/java/OrderController.java", "import org.springframework.stereotype.Controller;\n@Controller\nclass OrderController {\n@PostMapping(\"/orders\") String save(){return \"home\";}\n}\n"),
            file("unselected", "schema.sql", "CREATE TABLE sensitive (id INTEGER);\n"),
        ], excluded:Some(vec![]),vcs_origins:vec![],
    }).unwrap();
    let case = repo
        .create_case(
            p,
            NewCase {
                title: "受注システム".into(),
                snapshot_id: snap.snapshot_id.clone(),
                idempotency_key: "initial-case".into(),
            },
        )
        .unwrap();
    let input = NewRun {
        target: "受注".into(),
        snapshot_id: snap.snapshot_id.clone(),
        idempotency_key: "one-managed-run".into(),
    };
    let choice = || StudioSelection {
        case_id: Some(case.case_id.clone()),
        source_set_ids: vec!["app".into()],
        plan_revision: None,
        business_document_ids: vec![],
    };
    let run = repo.create_studio_run(p, input.clone(), choice()).unwrap();
    let plan = repo.frozen_plan(p, &run.run_id).unwrap().unwrap();
    assert_eq!(plan.case_id, case.case_id);
    assert_eq!(Some(plan.plan_revision.clone()), run.book_plan_revision);
    assert_eq!(plan.source_set_ids, ["app"]);
    let entries = plan.catalog["entries"].as_array().unwrap();
    let status = |id| entries.iter().find(|r| r["catalogId"] == id).unwrap()["status"].as_str();
    assert_eq!(status("screen"), Some("adopted"));
    assert_ne!(status("api"), Some("adopted"));
    assert_ne!(status("data"), Some("adopted"));
    assert_eq!(
        repo.create_studio_run(p, input.clone(), choice())
            .unwrap()
            .run_id,
        run.run_id
    );
    assert!(matches!(
        repo.create_studio_run(
            p,
            input.clone(),
            StudioSelection {
                source_set_ids: vec!["unselected".into()],
                ..choice()
            }
        ),
        Err(Error::Conflict)
    ));
    assert!(matches!(
        repo.create_studio_run(
            p,
            input.clone(),
            StudioSelection {
                plan_revision: Some("not-the-frozen-plan".into()),
                ..choice()
            }
        ),
        Err(Error::Conflict)
    ));
    assert!(matches!(repo.create_run(p, input), Err(Error::Conflict)));
    assert!(matches!(
        repo.start_generation(
            p,
            &run.run_id,
            StartGeneration {
                source_set_ids: vec!["unselected".into()]
            }
        ),
        Err(Error::Conflict)
    ));
    let generation = repo
        .start_generation(
            p,
            &run.run_id,
            StartGeneration {
                source_set_ids: vec![],
            },
        )
        .unwrap();
    assert_eq!(generation.scope.source_set_ids, ["app"]);
    assert!(
        generation
            .planned_profiles
            .iter()
            .any(|x| x == "screen_spec")
    );
    assert!(
        !generation
            .planned_profiles
            .iter()
            .any(|x| matches!(x.as_str(), "api_spec" | "database"))
    );

    let extra = repo
        .import(
            p,
            Import {
                files: vec![file("additional", "manual.md", "追補資料\n")],
                excluded: None,
                vcs_origins: vec![],
            },
        )
        .unwrap();
    let view = repo
        .add_case_snapshot(p, &case.case_id, &extra.snapshot_id)
        .unwrap();
    assert!(view.snapshot_ids.contains(&extra.snapshot_id));
    assert_eq!(view.run_ids.as_slice(), std::slice::from_ref(&run.run_id));
    assert_eq!(
        repo.run(p, &run.run_id).unwrap().input.snapshot_id,
        snap.snapshot_id
    );
    assert!(matches!(
        repo.case_view("other", &case.case_id),
        Err(Error::Missing)
    ));
}

#[test]
fn business_authority_is_explicit_scope_checked_and_bound_to_the_frozen_plan() {
    use genzu::claim_evidence::SourceRole;
    let (scratch, repo) = fixture();
    let p = "workspace";
    let snap = repo
        .import(
            p,
            Import {
                files: vec![
                    file("business", "Release.java", "class Release {}"),
                    file("business", "docs/Release.md", "承認された版のみ公開する。"),
                    file("business", "README.md", "実行環境の説明。"),
                    file("business", "tests/expected.txt", "公開可"),
                    file("excluded", "other.md", "別システムの業務規定。"),
                ],
                excluded: Some(vec![]),
                vcs_origins: vec![],
            },
        )
        .unwrap();
    let get = |path: &str| snap.files.iter().find(|f| f.relative_path == path).unwrap();
    let start = |key: &str, paths: &[&str]| {
        repo.create_studio_run(
            p,
            NewRun {
                target: "設計書公開".into(),
                snapshot_id: snap.snapshot_id.clone(),
                idempotency_key: key.into(),
            },
            StudioSelection {
                source_set_ids: vec!["business".into()],
                plan_revision: None,
                case_id: None,
                business_document_ids: paths
                    .iter()
                    .map(|path| get(path).source_id.clone())
                    .collect(),
            },
        )
    };
    for rejected in [
        vec!["Release.java"],
        vec!["tests/expected.txt"],
        vec!["other.md"],
        vec!["docs/Release.md", "docs/Release.md"],
    ] {
        assert!(matches!(
            start("invalid", &rejected),
            Err(Error::Invalid(_))
        ));
    }
    let empty = start("source-only", &[]).unwrap();
    let designated = start("with-doc", &["docs/Release.md"]).unwrap();
    assert_ne!(empty.book_plan_revision, designated.book_plan_revision);
    assert!(matches!(
        start("with-doc", &["README.md"]),
        Err(Error::Conflict)
    ));
    let reopened = Repository::open(scratch.0.clone()).unwrap();
    let plan = reopened
        .frozen_plan(p, &designated.run_id)
        .unwrap()
        .unwrap();
    for (name, role) in [
        ("Release.java", SourceRole::Implementation),
        ("docs/Release.md", SourceRole::BusinessDocument),
        ("README.md", SourceRole::ReferenceDocument),
        ("tests/expected.txt", SourceRole::Supporting),
    ] {
        assert_eq!(SourceRole::in_plan(get(name), Some(&plan)).unwrap(), role);
    }
    assert_eq!(
        SourceRole::in_plan(get("docs/Release.md"), None).unwrap(),
        SourceRole::ReferenceDocument
    );
    // A changed declaration cannot be accepted on re-reading a prior revision.
    let path = scratch
        .0
        .join(p)
        .join("book-plans")
        .join(&designated.run_id);
    let mut altered = plan;
    altered.business_document_ids = vec![get("README.md").source_id.clone()];
    std::fs::write(path, serde_json::to_vec(&altered).unwrap()).unwrap();
    assert!(matches!(
        reopened.frozen_plan(p, &designated.run_id),
        Err(Error::Unavailable)
    ));
}
