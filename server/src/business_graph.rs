use crate::{Error, ReadRequest, Repository, Result, hash_id, read_json, slug, write_json};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fs, io,
};

const MAX_NODES: usize = 120;
const MAX_EDGES: usize = 200;
const MAX_REFS: usize = 320;
const MAX_REVISIONS: u64 = 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeKind {
    Concept,
    State,
    Rule,
    Process,
    Requirement,
    Implementation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Relation {
    HasState,
    TransitionsTo,
    Governs,
    Implements,
    References,
    Contradicts,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RelationStatus {
    Candidate,
    Observed,
    Unresolved,
    Conflict,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceSide {
    Business,
    Implementation,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GraphEvidence {
    pub evidence_id: String,
    pub source_id: String,
    pub start_line: usize,
    pub end_line: usize,
    pub side: EvidenceSide,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GraphNode {
    pub id: String,
    pub kind: NodeKind,
    pub label: String,
    #[serde(default)]
    pub description: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GraphEdge {
    pub id: String,
    pub from: String,
    pub to: String,
    pub relation: Relation,
    pub status: RelationStatus,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub evidence: Vec<GraphEvidence>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Graph {
    pub run_id: String,
    pub snapshot_id: String,
    pub revision: u64,
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<GraphEdge>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SaveGraph {
    pub expected_revision: u64,
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<GraphEdge>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GraphQuery {
    pub node_id: Option<String>,
    pub query: Option<String>,
    pub relation_types: Option<Vec<Relation>>,
    pub depth: Option<usize>,
    pub limit: Option<usize>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphResult {
    pub run_id: String,
    pub snapshot_id: String,
    pub revision: u64,
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<GraphEdge>,
    pub gaps: Vec<String>,
    pub truncated: bool,
}

fn text(value: &str, max: usize) -> bool {
    value.chars().count() <= max
        && !value
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
}

fn valid_relation(kind: Relation, from: NodeKind, to: NodeKind) -> bool {
    use NodeKind::*;
    match kind {
        Relation::HasState => from == Concept && to == State,
        Relation::TransitionsTo => from == State && to == State,
        Relation::Governs => {
            matches!(from, Rule | Requirement) && matches!(to, Concept | State | Process)
        }
        Relation::Implements => {
            from == Implementation && matches!(to, Rule | Requirement | Process)
        }
        Relation::References => true,
        Relation::Contradicts => {
            matches!(
                (from, to),
                (Implementation, Rule | Requirement) | (Rule | Requirement, Implementation)
            )
        }
    }
}

impl Repository {
    pub fn graph(&self, project: &str, run_id: &str) -> Result<Graph> {
        let run = self.run(project, run_id)?;
        let dir = self.project(project)?.join("business-graph").join(run_id);
        let revision = match fs::read_dir(&dir) {
            Ok(entries) => {
                let mut latest = 0;
                for entry in entries {
                    let name = entry.map_err(|_| Error::Unavailable)?.file_name();
                    let Some(name) = name.to_str() else { continue };
                    let Some(stem) = name.strip_suffix(".json") else {
                        continue;
                    };
                    if let Ok(rev) = stem.parse::<u64>()
                        && rev.to_string() == stem
                    {
                        latest = latest.max(rev);
                    }
                }
                latest
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => 0,
            Err(_) => return Err(Error::Unavailable),
        };
        if revision == 0 {
            return Ok(Graph {
                run_id: run_id.into(),
                snapshot_id: run.input.snapshot_id,
                revision,
                nodes: Vec::new(),
                edges: Vec::new(),
            });
        }
        let saved: Graph =
            read_json(&dir.join(format!("{revision}.json"))).map_err(|_| Error::Unavailable)?;
        if saved.run_id != run_id
            || saved.snapshot_id != run.input.snapshot_id
            || saved.revision != revision
        {
            return Err(Error::Unavailable);
        }
        Ok(saved)
    }

    pub fn save_graph(&self, project: &str, run_id: &str, input: SaveGraph) -> Result<Graph> {
        let current = self.graph(project, run_id)?;
        if current.revision != input.expected_revision {
            return Err(Error::Conflict);
        }
        if current.revision >= MAX_REVISIONS
            || input.nodes.len() > MAX_NODES
            || input.edges.len() > MAX_EDGES
        {
            return Err(Error::Invalid("グラフの上限を超えています"));
        }
        self.snapshot(project, &current.snapshot_id)?;
        let mut nodes = BTreeMap::new();
        for node in &input.nodes {
            slug(&node.id)?;
            if node.label.trim().is_empty()
                || !text(&node.label, 100)
                || !text(&node.description, 500)
                || nodes.insert(node.id.as_str(), node.kind).is_some()
            {
                return Err(Error::Invalid(
                    "ノードの識別子・名称・説明を確認してください",
                ));
            }
        }
        let mut ids = BTreeSet::new();
        let mut relations = BTreeSet::new();
        let mut verified = BTreeMap::new();
        let mut refs = 0;
        for edge in &input.edges {
            slug(&edge.id)?;
            let from = nodes.get(edge.from.as_str()).copied();
            let to = nodes.get(edge.to.as_str()).copied();
            if edge.from == edge.to
                || !from
                    .zip(to)
                    .is_some_and(|(from, to)| valid_relation(edge.relation, from, to))
                || !ids.insert(edge.id.as_str())
                || !relations.insert((&edge.from, &edge.to, edge.relation))
                || !text(&edge.reason, 500)
                || edge.evidence.len() > 8
            {
                return Err(Error::Invalid(
                    "関係の方向・型・重複・入力値を確認してください",
                ));
            }
            match edge.status {
                RelationStatus::Observed
                    if edge.evidence.is_empty() || edge.relation == Relation::Contradicts =>
                {
                    return Err(Error::Invalid(
                        "出典ありの関係には根拠が必要です。不一致は別の状態で記録してください",
                    ));
                }
                RelationStatus::Candidate
                | RelationStatus::Unresolved
                | RelationStatus::Conflict
                    if edge.reason.trim().is_empty() =>
                {
                    return Err(Error::Invalid("候補・未確認・不一致には理由が必要です"));
                }
                _ => {}
            }
            refs += edge.evidence.len();
            if refs > MAX_REFS {
                return Err(Error::Invalid("根拠件数の上限を超えています"));
            }
            let mut seen = BTreeSet::new();
            let mut sides = BTreeSet::new();
            for proof in &edge.evidence {
                hash_id(&proof.evidence_id)?;
                if !seen.insert(proof.evidence_id.as_str()) {
                    return Err(Error::Invalid("同じ根拠は一つの関係に重複登録できません"));
                }
                sides.insert(proof.side);
                let key = (proof.source_id.as_str(), proof.start_line, proof.end_line);
                let evidence_id = match verified.entry(key) {
                    std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                    std::collections::btree_map::Entry::Vacant(entry) => {
                        let proof = self
                            .evidence(
                                project,
                                &current.snapshot_id,
                                ReadRequest {
                                    source_id: proof.source_id.clone(),
                                    start_line: proof.start_line,
                                    end_line: proof.end_line,
                                },
                            )
                            .map_err(|err| match err {
                                Error::Missing => {
                                    Error::Invalid("この Run の固定版に根拠がありません")
                                }
                                other => other,
                            })?;
                        entry.insert(proof.evidence_id)
                    }
                };
                if evidence_id != &proof.evidence_id {
                    return Err(Error::Invalid("Evidence ID が固定版の原文と一致しません"));
                }
            }
            if edge.status == RelationStatus::Conflict
                && (!sides.contains(&EvidenceSide::Business)
                    || !sides.contains(&EvidenceSide::Implementation))
            {
                return Err(Error::Invalid(
                    "不一致には業務側と実装側それぞれの根拠が必要です",
                ));
            }
        }
        let graph = Graph {
            run_id: current.run_id,
            snapshot_id: current.snapshot_id,
            revision: current.revision + 1,
            nodes: input.nodes,
            edges: input.edges,
        };
        write_json(
            &self
                .project(project)?
                .join("business-graph")
                .join(run_id)
                .join(format!("{}.json", graph.revision)),
            &graph,
        )?;
        Ok(graph)
    }

    pub fn query_graph(
        &self,
        project: &str,
        run_id: &str,
        input: GraphQuery,
    ) -> Result<GraphResult> {
        let graph = self.graph(project, run_id)?;
        let depth = input.depth.unwrap_or(1);
        let limit = input.limit.unwrap_or(30);
        let needle = input.query.as_deref().unwrap_or("").trim().to_lowercase();
        let filters = input.relation_types.as_deref().unwrap_or_default();
        if depth > 4 || !(1..=80).contains(&limit) || !text(&needle, 100) || filters.len() > 6 {
            return Err(Error::Invalid("グラフの検索範囲が上限を超えています"));
        }
        let mut seeds = VecDeque::new();
        if let Some(id) = &input.node_id {
            slug(id)?;
            if !graph.nodes.iter().any(|n| &n.id == id) {
                return Err(Error::Missing);
            }
            seeds.push_back((id.as_str(), 0));
        } else {
            for node in &graph.nodes {
                if needle.is_empty()
                    || node.label.to_lowercase().contains(&needle)
                    || node.id.to_lowercase().contains(&needle)
                    || node.description.to_lowercase().contains(&needle)
                {
                    seeds.push_back((node.id.as_str(), 0));
                }
            }
        }

        let edges: Vec<_> = graph
            .edges
            .iter()
            .filter(|edge| filters.is_empty() || filters.contains(&edge.relation))
            .collect();
        let mut seen = BTreeSet::new();
        let mut truncated = false;
        while let Some((node, hops)) = seeds.pop_front() {
            if seen.contains(node) {
                continue;
            }
            if seen.len() == limit {
                truncated = true;
                break;
            }
            seen.insert(node);
            if hops < depth {
                for edge in &edges {
                    if edge.from == node {
                        seeds.push_back((&edge.to, hops + 1));
                    } else if edge.to == node {
                        seeds.push_back((&edge.from, hops + 1));
                    }
                }
            }
        }
        let nodes = graph
            .nodes
            .iter()
            .filter(|n| seen.contains(n.id.as_str()))
            .cloned()
            .collect();
        let edges: Vec<_> = edges
            .into_iter()
            .filter(|e| seen.contains(e.from.as_str()) && seen.contains(e.to.as_str()))
            .cloned()
            .collect();
        let gaps = edges
            .iter()
            .filter(|edge| edge.status != RelationStatus::Observed)
            .map(|edge| edge.id.clone())
            .collect();
        Ok(GraphResult {
            run_id: graph.run_id,
            snapshot_id: graph.snapshot_id,
            revision: graph.revision,
            nodes,
            edges,
            gaps,
            truncated,
        })
    }
}
