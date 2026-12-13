//! Bounded, read-only declaration inventory. No parser execution, build, network or code evaluation.
use super::{Error, FileMeta, MAX_LINES, Repository, Result, digest};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

mod persistence;
pub(crate) mod spring_trace;

// The transport budget is independent of the scan and the ambiguity check.
const PAGE_ANCHORS: usize = 600;
const PAGE_LINKS: usize = 350;
const MAX_ANCHORS: usize = 100_000;
const MAX_LINKS: usize = 150_000;
#[derive(Default, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StructureQuery {
    /// Zero-based page. Continue until nextPage is null.
    pub page: Option<usize>,
    /// Anchors per page (1–600). Links and gaps each use at most 350.
    pub page_size: Option<usize>,
    /// Search source set, path, declaration, or associated name across the full inventory.
    pub search: Option<String>,
    pub profile: Option<String>,
    /// Include bounded predecessor/successor links for the current page's paths.
    /// Context is supplemental; do not count it in the paged result.
    pub with_paths: Option<bool>,
}
#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Paging {
    page: usize,
    page_size: usize,
    page_count: usize,
    next_page: Option<usize>,
    matched_anchors: usize,
    matched_links: usize,
    matched_gaps: usize,
    analysis_truncated: bool,
    context_anchors: Vec<Anchor>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    context_links: Vec<Link>,
}
pub(super) type Cache = Arc<Mutex<Option<CachedIndex>>>;
pub(super) struct CachedIndex {
    project: String,
    scope_hash: String,
    stamps: Vec<(u64, SystemTime)>,
    index: Arc<Structure>,
}

const MAX_UNAVAILABLE: usize = 50;
const MAX_TOKEN: usize = 240;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Structure {
    #[serde(flatten)]
    paging: Paging,
    #[serde(skip)]
    anchor_positions: BTreeMap<String, usize>,
    #[serde(skip)]
    trace_links: BTreeSet<String>,
    run_id: String,
    snapshot_id: String,
    inventory_version: &'static str,
    indexed_count: usize,
    excluded_count: Option<usize>,
    scanned_count: usize,
    unsupported_count: usize,
    pub(crate) unavailable_count: usize,
    unavailable: Vec<Unavailable>,
    profiles: BTreeMap<&'static str, usize>,
    detected_anchors: usize,
    pub anchors: Vec<Anchor>,
    pub links: Vec<Link>,
    gaps: Vec<Gap>,
    pub(crate) truncated: bool,
    link_candidates_partial: bool,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Unavailable {
    source_id: String,
    source_set_id: String,
    relative_path: String,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Anchor {
    pub anchor_id: String,
    pub source_id: String,
    pub source_set_id: String,
    pub relative_path: String,
    pub start_line: usize,
    pub end_line: usize,
    pub profile: &'static str,
    pub kind: &'static str,
    pub value: Option<String>,
    pub related_value: Option<String>,
    pub status: &'static str,
    /// A literal SQL operation on this target, not an observed runtime effect.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub access: Option<&'static str>,
    pub note: Option<&'static str>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Link {
    pub candidate_id: String,
    pub from_anchor_id: String,
    pub to_anchor_id: String,
    pub kind: &'static str,
    pub status: &'static str,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Gap {
    anchor_id: String,
    kind: &'static str,
    reason: &'static str,
}

struct Match {
    first: usize,
    last: usize,
    kind: &'static str,
    value: Option<String>,
    related_value: Option<String>,
    note: Option<&'static str>,
}

impl Repository {
    pub fn structure(&self, project: &str, run_id: &str) -> Result<Structure> {
        self.structure_page(project, run_id, StructureQuery::default())
    }
    pub fn structure_page(
        &self,
        project: &str,
        run_id: &str,
        q: StructureQuery,
    ) -> Result<Structure> {
        if !(1..=PAGE_ANCHORS).contains(&q.page_size.unwrap_or(PAGE_ANCHORS))
            || q.search.as_ref().is_some_and(|s| s.len() > 512)
            || q.profile.as_ref().is_some_and(|s| s.len() > 64)
        {
            return Err(Error::Invalid("取得件数または検索条件が範囲外です"));
        }
        let index = self.structure_index(project, run_id, false)?;
        index.page(q)
    }

    // One immutable run at a time per process. Never trust a page or the cache for
    // a graph mutation. Coalesce scans and invalidate changed or missing blobs.
    pub(crate) fn structure_index(
        &self,
        project: &str,
        run_id: &str,
        verify: bool,
    ) -> Result<Arc<Structure>> {
        let s = self.run_snapshot(project, run_id)?;
        let scope_hash = s.manifest_hash()?;
        let dir = self.project(project)?.join("blobs");
        let mut cache = self
            .structure_cache
            .lock()
            .map_err(|_| Error::Unavailable)?;
        let stamps = s
            .files
            .iter()
            .map(|f| {
                let meta = std::fs::metadata(dir.join(&f.content_hash)).ok()?;
                Some((meta.len(), meta.modified().ok()?))
            })
            .collect::<Option<Vec<_>>>();
        if !verify
            && let Some(c) = cache.as_ref()
            && c.project == project
            && c.index.run_id == run_id
            && c.index.snapshot_id == s.snapshot_id
            // A legacy Run can acquire a narrower scope after an initial scan.
            // Even when only exclusions were removed, coverage must be recomputed.
            && c.scope_hash == scope_hash
            && stamps.as_ref() == Some(&c.stamps)
        {
            return Ok(c.index.clone());
        }
        *cache = None;
        let mut inventory = Structure {
            paging: Paging::default(),
            anchor_positions: BTreeMap::new(),
            trace_links: BTreeSet::new(),
            run_id: run_id.to_owned(),
            snapshot_id: s.snapshot_id,
            inventory_version: "literal-declarations-v6",
            indexed_count: s.files.len(),
            excluded_count: s.excluded.as_ref().map(Vec::len),
            scanned_count: 0,
            unsupported_count: 0,
            unavailable_count: 0,
            unavailable: Vec::new(),
            profiles: BTreeMap::new(),
            detected_anchors: 0,
            anchors: Vec::new(),
            links: Vec::new(),
            gaps: Vec::new(),
            truncated: false,
            link_candidates_partial: false,
        };
        // Struts, HTTP and batch entry points do not depend on a view engine.
        let mut trace = spring_trace::Trace::default();
        for file in s.files {
            let Some(profile) = profile(&file.relative_path).or_else(|| {
                file.relative_path
                    .to_ascii_lowercase()
                    .ends_with(".xml")
                    .then_some("mybatis")
            }) else {
                inventory.unsupported_count += 1;
                continue;
            };
            let contents = match self.content(project, &file) {
                Ok(x) => x,
                Err(Error::Unavailable | Error::Missing) => {
                    inventory.unavailable_count += 1;
                    if inventory.unavailable.len() < MAX_UNAVAILABLE {
                        inventory.unavailable.push(Unavailable {
                            source_id: file.source_id,
                            source_set_id: file.source_set_id,
                            relative_path: file.relative_path,
                        });
                    }
                    continue;
                }
                Err(error) => return Err(error),
            };
            if profile == "mybatis" && !persistence::xml(&mut inventory, &file, &contents) {
                inventory.unsupported_count += 1;
                continue;
            }
            inventory.scanned_count += 1;
            *inventory.profiles.entry(profile).or_default() += 1;
            scan(profile, &contents, |m| inventory.push(profile, &file, m));
            trace.add(profile, &file, &contents);
            if profile == "spring" {
                let count = inventory.anchors.len();
                persistence::java(&mut inventory, &file, &contents);
                let jpa = inventory.anchors[count..]
                    .iter()
                    .any(|a| a.kind == "jpa_entity");
                java_context(&file.relative_path, &contents, &mut |m| {
                    if jpa && m.kind == "orm_table" {
                        return;
                    }
                    inventory.push(profile, &file, m)
                });
            }
        }
        inventory.finish();
        trace.finish(&mut inventory);
        persistence::connect(&mut inventory);
        inventory.trace_links.clear();
        inventory.anchor_positions = inventory
            .anchors
            .iter()
            .enumerate()
            .map(|(i, a)| (a.anchor_id.clone(), i))
            .collect();
        let index = Arc::new(inventory);
        if let Some(stamps) = stamps
            && index.unavailable_count == 0
        {
            *cache = Some(CachedIndex {
                project: project.to_owned(),
                scope_hash,
                stamps,
                index: index.clone(),
            });
        }
        Ok(index)
    }
}

impl Structure {
    fn page(&self, q: StructureQuery) -> Result<Structure> {
        let page = q.page.unwrap_or(0);
        let size = q.page_size.unwrap_or(PAGE_ANCHORS);
        let per_links = size.min(PAGE_LINKS);
        let needle = q.search.unwrap_or_default().trim().to_lowercase();
        let profile = q.profile.unwrap_or_default();
        let all = needle.is_empty() && profile.is_empty();
        let mut hits = BTreeSet::new();
        let mut anchors = Vec::new();
        let mut links = Vec::new();
        let mut gaps = Vec::new();
        let mut paging = Paging {
            page,
            page_size: size,
            analysis_truncated: self.truncated,
            ..Default::default()
        };
        for a in &self.anchors {
            if !profile.is_empty() && a.profile != profile {
                continue;
            }
            if !needle.is_empty()
                && ![
                    a.source_set_id.as_str(),
                    &a.relative_path,
                    a.value.as_deref().unwrap_or(""),
                    a.related_value.as_deref().unwrap_or(""),
                ]
                .iter()
                .any(|v| v.to_lowercase().contains(&needle))
            {
                continue;
            }
            if !all {
                hits.insert(a.anchor_id.as_str());
            }
            if paging.matched_anchors / size == page {
                anchors.push(a.clone());
            }
            paging.matched_anchors += 1;
        }
        let matches = |id: &str| all || hits.contains(id);
        for l in &self.links {
            if !matches(&l.from_anchor_id) && !matches(&l.to_anchor_id) {
                continue;
            }
            if paging.matched_links / per_links == page {
                links.push(l.clone());
            }
            paging.matched_links += 1;
        }
        for g in &self.gaps {
            if !matches(&g.anchor_id) {
                continue;
            }
            if paging.matched_gaps / per_links == page {
                gaps.push(g.clone());
            }
            paging.matched_gaps += 1;
        }
        paging.page_count = 1
            .max(paging.matched_anchors.div_ceil(size))
            .max(paging.matched_links.div_ceil(per_links))
            .max(paging.matched_gaps.div_ceil(per_links));
        if page >= paging.page_count {
            return Err(Error::Invalid("指定したページは存在しません"));
        }
        paging.next_page = (page + 1 < paging.page_count).then_some(page + 1);
        if q.with_paths == Some(true) && !links.is_empty() && links.len() < self.links.len() {
            paging.context_links = self.path_context(&links);
        }
        // Supplemental endpoints are not part of the cursor stream. Every edge
        // remains inspectable even when its endpoints occur on different pages.
        let mut seen: BTreeSet<&str> = anchors.iter().map(|a| a.anchor_id.as_str()).collect();
        for id in links
            .iter()
            .chain(&paging.context_links)
            .flat_map(|l| [&l.from_anchor_id, &l.to_anchor_id])
            .chain(gaps.iter().map(|g| &g.anchor_id))
        {
            if seen.insert(id)
                && let Some(&pos) = self.anchor_positions.get(id)
            {
                paging.context_anchors.push(self.anchors[pos].clone());
            }
        }
        Ok(Structure {
            run_id: self.run_id.clone(),
            snapshot_id: self.snapshot_id.clone(),
            inventory_version: self.inventory_version,
            indexed_count: self.indexed_count,
            excluded_count: self.excluded_count,
            scanned_count: self.scanned_count,
            unsupported_count: self.unsupported_count,
            unavailable_count: self.unavailable_count,
            unavailable: self.unavailable.clone(),
            profiles: self.profiles.clone(),
            detected_anchors: self.detected_anchors,
            truncated: self.truncated || paging.page_count > 1,
            link_candidates_partial: self.link_candidates_partial,
            paging,
            anchors,
            links,
            gaps,
            anchor_positions: BTreeMap::new(),
            trace_links: BTreeSet::new(),
        })
    }

    // Follow each direction separately. Walking an undirected neighborhood
    // would mix unrelated handlers merely because they share a table.
    // The raw cursor and counts remain stable regardless of this preview.
    fn path_context(&self, page: &[Link]) -> Vec<Link> {
        let mut extra = Vec::new();
        let mut seen: BTreeSet<_> = page.iter().map(|e| e.candidate_id.as_str()).collect();
        for reverse in [false, true] {
            let mut edges: BTreeMap<&str, Vec<&Link>> = BTreeMap::new();
            for e in &self.links {
                let id = if reverse {
                    &e.to_anchor_id
                } else {
                    &e.from_anchor_id
                };
                edges.entry(id).or_default().push(e);
            }
            let mut queue: std::collections::VecDeque<_> = page
                .iter()
                .map(|e| {
                    let id = if reverse {
                        &e.from_anchor_id
                    } else {
                        &e.to_anchor_id
                    };
                    (id, 1)
                })
                .collect();
            let mut visited = BTreeSet::new();
            while let Some((id, depth)) = queue.pop_front() {
                if depth >= 11 || !visited.insert(id) {
                    continue;
                }
                for &edge in edges.get(id.as_str()).into_iter().flatten() {
                    if !seen.insert(edge.candidate_id.as_str()) {
                        continue;
                    }
                    extra.push(edge.clone());
                    if extra.len() >= PAGE_LINKS {
                        return extra;
                    }
                    let next = if reverse {
                        &edge.from_anchor_id
                    } else {
                        &edge.to_anchor_id
                    };
                    queue.push_back((next, depth + 1));
                }
            }
        }
        extra
    }

    fn push(&mut self, profile: &'static str, file: &FileMeta, m: Match) {
        self.detected_anchors += 1;
        if self.anchors.len() == MAX_ANCHORS {
            self.truncated = true;
            return;
        }
        let anchor_id = digest(format!(
            "genzu.structure.v2\0{}\0{}\0{}\0{}\0{}\0{}",
            self.snapshot_id, file.source_id, m.first, m.last, m.kind, self.detected_anchors
        ));
        self.anchors.push(Anchor {
            anchor_id,
            source_id: file.source_id.clone(),
            source_set_id: file.source_set_id.clone(),
            relative_path: file.relative_path.clone(),
            start_line: m.first,
            end_line: m.last,
            profile,
            kind: m.kind,
            status: if m.value.is_some() {
                "literal_declaration"
            } else {
                "unresolved"
            },
            value: m.value,
            related_value: m.related_value,
            note: m.note,
            access: None,
        });
    }

    fn finish(&mut self) {
        // Candidate links show a match only within the traversed lexical inventory.
        // Do not invent a unique result if the returned anchors were globally capped.
        self.link_candidates_partial =
            self.truncated || self.unavailable_count > 0 || self.excluded_count != Some(0);
        if self.truncated {
            return;
        }
        // Join only exact declarations inside a single source group; ambiguous peers are not connected.
        let mut by_value: BTreeMap<(&str, &str, &str), Vec<&Anchor>> = BTreeMap::new();
        let mut by_file: BTreeMap<(&str, &str, &str), Vec<&Anchor>> = BTreeMap::new();
        for a in &self.anchors {
            if let Some(v) = a.value.as_deref() {
                by_value
                    .entry((&a.source_set_id, a.kind, v))
                    .or_default()
                    .push(a);
                by_file
                    .entry((&a.source_set_id, a.kind, &a.relative_path))
                    .or_default()
                    .push(a);
            }
        }
        for a in &self.anchors {
            let Some(value) = a.value.as_deref() else {
                continue;
            };
            let group = a.source_set_id.as_str();
            let expected;
            let (kind, targets): (&str, &[&Anchor]) = match a.kind {
                "jsp_form_action" if http_path(value) => (
                    "same_literal_path",
                    by_value
                        .get(&(group, "struts_action", value))
                        .map(Vec::as_slice)
                        .unwrap_or_default(),
                ),
                "jsp_struts_action" => (
                    "same_action_name",
                    by_value
                        .get(&(group, "struts_named_action", value))
                        .map(Vec::as_slice)
                        .unwrap_or_default(),
                ),
                "struts_action" | "struts_named_action" if a.related_value.is_some() => (
                    "declared_action_class",
                    a.related_value
                        .as_deref()
                        .and_then(|value| by_value.get(&(group, "java_declared_class", value)))
                        .map(Vec::as_slice)
                        .unwrap_or_default(),
                ),
                "webxml_struts_config" => {
                    let segment = value.trim_start_matches('/');
                    let root = a
                        .relative_path
                        .strip_suffix("WEB-INF/web.xml")
                        .filter(|r| r.is_empty() || r.ends_with('/'));
                    expected = root.map(|r| format!("{r}{segment}"));
                    (
                        "literal_config_reference",
                        expected
                            .as_deref()
                            .and_then(|path| by_file.get(&(group, "struts_config_file", path)))
                            .map(Vec::as_slice)
                            .unwrap_or_default(),
                    )
                }

                "spring_composed_route" => (
                    "spring_prefix_composition",
                    by_file
                        .get(&(group, "spring_class_prefix", &a.relative_path))
                        .map(Vec::as_slice)
                        .unwrap_or_default(),
                ),
                "frontend_fetch_get" => (
                    "literal_http_route",
                    by_value
                        .get(&(group, "express_get", value))
                        .map(Vec::as_slice)
                        .unwrap_or_default(),
                ),
                "orm_table" => (
                    "explicit_orm_table",
                    by_value
                        .get(&(group, "sql_create_table", value))
                        .map(Vec::as_slice)
                        .unwrap_or_default(),
                ),
                _ => continue,
            };
            // A fetch or config path may map to its own file in malformed/examples. Neither is a cross-file candidate.
            let targets: Vec<_> = targets
                .iter()
                .copied()
                .filter(|b| b.source_id != a.source_id || kind == "spring_prefix_composition")
                .take(2)
                .collect();
            if let [b] = targets.as_slice() {
                if self.links.len() == MAX_LINKS {
                    self.truncated = true;
                    self.link_candidates_partial = true;
                    return;
                }
                let candidate_id = digest(format!(
                    "genzu.structure.candidate.v1\0{}\0{}\0{}\0{kind}",
                    self.snapshot_id, a.anchor_id, b.anchor_id
                ));
                self.links.push(Link {
                    candidate_id,
                    from_anchor_id: a.anchor_id.clone(),
                    to_anchor_id: b.anchor_id.clone(),
                    kind,
                    status: "candidate",
                });
            } else if self.gaps.len() < MAX_LINKS {
                self.gaps.push(Gap {
                    anchor_id: a.anchor_id.clone(),
                    kind,
                    reason: if targets.is_empty() {
                        "no_unique_static_target"
                    } else {
                        "ambiguous_static_targets"
                    },
                });
            } else {
                self.truncated = true;
                self.link_candidates_partial = true;
            }
        }
    }
}

fn profile(path: &str) -> Option<&'static str> {
    let name = path.rsplit('/').next()?.to_ascii_lowercase();
    let extension = name.rsplit_once('.')?.1;
    match extension {
        "jsp" | "jspx" => Some("jsp"),
        "xml" if name == "struts.xml" || name.starts_with("struts-config") => Some("struts"),
        "xml" if name == "web.xml" => Some("webxml"),
        "java" => Some("spring"),
        "html" if path.contains("/templates/") || path.starts_with("templates/") => {
            Some("thymeleaf")
        }
        "js" | "mjs" | "cjs" | "jsx" | "ts" | "tsx" => Some("js_http"),
        "py" => Some("python_web"),
        "sql" | "ddl" => Some("sql"),
        _ => None,
    }
}

fn scan(profile: &str, source: &str, mut emit: impl FnMut(Match)) {
    match profile {
        "jsp" | "struts" => markup(profile, source, &mut emit),
        "webxml" => webxml(source, &mut emit),
        "js_http" => js_http(source, &mut emit),
        "spring" | "python_web" | "sql" => code(profile, source, &mut emit),
        _ => {}
    }
}

fn markup(profile: &str, source: &str, emit: &mut impl FnMut(Match)) {
    if profile == "struts" && !source.trim().is_empty() {
        // Source is a recognized Struts configuration by exact filename convention; this
        // anchor identifies the referenced file, not an inferred mapping inside it.
        let n = source
            .lines()
            .position(|l| !l.trim().is_empty())
            .unwrap_or_default()
            + 1;
        emit(Match {
            related_value: None,
            first: n,
            last: n,
            kind: "struts_config_file",
            value: Some("Struts configuration".into()),
            note: None,
        });
    }
    let bytes = source.as_bytes();
    let mut cursor = 0;
    let mut line = 1;
    while cursor < bytes.len() {
        let Some(next) = source[cursor..].find('<') else {
            break;
        };
        let start = cursor + next;
        line += bytes[cursor..start].iter().filter(|x| **x == b'\n').count();
        let first = line;
        let part = &source[start..];
        let end = if let Some(content) = part.strip_prefix("<!--") {
            content.find("-->").map_or(bytes.len(), |n| start + n + 7)
        } else if let Some(content) = part.strip_prefix("<%--") {
            content.find("--%>").map_or(bytes.len(), |n| start + n + 8)
        } else if let Some(content) = part.strip_prefix("<%") {
            content.find("%>").map_or(bytes.len(), |n| start + n + 4)
        } else if let Some(content) = part.strip_prefix("<![CDATA[") {
            content.find("]]>").map_or(bytes.len(), |n| start + n + 12)
        } else {
            let Some(relative_end) = tag_end(part.as_bytes()) else {
                break;
            };
            let end = start + relative_end + 1;
            let interior = &source[start + 1..end - 1];
            let name_end = interior
                .find(|c: char| c.is_ascii_whitespace() || c == '/')
                .unwrap_or(interior.len());
            let name = &interior[..name_end];
            let attrs = &interior[name_end..];
            let last = first + bytes[start..end].iter().filter(|x| **x == b'\n').count();
            let target = match (profile, name) {
                ("jsp", "html:form" | "form") => Some(("jsp_form_action", "action")),
                ("jsp", "jsp:include" | "jsp:forward") => Some(("jsp_page_reference", "page")),
                ("jsp", "s:form" | "s:url" | "s:a") => Some(("jsp_struts_action", "action")),
                ("struts", "action")
                    if attribute(attrs, "name").is_some() && attribute(attrs, "path").is_none() =>
                {
                    Some(("struts_named_action", "name"))
                }
                ("struts", "action") => Some(("struts_action", "path")),
                ("struts", "forward") => Some(("struts_forward", "path")),
                _ => None,
            };
            let control = matches!(profile, "operations" | "jsp_operations");
            if (profile == "jsp" || control)
                && (name.eq_ignore_ascii_case("script") || name.eq_ignore_ascii_case("style"))
            {
                let close = if name.eq_ignore_ascii_case("script") {
                    "</script"
                } else {
                    "</style"
                };
                let body = &source[end..];
                let pos = body
                    .as_bytes()
                    .windows(close.len())
                    .position(|window| window.eq_ignore_ascii_case(close.as_bytes()));
                if let Some(pos) = pos {
                    let close_start = end + pos;
                    cursor = close_start;
                    line += bytes[start..close_start]
                        .iter()
                        .filter(|x| **x == b'\n')
                        .count();
                    continue;
                }
                break;
            }
            if control {
                // Emit individual controls even in a single-line template and
                // keep expression bodies out of the offline inventory.
                let tag = name.to_ascii_lowercase();
                let submit = matches!(
                    tag.as_str(),
                    "button" | "html:submit" | "html:button" | "s:submit" | "s:button"
                ) || (tag == "input"
                    && attribute(attrs, "type").is_some_and(|ty| {
                        ["submit", "image", "button"]
                            .iter()
                            .any(|v| ty.eq_ignore_ascii_case(v))
                    }));
                // JSP form tags are already inventoried by the JSP pass below.
                let form = profile == "operations"
                    && tag == "form"
                    && (attribute(attrs, "action").is_some()
                        || attribute(attrs, "th:action").is_some());
                if submit || form {
                    let value = [
                        "formaction",
                        "th:formaction",
                        "th:action",
                        "action",
                        "value",
                        "id",
                        "name",
                        "property",
                        "aria-label",
                    ]
                    .iter()
                    .find_map(|attr| attribute(attrs, attr).and_then(literal_path))
                    .or_else(|| {
                        (tag == "button")
                            .then(|| {
                                source[end..]
                                    .split_once('<')
                                    .and_then(|(text, _)| literal_path(text))
                            })
                            .flatten()
                    });
                    emit(Match {
                        first,
                        last: last.min(first + MAX_LINES - 1),
                        kind: if submit {
                            "screen_operation"
                        } else {
                            "form_operation"
                        },
                        value,
                        related_value: None,
                        note: None,
                    });
                }
            }
            if let Some((kind, attr)) = target {
                let over_limit = last - first >= MAX_LINES;
                let value = if over_limit {
                    None
                } else {
                    attribute(attrs, attr).and_then(|raw| {
                        if profile == "jsp" && name == "form" {
                            // A single well-known context prefix, never evaluate EL.
                            let path = raw
                                .strip_prefix("${pageContext.request.contextPath}")
                                .filter(|p| http_path(p))
                                .unwrap_or(raw);
                            literal_path(path)
                        } else {
                            literal_path(raw)
                        }
                    })
                };
                let named = matches!(kind, "struts_named_action" | "jsp_struts_action");
                // Do not resolve wildcard, namespace-dependent or method-dispatch
                // expressions as a default Action.execute call.
                let value = value.filter(|v| {
                    !named
                        || (attribute(attrs, "namespace").is_none()
                            && attribute(attrs, "method").is_none_or(|method| {
                                method == "execute"
                                    || profile == "jsp"
                                        && matches!(method, "get" | "post" | "GET" | "POST")
                            })
                            && v.bytes().all(|b| {
                                b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.')
                            }))
                });
                let related_value = if matches!(kind, "struts_action" | "struts_named_action")
                    && !over_limit
                    && attribute(attrs, "parameter").is_none()
                {
                    attribute(attrs, if named { "class" } else { "type" })
                        .filter(|s| qualified_java(s))
                        .map(str::to_owned)
                } else if profile == "jsp" && name == "form" && !over_limit {
                    Some(
                        attribute(attrs, "method")
                            .unwrap_or("GET")
                            .to_ascii_uppercase(),
                    )
                    .filter(|v| matches!(v.as_str(), "GET" | "POST"))
                } else {
                    None
                };
                emit(Match {
                    related_value,
                    first,
                    last: last.min(first + MAX_LINES - 1),
                    kind,
                    note: if over_limit {
                        Some("declaration_span_limit")
                    } else {
                        value.is_none().then_some("missing_or_dynamic_literal")
                    },
                    value,
                });
            }
            end
        };
        line += bytes[start..end].iter().filter(|x| **x == b'\n').count();
        cursor = end;
    }
}
fn tag_end(bytes: &[u8]) -> Option<usize> {
    let mut quote = None;
    for (i, c) in bytes.iter().copied().enumerate().skip(1) {
        if let Some(q) = quote {
            if c == q {
                quote = None;
            }
        } else if c == b'\'' || c == b'"' {
            quote = Some(c);
        } else if c == b'>' {
            return Some(i);
        }
    }
    None
}
fn attribute<'a>(mut rest: &'a str, name: &str) -> Option<&'a str> {
    loop {
        rest = rest.trim_start();
        if rest.is_empty() || rest.starts_with('/') {
            return None;
        }
        let position = rest
            .find(|c: char| c.is_ascii_whitespace() || c == '=')
            .unwrap_or(rest.len());
        if position == 0 {
            return None;
        }
        let attr = &rest[..position];
        rest = rest[position..].trim_start();
        let Some(rhs) = rest.strip_prefix('=') else {
            if attr == name {
                return None;
            }
            continue;
        };
        rest = rhs.trim_start();
        let quote = *rest.as_bytes().first()?;
        if !matches!(quote, b'\'' | b'"') {
            return None;
        }
        rest = &rest[1..];
        let end = rest.find(quote as char)?;
        if attr == name {
            return Some(&rest[..end]);
        }
        rest = &rest[end + 1..];
    }
}
fn literal_path(text: &str) -> Option<String> {
    let s = text.trim();
    (!s.is_empty()
        && s.len() <= MAX_TOKEN
        && !s.starts_with("//")
        && !s.contains(['\r', '\n', '\0', '\\', '&'])
        && !s.contains("${")
        && !s.contains("#{")
        && !s.contains("%{")
        && !s.contains("<%")
        && !s.contains("://"))
    .then(|| s.to_owned())
}

fn http_path(s: &str) -> bool {
    s.starts_with('/')
        && !s.starts_with("//")
        && s.len() <= MAX_TOKEN
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'/' | b'_' | b'-' | b'.' | b'~'))
}
fn qualified_java(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= MAX_TOKEN
        && s.split('.').all(|part| {
            let mut b = part.bytes();
            b.next()
                .is_some_and(|x| x.is_ascii_alphabetic() || x == b'_')
                && b.all(|x| x.is_ascii_alphanumeric() || x == b'_')
        })
}
fn literal_expr(s: &str) -> Option<String> {
    let s = s.trim();
    let quote = s.chars().next().filter(|q| matches!(q, '"' | '\''))?;
    let raw = s.strip_prefix(quote)?.strip_suffix(quote)?;
    (!raw.contains(quote)).then_some(raw).and_then(literal_path)
}

// Mask quoted/comment text before asking structural questions. Retain byte offsets for
// indexing into the original line and never interpret textual braces as class scopes.
fn mask_quoted(s: &str) -> String {
    let src = s.as_bytes();
    let mut out = src.to_vec();
    let mut quote = None;
    let mut i = 0;
    while i < src.len() {
        let c = src[i];
        if let Some(q) = quote {
            out[i] = b' ';
            if c == b'\\' && i + 1 < src.len() {
                out[i + 1] = b' ';
                i += 1;
            } else if c == q {
                quote = None;
            }
        } else if matches!(c, b'\'' | b'"') {
            out[i] = b' ';
            quote = Some(c);
        }
        i += 1;
    }
    String::from_utf8(out).unwrap_or_default()
}

fn java_context(path: &str, src: &str, emit: &mut impl FnMut(Match)) {
    let mut lx = Lexer::default();
    let mut depth = 0i32;
    let mut scoped = Vec::new();
    let mut package = None;
    let mut classes = Vec::new();
    // Limit extra work for one source and keep the core lexical anchors independent.
    for (i, raw) in src.lines().enumerate() {
        if i >= 20_000 {
            return;
        }
        let clean = lx.line(raw, "spring");
        let masked = mask_quoted(&clean);
        let line = masked.trim();
        if depth == 0 {
            if let Some(p) = line
                .strip_prefix("package ")
                .and_then(|x| x.strip_suffix(';'))
                && qualified_java(p.trim())
            {
                package = Some((p.trim().to_owned(), i + 1));
            }
            let mut words = line
                .split(|x: char| x.is_ascii_whitespace() || x == '{')
                .filter(|s| !s.is_empty());
            if line.ends_with('{')
                && words.by_ref().any(|x| x == "class")
                && let Some(name) = words
                    .next()
                    .filter(|x| qualified_java(x) && !x.contains('.'))
            {
                classes.push((i + 1, name.to_owned()));
            }
        }
        scoped.push((depth, clean));
        for b in masked.bytes() {
            if b == b'{' {
                depth += 1;
            } else if b == b'}' {
                depth -= 1;
            }
        }
        if depth < 0 {
            return;
        }
    }
    let [(class_line, class)] = classes.as_slice() else {
        return;
    };
    if depth != 0
        || path
            .rsplit('/')
            .next()
            .and_then(|x| x.strip_suffix(".java"))
            != Some(class.as_str())
    {
        return;
    }
    if let Some((p, package_line)) = package
        && package_line <= *class_line
        && *class_line - package_line < MAX_LINES
    {
        emit(Match {
            related_value: None,
            first: package_line,
            last: *class_line,
            kind: "java_declared_class",
            value: Some(format!("{p}.{class}")),
            note: None,
        });
    }
    let mut route_matches = Vec::new();
    code("spring", src, &mut |item| route_matches.push(item));
    let adjacent = |from: usize, to: usize| {
        (to > from && to - from <= 8)
            && scoped.get(from..to - 1).is_some_and(|between| {
                between.iter().all(|(_, line)| {
                    let line = line.trim();
                    line.is_empty()
                        || matches!(line, "@Controller" | "@RestController" | "@ResponseBody")
                })
            })
    };
    let class_routes: Vec<_> = route_matches
        .iter()
        .filter(|m| {
            m.kind == "spring_request"
                && scoped.get(m.first - 1).is_some_and(|(d, _)| *d == 0)
                && adjacent(m.last, *class_line)
        })
        .collect();
    if let [m] = class_routes.as_slice()
        && let Some(prefix) = m.value.as_deref().filter(|v| http_path(v))
    {
        emit(Match {
            related_value: None,
            first: m.first,
            last: *class_line,
            kind: "spring_class_prefix",
            value: Some(prefix.into()),
            note: None,
        });
        for m in route_matches.iter().filter(|m| {
            m.first > *class_line && scoped.get(m.first - 1).is_some_and(|(d, _)| *d == 1)
        }) {
            // Only compose directly adjacent literal mapping + concrete method declaration
            // within the sole recognized top-level class. No interface/DI/runtime resolution.
            let Some((body, decl)) = scoped.get(m.last) else {
                continue;
            };
            let author_line = decl.trim();
            let method = author_line.split_once('(').map(|(head, _)| head.trim());
            if *body != 1
                || !author_line.ends_with('{')
                || !author_line.contains(')')
                || !method.is_some_and(|head| {
                    !head.contains('=') && head.split_ascii_whitespace().count() >= 2
                })
            {
                continue;
            }
            if let Some(child) = m
                .value
                .as_deref()
                .filter(|v| v.starts_with('/') && !v.starts_with("//"))
            {
                let joined = format!(
                    "{}/{}",
                    prefix.trim_end_matches('/'),
                    child.trim_start_matches('/')
                );
                if joined.len() <= MAX_TOKEN {
                    emit(Match {
                        related_value: None,
                        first: m.first,
                        last: m.last + 1,
                        kind: "spring_composed_route",
                        value: Some(joined),
                        note: None,
                    });
                }
            }
        }
    }
    for (i, (depth, line)) in scoped.iter().enumerate().take(*class_line - 1) {
        if *depth != 0 || !adjacent(i + 1, *class_line) {
            continue;
        }
        let line = line.trim();
        let Some(arg) = line
            .strip_prefix("@Table(")
            .and_then(|x| x.strip_suffix(')'))
            .and_then(|x| x.trim().strip_prefix("name"))
            .and_then(|x| x.trim_start().strip_prefix('='))
        else {
            continue;
        };
        let value = literal_expr(arg).filter(|v| qualified_java(v));
        emit(Match {
            related_value: None,
            first: i + 1,
            last: i + 1,
            kind: "orm_table",
            note: value.is_none().then_some("non_literal_identifier"),
            value,
        });
    }
}

fn webxml(src: &str, emit: &mut impl FnMut(Match)) {
    // Only ordinary recognized ActionServlet literal configuration. Expanded entities,
    // context aliases, vendor keys and external locations are intentionally not resolved.
    let mut clean = src.as_bytes().to_vec();
    for (open, close) in [("<!--", "-->"), ("<![CDATA[", "]]>")] {
        let mut from = 0;
        while let Some(next) = src[from..].find(open) {
            let start = from + next;
            let end = src[start + open.len()..]
                .find(close)
                .map_or(src.len(), |n| start + open.len() + n + close.len());
            for b in &mut clean[start..end] {
                if *b != b'\n' {
                    *b = b' ';
                }
            }
            from = end;
        }
    }
    let Ok(clean) = std::str::from_utf8(&clean) else {
        return;
    };
    let line_breaks: Vec<_> = clean
        .bytes()
        .enumerate()
        .filter_map(|(offset, c)| (c == b'\n').then_some(offset))
        .collect();
    let mut from = 0;
    while let Some(next) = clean[from..].find("<servlet>") {
        let start = from + next;
        let rest = &clean[start + 9..];
        let Some(end) = rest.find("</servlet>") else {
            break;
        };
        from = start + 9 + end + 10;
        let section = &rest[..end];
        if xml_plain(section, "servlet-class")
            .is_none_or(|v| v != "org.apache.struts.action.ActionServlet")
        {
            continue;
        }
        let mut inner = 0;
        while let Some(i) = section[inner..].find("<init-param>") {
            let a = inner + i;
            let sub = &section[a + 12..];
            let Some(j) = sub.find("</init-param>") else {
                break;
            };
            inner = a + 12 + j + 13;
            let block = &sub[..j];
            if !xml_plain(block, "param-name").is_some_and(|v| {
                v == "config"
                    || v.strip_prefix("config/")
                        .is_some_and(|m| !m.is_empty() && m.len() <= MAX_TOKEN)
            }) {
                continue;
            }
            let first = line_breaks.partition_point(|&offset| offset < start + 9 + a) + 1;
            let len = block.bytes().filter(|&b| b == b'\n').count();
            let value = xml_plain(block, "param-value")
                .and_then(literal_path)
                .filter(|v| {
                    len < MAX_LINES
                        && v.starts_with("/WEB-INF/")
                        && http_path(v)
                        && !v.split('/').any(|c| matches!(c, "." | ".."))
                });
            emit(Match {
                related_value: None,
                first,
                last: first + len.min(MAX_LINES - 1),
                kind: "webxml_struts_config",
                note: value.is_none().then_some("missing_or_dynamic_literal"),
                value,
            });
        }
    }
}
fn xml_plain<'a>(input: &'a str, key: &str) -> Option<&'a str> {
    let (_, tail) = input.split_once(&format!("<{key}>"))?;
    let (body, _) = tail.split_once(&format!("</{key}>"))?;
    let body = body.trim();
    (!body.contains(['<', '&'])).then_some(body)
}

fn call_arguments(s: &str) -> Option<&str> {
    let tail = s.strip_prefix('(')?;
    let mut depth = 0usize;
    let mut quote = None;
    let mut escape = false;
    for (i, ch) in tail.char_indices() {
        if let Some(q) = quote {
            if escape {
                escape = false;
            } else if ch == '\\' {
                escape = true;
            } else if ch == q {
                quote = None;
            }
        } else if matches!(ch, '\'' | '"') {
            quote = Some(ch);
        } else if matches!(ch, '(' | '[' | '{') {
            depth += 1;
        } else if ch == ')' && depth == 0 {
            return Some(&tail[..i]);
        } else if matches!(ch, ')' | ']' | '}') {
            depth = depth.checked_sub(1)?;
        }
    }
    None
}

fn js_http(src: &str, emit: &mut impl FnMut(Match)) {
    let mut lexer = Lexer::default();
    for (i, raw) in src.lines().enumerate() {
        let line = lexer.line(raw, "js_http");
        let masked = mask_quoted(&line);
        if masked.trim_start().starts_with("import ") {
            continue;
        }
        let mut covered = 0;
        for (prefix, kind) in [
            ("fetch(", "frontend_fetch_get"),
            ("app.get(", "express_get"),
            ("router.get(", "express_get"),
        ] {
            for (pos, _) in masked.match_indices(prefix).take(8) {
                if pos < covered
                    || masked[..pos]
                        .chars()
                        .next_back()
                        .is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | '$' | '.' | '!'))
                {
                    continue;
                }
                if kind == "frontend_fetch_get" && masked[..pos].trim_end().ends_with("function") {
                    continue;
                }
                covered = pos + prefix.len();
                let tail = &line[pos + prefix.len() - 1..];
                let value = if tail.len() > 1200 {
                    None
                } else {
                    call_arguments(tail).and_then(|body| {
                        covered = pos + prefix.len() + body.len() + 1;
                        let parts = args(body);
                        if (kind == "frontend_fetch_get" && parts.len() != 1)
                            || (kind == "express_get" && parts.len() < 2)
                        {
                            return None;
                        }
                        literal_expr(parts[0]).filter(|v| http_path(v))
                    })
                };
                emit(Match {
                    related_value: None,
                    first: i + 1,
                    last: i + 1,
                    kind,
                    note: value.is_none().then_some("non_literal_or_multiple_routes"),
                    value,
                });
            }
            covered = 0;
        }
    }
}

fn code(profile: &str, source: &str, emit: &mut impl FnMut(Match)) {
    // Skip ordinary comments and multiline literals; only scan source that resembles a declaration.
    let mut lexer = Lexer::default();
    let mut pending: Option<(usize, &'static str, String)> = None;
    for (number, original) in source.lines().enumerate() {
        let n = number + 1;
        let clean = lexer.line(original, profile);
        let line = clean.trim_start().trim_start_matches('\u{feff}');
        if let Some((first, kind, mut args)) = pending.take() {
            if n - first <= 6
                && args.len().saturating_add(line.len()) <= 1200
                && !line.starts_with('@')
            {
                args.push(' ');
                args.push_str(line.trim());
                if let Some(found) = route_call(&args) {
                    emit(Match {
                        related_value: None,
                        first,
                        last: n,
                        kind,
                        note: found.is_none().then_some("non_literal_or_multiple_routes"),
                        value: found,
                    });
                } else {
                    pending = Some((first, kind, args));
                }
                continue;
            }
            emit(Match {
                related_value: None,
                first,
                last: n - 1,
                kind,
                value: None,
                note: Some("declaration_span_limit"),
            });
        }
        if profile == "sql" {
            let mut tokens = line.split_ascii_whitespace();
            if matches!(tokens.next(), Some(x) if x.eq_ignore_ascii_case("create"))
                && matches!(tokens.next(), Some(x) if x.eq_ignore_ascii_case("table"))
            {
                let token = if let Some(x) = tokens.next() {
                    if x.eq_ignore_ascii_case("if") {
                        if matches!(tokens.next(), Some(x) if x.eq_ignore_ascii_case("not"))
                            && matches!(tokens.next(), Some(x) if x.eq_ignore_ascii_case("exists"))
                        {
                            tokens.next()
                        } else {
                            None
                        }
                    } else {
                        Some(x)
                    }
                } else {
                    None
                };
                let value = token.and_then(|x| {
                    let name = x
                        .split(['(', ';'])
                        .next()?
                        .trim_matches(['`', '"', '[', ']']);
                    (!name.is_empty()
                        && name.len() <= MAX_TOKEN
                        && name
                            .chars()
                            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '$')))
                    .then(|| name.to_owned())
                });
                emit(Match {
                    related_value: None,
                    first: n,
                    last: n,
                    kind: "sql_create_table",
                    note: value.is_none().then_some("non_literal_identifier"),
                    value,
                });
            }
            continue;
        }
        let Some((kind, remainder)) = decorator(profile, line) else {
            continue;
        };
        if remainder.len() > 1200 {
            emit(Match {
                related_value: None,
                first: n,
                last: n,
                kind,
                value: None,
                note: Some("declaration_span_limit"),
            });
        } else if !remainder.starts_with('(') {
            emit(Match {
                related_value: None,
                first: n,
                last: n,
                kind,
                value: None,
                note: Some("no_explicit_route_arguments"),
            });
        } else if let Some(value) = route_call(remainder) {
            emit(Match {
                related_value: None,
                first: n,
                last: n,
                kind,
                note: value.is_none().then_some("non_literal_or_multiple_routes"),
                value,
            });
        } else {
            pending = Some((n, kind, remainder.to_owned()));
        }
    }
    if let Some((first, kind, _)) = pending {
        emit(Match {
            related_value: None,
            first,
            last: source.lines().count(),
            kind,
            value: None,
            note: Some("unclosed_declaration"),
        });
    }
}
fn decorator<'a>(profile: &str, s: &'a str) -> Option<(&'static str, &'a str)> {
    let s = s.strip_prefix('@')?;
    let end = s
        .find(|c: char| !c.is_ascii_alphanumeric() && c != '.' && c != '_')
        .unwrap_or(s.len());
    let name = &s[..end];
    let last = name.rsplit('.').next()?;
    let rest = s[end..].trim_start();
    let kind = match (profile, last) {
        ("spring", "RequestMapping") => "spring_request",
        ("spring", "GetMapping") => "spring_get",
        ("spring", "PostMapping") => "spring_post",
        ("spring", "PutMapping") => "spring_put",
        ("spring", "PatchMapping") => "spring_patch",
        ("spring", "DeleteMapping") => "spring_delete",
        ("python_web", "route" | "get" | "post" | "put" | "patch" | "delete" | "api_route")
            if name.contains('.') =>
        {
            "python_route_candidate"
        }
        _ => return None,
    };
    Some((kind, rest))
}

/// Outer Option: declaration is complete. Inner Option: exactly one unescaped literal route.
fn route_call(s: &str) -> Option<Option<String>> {
    let s = s.strip_prefix('(')?;
    let mut quote = None;
    let mut escaped = false;
    let mut depth = 0usize;
    let mut end = None;
    for (i, ch) in s.char_indices() {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if q == ch {
                quote = None;
            }
        } else if ch == '"' || ch == '\'' {
            quote = Some(ch);
        } else if matches!(ch, '(' | '{' | '[') {
            depth += 1;
        } else if ch == ')' && depth == 0 {
            end = Some(i);
            break;
        } else if matches!(ch, ')' | '}' | ']') {
            depth = depth.saturating_sub(1);
        }
    }
    let outer = &s[..end?];
    // Look at top-level args; named path/value/rule can follow non-route qualifiers.
    let mut paths = Vec::new();
    for (i, arg) in args(outer).into_iter().enumerate() {
        let arg = arg.trim();
        let candidate = if let Some((name, rhs)) = arg.split_once('=') {
            matches!(name.trim(), "value" | "path" | "rule")
                .then(|| rhs.trim())
                .or_else(|| (i == 0 && arg.starts_with(['"', '\''])).then_some(arg))
        } else {
            (i == 0).then_some(arg)
        };
        if let Some(expr) = candidate {
            paths.push(expr);
        }
    }
    if paths.len() != 1 {
        return Some(None);
    }
    let expr = paths[0];
    let q = match expr.chars().next() {
        Some(q @ ('"' | '\'')) => q,
        _ => return Some(None),
    };
    let raw = expr.strip_prefix(q).and_then(|s| s.strip_suffix(q));
    Some(raw.filter(|s| !s.contains(q)).and_then(literal_path))
}
fn args(s: &str) -> Vec<&str> {
    let mut depth = 0usize;
    let mut quote = None;
    let mut escape = false;
    let mut segments = Vec::new();
    let mut start = 0;
    for (i, ch) in s.char_indices() {
        if let Some(q) = quote {
            if escape {
                escape = false;
            } else if ch == '\\' {
                escape = true;
            } else if ch == q {
                quote = None;
            }
        } else if matches!(ch, '"' | '\'') {
            quote = Some(ch);
        } else if matches!(ch, '(' | '[' | '{') {
            depth += 1;
        } else if matches!(ch, ')' | ']' | '}') {
            depth = depth.saturating_sub(1);
        } else if ch == ',' && depth == 0 {
            segments.push(&s[start..i]);
            start = i + 1;
        }
    }
    segments.push(&s[start..]);
    segments
}

#[derive(Default)]
struct Lexer {
    block_comment: bool,
    triple: Option<u8>,
    template: bool,
}
impl Lexer {
    fn line(&mut self, original: &str, profile: &str) -> String {
        let bytes = original.as_bytes();
        let mut out = bytes.to_vec();
        let mut i = 0;
        let mut quote = None;
        while i < bytes.len() {
            let c = bytes[i];
            let tail = &bytes[i..];
            if self.block_comment {
                if tail.starts_with(b"*/") {
                    out[i..i + 2].fill(b' ');
                    self.block_comment = false;
                    i += 2;
                } else {
                    out[i] = b' ';
                    i += 1;
                }
            } else if self.template {
                out[i] = b' ';
                if c == b'\\' && i + 1 < bytes.len() {
                    out[i + 1] = b' ';
                    i += 2;
                } else {
                    if c == b'`' {
                        self.template = false;
                    }
                    i += 1;
                }
            } else if let Some(q) = self.triple {
                if tail.starts_with(&[q, q, q]) {
                    out[i..i + 3].fill(b' ');
                    self.triple = None;
                    i += 3;
                } else {
                    out[i] = b' ';
                    i += 1;
                }
            } else if let Some(q) = quote {
                if c == q {
                    quote = None;
                }
                i += if c == b'\\' && i + 1 < bytes.len() {
                    2
                } else {
                    1
                };
            } else if profile == "js_http" && c == b'`' {
                out[i] = b' ';
                self.template = true;
                i += 1;
            } else if profile != "python_web" && tail.starts_with(b"/*") {
                self.block_comment = true;
                out[i..i + 2].fill(b' ');
                i += 2;
            } else if (profile == "python_web" && c == b'#')
                || (matches!(profile, "spring" | "js_http") && tail.starts_with(b"//"))
                || (profile == "sql" && tail.starts_with(b"--"))
            {
                out[i..].fill(b' ');
                break;
            } else if (profile == "python_web" && tail.starts_with(b"'''"))
                || (profile != "sql" && tail.starts_with(b"\"\"\""))
            {
                self.triple = Some(c);
                out[i..i + 3].fill(b' ');
                i += 3;
            } else {
                if c == b'\'' || c == b'"' {
                    quote = Some(c);
                }
                i += 1;
            }
        }
        String::from_utf8(out).unwrap_or_default()
    }
}

// Independent of the graph display limit. A candidate is not proof of execution.
pub(crate) fn entry_lines(
    file: &FileMeta,
    source: &str,
    mut emit: impl FnMut(usize, usize, &str, &str),
) {
    let path = &file.relative_path;
    let lower = path.to_ascii_lowercase();
    let name = lower.rsplit('/').next().unwrap_or("");
    if [".jsp", ".jspx", ".html", ".vue"]
        .iter()
        .any(|e| name.ends_with(e))
    {
        emit(1, source.lines().count().max(1), "screen", name);
        let mut index = 0;
        let controls = if profile(path) == Some("jsp") {
            "jsp_operations"
        } else {
            "operations"
        };
        markup(controls, source, &mut |m| {
            index += 1;
            emit(
                m.first,
                m.last,
                m.kind,
                &format!(
                    "{} · {}",
                    index,
                    m.value.as_deref().unwrap_or("操作名未解決")
                ),
            );
        });
    }
    let mut specific_batch = false;
    if name.ends_with(".java") {
        spring_trace::batch_declarations(file, source, |a, b, kind, label| {
            specific_batch = true;
            emit(a, b, kind, label);
        });
    }
    if !specific_batch
        && [
            "job.java",
            "batch.java",
            "tasklet.java",
            ".sh",
            ".bat",
            ".ps1",
            ".ksh",
            ".job",
            "job.xml",
        ]
        .iter()
        .any(|e| name.ends_with(e))
    {
        emit(1, source.lines().count().max(1), "batch", name);
    }
    if let Some(p) = profile(path) {
        scan(p, source, |m| {
            if matches!(
                m.kind,
                "jsp_form_action"
                    | "jsp_struts_action"
                    | "struts_named_action"
                    | "struts_action"
                    | "spring_request"
                    | "spring_get"
                    | "spring_post"
                    | "spring_put"
                    | "spring_patch"
                    | "spring_delete"
                    | "express_get"
                    | "python_route_candidate"
            ) {
                emit(
                    m.first,
                    m.last,
                    m.kind,
                    m.value.as_deref().unwrap_or("動的・未解決"),
                );
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Import, NewRun, ReadRequest};
    use serde_json::{Value, json};
    use std::{
        fs,
        time::{SystemTime, UNIX_EPOCH},
    };

    fn inventory(path: &str, text: &str) -> Vec<(usize, String, String)> {
        let file = FileMeta {
            source_id: "source".into(),
            source_set_id: "app".into(),
            relative_path: path.into(),
            content_hash: crate::digest(text),
            bytes: text.len(),
            lines: text.lines().count(),
            archive_origin: None,
        };
        let mut entries = vec![];
        entry_lines(&file, text, |line, _, kind, label| {
            entries.push((line, kind.to_owned(), label.to_owned()));
        });
        entries
    }

    #[test]
    fn inventory_keeps_two_same_line_operations_but_skips_commented_controls() {
        let entries = inventory(
            "templates/approval.html",
            r#"<!-- <button>ignored</button> -->
<SCRIPT>let html='<button>not in the DOM</button>';</SCRIPT>
<form action="/request">
<button>承認</button><button>差戻し</button></form>
<form th:action="@{/send}"><input type="submit" value="送信"></form>"#,
        );
        assert_eq!(entries.len(), 6);
        assert_eq!(entries[0].1, "screen");
        assert_eq!(entries[1].1, "form_operation");
        assert!(entries[1].2.ends_with("/request"));
        assert_eq!(
            entries[2],
            (4, "screen_operation".into(), "2 · 承認".into())
        );
        assert_eq!(
            entries[3],
            (4, "screen_operation".into(), "3 · 差戻し".into())
        );
        assert_eq!(entries[4].1, "form_operation");
        assert_eq!(entries[5].2, "5 · 送信");

        let jsp = inventory(
            "page.jsp",
            r#"<form action="/save"><html:submit property="submit"/></form>"#,
        );
        assert_eq!(jsp.len(), 3);
        assert_eq!(jsp[1].1, "screen_operation");
        assert_eq!(jsp[2].1, "jsp_form_action");
    }

    #[test]
    fn inventory_reviews_each_spring_batch_job_bean_not_its_steps() {
        let src = r#"package jp.example;
import org.springframework.context.annotation.Bean;
import org.springframework.batch.core.Job;
import org.springframework.batch.core.Step;
class SettlementConfig {
    @Bean(name="締日集計")
    public Job closeDay() { return new JobBuilder("close", repository).start(load()).build(); }
    @Bean public Job retryPayment() { return new JobBuilder("retry", repository).start(load()).build(); }
    @Bean public Step load() { return step; }
    private Job helper() { return null; }
    @Bean public jp.example.entity.Job unrelated() { return null; }
    // @Bean public Job disabled() {}
}"#;
        let entries = inventory("config/SettlementConfig.java", src);
        assert_eq!(entries.len(), 2, "{entries:?}");
        assert_eq!(entries[0].0, 6);
        assert_eq!(entries[1].0, 8);
        for (entry, method) in entries.iter().zip(["closeDay", "retryPayment"]) {
            assert_eq!(entry.1, "java_batch_entry");
            assert!(entry.2.ends_with(method));
        }
        let alternate = src.replace("batch.core.Job;", "batch.core.job.Job;");
        assert_eq!(
            inventory("config/SettlementConfig.java", &alternate),
            entries
        );
        let unrelated = src.replace(
            "org.springframework.batch.core.Job",
            "jp.example.entity.Job",
        );
        assert!(inventory("config/SettlementConfig.java", &unrelated).is_empty());
    }

    #[test]
    fn inventory_finds_batch_declarations_without_filename_hints() {
        let entries = inventory(
            "app/SettlementService.java",
            r#"package app;
import org.springframework.scheduling.annotation.Scheduled;
import org.springframework.boot.CommandLineRunner;
class SettlementService implements CommandLineRunner {
    // @KafkaListener
    @Scheduled(fixedDelay=1000) void collect() {}
    @Scheduled(fixedDelay=2000) void settle() {}
    public void run(String[] args) {}
    @KafkaListener(topics="settlements") void accept(String item) {}
}"#,
        );
        assert_eq!(entries.len(), 4, "{entries:?}");
        for (line, name) in [(6, "collect"), (7, "settle"), (8, "run")] {
            assert!(entries.iter().any(|(at, kind, label)| *at == line
                && kind == "java_batch_entry"
                && label.ends_with(name)));
        }
        assert_eq!(
            entries[3],
            (9, "message_listener".into(), "@KafkaListener".into())
        );
    }

    fn file(group: &str, path: &str, body: String) -> Value {
        json!({"sourceSetId": group, "relativePath": path, "text": body})
    }
    struct Temp(std::path::PathBuf);
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn prepare(
        files: Vec<Value>,
        excluded: Option<Vec<Value>>,
    ) -> (Temp, Repository, String, String) {
        let temp = Temp(std::env::temp_dir().join(format!(
            "genzu-structure-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        )));
        let r = Repository::open(temp.0.clone()).unwrap();
        let input: Import =
            serde_json::from_value(json!({"files":files,"excluded":excluded})).unwrap();
        let snap = r.import("fixture", input).unwrap();
        let run = r
            .create_run(
                "fixture",
                NewRun {
                    snapshot_id: snap.snapshot_id.clone(),
                    target: "出荷条件".into(),
                    idempotency_key: "structure".into(),
                },
            )
            .unwrap();
        (temp, r, snap.snapshot_id, run.run_id)
    }
    #[test]
    fn extracts_cross_module_anchors_without_claiming_runtime_edges() {
        let files = vec![
            file("legacy", "views/order.jsp", "<%--<form action='/fake'>--%>\n<html:form\n   action='/order'>\n<form action='${order.target}'>\n<jsp:include page='help.jsp'/>".into()),
            file("legacy", "WEB-INF/struts-config.xml", "<!-- <action path=\"/fake\"/> -->\n<action\n type=\"OrderAction\" path=\"/order\"/>\n<forward name='ok' path='/finish.jsp'/>\n".into()),
            file("modern", "order/Spring.java", "/* @GetMapping(\"/fake\") */\n@RequestMapping(\"/orders\")\n@GetMapping(\n  path = \"/{id}\",\n  produces = \"application/json\")\n@PostMapping(path = ROUTE)\n@PutMapping({\"/a\", \"/b\"})\n".into()),
            file("python", "server.py", "# @router.get('/fake')\n@router.get('/orders/{id}')\n@router.post(PREFIX + '/order')\n".into()),
            file("modern", "migrations/order.sql", "-- CREATE TABLE fake ();\nCREATE TABLE IF NOT EXISTS data.orders (\n id int\n);".into()),
            file("modern", "notes.md", "not a supported profile".into()),
        ];
        let (_tmp, repo, snap_id, run_id) = prepare(files, Some(vec![]));
        let output = repo.structure("fixture", &run_id).unwrap();
        assert_eq!(
            (
                output.indexed_count,
                output.scanned_count,
                output.unsupported_count
            ),
            (6, 5, 1)
        );
        assert_eq!(
            (output.unavailable_count, output.excluded_count),
            (0, Some(0))
        );
        assert_eq!(output.anchors.len(), 13);
        assert_eq!(output.links.len(), 1);
        assert!(!output.link_candidates_partial);
        assert!(
            !output
                .anchors
                .iter()
                .any(|a| a.value.as_deref() == Some("/fake"))
        );
        assert_eq!(
            output
                .anchors
                .iter()
                .filter(|a| a.status == "unresolved")
                .count(),
            4
        );
        let route = output
            .anchors
            .iter()
            .find(|a| a.kind == "spring_get")
            .unwrap();
        assert_eq!(
            (route.start_line, route.end_line, route.value.as_deref()),
            (3, 5, Some("/{id}"))
        );
        let quote = repo
            .evidence(
                "fixture",
                &snap_id,
                ReadRequest {
                    source_id: route.source_id.clone(),
                    start_line: route.start_line,
                    end_line: route.end_line,
                },
            )
            .unwrap();
        assert!(quote.excerpt.contains("path = \"/{id}\""));
        assert_eq!(
            repo.structure("fixture", &run_id).unwrap().anchors[0].anchor_id,
            output.anchors[0].anchor_id
        );
    }

    #[test]
    fn joins_verified_literals_across_files_and_keeps_gaps() {
        let docs = [
            (
                "shop",
                "web/order.jsp",
                r#"<html:form action="/orders"/><form action="/missing"/>"#,
            ),
            (
                "shop",
                "web/WEB-INF/web.xml",
                r#"<!-- <servlet><servlet-class>org.apache.struts.action.ActionServlet</servlet-class><init-param><param-name>config</param-name><param-value>/WEB-INF/fake.xml</param-value></init-param></servlet> -->
<servlet>
<servlet-class>org.apache.struts.action.ActionServlet</servlet-class>
<init-param>
<param-name>config</param-name>
<param-value>/WEB-INF/struts-config.xml</param-value>
</init-param>
</servlet>"#,
            ),
            (
                "shop",
                "web/WEB-INF/struts-config.xml",
                r#"<action path="/orders" type="example.OrderAction"/>"#,
            ),
            (
                "shop",
                "src/main/java/example/OrderAction.java",
                "package example;\npublic final class OrderAction {\n}",
            ),
            (
                "shop",
                "src/main/java/example/Order.java",
                r#"package example;
@Table(name = "orders")
public class Order {
}"#,
            ),
            ("shop", "db/schema.sql", "CREATE TABLE orders (id INT);"),
            (
                "modern",
                "Controller.java",
                r#"package modern;
@RequestMapping("/v1")
@RestController
public class Controller {
    @GetMapping(path = "/orders/{id}")
    public int getOrder() {
        return 1;
    }
    @GetMapping(Paths.DYNAMIC)
    public int uncaptured() {
        return 0;
    }
}"#,
            ),
            (
                "modern",
                "frontend/Orders.tsx",
                r#"const ignored = "fetch('/fake')";
const value = useQuery(() => fetch('/orders'));
const scoped = window.fetch('/do-not-infer');
const notGet = fetch('/orders', {'method':'POST'});
const noEndpoint = fetch('/without');"#,
            ),
            (
                "modern",
                "backend/api.ts",
                r#"// app.get('/fake', handler)
router.get('/orders', handler);
router.get('/dup', first);
app.get('/dup', second);"#,
            ),
            ("modern", "frontend/Dup.jsx", "const x = fetch('/dup');"),
        ];
        let files = docs
            .iter()
            .map(|(group, path, body)| file(group, path, body.to_string()))
            .collect();
        let (_tmp, repo, snap, run) = prepare(files, Some(vec![]));
        let result = repo.structure("fixture", &run).unwrap();
        let ids: std::collections::BTreeSet<_> =
            result.links.iter().map(|x| &x.candidate_id).collect();
        assert_eq!(ids.len(), result.links.len());
        for kind in [
            "same_literal_path",
            "declared_action_class",
            "literal_config_reference",
            "spring_prefix_composition",
            "literal_http_route",
            "explicit_orm_table",
        ] {
            let found = result
                .links
                .iter()
                .find(|x| x.kind == kind)
                .unwrap_or_else(|| panic!("missing {kind}"));
            assert_eq!(found.status, "candidate");
            for id in [&found.from_anchor_id, &found.to_anchor_id] {
                let a = result.anchors.iter().find(|a| &a.anchor_id == id).unwrap();
                repo.evidence(
                    "fixture",
                    &snap,
                    ReadRequest {
                        source_id: a.source_id.clone(),
                        start_line: a.start_line,
                        end_line: a.end_line,
                    },
                )
                .unwrap();
            }
        }
        assert_eq!(result.links.len(), 6);
        assert!(result.links.iter().any(|x| {
            x.kind == "same_literal_path"
                && result.links.iter().any(|y| {
                    y.kind == "declared_action_class" && x.to_anchor_id == y.from_anchor_id
                })
        }));
        assert!(
            result
                .anchors
                .iter()
                .any(|a| a.kind == "spring_composed_route"
                    && a.value.as_deref() == Some("/v1/orders/{id}"))
        );
        assert!(
            result
                .anchors
                .iter()
                .any(|a| a.kind == "frontend_fetch_get" && a.value.is_none())
        );
        assert!(
            result
                .gaps
                .iter()
                .any(|x| x.kind == "literal_http_route" && x.reason == "ambiguous_static_targets")
        );
        assert!(
            result
                .gaps
                .iter()
                .any(|x| x.kind == "same_literal_path" && x.reason == "no_unique_static_target")
        );
        assert!(!result.anchors.iter().any(|a| {
            a.value
                .as_deref()
                .is_some_and(|v| v.contains("fake") || v.contains("do-not-infer"))
        }));
        let replay = repo.structure("fixture", &run).unwrap();
        assert_eq!(
            serde_json::to_value(&result.links).unwrap(),
            serde_json::to_value(&replay.links).unwrap()
        );
    }

    #[test]
    fn limits_results_but_still_reports_full_detected_count() {
        // 650 files across many modules; lexical matches beyond the response are counted, not emitted.
        let files = (0..650)
            .map(|i| {
                file(
                    "large",
                    &format!("module-{i:04}/Controller.java"),
                    format!(
                        "@GetMapping(\"/service/{i}\")\n// fill\n{}",
                        "// other code\n".repeat(250)
                    ),
                )
            })
            .collect();
        let (temp, repo, snap_id, run_id) = prepare(files, Some(vec![]));
        let snap = repo.snapshot("fixture", &snap_id).unwrap();
        fs::remove_file(
            temp.0
                .join("fixture")
                .join("blobs")
                .join(&snap.files[649].content_hash),
        )
        .unwrap();
        let output = repo.structure("fixture", &run_id).unwrap();
        assert_eq!(output.unavailable_count, 1);
        assert_eq!(output.scanned_count, 649);
        assert_eq!(output.detected_anchors, 649);
        assert_eq!(output.anchors.len(), PAGE_ANCHORS);
        assert!(output.truncated);
        assert!(output.links.is_empty());
        assert!(output.link_candidates_partial);
    }

    #[test]
    fn long_tags_keep_an_openable_locator_and_do_not_invent_a_literal() {
        let body = format!(
            "<script>const example = \"<form action='/fake'>\";</script>\n<html:form\n{}action='/too-far'>",
            "  \n".repeat(MAX_LINES + 1)
        );
        let mut found = Vec::new();
        scan("jsp", &body, |m| found.push(m));
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].first, found[0].last), (2, MAX_LINES + 1));
        assert_eq!(found[0].value, None);
        assert_eq!(found[0].note, Some("declaration_span_limit"));
    }

    #[test]
    fn ambiguous_or_cross_group_paths_do_not_link() {
        let files = vec![
            file(
                "a",
                "view.jsp",
                "<form action='/same'><form action='/other'>".into(),
            ),
            file("a", "x/struts-config.xml", "<action path='/same'/>".into()),
            file("a", "y/struts-config.xml", "<action path='/same'/>".into()),
            file("b", "struts-config.xml", "<action path='/other'/>".into()),
        ];
        let (_tmp, repo, _snap, run_id) = prepare(files, None);
        let result = repo.structure("fixture", &run_id).unwrap();
        assert!(result.links.is_empty());
        assert!(result.link_candidates_partial);
        assert_eq!(result.excluded_count, None);
    }
}
