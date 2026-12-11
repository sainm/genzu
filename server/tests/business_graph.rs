use genzu::{
    Error, Import, InputFile, NewRun, ReadRequest, Repository,
    business_graph::{
        EvidenceSide, GraphEdge, GraphEvidence, GraphNode, GraphQuery, NodeKind, Relation,
        RelationStatus, SaveGraph,
    },
};
use std::{env, fs, time::SystemTime};

#[test]
fn graph_checks_fixed_evidence_types_revision_and_query() {
    let root = env::temp_dir().join(format!(
        "genzu-graph-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let repo = Repository::open(root.clone()).unwrap();
    let p = "fixture";
    let snapshot = repo
        .import(
            p,
            Import {
                vcs_origins: Vec::new(),
                files: vec![
                    InputFile {
                        archive_origin: None,
                        source_set_id: "business".into(),
                        relative_path: "shipping.md".into(),
                        text: "未決済なら出荷不可\n".into(),
                    },
                    InputFile {
                        archive_origin: None,
                        source_set_id: "implementation".into(),
                        relative_path: "Order.java".into(),
                        text: "return true;\n".into(),
                    },
                ],
                excluded: Some(vec![]),
            },
        )
        .unwrap();
    let run = repo
        .create_run(
            p,
            NewRun {
                snapshot_id: snapshot.snapshot_id.clone(),
                target: "出荷判断".into(),
                idempotency_key: "fixture".into(),
            },
        )
        .unwrap();
    let rid = run.run_id.as_str();
    let source = |idx: usize, side| {
        let source_id = snapshot.files[idx].source_id.clone();
        let e = repo
            .evidence(
                p,
                &snapshot.snapshot_id,
                ReadRequest {
                    source_id: source_id.clone(),
                    start_line: 1,
                    end_line: 1,
                },
            )
            .unwrap();
        GraphEvidence {
            evidence_id: e.evidence_id,
            source_id,
            start_line: 1,
            end_line: 1,
            side,
        }
    };
    let business = source(0, EvidenceSide::Business);
    let implementation = source(1, EvidenceSide::Implementation);
    let nodes = vec![
        GraphNode {
            id: "rule".into(),
            kind: NodeKind::Rule,
            label: "出荷条件".into(),
            description: String::new(),
        },
        GraphNode {
            id: "order".into(),
            kind: NodeKind::Concept,
            label: "受注".into(),
            description: String::new(),
        },
        GraphNode {
            id: "java".into(),
            kind: NodeKind::Implementation,
            label: "受注実装".into(),
            description: String::new(),
        },
    ];
    let governs = GraphEdge {
        id: "e1".into(),
        from: "rule".into(),
        to: "order".into(),
        relation: Relation::Governs,
        status: RelationStatus::Observed,
        reason: String::new(),
        statement_refs: vec![],
        structure_candidate_id: None,
        evidence: vec![business.clone()],
    };
    let conflict = GraphEdge {
        id: "e2".into(),
        from: "java".into(),
        to: "rule".into(),
        relation: Relation::Contradicts,
        status: RelationStatus::Conflict,
        reason: "実装では常に許可".into(),
        statement_refs: vec![],
        structure_candidate_id: None,
        evidence: vec![business, implementation],
    };
    let save = |revision, edges| {
        repo.save_graph(
            p,
            rid,
            SaveGraph {
                expected_revision: revision,
                nodes: nodes.clone(),
                edges,
            },
        )
    };
    assert_eq!(repo.graph(p, rid).unwrap().revision, 0);
    assert!(matches!(
        save(
            0,
            vec![GraphEdge {
                evidence: vec![],
                ..governs.clone()
            }]
        ),
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        save(
            0,
            vec![GraphEdge {
                from: "order".into(),
                to: "rule".into(),
                ..governs.clone()
            }]
        ),
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        save(
            0,
            vec![GraphEdge {
                evidence: conflict.evidence[..1].to_vec(),
                ..conflict.clone()
            }]
        ),
        Err(Error::Invalid(_))
    ));
    let mut forged = governs.clone();
    forged.evidence[0].evidence_id = "0".repeat(64);
    assert!(matches!(save(0, vec![forged]), Err(Error::Invalid(_))));
    assert_eq!(
        save(0, vec![governs.clone(), conflict.clone()])
            .unwrap()
            .revision,
        1
    );
    assert!(matches!(
        save(0, vec![governs, conflict]),
        Err(Error::Conflict)
    ));
    let reopened = Repository::open(root.clone()).unwrap();
    assert_eq!(reopened.graph(p, rid).unwrap().revision, 1);
    let query = reopened
        .query_graph(
            p,
            rid,
            GraphQuery {
                node_id: Some("rule".into()),
                query: None,
                relation_types: Some(vec![Relation::Contradicts]),
                depth: Some(1),
                limit: Some(3),
            },
        )
        .unwrap();
    assert_eq!(query.nodes.len(), 2);
    assert_eq!(query.edges.len(), 1);
    assert_eq!(query.gaps, vec!["e2"]);
    let query = reopened
        .query_graph(
            p,
            rid,
            GraphQuery {
                node_id: None,
                query: Some("出荷条件".into()),
                relation_types: None,
                depth: Some(1),
                limit: Some(1),
            },
        )
        .unwrap();
    assert_eq!(query.nodes.len(), 1);
    assert!(query.truncated);
    assert!(matches!(
        reopened.graph("another", rid),
        Err(Error::Missing)
    ));
    fs::remove_dir_all(root).unwrap();
}
