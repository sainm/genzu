use genzu::{Import, InputFile, NewRun, Repository};
use serde_json::Value;
fn scan(rows: &[(&str, &str, &str)]) -> Value {
    let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    let repo = Repository::open(dir.clone()).unwrap();
    let snap = repo
        .import(
            "workspace",
            Import {
                vcs_origins: vec![],
                excluded: Some(vec![]),
                files: rows
                    .iter()
                    .map(|(group, path, body)| InputFile {
                        source_set_id: group.to_string(),
                        relative_path: path.to_string(),
                        text: body.to_string(),
                        archive_origin: None,
                    })
                    .collect(),
            },
        )
        .unwrap();
    let run = repo
        .create_run(
            "workspace",
            NewRun {
                snapshot_id: snap.snapshot_id,
                target: "受注".into(),
                idempotency_key: "persistence".into(),
            },
        )
        .unwrap();
    let data = serde_json::to_value(repo.structure("workspace", &run.run_id).unwrap()).unwrap();
    drop(repo);
    std::fs::remove_dir_all(dir).unwrap();
    data
}
fn count(data: &Value, section: &str, kind: &str) -> usize {
    data[section]
        .as_array()
        .unwrap()
        .iter()
        .filter(|a| a["kind"] == kind)
        .count()
}
#[test]
fn mapper_bindings() {
    let data = scan(&[
        (
            "app",
            "OrderMapper.java",
            r#"package demo;
    @Mapper public interface OrderMapper {
    Order load(@Param("id") long id);
    @Update("update orders set name=#{name}") int save(Order row);
    }"#,
        ),
        (
            "app",
            "orders.xml",
            r#"<mapper namespace="demo.OrderMapper">
    <!-- <select id="fake">from missing</select> -->
    <select id="load">
        <![CDATA[select * from orders]]>
        <if test="active">where active=1</if>
    </select>
    <delete id="clear">delete from ${table}</delete>
    </mapper>"#,
        ),
        ("app", "schema.sql", "create table ORDERS (id int);"),
        ("other", "schema.sql", "create table orders (id int);"),
    ]);
    for (kind, n) in [
        ("mapper_binding", 1),
        ("mapper_access", 2),
        ("table_definition", 2),
    ] {
        assert_eq!(count(&data, "links", kind), n, "{data}");
    }
    assert_eq!(count(&data, "anchors", "mybatis_statement"), 2);
    let rows = data["anchors"].as_array().unwrap();
    assert!(
        rows.iter()
            .any(|a| a["kind"] == "mybatis_table" && a["value"] == "orders" && a["startLine"] == 4)
    );
    assert_eq!(
        rows.iter().filter(|a| a["note"] == "dynamic_sql").count(),
        2
    );
}
#[test]
fn jpa_jpql_and_native() {
    let data = scan(&[
        (
            "app",
            "Order.java",
            r#"package model;
        @Entity(name="Purchase")
        @Table(schema="sales", name="orders")
        public class Order {
        @Column(name="order_no") String id;
        }"#,
        ),
        (
            "app",
            "Orders.java",
            r#"package app;
        import model.Order;
        interface Orders extends JpaRepository<Order, Long> {
        @Query("select o from Purchase o") List<Order> list();
        @Query(value="SELECT * FROM sales.orders", nativeQuery = true)
        Order first();
        Order findById(long id);
        }"#,
        ),
        (
            "app",
            "schema.sql",
            "CREATE TABLE sales.orders (order_no int);",
        ),
    ]);
    for (kind, n) in [
        ("repository_entity", 1),
        ("entity_mapping", 1),
        ("jpql_entity", 1),
        ("table_definition", 2),
    ] {
        assert_eq!(count(&data, "links", kind), n, "{data}");
    }
    assert_eq!(count(&data, "anchors", "jpa_method"), 1);
    assert_eq!(count(&data, "anchors", "jpa_column"), 1);
}
#[test]
fn do_not_guess_or_cross_sources() {
    let data = scan(&[
        (
            "app",
            "Order.java",
            "// @Table(name=\"ghost\")\n@Entity class Order {}",
        ),
        (
            "app",
            "mapper.xml",
            r#"<mapper namespace="demo.Reader"><select id="all">select 'from ghost' from orders</select></mapper>"#,
        ),
        (
            "app",
            "bad.xml",
            r#"<mapper namespace="bad"><delete id="clear">delete from orders</delete>"#,
        ),
        ("app", "a.sql", "create table orders (id int);"),
        ("app", "b.sql", "create table orders (id int);"),
        (
            "other",
            "Orders.java",
            "interface Orders extends CrudRepository<Order, Long> {}",
        ),
    ]);
    assert_eq!(count(&data, "links", "repository_entity"), 0);
    assert_eq!(count(&data, "links", "table_definition"), 0);
    assert_eq!(count(&data, "anchors", "mybatis_table"), 1);
    assert!(
        data["gaps"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["reason"] == "ambiguous_static_targets")
    );
    for note in ["implicit_table", "invalid_mapper_xml"] {
        assert!(
            data["anchors"]
                .as_array()
                .unwrap()
                .iter()
                .any(|a| a["note"] == note),
            "{data}"
        );
    }
}

#[test]
fn mapper_fragments_and_query_text_blocks() {
    let data = scan(&[
        (
            "app",
            "common.xml",
            r#"<mapper namespace="demo.Common">
        <sql id="tables">from orders</sql>
        </mapper>"#,
        ),
        (
            "app",
            "orders.xml",
            r#"<mapper namespace="demo.Reader">
        <resultMap id="item" type="demo.Order"/>
        <select id="all" resultMap="item">select * <include refid="demo.Common.tables"/></select></mapper>"#,
        ),
        (
            "app",
            "Orders.java",
            r#"interface Orders extends JpaRepository<Order, Long> {
        @Query(value = """
            SELECT *
            FROM orders
            """, nativeQuery = true)
        Order find();
        }"#,
        ),
        ("app", "schema.sql", "create table orders (id int);"),
    ]);
    for kind in [
        "include_fragment",
        "fragment_access",
        "statement_result",
        "query_access",
    ] {
        assert_eq!(count(&data, "links", kind), 1, "{data}");
    }
    assert_eq!(count(&data, "links", "table_definition"), 2);
    assert!(
        data["anchors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["kind"] == "jpa_native_table" && a["startLine"] == 4)
    );
}
