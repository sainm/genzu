//! Bounded, read-only declaration inventory. No parser execution, build, network or code evaluation.
use super::{Error, FileMeta, MAX_LINES, Repository, Result, digest};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

const MAX_ANCHORS: usize = 400;
const MAX_LINKS: usize = 200;
const MAX_UNAVAILABLE: usize = 50;
const MAX_TOKEN: usize = 240;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Structure {
    run_id: String,
    snapshot_id: String,
    inventory_version: &'static str,
    indexed_count: usize,
    excluded_count: Option<usize>,
    scanned_count: usize,
    unsupported_count: usize,
    unavailable_count: usize,
    unavailable: Vec<Unavailable>,
    profiles: BTreeMap<&'static str, usize>,
    detected_anchors: usize,
    anchors: Vec<Anchor>,
    links: Vec<Link>,
    truncated: bool,
    link_candidates_partial: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Unavailable {
    source_id: String,
    source_set_id: String,
    relative_path: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Anchor {
    anchor_id: String,
    source_id: String,
    source_set_id: String,
    relative_path: String,
    start_line: usize,
    end_line: usize,
    profile: &'static str,
    kind: &'static str,
    value: Option<String>,
    status: &'static str,
    note: Option<&'static str>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Link {
    from_anchor_id: String,
    to_anchor_id: String,
    kind: &'static str,
    status: &'static str,
}

struct Match {
    first: usize,
    last: usize,
    kind: &'static str,
    value: Option<String>,
    note: Option<&'static str>,
}

impl Repository {
    pub fn structure(&self, project: &str, run_id: &str) -> Result<Structure> {
        let run = self.run(project, run_id)?;
        let s = self.snapshot(project, &run.input.snapshot_id)?;
        let mut inventory = Structure {
            run_id: run.run_id,
            snapshot_id: s.snapshot_id,
            inventory_version: "literal-declarations-v1",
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
            truncated: false,
            link_candidates_partial: false,
        };
        for file in s.files {
            let Some(profile) = profile(&file.relative_path) else {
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
            inventory.scanned_count += 1;
            *inventory.profiles.entry(profile).or_default() += 1;
            scan(profile, &contents, |m| inventory.push(profile, &file, m));
        }
        inventory.finish();
        Ok(inventory)
    }
}

impl Structure {
    fn push(&mut self, profile: &'static str, file: &FileMeta, m: Match) {
        self.detected_anchors += 1;
        if self.anchors.len() == MAX_ANCHORS {
            self.truncated = true;
            return;
        }
        let anchor_id = digest(format!(
            "genzu.structure.v1\0{}\0{}\0{}\0{}\0{}\0{}",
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
            note: m.note,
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
        let mut routes = BTreeMap::new();
        let mut ambiguous = BTreeSet::new();
        for a in self.anchors.iter().filter(|a| a.kind == "struts_action") {
            if let Some(value) = &a.value
                && value.starts_with('/')
            {
                let k = (&a.source_set_id, value);
                if routes.insert(k, &a.anchor_id).is_some() {
                    ambiguous.insert(k);
                }
            }
        }
        for a in self.anchors.iter().filter(|a| a.kind == "jsp_form_action") {
            let Some(value) = &a.value else { continue };
            let k = (&a.source_set_id, value);
            if !ambiguous.contains(&k)
                && let Some(target) = routes.get(&k)
            {
                if self.links.len() == MAX_LINKS {
                    self.truncated = true;
                    self.link_candidates_partial = true;
                    return;
                }
                self.links.push(Link {
                    from_anchor_id: a.anchor_id.clone(),
                    to_anchor_id: (*target).clone(),
                    kind: "same_literal_path",
                    status: "candidate",
                });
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
        "java" => Some("spring"),
        "py" => Some("python_web"),
        "sql" => Some("sql"),
        _ => None,
    }
}

fn scan(profile: &str, source: &str, mut emit: impl FnMut(Match)) {
    match profile {
        "jsp" | "struts" => markup(profile, source, &mut emit),
        "spring" | "python_web" | "sql" => code(profile, source, &mut emit),
        _ => {}
    }
}

fn markup(profile: &str, source: &str, emit: &mut impl FnMut(Match)) {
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
                ("struts", "action") => Some(("struts_action", "path")),
                ("struts", "forward") => Some(("struts_forward", "path")),
                _ => None,
            };
            if profile == "jsp" && matches!(name, "script" | "style") {
                let close = if name == "script" {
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
            if let Some((kind, attr)) = target {
                let over_limit = last - first >= MAX_LINES;
                let value = if over_limit {
                    None
                } else {
                    attribute(attrs, attr).and_then(literal_path)
                };
                emit(Match {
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
                first: n,
                last: n,
                kind,
                value: None,
                note: Some("declaration_span_limit"),
            });
        } else if !remainder.starts_with('(') {
            emit(Match {
                first: n,
                last: n,
                kind,
                value: None,
                note: Some("no_explicit_route_arguments"),
            });
        } else if let Some(value) = route_call(remainder) {
            emit(Match {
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
            } else if profile != "python_web" && tail.starts_with(b"/*") {
                self.block_comment = true;
                out[i..i + 2].fill(b' ');
                i += 2;
            } else if (profile == "python_web" && c == b'#')
                || (profile == "spring" && tail.starts_with(b"//"))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Import, NewRun, ReadRequest};
    use serde_json::{Value, json};
    use std::{
        fs,
        time::{SystemTime, UNIX_EPOCH},
    };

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
        assert_eq!(output.anchors.len(), 12);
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
        assert_eq!(output.anchors.len(), MAX_ANCHORS);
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
