// Static paths must stay verifiable without a browser, JVM, model or repository connection.
use genzu::{
    Import, InputFile, NewRun, ReadRequest, Repository,
    investigation::Query,
    structure::{Structure, StructureQuery},
};
use std::path::PathBuf;

struct Project {
    repo: Repository,
    path: PathBuf,
    snapshot: String,
    run: String,
}
impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn project(sources: &[(&str, &str)]) -> Project {
    let path = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    let repo = Repository::open(path.clone()).unwrap();
    let snapshot = repo
        .import(
            "test",
            Import {
                files: sources
                    .iter()
                    .map(|(name, text)| InputFile {
                        source_set_id: "app".into(),
                        relative_path: name.to_string(),
                        text: text.to_string(),
                        archive_origin: None,
                    })
                    .collect(),
                excluded: Some(vec![]),
                vcs_origins: vec![],
            },
        )
        .unwrap()
        .snapshot_id;
    let run = repo
        .create_run(
            "test",
            NewRun {
                snapshot_id: snapshot.clone(),
                target: "注文の処理".into(),
                idempotency_key: "java-trace".into(),
            },
        )
        .unwrap()
        .run_id;
    Project {
        repo,
        path,
        snapshot,
        run,
    }
}

impl Project {
    fn index(&self) -> Structure {
        let out = self.repo.structure("test", &self.run).unwrap();
        for link in &out.links {
            assert_eq!(link.status, "candidate");
            for id in [&link.from_anchor_id, &link.to_anchor_id] {
                let a = out.anchors.iter().find(|a| &a.anchor_id == id).unwrap();
                let proof = self
                    .repo
                    .evidence(
                        "test",
                        &self.snapshot,
                        ReadRequest {
                            source_id: a.source_id.clone(),
                            start_line: a.start_line,
                            end_line: a.end_line,
                        },
                    )
                    .unwrap();
                assert!(!proof.excerpt.is_empty());
            }
        }
        out
    }
    fn path(&self, entry: &str, expected: &[&str]) {
        // A one-link page with supplemental path context must still allow us
        // to walk every step, without altering the cursor or hit counts.
        let data = serde_json::to_value(
            self.repo
                .structure_page(
                    "test",
                    &self.run,
                    StructureQuery {
                        search: Some(entry.into()),
                        page_size: Some(1),
                        with_paths: Some(true),
                        ..Default::default()
                    },
                )
                .unwrap(),
        )
        .unwrap();
        assert_eq!(data["links"].as_array().unwrap().len(), 1);
        let mut edge = &data["links"][0];
        let mut links = data["contextLinks"].as_array().unwrap().iter();
        for (i, kind) in expected.iter().enumerate() {
            if i > 0 {
                edge = links
                    .find(|e| e["fromAnchorId"] == edge["toAnchorId"] && e["kind"] == *kind)
                    .unwrap_or_else(|| panic!("missing {kind}: {data}"));
            }
            assert_eq!(edge["kind"], *kind);
        }
    }
}

#[test]
fn jsp_action_business_datafunc_mapper_and_ddl_are_a_single_path() {
    let p = project(&[
        ("confirm.jsp", r#"<html:form action="/accept"/>"#),
        (
            "struts-config.xml",
            r#"<action path="/accept" type="orders.ApproveAction"/>"#,
        ),
        (
            "ApproveAction.java",
            r#"package orders;
public class ApproveAction extends Action {
    private ApprovalBLogic logic;
    public ActionForward execute(ActionMapping m, ActionForm f) { logic.apply(f); return m.findForward("ok"); }
}"#,
        ),
        (
            "ApprovalBLogic.java",
            "package orders; class ApprovalBLogic { private ApprovalDataFunc data; void apply(ActionForm f){data.close(f);} }",
        ),
        (
            "ApprovalDataFunc.java",
            "package orders; class ApprovalDataFunc { private ApprovalMapper mapper; void close(ActionForm f){mapper.commit(f);} }",
        ),
        (
            "ApprovalMapper.java",
            "package orders; interface ApprovalMapper { int commit(ActionForm f); }",
        ),
        (
            "mapper.xml",
            r#"<mapper namespace="orders.ApprovalMapper">
<update id="commit">UPDATE orders SET state='approved' WHERE id=#{id}</update>
</mapper>"#,
        ),
        (
            "schema.ddl",
            "CREATE TABLE orders(id bigint, state varchar(10));",
        ),
    ]);
    let out = p.index();
    p.path(
        "confirm.jsp",
        &[
            "same_literal_path",
            "declared_action_class",
            "struts_handler",
            "java_typed_call",
            "java_typed_call",
            "java_persistence_call",
            "mapper_binding",
            "mapper_access",
            "table_definition",
        ],
    );
    assert!(
        out.anchors
            .iter()
            .any(|a| a.value.as_deref() == Some("orders")
                && a.access == Some("write")
                && a.start_line == 2)
    );
}

#[test]
fn rest_jpa_and_batch_jdbc_distinguish_reads_writes_and_dynamic_sql() {
    let p = project(&[
        (
            "OrderController.java",
            r#"package orders;
import org.springframework.web.bind.annotation.*;
@RestController @RequestMapping("/orders")
class OrderController {
    @Autowired private OrderRepository repo;
    @DeleteMapping("/{id}") void cancel(long id){repo.cancel(id);}
    @GetMapping(PATH) void dynamic(){repo.save();}
}"#,
        ),
        (
            "OrderRepository.java",
            r#"package orders;
interface OrderRepository extends JpaRepository<Order, Long> {
    @Query("DELETE FROM Purchase p WHERE p.id=:id") void cancel(long id);
}"#,
        ),
        (
            "Order.java",
            r#"package orders;
@Entity(name="Purchase") @Table(name="orders") class Order {}"#,
        ),
        (
            "Sweep.java",
            r#"package orders;
import org.springframework.scheduling.annotation.Scheduled;
import org.springframework.jdbc.core.JdbcTemplate;
class Sweep {
    private final JdbcTemplate jdbc;
    @Scheduled(cron = "0 0 0 * * *")
    void nightly(){
        jdbc.update("INSERT INTO archive SELECT * FROM orders");
        jdbc.execute("DELETE FROM " + target);
    }
}"#,
        ),
        (
            "schema.sql",
            "CREATE TABLE archive(id int);\nCREATE TABLE orders(id int);",
        ),
    ]);
    let out = p.index();
    p.path(
        "DELETE /orders/{id}",
        &[
            "spring_handler",
            "java_persistence_call",
            "query_access",
            "jpql_entity",
            "entity_mapping",
            "table_definition",
        ],
    );
    assert!(
        out.anchors
            .iter()
            .any(|a| a.kind == "jpa_jpql" && a.access == Some("write"))
    );
    assert_eq!(
        out.links
            .iter()
            .filter(|l| l.kind == "batch_handler")
            .count(),
        1
    );
    assert_eq!(
        out.links
            .iter()
            .filter(|l| l.kind == "spring_handler")
            .count(),
        1
    );
    for (name, access) in [("archive", "write"), ("orders", "read")] {
        assert!(out.anchors.iter().any(|a| a.kind == "spring_jdbc_sql"
            && a.value.as_deref() == Some(name)
            && a.access == Some(access)));
    }
    assert!(out.anchors.iter().any(|a| a.kind == "spring_jdbc_sql"
        && a.access.is_none()
        && a.note == Some("dynamic_sql")));
    assert_eq!(
        out.links
            .iter()
            .filter(|l| l.kind == "literal_sql_table")
            .count(),
        2
    );
    let logic = p
        .repo
        .investigation(
            "test",
            &p.run,
            Query {
                view: Some("logic".into()),
                search: Some("orders".into()),
                ..Default::default()
            },
        )
        .unwrap();
    let facts = logic["items"].as_array().unwrap();
    assert!(
        facts
            .iter()
            .any(|f| f["fact"]["condition"] == "spring_jdbc_sql" && f["fact"]["kind"] == "read")
    );
    assert!(
        !facts
            .iter()
            .any(|f| f["fact"]["condition"] == "sql_create_table" && f["fact"]["kind"] == "write")
    );
}

#[test]
fn overloaded_and_shadowed_mapper_calls_are_not_resolved() {
    let p = project(&[
        (
            "PaymentTask.java",
            r#"package orders;
import org.springframework.batch.core.step.tasklet.Tasklet;
class PaymentTask implements Tasklet {
    private PaymentMapper mapper;
    public RepeatStatus execute(StepContribution c,ChunkContext ctx) {
        mapper.pay(1);
        return process(null);
    }
    RepeatStatus process(PaymentMapper mapper) {mapper.cancel(); return null;}
}"#,
        ),
        (
            "PaymentMapper.java",
            "package orders; interface PaymentMapper { void pay(int id); void pay(String id); void cancel(); }",
        ),
    ]);
    let out = p.index();
    assert!(out.links.iter().any(|l| l.kind == "batch_handler"));
    assert!(!out.links.iter().any(|l| l.kind == "java_persistence_call"));
    let json = serde_json::to_value(out).unwrap();
    assert!(
        json["gaps"]
            .as_array()
            .unwrap()
            .iter()
            .any(|g| g["kind"] == "java_typed_call" && g["reason"] == "ambiguous_static_targets")
    );
}
