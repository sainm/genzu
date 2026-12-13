use genzu::{
    Import, InputFile, NewRun, Repository, business_graph::ImportStructureCandidate,
    structure::StructureQuery,
};
use std::collections::BTreeSet;
use std::time::Instant;
struct Scratch(std::path::PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn exercise(n: usize) {
    let t = Instant::now();
    let dir = Scratch(std::env::temp_dir().join(uuid::Uuid::new_v4().to_string()));
    let repo = Repository::open(dir.0.clone()).unwrap();
    let mut files = vec![];
    let mut ddl = String::new();
    let file = |relative_path: String, text: String| InputFile {
        relative_path,
        source_set_id: "app".into(),
        text,
        archive_origin: None,
    };
    for i in 0..n {
        files.push(file(
            format!("java/Order{i}Mapper.java"),
            format!("package app;\n@Mapper interface Order{i}Mapper {{ Order find(long id); }}"),
        ));
        files.push(file(format!("xml/Order{i}.xml"),format!(r#"<mapper namespace="app.Order{i}Mapper"><select id="find">select * from orders_{i}</select></mapper>"#)));
        ddl.push_str(&format!("CREATE TABLE orders_{i} (id int);\n"));
    }
    files.push(file("a.sql".into(), ddl));
    // Deliberately place a duplicate definition on a distant page.
    files.push(file(
        "z.sql".into(),
        "CREATE TABLE orders_0 (id int);".into(),
    ));
    let snap = repo
        .import(
            "workspace",
            Import {
                files,
                excluded: Some(vec![]),
                vcs_origins: vec![],
            },
        )
        .unwrap();
    let run = repo
        .create_run(
            "workspace",
            NewRun {
                snapshot_id: snap.snapshot_id,
                target: "受注".into(),
                idempotency_key: "scale".into(),
            },
        )
        .unwrap()
        .run_id;
    let plan = repo
        .start_generation("workspace", &run, Default::default())
        .unwrap();
    let ids = plan
        .units
        .iter()
        .flat_map(|u| &u.source_ids)
        .collect::<BTreeSet<_>>();
    assert_eq!(ids.len(), 2 * n + 2);
    assert!(plan.units.iter().all(|u| u.source_ids.len() <= 24));
    if n > 3000 {
        assert!(plan.units.len() > 160);
    }
    let report = repo
        .investigation("workspace", &run, Default::default())
        .unwrap();
    assert_eq!(report["files"], 2 * n + 2);
    assert_eq!(report["parsedJava"], n);
    assert_eq!(report["dependencies"], 2 * n - 1);
    let focused = repo
        .investigation(
            "workspace",
            &run,
            genzu::investigation::Query {
                view: Some("logic".into()),
                search: Some(format!("orders_{}", n - 1)),
                ..Default::default()
            },
        )
        .unwrap();
    assert!(focused["matched"].as_u64().unwrap() >= 2);
    let started = Instant::now();
    let mut page = 0;
    let mut ids = BTreeSet::new();
    let mut links = BTreeSet::new();
    let mut last = None;
    let mut ambiguous = false;
    loop {
        let part = repo
            .structure_page(
                "workspace",
                &run,
                StructureQuery {
                    page: Some(page),
                    ..Default::default()
                },
            )
            .unwrap();
        let json = serde_json::to_value(&part).unwrap();
        if page == 0 {
            eprintln!(
                "first page {:?}, {} anchors, {} links",
                started.elapsed(),
                json["detectedAnchors"],
                json["matchedLinks"]
            );
        }
        assert_eq!(json["analysisTruncated"], false);
        assert_eq!(json["linkCandidatesPartial"], false);
        assert_eq!(json["matchedLinks"], n * 3 - 1);
        let mut available = BTreeSet::new();
        for a in &part.anchors {
            assert!(ids.insert(a.anchor_id.clone()));
            available.insert(a.anchor_id.as_str());
        }
        for a in json["contextAnchors"].as_array().unwrap() {
            available.insert(a["anchorId"].as_str().unwrap());
        }
        for l in part.links {
            assert!(
                available.contains(l.from_anchor_id.as_str())
                    && available.contains(l.to_anchor_id.as_str())
            );
            assert!(links.insert(l.candidate_id.clone()));
            if page > 0 {
                last = Some(l.candidate_id);
            }
        }
        ambiguous |= json["gaps"]
            .as_array()
            .unwrap()
            .iter()
            .any(|g| g["reason"] == "ambiguous_static_targets");
        if json["nextPage"].is_null() {
            assert_eq!(
                ids.len(),
                json["detectedAnchors"].as_u64().unwrap() as usize
            );
            break;
        }
        page += 1;
        assert_eq!(json["nextPage"], page);
    }
    assert!(ambiguous);
    assert_eq!(links.len(), n * 3 - 1);
    let result = repo
        .structure_page(
            "workspace",
            &run,
            StructureQuery {
                search: Some(format!("orders_{}", n - 1)),
                profile: Some("sql".into()),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!((result.anchors.len(), result.links.len()), (1, 1));
    let graph = repo
        .import_structure_candidate(
            "workspace",
            &run,
            ImportStructureCandidate {
                expected_revision: 0,
                candidate_id: last.unwrap(),
            },
        )
        .unwrap();
    assert_eq!(graph.edges.len(), 1);
    assert!(
        repo.structure_page(
            "workspace",
            &run,
            StructureQuery {
                page_size: Some(0),
                ..Default::default()
            }
        )
        .is_err()
    );
    assert!(
        repo.structure_page(
            "workspace",
            &run,
            StructureQuery {
                page: Some(usize::MAX),
                ..Default::default()
            }
        )
        .is_err()
    );
    std::fs::remove_file(
        dir.0
            .join("workspace/blobs")
            .join(&snap.files[0].content_hash),
    )
    .unwrap();
    let changed = repo.structure("workspace", &run).unwrap();
    assert_eq!(
        serde_json::to_value(changed).unwrap()["unavailableCount"],
        1
    );
    eprintln!(
        "{} inputs, {} units, {} pages, {} links verified in {:?}",
        n * 2 + 2,
        plan.units.len(),
        page + 1,
        links.len(),
        t.elapsed()
    );
}
#[test]
fn paged_index_and_cross_page_graph() {
    exercise(380);
}
#[test]
#[ignore = "full input budget, including disk I/O"]
fn eight_thousand_inputs() {
    exercise(3999);
}
