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
