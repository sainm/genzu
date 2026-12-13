use genzu::{
    Error, ExcludedFile, ExclusionReason, Import, InputFile, ReadRequest, Repository,
    project_profile::ProjectProfile,
};
use std::{env, fs, path::PathBuf};
use uuid::Uuid;

struct Store(PathBuf, Repository);
impl Store {
    fn new() -> Self {
        let p = env::temp_dir().join(format!("genzu-profile-{}", Uuid::new_v4()));
        let repo = Repository::open(p.clone()).unwrap();
        Self(p, repo)
    }
    fn import(
        &self,
        rows: &[(&str, &str, &str)],
        excluded: Option<Vec<ExcludedFile>>,
    ) -> genzu::Snapshot {
        self.1
            .import(
                "workspace",
                Import {
                    files: rows
                        .iter()
                        .map(|(g, p, s)| InputFile {
                            source_set_id: (*g).into(),
                            relative_path: (*p).into(),
                            text: (*s).into(),
                            archive_origin: None,
                        })
                        .collect(),
                    excluded,
                    vcs_origins: vec![],
                },
            )
            .unwrap()
    }
}
impl Drop for Store {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn status<'a>(p: &'a ProjectProfile, id: &str) -> &'a str {
    p.plan
        .entries
        .iter()
        .find(|e| e.catalog_id == id)
        .unwrap()
        .status
        .as_str()
}
fn has(p: &ProjectProfile, label: &str) -> bool {
    p.claims.iter().any(|c| c.label == label)
}

#[test]
fn declared_server_side_stack_with_verified_chapter_plan_and_source_scope() {
    let s = Store::new();
    let snapshot=s.import(&[
        ("app","pom.xml",r#"<project>
 <parent><groupId>org.springframework.boot</groupId><artifactId>spring-boot-starter-parent</artifactId></parent>
 <groupId>sample</groupId><artifactId>root</artifactId><modules><module>server</module><module>domain</module></modules>
</project>"#),
        ("app","domain/pom.xml",r#"<project><groupId>sample</groupId><artifactId>domain</artifactId></project>"#),
        ("app","server/pom.xml",r#"<project><groupId>sample</groupId><artifactId>web</artifactId>
 <dependencies><dependency><groupId>org.springframework.boot</groupId><artifactId>spring-boot-starter-thymeleaf</artifactId></dependency>
 <dependency><groupId>sample</groupId><artifactId>domain</artifactId></dependency></dependencies>
</project>"#),
        ("app","server/src/main/resources/templates/release.html",r#"<!doctype html>
 <form
   th:action="@{/changes/{id}/publication(id=${work.id})}">
 </form>"#),
        ("app","server/src/main/java/controller/Release.java",r#"@Controller
@RequestMapping("/changes/{id}/publication")
public class Release {
 @GetMapping
 public void page() {}
 @PostMapping
 public void publish() {}
}"#),
        ("app","server/src/main/resources/db/schema.sql","-- schema\nCREATE TABLE change_release(id BIGINT);"),
        ("app","server/src/test/java/controller/Example.java","@RestController\npublic class Example {}"),
        ("app","server/package.json",r#"{"name":"static-asset-bundler","devDependencies":{"react":"19"}} "#),
        ("ref","api/openapi.yaml","openapi: 3.1.0\npaths: {}"),
    ],Some(vec![ExcludedFile{source_set_id:"app".into(),relative_path:"legacy.pdf".into(),reason:ExclusionReason::Binary}]));
    let p =
        s.1.project_profile_for_groups("workspace", &snapshot.snapshot_id, &["app".into()])
            .unwrap();
    assert_eq!(p.coverage.indexed_count, 8);
    assert_eq!(p.coverage.excluded_count, Some(1));
    assert_eq!(p.status, "partial");
    assert!(has(&p, "Maven") && has(&p, "Spring Boot") && has(&p, "Thymeleaf"));
    assert!(has(&p, "サーバー側描画の構成"));
    assert!(has(&p, "独立した配備は未確認"));
    assert!(!has(&p, "別フロントエンドの構成候補"));
    assert_eq!(p.modules.len(), 3);
    assert_eq!(
        p.relations
            .iter()
            .filter(|r| r.kind == "contains_module")
            .count(),
        2
    );
    assert_eq!(
        p.relations
            .iter()
            .filter(|r| r.kind == "declared_dependency")
            .count(),
        1
    );
    for id in [
        "business_overview",
        "system_overview",
        "evidence_register",
        "screen",
        "event",
        "data",
    ] {
        assert_eq!(status(&p, id), "adopted", "{id}");
    }
    assert_eq!(status(&p, "api"), "pending");
    let entire =
        s.1.project_profile("workspace", &snapshot.snapshot_id)
            .unwrap();
    assert_eq!(status(&entire, "api"), "adopted");
    assert!(
        s.1.project_profile_for_groups("workspace", &snapshot.snapshot_id, &["unknown".into()])
            .is_err()
    );
    assert!(matches!(
        s.1.project_profile("foreign", &snapshot.snapshot_id),
        Err(Error::Missing)
    ));
    for e in p
        .claims
        .iter()
        .flat_map(|c| &c.evidence)
        .chain(p.plan.entries.iter().flat_map(|p| &p.evidence))
        .chain(p.relations.iter().flat_map(|p| &p.evidence))
    {
        let quote =
            s.1.evidence(
                "workspace",
                &snapshot.snapshot_id,
                ReadRequest {
                    source_id: e.source_id.clone(),
                    start_line: e.start_line,
                    end_line: e.end_line,
                },
            )
            .unwrap();
        assert_eq!(quote.evidence_id, e.evidence_id);
        assert_eq!(quote.excerpt_hash, e.excerpt_hash);
        assert_eq!(e.source_set_id, "app");
    }
}

#[test]
fn does_not_promote_unavailable_or_ambiguous_and_recognizes_separated_source_without_deployment() {
    let s = Store::new();
    let snapshot = s.import(
        &[
            (
                "app",
                "web/package.json",
                r#"{"name":"web","dependencies":{"react":"19"}}"#,
            ),
            (
                "app",
                "web/index.tsx",
                "import {createRoot} from 'react-dom/client';\ncreateRoot(node).render(app);",
            ),
            (
                "app",
                "svc/build.gradle.kts",
                "plugins {\n id(\"org.springframework.boot\") version \"3.0\"\n}\n",
            ),
            (
                "app",
                "svc/Action/Legacy.java",
                "public class Legacy {\n @GetMapping(\"/ship\")\n public void send() {}\n}\n",
            ),
            (
                "app",
                "svc/BLogic/Calculate.java",
                "public class Calculate {}",
            ),
            ("app", "svc/DataFunc/Map.java", "public class Map {}"),
            ("app", "svc/DBAccess/Write.java", "public class Write {}"),
            ("app", "svc/Dockerfile", "FROM eclipse-temurin:17"),
            ("app", "svc/openapi.yaml", "openapi: \"3.1.0\"\npaths: {}"),
            ("app", "svc/opaque.bin", "opaque"),
            ("app", "svc/README.md", "@Scheduled @PostMapping /test"),
        ],
        None,
    );
    let before =
        s.1.project_profile("workspace", &snapshot.snapshot_id)
            .unwrap();
    assert_eq!(status(&before, "api"), "adopted");
    let cache = s.0.join("workspace/project-profiles");
    assert_eq!(fs::read_dir(&cache).unwrap().count(), 1);
    let rerun = Repository::open(s.0.clone())
        .unwrap()
        .project_profile("workspace", &snapshot.snapshot_id)
        .unwrap();
    assert_eq!(
        serde_json::to_value(before).unwrap(),
        serde_json::to_value(rerun).unwrap()
    );
    assert_eq!(fs::read_dir(&cache).unwrap().count(), 1);
    let missing = snapshot
        .files
        .iter()
        .find(|f| f.relative_path.ends_with("openapi.yaml"))
        .unwrap();
    fs::remove_file(s.0.join("workspace/blobs").join(&missing.content_hash)).unwrap();
    let p =
        s.1.project_profile("workspace", &snapshot.snapshot_id)
            .unwrap();
    assert_eq!(p.coverage.unavailable_count, 1);
    assert_eq!(p.coverage.unclassified_count, 1);
    assert_eq!(p.coverage.excluded_count, None);
    assert!(has(&p, "Gradle") && has(&p, "React"));
    let arch = p.claims.iter().find(|c| c.kind == "architecture").unwrap();
    assert_eq!(arch.status, "candidate");
    assert_eq!(arch.label, "別フロントエンドの構成候補");
    let deploy = p.claims.iter().find(|c| c.kind == "deployment").unwrap();
    assert_eq!(deploy.status, "unresolved");
    let roles: Vec<_> = p
        .modules
        .iter()
        .flat_map(|m| m.roles.iter().map(String::as_str))
        .collect();
    for role in ["Action", "BLogic", "DataFunc", "DBAccess"] {
        assert!(roles.contains(&role), "{role}");
    }
    assert_eq!(status(&p, "api"), "pending");
    assert_eq!(status(&p, "batch"), "pending");
}

#[test]
fn shirube_pin_project_profile() {
    let Some(path) = env::var_os("GENZU_PROFILE_SHIRUBE_ZIP") else {
        return;
    };
    let bytes = fs::read(path).unwrap();
    let s = Store::new();
    let imp = genzu::archive::decode_zip("app", &bytes, false).unwrap();
    let snapshot = s.1.import("workspace", imp).unwrap();
    let p =
        s.1.project_profile("workspace", &snapshot.snapshot_id)
            .unwrap();
    eprintln!(
        "files={} modules={} relations={} claims={:?} plan={:?}",
        p.coverage.indexed_count,
        p.modules.len(),
        p.relations.len(),
        p.claims
            .iter()
            .map(|c| c.label.as_str())
            .collect::<Vec<_>>(),
        p.plan
            .entries
            .iter()
            .map(|e| (e.catalog_id.as_str(), e.status.as_str()))
            .collect::<Vec<_>>()
    );
    for t in ["Maven", "Spring Boot", "Thymeleaf", "サーバー側描画の構成"] {
        assert!(has(&p, t), "{t}");
    }
    for id in ["screen", "event", "data"] {
        assert_eq!(status(&p, id), "adopted", "{id}");
    }
    assert_eq!(status(&p, "api"), "pending");
}

#[test]
fn generation_keeps_selected_modules_beyond_the_former_preview_boundary() {
    use genzu::{NewRun, generation::StartGeneration};
    let s = Store::new();
    let mut files = Vec::new();
    let mut add = |group: &str, path: String, text: String| {
        files.push(InputFile {
            source_set_id: group.into(),
            relative_path: path,
            text,
            archive_origin: None,
        })
    };
    let children = (0..130)
        .map(|i| format!("<module>m{i}</module>"))
        .collect::<String>();
    add(
        "app",
        "pom.xml".into(),
        format!(
            "<project><groupId>g</groupId><artifactId>root</artifactId><modules>{children}</modules></project>"
        ),
    );
    for i in 0..130 {
        let dep = (i + 1) % 130;
        add(
            "app",
            format!("m{i}/pom.xml"),
            format!(
                "<project><parent><groupId>g</groupId><artifactId>root</artifactId></parent><artifactId>m{i}</artifactId><dependencies><dependency><groupId>g</groupId><artifactId>m{dep}</artifactId></dependency></dependencies></project>"
            ),
        );
        for name in ["Check", "Approval", "Release"] {
            add(
                "app",
                format!("m{i}/src/{name}.java"),
                format!("class {name} {{}}"),
            );
        }
        add("other", format!("m{i}/build.gradle"), "plugins {}".into());
    }
    let snap =
        s.1.import(
            "p",
            Import {
                files,
                excluded: Some(vec![]),
                vcs_origins: vec![],
            },
        )
        .unwrap();
    let p =
        s.1.project_profile_for_groups("p", &snap.snapshot_id, &["app".into()])
            .unwrap();
    assert_eq!(p.modules.len(), 131);
    assert_eq!(p.relation_count, 390);
    assert_eq!(p.relations.len(), 390);
    for kind in ["contains_module", "inherits_parent", "declared_dependency"] {
        assert_eq!(p.relations.iter().filter(|r| r.kind == kind).count(), 130);
    }
    assert!(p.modules.iter().all(|m| m.source_set_id == "app"));
    let run =
        s.1.create_run(
            "p",
            NewRun {
                snapshot_id: snap.snapshot_id,
                target: "設計審査".into(),
                idempotency_key: "many-modules".into(),
            },
        )
        .unwrap();
    let plan =
        s.1.start_generation(
            "p",
            &run.run_id,
            StartGeneration {
                source_set_ids: vec!["app".into()],
            },
        )
        .unwrap();
    assert_eq!(plan.scope.indexed_count, 521);
    assert_eq!(
        plan.units
            .iter()
            .filter(|u| u.profile_id == "implementation_map")
            .count(),
        131
    );
    for u in plan.units {
        assert!(u.source_paths.iter().all(|p| p.starts_with("app/")));
        assert!(
            u.source_paths
                .iter()
                .map(|p| p.split('/').nth(1))
                .collect::<std::collections::BTreeSet<_>>()
                .len()
                <= 1
        );
    }
}

#[test]
fn bounded_evidence_preview_exposes_omissions_and_counts_all_declared_edges() {
    let s = Store::new();
    let files=(0..66).map(|i|{
        let dependencies=(0..66).filter(|j|*j!=i).map(|j|format!("<dependency><groupId>g</groupId><artifactId>m{j}</artifactId></dependency>")).collect::<String>();
        InputFile{source_set_id:"app".into(),relative_path:format!("m{i}/pom.xml"),
            text:format!("<project><groupId>g</groupId><artifactId>m{i}</artifactId><dependencies>{dependencies}</dependencies></project>"),archive_origin:None}
    }).collect();
    let snap =
        s.1.import(
            "p",
            Import {
                files,
                excluded: Some(vec![]),
                vcs_origins: vec![],
            },
        )
        .unwrap();
    let p = s.1.project_profile("p", &snap.snapshot_id).unwrap();
    assert_eq!(p.relation_count, 66 * 65);
    assert_eq!(p.relations.len(), 4096);
    assert_eq!(p.status, "partial");
    assert!(
        p.gaps
            .iter()
            .any(|g| g.kind == "relation_display_limit" && g.count == 194)
    );
}

#[test]
fn group_with_only_exclusions_can_be_counted_alongside_source_but_not_alone() {
    let s = Store::new();
    let snap = s.import(
        &[("core", "Approval.java", "class Approval {}")],
        Some(vec![ExcludedFile {
            source_set_id: "legacy".into(),
            relative_path: "付録.pdf".into(),
            reason: ExclusionReason::Binary,
        }]),
    );
    let profile = |groups: &[String]| {
        s.1.project_profile_for_groups("workspace", &snap.snapshot_id, groups)
    };
    let mixed = profile(&["core".into(), "legacy".into()]).unwrap();
    assert_eq!(mixed.coverage.indexed_count, 1);
    assert_eq!(mixed.coverage.excluded_count, Some(1));
    assert_eq!(
        profile(&["core".into()]).unwrap().coverage.excluded_count,
        Some(0)
    );
    assert!(profile(&["legacy".into()]).is_err());
}
