//! Static candidates grouped by the frozen source set, module and processing layer.
//! Never copy review decisions, execute project code or send code to a model.
mod java;
mod tasks;
use super::{Error, FileMeta, Repository, Result, workflow::Workflow};
use java::{Fact, Parsed};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap as Map, BTreeSet as Set, VecDeque},
    sync::{Arc, Mutex},
    time::SystemTime,
};

#[derive(Default, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Query {
    /// modules, logic, changes, dependencies or tasks
    pub view: Option<String>,
    pub base_run_id: Option<String>,
    pub expected_revision: Option<u64>,
    pub offset: Option<usize>,
    pub module: Option<String>,
    pub layer: Option<String>,
    pub source_id: Option<String>,
    pub statement_id: Option<String>,
    pub search: Option<String>,
}

pub(crate) type Cache = Arc<Mutex<VecDeque<Arc<Index>>>>;
struct Node {
    f: FileMeta,
    module: String,
    layer: &'static str,
    parsed: Arc<Parsed>,
    extra: Vec<Fact>,
    deps: Map<String, &'static str>,
}
impl Node {
    fn facts(&self) -> impl Iterator<Item = &Fact> {
        self.parsed.facts.iter().chain(&self.extra)
    }
    fn path(&self) -> String {
        format!("{}/{}", self.f.source_set_id, self.f.relative_path)
    }
}
pub(crate) struct Index {
    project: String,
    snapshot: String,
    scope: Vec<String>,
    stamps: Vec<(u64, SystemTime)>,
    nodes: Map<String, Node>,
    // None is a pre-receipt version: absence from the index is not proof
    // of absence from that import. Keep only the Run's own group/path keys.
    excluded_paths: Option<Set<String>>,
    partial: bool,
    ambiguous: usize,
    parsed: usize,
    reused: usize,
}
fn layer(path: &str) -> &'static str {
    let p = path.to_ascii_lowercase();
    if [".jsp", ".html", ".vue", ".tsx"]
        .iter()
        .any(|s| p.ends_with(s))
    {
        "画面"
    } else if ["controller.java", "action.java", "resource.java"]
        .iter()
        .any(|s| p.ends_with(s))
    {
        "受付"
    } else if [
        "mapper.java",
        "repository.java",
        "dao.java",
        "dbaccess.java",
        ".sql",
    ]
    .iter()
    .any(|s| p.ends_with(s))
        || (p.ends_with(".xml") && p.contains("mapper"))
    {
        "データアクセス"
    } else if p.ends_with(".java") {
        "業務処理・共通"
    } else {
        "設定・資料"
    }
}
fn add_edge(index: &mut Index, from: &str, to: &str, kind: &'static str, count: &mut usize) {
    if from == to || !index.nodes.contains_key(to) {
        return;
    }
    if *count >= 180_000 {
        index.partial = true;
        return;
    }
    if let Some(node) = index.nodes.get_mut(from)
        && node.deps.insert(to.to_owned(), kind).is_none()
    {
        *count += 1;
    }
}
impl Repository {
    fn logic_index(&self, p: &str, id: &str, previous: Option<&Index>) -> Result<Arc<Index>> {
        let run = self.run(p, id)?;
        let mut snap = self.snapshot(p, &run.input.snapshot_id)?;
        let mut scope: Vec<String> = match self.run_source_sets(p, id)? {
            Some(selected) => selected.into_iter().collect(),
            None => snap.files.iter().map(|f| f.source_set_id.clone()).collect(),
        };
        scope.sort();
        scope.dedup();
        if previous.is_some_and(|s| s.scope != scope) {
            return Err(Error::Invalid("同じ資料群を指定した調査を選択してください"));
        }
        snap.files
            .retain(|f| scope.binary_search(&f.source_set_id).is_ok());
        let dir = self.project(p)?.join("blobs");
        let stamps = snap
            .files
            .iter()
            .map(|f| {
                let m =
                    std::fs::metadata(dir.join(&f.content_hash)).map_err(|_| Error::Unavailable)?;
                Ok((m.len(), m.modified().map_err(|_| Error::Unavailable)?))
            })
            .collect::<Result<Vec<_>>>()?;
        let mut cache = self.logic_cache.lock().map_err(|_| Error::Unavailable)?;
        if let Some(i) = cache.iter().position(|s| {
            s.project == p
                && s.snapshot == snap.snapshot_id
                && s.scope == scope
                && s.stamps == stamps
        }) {
            let found = cache.remove(i).ok_or(Error::Unavailable)?;
            cache.push_front(found.clone());
            return Ok(found);
        }
        // Opening the current version before selecting a base may also reuse
        // the last complete parse in this process, never another project's scope.
        let previous = previous.or_else(|| {
            cache
                .iter()
                .find(|s| s.project == p && s.scope == scope && !s.partial)
                .map(Arc::as_ref)
        });
        let structure = self.structure_index(p, id, false)?;
        let excluded_paths = snap.excluded.map(|files| {
            files
                .into_iter()
                .filter(|f| scope.binary_search(&f.source_set_id).is_ok())
                .map(|f| format!("{}/{}", f.source_set_id, f.relative_path))
                .collect::<Set<_>>()
        });
        let partial = structure.truncated
            || structure.unavailable_count != 0
            || excluded_paths
                .as_ref()
                .is_none_or(|paths| !paths.is_empty());
        let mut index = Index {
            project: p.into(),
            snapshot: snap.snapshot_id,
            scope,
            stamps,
            nodes: Map::new(),
            excluded_paths,
            partial,
            ambiguous: 0,
            parsed: 0,
            reused: 0,
        };
        let mut modules = crate::project_profile::module_paths(&snap.files);
        let mut types: Map<(String, String), Vec<String>> = Map::new();
        let mut fact_count = 0;
        for f in snap.files {
            let parsed = if !f.relative_path.ends_with(".java") {
                Arc::new(Parsed::default())
            } else if fact_count >= 100_000 {
                index.partial = true;
                Arc::new(Parsed::default())
            } else if let Some(prev) =
                previous
                    .and_then(|s| s.nodes.get(&f.source_id))
                    .filter(|old| {
                        old.f.content_hash == f.content_hash
                            && !old.parsed.partial
                            && !previous.is_some_and(|s| s.partial)
                    })
            {
                index.reused += 1;
                prev.parsed.clone()
            } else {
                index.parsed += 1;
                Arc::new(
                    java::parse(&self.content(p, &f)?).unwrap_or_else(|| Parsed {
                        partial: true,
                        ..Default::default()
                    }),
                )
            };
            index.partial |= parsed.partial;
            fact_count += parsed.facts.len();
            index.partial |= fact_count > 100_000;
            for name in &parsed.types {
                types
                    .entry((f.source_set_id.clone(), name.clone()))
                    .or_default()
                    .push(f.source_id.clone());
            }
            let module = modules.remove(&f.source_id).ok_or(Error::Unavailable)?;
            index.nodes.insert(
                f.source_id.clone(),
                Node {
                    module,
                    layer: layer(&f.relative_path),
                    f,
                    parsed,
                    extra: vec![],
                    deps: Map::new(),
                },
            );
        }
        let mut count = 0;
        for (id, node) in &mut index.nodes {
            for name in &node.parsed.uses {
                if let Some(candidates) = types.get(&(node.f.source_set_id.clone(), name.clone())) {
                    if let [target] = candidates.as_slice() {
                        if target != id && count < 180_000 {
                            node.deps.insert(target.clone(), "java_type");
                            count += 1;
                        } else if count >= 180_000 {
                            index.partial = true;
                        }
                    } else {
                        index.ambiguous += 1;
                    }
                }
            }
        }
        let mut sources = Map::new();
        for a in &structure.anchors {
            let Some(n) = index.nodes.get_mut(&a.source_id) else {
                continue;
            };
            sources.insert(&a.anchor_id, &a.source_id);
            let kind = match a.kind {
                _ if a.access.is_some() => a.access.unwrap_or("data"),
                "spring_jdbc_sql"
                | "mybatis_table"
                | "mybatis_fragment_table"
                | "mybatis_annotation_table"
                | "jpa_table"
                | "jpa_native_table"
                | "jpa_jpql"
                | "sql_create_table"
                | "mybatis_statement"
                | "jpa_query" => "data",
                "java_batch_entry"
                | "spring_route_entry"
                | "jsp_struts_action"
                | "struts_named_action"
                | "struts_action"
                | "jsp_form_action"
                | "spring_get"
                | "spring_post"
                | "spring_request"
                | "spring_composed_route"
                | "spring_put"
                | "spring_patch"
                | "spring_delete" => "entry",
                _ => continue,
            };
            if fact_count >= 100_000 {
                index.partial = true;
                continue;
            }
            n.extra.push(Fact {
                kind: kind.into(),
                start_line: a.start_line,
                end_line: a.end_line,
                condition: a.kind.into(),
                action: a.value.as_deref().unwrap_or("要確認").into(),
            });
            fact_count += 1;
        }
        for e in &structure.links {
            if let (Some(from), Some(to)) =
                (sources.get(&e.from_anchor_id), sources.get(&e.to_anchor_id))
            {
                add_edge(&mut index, from, to, e.kind, &mut count);
            }
        }
        let index = Arc::new(index);
        cache.push_front(index.clone());
        cache.truncate(2);
        Ok(index)
    }
    pub(crate) fn impact(&self, p: &str, id: &str, base: Option<&str>) -> Result<Impact> {
        let old = if let Some(b) = base {
            let run = self.run(p, id)?;
            if id == b || run.case_id.is_none() || run.case_id != self.run(p, b)?.case_id {
                return Err(Error::Conflict);
            }
            Some(self.logic_index(p, b, None)?)
        } else {
            None
        };
        let new = self.logic_index(p, id, old.as_deref())?;
        let mut changes: Map<String, (&'static str, Option<String>)> = Map::new();
        if let Some(old) = &old {
            let mut reverse: Map<&String, Set<&String>> = Map::new();
            for idx in [&**old, &*new] {
                for (key, node) in &idx.nodes {
                    for dep in node.deps.keys() {
                        reverse.entry(dep).or_default().insert(key);
                    }
                }
            }
            for (key, node) in &new.nodes {
                let state = match old.nodes.get(key) {
                    None => match &old.excluded_paths {
                        None => "coverage_unknown",
                        Some(paths) if paths.contains(&node.path()) => "newly_indexed",
                        Some(_) => "added",
                    },
                    Some(o) if o.f.content_hash != node.f.content_hash => "modified",
                    Some(o) if o.deps != node.deps || o.module != node.module => "resolution",
                    _ => continue,
                };
                changes.insert(key.clone(), (state, None));
            }
            for (key, node) in &old.nodes {
                if new.nodes.contains_key(key) {
                    continue;
                }
                let state = match &new.excluded_paths {
                    None => "coverage_unknown",
                    Some(paths) if paths.contains(&node.path()) => "not_indexed",
                    Some(_) => "deleted",
                };
                changes.insert(key.clone(), (state, None));
            }
            let mut queue: VecDeque<_> = changes.keys().cloned().collect();
            while let Some(changed) = queue.pop_front() {
                if let Some(users) = reverse.get(&changed) {
                    for &caller in users {
                        if !changes.contains_key(caller) {
                            changes.insert(caller.clone(), ("dependent", Some(changed.clone())));
                            queue.push_back(caller.clone());
                        }
                    }
                }
            }
        }
        Ok(Impact { old, new, changes })
    }
}
pub(crate) struct Impact {
    old: Option<Arc<Index>>,
    new: Arc<Index>,
    pub changes: Map<String, (&'static str, Option<String>)>,
}
impl Impact {
    pub fn partial(&self) -> bool {
        self.old
            .iter()
            .chain(std::iter::once(&self.new))
            .any(|i| i.partial || i.ambiguous > 0)
    }
    fn node(&self, key: &str) -> Option<&Node> {
        self.new
            .nodes
            .get(key)
            .or_else(|| self.old.as_ref()?.nodes.get(key))
    }
}

const PAGE: usize = 20;
struct Page {
    offset: usize,
    matched: usize,
    items: Vec<Value>,
}
impl Page {
    fn push(&mut self, make: impl FnOnce() -> Value) {
        if (self.offset..self.offset + PAGE).contains(&self.matched) {
            self.items.push(make());
        }
        self.matched += 1;
    }
}
impl Repository {
    pub fn investigation(&self, p: &str, id: &str, q: Query) -> Result<Value> {
        let flow = self.workflow(p, id)?;
        if q.expected_revision.is_some_and(|r| r != flow.revision) {
            return Err(Error::Conflict);
        }
        let offset = q.offset.unwrap_or(0);
        let view = q.view.as_deref().unwrap_or("modules");
        let search = q.search.as_deref().unwrap_or("").trim().to_lowercase();
        if search.len() > 512
            || offset > 1_000_000
            || !matches!(
                view,
                "modules" | "logic" | "changes" | "dependencies" | "tasks"
            )
        {
            return Err(Error::Invalid("調査条件を確認してください"));
        }
        let delta = self.impact(p, id, q.base_run_id.as_deref())?;
        let base = q
            .base_run_id
            .as_ref()
            .map(|b| self.workflow(p, b))
            .transpose()?;
        let index = &delta.new;
        let mut page = Page {
            offset,
            matched: 0,
            items: vec![],
        };
        let mut groups = Map::<(&str, &str), [usize; 4]>::new();
        let mut kinds = Map::new();
        let mut links = 0;
        let mut total = 0;
        let matches = |key: &str, n: &Node| {
            q.layer.as_deref().is_none_or(|l| l == n.layer)
                && q.module.as_ref().is_none_or(|m| m == &n.module)
                && q.source_id.as_ref().is_none_or(|s| s == key)
        };
        for (key, n) in &index.nodes {
            let group = groups.entry((&n.module, n.layer)).or_default();
            group[0] += 1;
            group[2] += n.deps.len();
            links += n.deps.len();
            group[3] += usize::from(delta.changes.contains_key(key));
            let include = matches(key, n);
            let by_file =
                include && (search.is_empty() || n.path().to_lowercase().contains(&search));
            for f in n.facts() {
                group[1] += 1;
                total += 1;
                *kinds.entry(&f.kind).or_insert(0) += 1;
                if view == "logic"
                    && include
                    && (by_file
                        || f.condition.to_lowercase().contains(&search)
                        || f.action.to_lowercase().contains(&search)
                        || f.kind.contains(&search))
                {
                    page.push(||json!({"module":n.module,"layer":n.layer,"path":n.path(),"sourceId":key,"fact":f}));
                }
            }
            if view == "dependencies" && include {
                for (target, kind) in &n.deps {
                    let to = &index.nodes[target];
                    if by_file || to.path().to_lowercase().contains(&search) {
                        page.push(||json!({"sourceId":key,"path":n.path(),"targetId":target,"target":to.path(),"kind":kind,"module":n.module}));
                    }
                }
            }
        }
        if view == "modules" {
            for ((module, layer), [files, facts, relations, affected]) in &groups {
                if (search.is_empty()
                    || module.to_lowercase().contains(&search)
                    || layer.contains(&search))
                    && q.module.as_deref().is_none_or(|m| m == *module)
                {
                    page.push(||json!({"module":module,"layer":layer,"files":files,"facts":facts,"relations":relations,"affected":affected}));
                }
            }
        }
        let mut change_counts = Map::new();
        for (key, (kind, cause)) in &delta.changes {
            *change_counts.entry(*kind).or_insert(0) += 1;
            let n = delta.node(key).ok_or(Error::Unavailable)?;
            if view == "changes" && matches(key, n) && n.path().to_lowercase().contains(&search) {
                page.push(|| {
                    json!({"sourceId":key,"path":n.path(),"module":n.module,"kind":kind,
                    "via":cause.as_ref().and_then(|k|delta.node(k)).map(Node::path)})
                });
            }
        }
        if view == "tasks" {
            tasks::diagnose(index, &flow, &q, &search, &mut page);
        }
        let next = offset + page.items.len();
        if offset > page.matched {
            return Err(Error::Invalid("該当する調査ページがありません"));
        }
        Ok(
            json!({"runId":id,"snapshotId":flow.snapshot_id,"revision":flow.revision,
            "baseRevision":base.as_ref().map(|b|b.revision),"baseReady":base.is_some_and(|b|matches!(b.state,crate::workflow::State::Reviewed|crate::workflow::State::ReviewReady)&&b.draft.is_some_and(|d|d.origin==crate::workflow::Origin::Generated)),
            "baseRunId":q.base_run_id,"view":view,"items":page.items,"matched":page.matched,
            "nextOffset":(next<page.matched).then_some(next),"files":index.nodes.len(),"facts":total,
            "modules":groups.keys().map(|k|k.0).collect::<Set<_>>().len(),"kinds":kinds,"dependencies":links,
            "changes":change_counts,"affected":delta.changes.len(),"ambiguous":index.ambiguous,
            "partial":delta.partial(),"parsedJava":index.parsed,"reusedJava":index.reused,
            "hasDraft":flow.draft.is_some()}),
        )
    }
}
