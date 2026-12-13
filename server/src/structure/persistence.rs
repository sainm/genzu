//! Source-only candidates. No XML resolver, reflection, naming strategy or query execution.
use super::{
    Anchor, FileMeta, Gap, Lexer, Link, MAX_LINKS, MAX_TOKEN, Match, Structure, digest, mask_quoted,
};
use quick_xml::{Reader, events::Event};
use regex::Regex;
use std::sync::LazyLock;

macro_rules! re {
    ($s:literal) => {{
        static R: LazyLock<Regex> = LazyLock::new(|| Regex::new($s).unwrap());
        &*R
    }};
}

struct Scan<'a> {
    file: &'a FileMeta,
    out: &'a mut Structure,
    starts: Vec<usize>,
}
impl<'a> Scan<'a> {
    fn new(file: &'a FileMeta, out: &'a mut Structure, src: &str) -> Self {
        Self {
            file,
            out,
            starts: src.match_indices('\n').map(|(i, _)| i).collect(),
        }
    }
    fn line(&self, pos: usize) -> usize {
        1 + self.starts.partition_point(|i| *i < pos)
    }
    fn add(
        &mut self,
        kind: &'static str,
        line: usize,
        name: Option<&str>,
        owner: Option<&str>,
        reason: &'static str,
    ) {
        let valid = |s: &&str| {
            !s.is_empty()
                && s.len() <= MAX_TOKEN
                && s.split('.').all(|p| {
                    !p.is_empty()
                        && p.chars()
                            .all(|c| c.is_alphanumeric() || c == '_' || c == '$')
                })
        };
        let value = name.filter(valid).map(str::to_owned);
        self.out.push(
            if kind.starts_with("jpa_") {
                "jpa"
            } else {
                "mybatis"
            },
            self.file,
            Match {
                first: line,
                last: line,
                kind,
                note: value.is_none().then_some(reason),
                value,
                related_value: owner.filter(valid).map(str::to_owned),
            },
        );
    }
    fn query(&mut self, kind: &'static str, line: usize, sql: &str, owner: &str, dynamic: bool) {
        let uncertain = sql_targets(sql, kind == "jpa_jpql", |offset, table, access| {
            let at = self.out.anchors.len();
            self.add(kind, line + offset, Some(table), Some(owner), "dynamic_sql");
            if let Some(a) = self.out.anchors.get_mut(at).filter(|a| a.value.is_some()) {
                a.access = access;
            }
        });
        if uncertain || dynamic {
            self.add(kind, line, None, Some(owner), "dynamic_sql");
        }
    }
}

/// Static targets are directional, never proof of a committed write. For
/// INSERT ... SELECT, reads on the source are separate from the target write.
/// A fragment can omit the verb, in which case no access mode is asserted.
pub(super) fn sql_targets(
    sql: &str,
    jpql: bool,
    mut emit: impl FnMut(usize, &str, Option<&'static str>),
) -> bool {
    let clean = re!(r#"(?s)/\*.*?(?:\*/|$)|--[^\n]*|'(?:''|[^'])*(?:'|$)|"(?:""|[^"])*(?:"|$)"#)
        .replace_all(sql, |c: &regex::Captures| {
            c[0].chars()
                .map(|c| if c == '\n' { c } else { ' ' })
                .collect::<String>()
        });
    let mut uncertain = clean.contains("${") || clean.contains("#{#");
    let mut found = false;
    let mut offset = 0;
    let mut row = 0;
    let has_verb = re!(r"(?i)^\s*(select|insert|delete|update)\b").is_match(&clean);
    for cap in re!(r"(?i)\b(delete\s+from|from|join|update|insert\s+into)\s+([^\s,;()]+)")
        .captures_iter(&clean)
    {
        let token = cap.get(2).unwrap();
        row += clean[offset..token.start()].matches('\n').count();
        offset = token.start();
        let table = token.as_str();
        let verb = cap[1]
            .split_whitespace()
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        if jpql && verb == "join" {
            continue;
        }
        if !re!(r"^[\pL_]\w*(?:\.[\pL_]\w*)*$").is_match(table)
            || table.len() > MAX_TOKEN
            || ["set", "select", "skip", "nowait", "of", "only"]
                .iter()
                .any(|s| table.eq_ignore_ascii_case(s))
        {
            uncertain = true;
            continue;
        }
        let mode = match verb.as_str() {
            "delete" | "update" | "insert" => Some("write"),
            _ if has_verb => Some("read"),
            _ => None,
        };
        emit(row, table, mode);
        found = true;
    }
    uncertain || !found
}

fn qualify(namespace: Option<&str>, id: &str) -> Option<String> {
    if id.is_empty() || id.contains('$') {
        return None;
    }
    if id.contains('.') {
        Some(id.to_owned())
    } else {
        Some(format!("{}.{id}", namespace?))
    }
}

pub(super) fn xml(out: &mut Structure, file: &FileMeta, src: &str) -> bool {
    if !src.contains("<mapper") {
        return false;
    }
    let mut scan = Scan::new(file, out, src);
    let mut reader = Reader::from_str(src);
    reader.config_mut().expand_empty_elements = true;
    let mut depth = 0;
    let mut namespace = None;
    let mut statement = None;
    let mut fragment = false;
    let mut sql = String::new();
    let mut dynamic = false;
    let mut offset = 0;
    let mut line = 1;
    let mut root_closed = false;
    let before = scan.out.anchors.len();
    let detected = scan.out.detected_anchors;
    let truncated = scan.out.truncated;
    loop {
        let pos = reader.buffer_position() as usize;
        match reader.read_event() {
            Ok(Event::Start(tag)) => {
                let attr = |key: &[u8]| {
                    tag.try_get_attribute(key)
                        .ok()
                        .flatten()?
                        .decode_and_unescape_value(reader.decoder())
                        .ok()
                        .map(|s| s.into_owned())
                };
                depth += 1;
                if depth == 1 {
                    if tag.name().as_ref() != b"mapper" || root_closed {
                        break;
                    }
                    namespace = attr(b"namespace");
                } else if depth == 2
                    && matches!(
                        tag.name().as_ref(),
                        b"select" | b"insert" | b"update" | b"delete" | b"sql"
                    )
                {
                    line = scan.line(pos);
                    statement = namespace
                        .as_ref()
                        .zip(attr(b"id"))
                        .map(|(ns, id)| format!("{ns}.{id}"));
                    fragment = tag.name().as_ref() == b"sql";
                    if !fragment && let Some(reference) = attr(b"resultMap") {
                        let target = qualify(namespace.as_deref(), &reference);
                        scan.add(
                            "mybatis_result_ref",
                            line,
                            target.as_deref(),
                            statement.as_deref(),
                            "mapper_identity",
                        );
                    }
                    scan.add(
                        if fragment {
                            "mybatis_fragment"
                        } else {
                            "mybatis_statement"
                        },
                        line,
                        statement.as_deref(),
                        None,
                        "mapper_identity",
                    );
                    sql.clear();
                    offset = line;
                    dynamic = false;
                } else if depth == 2 && tag.name().as_ref() == b"resultMap" {
                    let id = attr(b"id").and_then(|v| qualify(namespace.as_deref(), &v));
                    scan.add(
                        "mybatis_result_map",
                        scan.line(pos),
                        id.as_deref(),
                        attr(b"type").as_deref(),
                        "mapper_identity",
                    );
                } else if depth > 2 {
                    if tag.name().as_ref() == b"include" && statement.is_some() {
                        let id = attr(b"refid").and_then(|v| qualify(namespace.as_deref(), &v));
                        scan.add(
                            "mybatis_include",
                            scan.line(pos),
                            id.as_deref(),
                            statement.as_deref(),
                            "mapper_identity",
                        );
                    }
                    // A branch must never complete an identifier started outside it.
                    sql.push_str(" ? ");
                    dynamic = true;
                }
            }
            Ok(Event::End(_)) => {
                if depth > 2 {
                    sql.push_str(" ? ");
                }
                if depth == 2
                    && let Some(name) = statement.take()
                    && (!fragment || re!(r"(?i)\b(from|join|update|insert)\b").is_match(&sql))
                {
                    scan.query(
                        if fragment {
                            "mybatis_fragment_table"
                        } else {
                            "mybatis_table"
                        },
                        line,
                        &sql,
                        &name,
                        dynamic,
                    );
                }
                if depth == 0 {
                    break;
                }
                depth -= 1;
                root_closed = depth == 0;
            }
            Ok(Event::Eof) if root_closed => return true,
            Ok(Event::Eof) | Err(_) => break,
            Ok(e) if statement.is_some() => {
                let (bytes, at) = match &e {
                    Event::Text(t) => (t.as_ref(), pos),
                    Event::CData(t) => (t.as_ref(), pos + 9),
                    _ => continue,
                };
                let part = String::from_utf8_lossy(bytes);
                let here = scan.line(at);
                sql.push(' ');
                sql.extend(std::iter::repeat_n('\n', here.saturating_sub(offset)));
                sql.push_str(&part);
                offset = here + part.matches('\n').count();
            }
            _ => {}
        }
    }
    if namespace.is_none() {
        return false;
    }
    scan.out.anchors.truncate(before);
    scan.out.detected_anchors = detected;
    scan.out.truncated = truncated;
    scan.add("mybatis_statement", 1, None, None, "invalid_mapper_xml");
    true
}

fn attribute<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    re!(r#"(\w+)\s*=\s*"([^"]+)""#)
        .captures_iter(text)
        .find(|c| &c[1] == key)?
        .get(2)
        .map(|x| x.as_str())
}

pub(super) fn java(out: &mut Structure, file: &FileMeta, src: &str) {
    if ![
        "Mapper",
        "Entity",
        "Repository",
        "@Select",
        "@Insert",
        "@Delete",
        "@Update",
    ]
    .iter()
    .any(|k| src.contains(k))
    {
        return;
    }
    if src.contains("import org.mapstruct.Mapper;") || src.contains("@org.mapstruct.Mapper") {
        return;
    }
    let normalized = src.replace("\r\n", "\n");
    let src = normalized.as_str();
    let mut scan = Scan::new(file, out, src);
    let before = scan.out.anchors.len();
    let mut lexer = Lexer::default();
    let clean = src
        .lines()
        .map(|l| lexer.line(l, "spring"))
        .collect::<Vec<_>>()
        .join("\n");
    let code = mask_quoted(&clean);
    let package = re!(r"\bpackage\s+([\w.]+)\s*;")
        .captures(&code)
        .map(|c| format!("{}.", &c[1]))
        .unwrap_or_default();
    let Some(decl) = re!(r"\b(class|interface|record)\s+(\w+)[^{]*\{").captures(&code) else {
        return;
    };
    let class = format!("{package}{}", &decl[2]);
    let header = &code[..decl.get(0).unwrap().start()];
    if let Some(entity) =
        re!(r"@(?:jakarta\.persistence\.|javax\.persistence\.)?Entity\b(?:\s*\([^)]*\))?")
            .find(header)
    {
        let alias = attribute(&clean[entity.range()], "name").unwrap_or(&decl[2]);
        scan.add(
            "jpa_entity",
            scan.line(entity.start()),
            Some(&class),
            Some(alias),
            "non_literal_identifier",
        );
        let table = re!(r"@(?:[\w.]+\.)?Table\s*\([^)]*\)").find(header);
        let args = table.map(|t| &clean[t.range()]).unwrap_or("");
        let name = attribute(args, "name").map(|name| match attribute(args, "schema") {
            Some(schema) => format!("{schema}.{name}"),
            None => name.to_string(),
        });
        scan.add(
            "jpa_table",
            scan.line(table.unwrap_or(entity).start()),
            name.as_deref(),
            Some(&class),
            "implicit_table",
        );
        for field in re!(r"@(?:[\w.]+\.)?(?:JoinColumn|Column)\s*\([^)]*\)").find_iter(&code) {
            scan.add(
                "jpa_column",
                scan.line(field.start()),
                attribute(&clean[field.range()], "name"),
                Some(&class),
                "non_literal_identifier",
            );
        }
    }
    if scan.out.anchors.len() > before {
        *scan.out.profiles.entry("jpa").or_default() += 1;
    }
    if &decl[1] != "interface" {
        return;
    }
    let repo=re!(r"\b(?:JpaRepository|CrudRepository|ListCrudRepository|PagingAndSortingRepository|Repository)\s*<\s*([\w.]+)\s*,").captures(&decl[0]);
    if let Some(c) = &repo {
        let ty = &c[1];
        let qualified = re!(r"\bimport\s+([\w.]+);")
            .captures_iter(header)
            .map(|i| i.get(1).unwrap().as_str())
            .find(|s| s.rsplit('.').next() == Some(ty))
            .unwrap_or(ty);
        scan.add(
            "jpa_repository",
            scan.line(decl.get(2).unwrap().start()),
            Some(&class),
            Some(qualified),
            "non_literal_identifier",
        );
    } else if !decl[2].ends_with("Mapper")
        && !re!(r"@(?:[\w.]+\.)?(?:Mapper|Select|Update|Delete|Insert)\b").is_match(&code)
    {
        return;
    }
    *scan
        .out
        .profiles
        .entry(if repo.is_some() { "jpa" } else { "mybatis" })
        .or_default() += 1;
    let mut start = decl.get(0).unwrap().end();
    for part in code[start..].split_inclusive(';') {
        let pos = start;
        start += part.len();
        if !part.ends_with(';') || part.contains('{') {
            continue;
        }
        let Some(captures) =
            re!(r"\b(\w+)\s*\((?:[^();]|\([^()]*\))*\)\s*(?:throws\s+[\w.,\s]+)?;").captures(part)
        else {
            continue;
        };
        let method = &captures[1];
        let name = format!("{class}.{method}");
        let query =
            re!(r"@(?:[\w.]+\.)?(Query|NativeQuery|Select|Insert|Update|Delete)\s*\(([^)]*)\)")
                .captures(part);
        let method_line = scan.line(pos + captures.get(1).unwrap().start());
        scan.add(
            if repo.is_some() {
                if query.is_some() {
                    "jpa_query"
                } else {
                    "jpa_method"
                }
            } else if query.is_some() {
                "mybatis_annotation"
            } else {
                "mybatis_method"
            },
            method_line,
            Some(&name),
            Some(&class),
            "non_literal_identifier",
        );
        let Some(q) = query else { continue };
        let arg = q.get(2).unwrap();
        // Text blocks are masked by the Java lexer. Recover only the query argument,
        // never scan unrelated strings or commented-out annotations.
        let original = &src[pos + arg.start()..pos + arg.end()];
        let text = &clean[pos + arg.start()..pos + arg.end()];
        let kind = if repo.is_none() {
            "mybatis_annotation_table"
        } else if &q[1] == "NativeQuery"
            || re!(r"\bnativeQuery\s*=\s*true\b").is_match(arg.as_str())
        {
            "jpa_native_table"
        } else {
            "jpa_jpql"
        };
        let line = scan.line(pos + q.get(0).unwrap().start());
        if let Some(block) =
            re!(r#"(?s)^\s*(?:value\s*=\s*)?"""[ \t]*\n(.*?)"""\s*(?:,|$)"#).captures(original)
        {
            let literal = block.get(1).unwrap();
            scan.query(
                kind,
                scan.line(pos + arg.start() + literal.start()),
                literal.as_str(),
                &name,
                false,
            );
        } else if let Some(literal) =
            re!(r#"^\s*(?:value\s*=\s*)?"([^"]*)"\s*(?:,|$)"#).captures(text)
        {
            let literal = literal.get(1).unwrap();
            scan.query(
                kind,
                scan.line(pos + arg.start() + literal.start()),
                literal.as_str(),
                &name,
                false,
            );
        } else {
            scan.add(kind, line, None, Some(&name), "dynamic_sql");
        }
    }
}

// Resolution is restricted to one source set. Every ambiguous join stays open.
pub(super) fn connect(out: &mut Structure) {
    if out.truncated {
        return;
    }
    let anchors = &out.anchors;
    // Index both the Java type and JPQL alias, without counting the same
    // declaration twice. Physical table names use the existing ASCII fold.
    let mut index = std::collections::BTreeMap::new();
    for b in anchors {
        if !matches!(b.profile, "jpa" | "mybatis" | "sql") {
            continue;
        }
        let Some(name) = b.value.as_deref() else {
            continue;
        };
        let mut keys = std::collections::BTreeSet::from([if b.kind == "sql_create_table" {
            name.to_ascii_lowercase()
        } else {
            name.to_owned()
        }]);
        if b.kind == "jpa_entity" {
            if let Some(alias) = &b.related_value {
                keys.insert(alias.clone());
            }
            keys.insert(name.rsplit('.').next().unwrap_or(name).to_owned());
        }
        for key in keys {
            index
                .entry((b.source_set_id.as_str(), b.kind, key))
                .or_insert_with(Vec::new)
                .push(b);
        }
    }
    for a in anchors {
        let Some(value) = a.value.as_deref() else {
            continue;
        };
        let owner = a.related_value.as_deref();
        let mut resolve = |kind: &'static str,
                           target: &str,
                           reverse: bool,
                           accept: &dyn Fn(&Anchor, &str) -> bool| {
            let key = if reverse || kind == "repository_entity" {
                owner.unwrap_or_default().to_owned()
            } else if target == "sql_create_table" {
                value.to_ascii_lowercase()
            } else {
                value.to_owned()
            };
            let mut peers = index
                .get(&(a.source_set_id.as_str(), target, key))
                .into_iter()
                .flatten()
                .copied()
                .filter(|b| b.value.as_deref().is_some_and(|v| accept(b, v)));
            let first = peers.next();
            if let Some(b) = first
                && peers.next().is_none()
            {
                if out.links.len() >= MAX_LINKS {
                    out.truncated = true;
                    out.link_candidates_partial = true;
                    return;
                }
                let (from, to) = if reverse { (b, a) } else { (a, b) };
                out.links.push(Link {
                    candidate_id: digest(format!(
                        "genzu.structure.candidate.v1\0{}\0{}\0{}\0{kind}",
                        out.snapshot_id, from.anchor_id, to.anchor_id
                    )),
                    from_anchor_id: from.anchor_id.clone(),
                    to_anchor_id: to.anchor_id.clone(),
                    kind,
                    status: "candidate",
                });
            } else if out.gaps.len() < MAX_LINKS {
                out.gaps.push(Gap {
                    anchor_id: a.anchor_id.clone(),
                    kind,
                    reason: if first.is_some() {
                        "ambiguous_static_targets"
                    } else {
                        "no_unique_static_target"
                    },
                });
            } else {
                out.truncated = true;
                out.link_candidates_partial = true;
            }
        };
        if matches!(a.kind, "jpa_jpql" | "jpa_native_table") {
            resolve("query_access", "jpa_query", true, &|b, v| {
                b.source_id == a.source_id && Some(v) == owner
            });
        }
        match a.kind {
            "jpa_method" | "jpa_query" => {
                resolve("repository_method", "jpa_repository", true, &|b, v| {
                    b.source_id == a.source_id && Some(v) == owner
                })
            }
            "mybatis_include" | "mybatis_result_ref" => {
                let (kind, target) = if a.kind == "mybatis_include" {
                    ("include_fragment", "mybatis_fragment")
                } else {
                    ("statement_result", "mybatis_result_map")
                };
                resolve(kind, target, false, &|_, v| v == value);
                let definition = if index
                    .get(&(
                        a.source_set_id.as_str(),
                        "mybatis_fragment",
                        owner.unwrap_or_default().to_owned(),
                    ))
                    .into_iter()
                    .flatten()
                    .any(|b| {
                        b.source_id == a.source_id
                            && b.kind == "mybatis_fragment"
                            && b.value.as_deref() == owner
                    }) {
                    "mybatis_fragment"
                } else {
                    "mybatis_statement"
                };
                resolve("mapper_reference", definition, true, &|b, v| {
                    b.source_id == a.source_id && Some(v) == owner
                });
            }
            "mybatis_method" => resolve("mapper_binding", "mybatis_statement", false, &|_, v| {
                v == value
            }),
            "mybatis_table"
            | "mybatis_fragment_table"
            | "mybatis_annotation_table"
            | "jpa_native_table"
            | "jpa_table" => {
                match a.kind {
                    "mybatis_fragment_table" => {
                        resolve("fragment_access", "mybatis_fragment", true, &|b, v| {
                            b.source_id == a.source_id && Some(v) == owner
                        })
                    }
                    "mybatis_table" | "mybatis_annotation_table" => resolve(
                        "mapper_access",
                        if a.kind == "mybatis_table" {
                            "mybatis_statement"
                        } else {
                            "mybatis_annotation"
                        },
                        true,
                        &|b, v| b.source_id == a.source_id && Some(v) == owner,
                    ),
                    "jpa_table" => resolve("entity_mapping", "jpa_entity", true, &|b, v| {
                        b.source_id == a.source_id && Some(v) == owner
                    }),
                    _ => {}
                }
                resolve("table_definition", "sql_create_table", false, &|_, v| {
                    v.eq_ignore_ascii_case(value)
                });
            }
            "jpa_repository" => resolve("repository_entity", "jpa_entity", false, &|_, v| {
                Some(v) == owner || v.rsplit('.').next() == owner
            }),
            "jpa_jpql" => resolve("jpql_entity", "jpa_entity", false, &|b, v| {
                v == value || b.related_value.as_deref() == Some(value)
            }),
            _ => {}
        }
    }
}
