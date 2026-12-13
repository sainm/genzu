use crate::{Error, ReadRequest, Repository, Result, digest, hash_id, read_json, slug, write_json};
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub statement_refs: Vec<GraphStatementRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub structure_candidate_id: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, Eq, PartialEq, Ord, PartialOrd)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GraphStatementRef {
    pub draft_id: String,
    pub statement_id: String,
    pub workflow_revision: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImportStructureCandidate {
    pub expected_revision: u64,
    pub candidate_id: String,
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
        hash_id(run_id)?;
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
        self.graph_at(project, run_id, revision)
    }

    pub fn graph_at(&self, project: &str, run_id: &str, revision: u64) -> Result<Graph> {
        let run = self.run(project, run_id)?;
        if revision > MAX_REVISIONS {
            return Err(Error::Missing);
        }
        if revision == 0 {
            return Ok(Graph {
                run_id: run_id.into(),
                snapshot_id: run.input.snapshot_id,
                revision,
                nodes: Vec::new(),
                edges: Vec::new(),
            });
        }
        let dir = self.project(project)?.join("business-graph").join(run_id);
        let saved: Graph = read_json(&dir.join(format!("{revision}.json")))?;
        if saved.run_id != run_id
            || saved.snapshot_id != run.input.snapshot_id
            || saved.revision != revision
        {
            return Err(Error::Unavailable);
        }
        Ok(saved)
    }

    pub fn graph_export(&self, project: &str, run_id: &str, revision: u64) -> Result<Vec<u8>> {
        if revision == 0 {
            return Err(Error::Invalid("保存したグラフ改訂を指定してください"));
        }
        let graph = self.graph_at(project, run_id, revision)?;
        serde_json::to_vec_pretty(&graph).map_err(|_| Error::Unavailable)
    }

    pub fn import_structure_candidate(
        &self,
        project: &str,
        run_id: &str,
        input: ImportStructureCandidate,
    ) -> Result<Graph> {
        hash_id(&input.candidate_id)?;
        let mut graph = self.graph(project, run_id)?;
        if graph.revision != input.expected_revision {
            return Err(Error::Conflict);
        }
        let index = self.structure_index(project, run_id, true)?;
        let candidate = index
            .links
            .iter()
            .find(|l| l.candidate_id == input.candidate_id && l.status == "candidate")
            .ok_or(Error::Missing)?;
        let edge_id = digest(format!(
            "genzu.graph.candidate.v1\0{}",
            candidate.candidate_id
        ));
        if graph.edges.iter().any(|e| e.id == edge_id) {
            return Ok(graph);
        }
        let mut proof = Vec::new();
        let mut endpoints = Vec::new();
        for anchor_id in [&candidate.from_anchor_id, &candidate.to_anchor_id] {
            let anchor = index
                .anchors
                .iter()
                .find(|a| &a.anchor_id == anchor_id)
                .ok_or(Error::Unavailable)?;
            let quote = self.evidence(
                project,
                &graph.snapshot_id,
                ReadRequest {
                    source_id: anchor.source_id.clone(),
                    start_line: anchor.start_line,
                    end_line: anchor.end_line,
                },
            )?;
            if !proof
                .iter()
                .any(|p: &GraphEvidence| p.evidence_id == quote.evidence_id)
            {
                proof.push(GraphEvidence {
                    evidence_id: quote.evidence_id,
                    source_id: anchor.source_id.clone(),
                    start_line: anchor.start_line,
                    end_line: anchor.end_line,
                    side: EvidenceSide::Implementation,
                });
            }
            let id = digest(format!("genzu.graph.anchor.v1\0{}", anchor.anchor_id));
            if !graph.nodes.iter().any(|n| n.id == id) {
                let label = anchor
                    .value
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(&anchor.relative_path);
                graph.nodes.push(GraphNode {
                    id: id.clone(),
                    kind: NodeKind::Implementation,
                    label: label
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(100)
                        .collect(),
                    description: format!(
                        "{}:{}–{}",
                        anchor.relative_path, anchor.start_line, anchor.end_line
                    )
                    .chars()
                    .take(500)
                    .collect(),
                });
            }
            endpoints.push(id);
        }
        graph.edges.push(GraphEdge {
            id: edge_id,
            from: endpoints[0].clone(),
            to: endpoints[1].clone(),
            relation: Relation::References,
            status: RelationStatus::Candidate,
            reason: format!(
                "構造索引の候補（{}）。原文比較による確認が必要です。",
                candidate.kind
            ),
            evidence: proof,
            statement_refs: Vec::new(),
            structure_candidate_id: Some(input.candidate_id),
        });
        self.save_graph_impl(
            project,
            run_id,
            SaveGraph {
                expected_revision: graph.revision,
                nodes: graph.nodes,
                edges: graph.edges,
            },
            true,
        )
    }

    pub fn save_graph(&self, project: &str, run_id: &str, input: SaveGraph) -> Result<Graph> {
        self.save_graph_impl(project, run_id, input, false)
    }

    fn save_graph_impl(
        &self,
        project: &str,
        run_id: &str,
        input: SaveGraph,
        importing: bool,
    ) -> Result<Graph> {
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
        let scoped_files: BTreeMap<_, _> = self
            .run_snapshot(project, run_id)?
            .files
            .into_iter()
            .map(|f| (f.source_id.clone(), f))
            .collect();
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
        let mut workflow_revisions = BTreeMap::new();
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
                            .evidence_file(
                                project,
                                &current.snapshot_id,
                                scoped_files
                                    .get(&proof.source_id)
                                    .ok_or(Error::Invalid("この Run の対象資料に根拠がありません"))?
                                    .clone(),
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
            if let Some(id) = &edge.structure_candidate_id {
                hash_id(id)?;
                if edge.status == RelationStatus::Observed
                    && (edge.reason.trim().is_empty()
                        || current.edges.iter().any(|prior| {
                            prior.id == edge.id
                                && prior.status != RelationStatus::Observed
                                && prior.reason.trim() == edge.reason.trim()
                        }))
                {
                    return Err(Error::Invalid("構造候補を照合した内容を記録してください"));
                }
                if !importing
                    && !current.edges.iter().any(|prior| {
                        prior.id == edge.id
                            && prior.structure_candidate_id.as_ref() == Some(id)
                            && prior.from == edge.from
                            && prior.to == edge.to
                            && prior.relation == edge.relation
                            && from == Some(NodeKind::Implementation)
                            && to == Some(NodeKind::Implementation)
                            && prior
                                .evidence
                                .iter()
                                .all(|proof| edge.evidence.contains(proof))
                    })
                {
                    return Err(Error::Invalid(
                        "構造候補の由来・両端・根拠は専用取込のまま保持してください",
                    ));
                }
            } else if current
                .edges
                .iter()
                .any(|prior| prior.id == edge.id && prior.structure_candidate_id.is_some())
            {
                return Err(Error::Invalid("構造候補の由来は削除できません"));
            }
            if edge.statement_refs.len() > 8
                || (!edge.statement_refs.is_empty() && edge.status != RelationStatus::Observed)
            {
                return Err(Error::Invalid(
                    "設計記述との関連は根拠ありの関係に最大8件までです",
                ));
            }
            let mut seen_statements = BTreeSet::new();
            for reference in &edge.statement_refs {
                hash_id(&reference.draft_id)?;
                slug(&reference.statement_id)?;
                if !seen_statements.insert(reference) {
                    return Err(Error::Invalid("設計記述の関連が重複しています"));
                }
                let workflow = match workflow_revisions.entry(reference.workflow_revision) {
                    std::collections::btree_map::Entry::Occupied(e) => e.into_mut(),
                    std::collections::btree_map::Entry::Vacant(e) => {
                        e.insert(self.workflow_at(project, run_id, reference.workflow_revision)?)
                    }
                };
                let statement = workflow
                    .draft
                    .as_ref()
                    .filter(|d| d.draft_id == reference.draft_id)
                    .and_then(|d| d.statements.iter().find(|s| s.id == reference.statement_id))
                    .ok_or(Error::Invalid("指定した改訂に設計記述が存在しません"))?;
                if !statement
                    .source_refs
                    .iter()
                    .any(|r| seen.contains(r.evidence_id.as_str()))
                {
                    return Err(Error::Invalid(
                        "設計記述と関係に共通する固定版の根拠が必要です",
                    ));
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
        // A legacy Run may have acquired a narrower scope after the Graph
        // was saved. Keep the editable original, but do not return mixed
        // conclusions (or silently omit their evidence) to an investigator.
        if graph.edges.iter().any(|e| !e.evidence.is_empty()) {
            let sources: BTreeSet<_> = self
                .run_snapshot(project, run_id)?
                .files
                .into_iter()
                .map(|f| f.source_id)
                .collect();
            if graph
                .edges
                .iter()
                .flat_map(|e| &e.evidence)
                .any(|e| !sources.contains(&e.source_id))
            {
                return Err(Error::Invalid(
                    "対象外の根拠があります。Web でグラフを確認してください",
                ));
            }
        }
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
