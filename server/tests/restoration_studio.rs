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
