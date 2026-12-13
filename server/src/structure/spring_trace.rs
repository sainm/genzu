//! Bounded Java call paths seeded by literal MVC, Struts and batch declarations.
//! A typed lexical call is a navigation candidate, never a runtime observation.
use super::{
    Anchor, FileMeta, MAX_ANCHORS, MAX_LINES, MAX_LINKS, Match, Structure, attribute, digest,
    qualified_java, tag_end,
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

#[derive(Clone, Debug)]
pub(crate) struct Token {
    pub(crate) text: String,
    pub(crate) line: usize,
    pub(crate) end: usize,
    pub(crate) literal: bool,
}
pub(crate) fn tokens(source: &str) -> Option<Vec<Token>> {
    let b = source.as_bytes();
    let mut i = 0;
    let mut line = 1;
    let mut out = Vec::new();
    // Java Unicode escapes are processed even in comments, before tokenization.
    if source.contains("\\u") {
        return None;
    }
    while i < b.len() {
        let start = i;
        let first = line;
        if out.len() >= 40_000 || line > 20_000 {
            return None;
        }
        let mut literal = false;
        match b[i] {
            c if c.is_ascii_whitespace() => {
                line += usize::from(c == b'\n');
                i += 1;
                continue;
            }
            b'/' if b.get(i + 1) == Some(&b'/') => {
                i = source[i..].find('\n').map_or(b.len(), |n| i + n);
                continue;
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                i += source[i + 2..].find("*/")? + 4;
                line += b[start..i].iter().filter(|c| **c == b'\n').count();
                continue;
            }
            q @ (b'"' | b'\'') => {
                let long = q == b'"' && b[i..].starts_with(b"\"\"\"");
                let delim = if long { 3 } else { 1 };
                i += delim;
                while i < b.len() && !(b[i] == q && (!long || b[i..].starts_with(b"\"\"\""))) {
                    if b[i] == b'\\' {
                        i += 1;
                    }
                    if i < b.len() {
                        i += 1;
                    }
                }
                if i >= b.len() {
                    return None;
                }
                i += delim;
                line += b[start..i].iter().filter(|c| **c == b'\n').count();
                literal = q == b'"';
            }
            c if c.is_ascii_alphanumeric() || matches!(c, b'_' | b'$') => {
                i += 1;
                while i < b.len() && (b[i].is_ascii_alphanumeric() || matches!(b[i], b'_' | b'$')) {
                    i += 1;
                }
            }
            _ => i += source[i..].chars().next()?.len_utf8(),
        }
        out.push(Token {
            text: source[start..i].into(),
            line: first,
            end: line,
            literal,
        });
    }
    Some(out)
}
fn sym(t: &[Token], i: usize, s: &str) -> bool {
    t.get(i).is_some_and(|x| !x.literal && x.text == s)
}
fn ident(t: &Token) -> bool {
    !t.literal && !t.text.contains('.') && qualified_java(&t.text)
}
fn literal(t: &Token) -> Option<&str> {
    if !t.literal || t.text.contains('\\') {
        return None;
    }
    let quote = if t.text.starts_with("\"\"\"") {
        "\"\"\""
    } else {
        "\""
    };
    t.text.strip_prefix(quote)?.strip_suffix(quote)
}
pub(crate) fn pairs(t: &[Token]) -> Option<Vec<usize>> {
    let mut out = vec![usize::MAX; t.len()];
    let mut stack = Vec::new();
    for (i, v) in t.iter().enumerate().filter(|(_, v)| !v.literal) {
        match v.text.as_str() {
            "(" | "{" | "[" => stack.push(i),
            ")" | "}" | "]" => {
                let start: usize = stack.pop()?;
                let expected = match v.text.as_str() {
                    ")" => "(",
                    "}" => "{",
                    _ => "[",
                };
                if !sym(t, start, expected) {
                    return None;
                }
                out[i] = start;
                out[start] = i;
            }
            _ => {}
        }
    }
    stack.is_empty().then_some(out)
}

#[derive(Clone, Debug)]
struct Span {
    first: usize,
    last: usize,
}
impl Span {
    fn new(a: &Token, b: &Token) -> Option<Self> {
        (b.end >= a.line && b.end - a.line < MAX_LINES).then_some(Self {
            first: a.line,
            last: b.end,
        })
    }
}
#[derive(Debug)]
struct Java {
    file: FileMeta,
    name: String,
    package: String,
    imports: Vec<String>,
    field_types: BTreeMap<String, String>,
    methods: Vec<Method>,
}
#[derive(Debug)]
struct Method {
    name: String,
    span: Option<Span>,
    route: Option<(String, String)>,
    batch: Option<&'static str>,
    // A factory defines a job to review, not a call path or a scheduled execution.
    job_factory: bool,
    declaration: Option<Span>,
    view: Option<String>,
    calls: Vec<(Option<String>, String)>,
    sql: Vec<(Span, Option<String>, Option<&'static str>)>,
    params: Vec<(Span, String)>,
}
fn annotation<'a>(t: &'a [Token], names: &[&str]) -> Option<(&'a str, &'a str)> {
    let p = pairs(t)?;
    let mut hit = None;
    let mut i = 0;
    while i < t.len() {
        if sym(t, i, "(") || sym(t, i, "[") || sym(t, i, "{") {
            i = p[i] + 1;
            continue;
        }
        if sym(t, i, "@")
            && let Some(n) = t.get(i + 1).map(|n| n.text.as_str())
            && names.contains(&n)
        {
            if hit.is_some() {
                return None;
            }
            let value = if sym(t, i + 2, "(") {
                let end = p[i + 2];
                let candidates = &t[i + 3..end];
                let item = match candidates {
                    [] => "",
                    [x] => literal(x)?,
                    [name, eq, x]
                        if (name.text == "value"
                            || n == "RequestParam" && name.text == "name"
                            || n != "RequestParam" && name.text == "path")
                            && eq.text == "=" =>
                    {
                        literal(x)?
                    }
                    _ => return None,
                };
                i = end;
                item
            } else {
                i += 1;
                ""
            };
            hit = Some((n, value));
        }
        i += 1;
    }
    hit
}

fn annotated(t: &[Token], name: &str) -> bool {
    t.windows(2)
        .any(|pair| pair[0].text == "@" && pair[1].text == name)
}

fn imported(imports: &[String], fqn: &str) -> bool {
    imports
        .iter()
        .any(|q| q == fqn || q.strip_suffix(".*") == fqn.rsplit_once('.').map(|x| x.0))
}

// Field injection and constructor injection have the same lexical type;
// deliberately skip generics, initializer expressions and multiple declarators.
fn field(segment: &[Token]) -> Option<(&str, &str)> {
    let [head @ .., ty, name] = segment else {
        return None;
    };
    let mut i = 0;
    while i < head.len() {
        if sym(head, i, "@") && head.get(i + 1).is_some_and(ident) {
            i += 2;
        } else if matches!(
            head[i].text.as_str(),
            "private" | "protected" | "public" | "final" | "transient"
        ) {
            i += 1;
        } else {
            return None;
        }
    }
    (ident(ty) && ident(name)).then_some((&ty.text, &name.text))
}

fn parse_java(file: &FileMeta, source: &str) -> Option<Java> {
    let t = tokens(source)?;
    let p = pairs(&t)?;
    // Permit a Struts base class or Tasklet interface without inferring
    // inherited methods, implementations, dispatch or dependency injection.
    let at = (0..t.len()).find(|&i| sym(&t, i, "class") && (i == 0 || !sym(&t, i - 1, ".")))?;
    let class = t.get(at + 1).filter(|v| ident(v))?;
    let brace = (at + 2..t.len()).find(|&i| sym(&t, i, "{"))?;
    let parents = &t[at + 2..brace];
    if !parents
        .iter()
        .all(|v| ident(v) || matches!(v.text.as_str(), "." | ","))
        || p[brace] + 1 != t.len()
        || file.relative_path.rsplit('/').next()?.strip_suffix(".java") != Some(class.text.as_str())
    {
        return None;
    }
    let mut package = None;
    let mut imports = Vec::new();
    let mut begin = 0;
    for i in 0..at {
        if !sym(&t, i, ";") {
            continue;
        }
        let value = t[begin + 1..i]
            .iter()
            .map(|v| v.text.as_str())
            .collect::<String>();
        if sym(&t, begin, "package") && qualified_java(&value) {
            package = Some(value);
        } else if sym(&t, begin, "import") {
            imports.push(value);
        }
        begin = i + 1;
    }
    let package = package?;
    let class_annot = &t[begin..at];
    if class_annot.iter().any(|x| x.text == "abstract") {
        return None;
    }
    let rest = annotated(class_annot, "RestController")
        && imported(
            &imports,
            "org.springframework.web.bind.annotation.RestController",
        );
    let controller = rest
        || (annotated(class_annot, "Controller")
            && imported(&imports, "org.springframework.stereotype.Controller"));
    let scheduled = imported(
        &imports,
        "org.springframework.scheduling.annotation.Scheduled",
    );
    let tasklet = imported(
        &imports,
        "org.springframework.batch.core.step.tasklet.Tasklet",
    ) && parents
        .windows(2)
        .any(|w| matches!(w[0].text.as_str(), "implements" | ",") && w[1].text == "Tasklet");
    let spring_job = imported(&imports, "org.springframework.context.annotation.Bean")
        && (imported(&imports, "org.springframework.batch.core.Job")
            || imported(&imports, "org.springframework.batch.core.job.Job"));
    let runner = imported(&imports, "org.springframework.boot.CommandLineRunner")
        && parents.windows(2).any(|w| {
            matches!(w[0].text.as_str(), "implements" | ",") && w[1].text == "CommandLineRunner"
        });
    let prefix = if class_annot
        .windows(2)
        .any(|x| x[0].text == "@" && x[1].text == "RequestMapping")
    {
        annotation(class_annot, &["RequestMapping"])
            .map(|x| x.1)
            .filter(|x| valid_route(x))
    } else {
        Some("")
    };
    let mut java = Java {
        file: file.clone(),
        name: format!("{package}.{}", class.text),
        package,
        imports,
        field_types: BTreeMap::new(),
        methods: Vec::new(),
    };
    let mut bodies = Vec::new();
    let mut cursor = brace + 1;
    let mut from = cursor;
    while cursor < p[brace] {
        if sym(&t, cursor, "(") || sym(&t, cursor, "[") {
            cursor = p[cursor] + 1;
            continue;
        }
        if sym(&t, cursor, ";") {
            if let Some((ty, name)) = field(&t[from..cursor]) {
                java.field_types.insert(name.into(), ty.into());
            }
            cursor += 1;
            from = cursor;
            continue;
        }
        if sym(&t, cursor, "{") {
            let end = p[cursor];
            let args_end = (from..cursor).rev().find(|&i| sym(&t, i, ")")).filter(|i| {
                *i + 1 == cursor
                    || sym(&t, *i + 1, "throws")
                        && t[*i + 2..cursor]
                            .iter()
                            .all(|v| ident(v) || matches!(v.text.as_str(), "." | ","))
            });
            if let Some(args_end) = args_end {
                let open = p[args_end];
                if open >= from + 2
                    && ident(&t[open - 1])
                    && t[open - 1].text != class.text
                    && !t[from..open - 1].iter().any(|x| x.text == "new")
                {
                    bodies.push((from, open, args_end, cursor, end));
                }
            }
            cursor = end + 1;
            from = cursor;
            continue;
        }
        cursor += 1;
    }
    for (from, open, args_end, body, end) in bodies {
        let annotations = &t[from..open - 1];
        let batch = if scheduled && annotated(annotations, "Scheduled") && open + 1 == args_end {
            Some("@Scheduled")
        } else if tasklet && t[open - 1].text == "execute" {
            Some("Tasklet.execute")
        } else if runner && t[open - 1].text == "run" {
            Some("CommandLineRunner.run")
        } else {
            None
        };
        let route = if controller {
            annotation(
                annotations,
                &[
                    "GetMapping",
                    "PostMapping",
                    "DeleteMapping",
                    "PatchMapping",
                    "PutMapping",
                    "RequestMapping",
                ],
            )
            .and_then(|(method, path)| {
                if !imported(
                    &java.imports,
                    &format!("org.springframework.web.bind.annotation.{method}"),
                ) || !path.is_empty() && !valid_route(path)
                {
                    return None;
                }
                let prefix = prefix?;
                let merged = format!("{}{}", prefix.trim_end_matches('/'), path);
                let route = if merged.is_empty() {
                    "/".into()
                } else {
                    merged
                };
                Some((
                    if method == "RequestMapping" {
                        "ANY".to_owned()
                    } else {
                        method.strip_suffix("Mapping")?.to_ascii_uppercase()
                    },
                    route,
                ))
            })
        } else {
            None
        };
        let returns: Vec<_> = (body + 1..end).filter(|&i| sym(&t, i, "return")).collect();
        let view = if !rest
            && route.as_ref().is_some_and(|r| r.0 == "GET")
            && !annotations.iter().any(|a| a.text == "ResponseBody")
            && !class_annot.iter().any(|a| a.text == "ResponseBody")
            && let [i] = returns.as_slice()
            && sym(&t, i + 2, ";")
        {
            literal(&t[i + 1])
                .filter(|s| safe_view(s))
                .map(str::to_owned)
        } else {
            None
        };
        let args = &t[open + 1..args_end];
        let params = if route.is_some() {
            request_params(args)
        } else {
            Vec::new()
        };
        let in_body = &t[body + 1..end];
        let mut calls = Vec::new();
        let mut sql = Vec::new();
        for i in body + 1..end {
            if !ident(&t[i]) || !sym(&t, i + 1, "(") {
                continue;
            }
            let close = p[i + 1];
            if close >= end {
                continue;
            }
            let receiver = if i >= 2 && sym(&t, i - 1, ".") && ident(&t[i - 2]) && i - 2 > body {
                let field = &t[i - 2].text;
                if !java.field_types.contains_key(field)
                    || (i >= 4 && sym(&t, i - 3, ".") && !sym(&t, i - 4, "this"))
                    || args.iter().any(|a| a.text == *field)
                    || in_body.windows(3).any(|a| {
                        ident(&a[0])
                            && a[1].text == *field
                            && matches!(a[2].text.as_str(), "=" | ";" | "," | ")" | ":")
                    })
                {
                    continue;
                }
                Some(field.clone())
            } else if i > 0 && !sym(&t, i - 1, ".") && !sym(&t, i - 1, "new") {
                None
            } else {
                continue;
            };
            let called = t[i].text.clone();
            if let Some(field) = &receiver
                && java
                    .field_types
                    .get(field)
                    .is_some_and(|f| f == "JdbcTemplate")
                && java
                    .imports
                    .iter()
                    .any(|q| q == "org.springframework.jdbc.core.JdbcTemplate")
                && matches!(
                    called.as_str(),
                    "update"
                        | "execute"
                        | "query"
                        | "queryForObject"
                        | "queryForList"
                        | "queryForMap"
                        | "batchUpdate"
                )
            {
                let arg = &t[i + 2];
                let Some(span) = Span::new(&t[i - 2], arg) else {
                    continue;
                };
                let unresolved = if let Some(text) = literal(arg)
                    && (sym(&t, i + 3, ",") || sym(&t, i + 3, ")"))
                {
                    super::persistence::sql_targets(text, false, |_, table, access| {
                        sql.push((span.clone(), Some(table.to_ascii_lowercase()), access));
                    })
                } else {
                    true
                };
                if unresolved {
                    sql.push((span, None, None));
                }
                continue;
            }
            calls.push((receiver, called));
        }
        java.methods.push(Method {
            name: t[open - 1].text.clone(),
            span: Span::new(&t[from], &t[end]),
            route,
            batch,
            job_factory: spring_job
                && annotated(annotations, "Bean")
                && matches!(annotations, [.., prev, ty] if prev.text != "." && ty.text == "Job"),
            declaration: Span::new(&t[from], &t[open - 1]),
            view,
            calls,
            sql,
            params,
        });
    }
    Some(java)
}

// Use the same declarations as the trace graph, without its display
// limits. Additional lexical listener candidates always need human review.
pub(super) fn batch_declarations(
    file: &FileMeta,
    source: &str,
    mut emit: impl FnMut(usize, usize, &str, &str),
) {
    if ![
        "Scheduled",
        "CommandLineRunner",
        "org.springframework.batch.core",
        "Tasklet",
        "KafkaListener",
        "RabbitListener",
        "JmsListener",
    ]
    .iter()
    .any(|name| source.contains(name))
    {
        return;
    }
    let mut scheduled_spans = BTreeSet::new();
    if let Some(java) = parse_java(file, source) {
        for m in &java.methods {
            let entry = m.batch.or(m.job_factory.then_some("@Bean Job"));
            if let (Some(batch), Some(span)) = (entry, m.declaration.as_ref()) {
                if batch == "@Scheduled" {
                    scheduled_spans.extend(span.first..=span.last);
                }
                emit(
                    span.first,
                    span.last,
                    "java_batch_entry",
                    &format!("{batch} — {}#{}", java.name, m.name),
                );
            }
        }
    }
    if let Some(t) = tokens(source) {
        for (i, token) in t.iter().enumerate().filter(|(_, v)| v.text == "@") {
            let mut j = i + 1;
            while sym(&t, j + 1, ".") {
                j += 2;
            }
            let Some(name) = t.get(j) else { continue };
            let kind = match name.text.as_str() {
                "Scheduled" if !scheduled_spans.contains(&token.line) => "java_batch_entry",
                "KafkaListener" | "RabbitListener" | "JmsListener" => "message_listener",
                _ => continue,
            };
            emit(token.line, name.end, kind, &format!("@{}", name.text));
        }
    }
}

fn request_params(args: &[Token]) -> Vec<(Span, String)> {
    let Some(p) = pairs(args) else {
        return Vec::new();
    };
    let mut result = Vec::new();
    let mut i = 0;
    let mut start = 0;
    while i <= args.len() {
        if i == args.len() || sym(args, i, ",") {
            let segment = &args[start..i];
            let annotation = segment
                .windows(2)
                .position(|x| x[0].text == "@" && x[1].text == "RequestParam");
            if let Some(index) = annotation
                && let Some(last) = segment.last().filter(|x| ident(x))
            {
                let literal_name = annotation_name(segment, index, last.text.as_str());
                if let Some(name) = literal_name.filter(|name| qualified_java(name))
                    && let Some(span) = Span::new(&segment[index], last)
                {
                    result.push((span, name.to_owned()));
                }
            }
            start = i + 1;
        } else if sym(args, i, "(") || sym(args, i, "[") || sym(args, i, "{") {
            i = p[i];
        }
        i += 1;
    }
    result
}
fn annotation_name<'a>(s: &'a [Token], index: usize, default: &'a str) -> Option<&'a str> {
    if !sym(s, index + 2, "(") {
        return Some(default);
    }
    let (name, val) = annotation(s, &["RequestParam"])?;
    if name != "RequestParam" {
        return None;
    }
    Some(if val.is_empty() { default } else { val })
}

fn safe_view(s: &str) -> bool {
    !s.is_empty()
        && s.len() < 200
        && s.split('/').all(|p| {
            !p.is_empty()
                && p.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
        })
}
fn valid_route(s: &str) -> bool {
    s.starts_with('/')
        && s.len() < 240
        && !s.contains("//")
        && s[1..].split('/').all(|p| {
            if let Some(v) = p.strip_prefix('{').and_then(|x| x.strip_suffix('}')) {
                qualified_java(v)
            } else {
                p.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.' | b'~'))
            }
        })
}
fn form_path(s: &str) -> Option<String> {
    let s = s.strip_prefix("@{")?.strip_suffix('}')?;
    if let Some((route, tail)) = s.split_once('(') {
        if !valid_route(route) {
            return None;
        }
        let variables: BTreeSet<_> = route
            .split('/')
            .filter_map(|p| p.strip_prefix('{')?.strip_suffix('}'))
            .collect();
        let mut named = BTreeSet::new();
        for arg in tail.strip_suffix(')')?.split(',') {
            let (k, v) = arg.trim().split_once('=')?;
            let variable = v.trim().strip_prefix("${")?.strip_suffix('}')?;
            if !qualified_java(variable) || !named.insert(k.trim()) {
                return None;
            }
        }
        (named == variables).then(|| route.into())
    } else {
        (valid_route(s) && !s.contains('{')).then(|| s.into())
    }
}

#[derive(Default)]
pub(super) struct Trace {
    java: Vec<Java>,
    templates: Vec<(FileMeta, Vec<Form>)>,
}
struct Form {
    span: Span,
    route: Option<String>,
    method: Option<String>,
    fields: Vec<(Span, String)>,
}

fn forms(source: &str) -> Vec<Form> {
    let mut out: Vec<Form> = Vec::new();
    let mut active: Option<usize> = None;
    let mut at = 0;
    let mut line = 1;
    let b = source.as_bytes();
    while at < b.len() && out.len() < 300 {
        let Some(offset) = source[at..].find('<') else {
            break;
        };
        let start = at + offset;
        line += b[at..start].iter().filter(|n| **n == b'\n').count();
        let first = line;
        let tail = &source[start..];
        let end = if let Some(comment) = tail.strip_prefix("<!--") {
            let Some(pos) = comment.find("-->") else {
                break;
            };
            start + pos + 7
        } else {
            let Some(pos) = tag_end(tail.as_bytes()) else {
                break;
            };
            let end = start + pos + 1;
            let tag = &source[start + 1..end - 1];
            let split = tag
                .find(|c: char| c.is_ascii_whitespace() || c == '/')
                .unwrap_or(tag.len());
            let name = &tag[..split];
            let attrs = &tag[split..];
            let last = first + b[start..end].iter().filter(|n| **n == b'\n').count();
            if tag.trim().eq_ignore_ascii_case("/form") {
                active = None;
            }
            if matches!(name, "input" | "select" | "textarea")
                && let Some(index) = active
                && out[index].fields.len() < 100
                && last - first < MAX_LINES
                && attribute(attrs, "th:field").is_none()
                && attribute(attrs, "th:name").is_none()
                && attribute(attrs, "th:attr").is_none()
                && let Some(field) = attribute(attrs, "name").filter(|v| qualified_java(v))
            {
                if field == "_method" {
                    out[index].method = None;
                } else {
                    out[index].fields.push((Span { first, last }, field.into()));
                }
            }

            if matches!(
                name.to_ascii_lowercase().as_str(),
                "script" | "style" | "textarea"
            ) {
                let closing = format!("</{}", name.to_ascii_lowercase());
                let Some(pos) = b[end..]
                    .windows(closing.len())
                    .position(|x| x.eq_ignore_ascii_case(closing.as_bytes()))
                else {
                    break;
                };
                line += b[start..end + pos].iter().filter(|n| **n == b'\n').count();
                at = end + pos;
                continue;
            }
            if name.eq_ignore_ascii_case("form") && attribute(attrs, "th:action").is_none() {
                active = None;
            }
            if name.eq_ignore_ascii_case("form")
                && let Some(action) = attribute(attrs, "th:action")
                && last - first < MAX_LINES
            {
                let method = attribute(attrs, "method")
                    .unwrap_or("GET")
                    .to_ascii_uppercase();
                active = Some(out.len());
                out.push(Form {
                    fields: Vec::new(),
                    span: Span { first, last },
                    route: form_path(action),
                    method: (attribute(attrs, "th:method").is_none()
                        && attribute(attrs, "th:attr").is_none()
                        && matches!(method.as_str(), "GET" | "POST"))
                    .then_some(method),
                });
            }
            end
        };
        line += b[start..end].iter().filter(|n| **n == b'\n').count();
        at = end;
    }
    out
}

fn module(path: &str, needle: &str) -> Option<String> {
    if let Some((root, _)) = path.split_once(&format!("/{needle}/")) {
        return Some(root.into());
    }
    path.starts_with(&format!("{needle}/")).then(String::new)
}
type MethodKey = (usize, usize);
impl Trace {
    pub(super) fn add(&mut self, profile: &str, file: &FileMeta, source: &str) {
        if profile == "spring"
            && let Some(java) = parse_java(file, source)
        {
            self.java.push(java);
        } else if profile == "thymeleaf" {
            self.templates.push((file.clone(), forms(source)));
        }
    }

    pub(super) fn finish(&self, output: &mut Structure) {
        if output.truncated {
            return;
        }
        let mut by_class: BTreeMap<(&str, &str), Vec<usize>> = BTreeMap::new();
        for (k, c) in self.java.iter().enumerate() {
            by_class
                .entry((&c.file.source_set_id, &c.name))
                .or_default()
                .push(k);
        }
        let mut route_index: BTreeMap<(String, String, String, String), Vec<MethodKey>> =
            BTreeMap::new();
        for (c, j) in self.java.iter().enumerate() {
            let Some(root) = module(&j.file.relative_path, "src/main/java") else {
                continue;
            };
            for (m, v) in j.methods.iter().enumerate() {
                if let Some((verb, path)) = &v.route {
                    route_index
                        .entry((
                            j.file.source_set_id.clone(),
                            root.clone(),
                            verb.clone(),
                            path.clone(),
                        ))
                        .or_default()
                        .push((c, m));
                }
            }
        }
        let mut tables = BTreeMap::new();
        for a in output
            .anchors
            .iter()
            .filter(|a| a.kind == "sql_create_table")
        {
            if let Some(name) = &a.value {
                tables
                    .entry((a.source_set_id.clone(), name.to_ascii_lowercase()))
                    .or_insert_with(Vec::new)
                    .push(a.anchor_id.clone());
            }
        }
        let mut method_nodes = BTreeMap::new();
        let mut queue = VecDeque::new();
        for (template, forms) in &self.templates {
            let Some(root) = module(&template.relative_path, "src/main/resources/templates") else {
                continue;
            };
            for form in forms {
                let value = form
                    .route
                    .as_ref()
                    .zip(form.method.as_ref())
                    .map(|(route, verb)| format!("{verb} {route}"));
                let Some(src) = push(
                    output,
                    "thymeleaf",
                    template,
                    &form.span,
                    "thymeleaf_form",
                    value.clone(),
                    value.is_none().then_some("missing_or_dynamic_literal"),
                ) else {
                    return;
                };
                if let Some((verb, route)) = form.method.as_ref().zip(form.route.as_ref()) {
                    let candidates = route_index
                        .get(&(
                            template.source_set_id.clone(),
                            root.clone(),
                            verb.clone(),
                            route.clone(),
                        ))
                        .map(Vec::as_slice)
                        .unwrap_or_default();
                    if let [key] = candidates {
                        if let Some(dst) = self.method_node(output, &mut method_nodes, *key) {
                            link(output, &src, &dst, "thymeleaf_form_route");
                            queue.push_back((*key, 0));
                            let class = &self.java[key.0];
                            let method = &class.methods[key.1];
                            for (span, field) in &form.fields {
                                let mut params =
                                    method.params.iter().filter(|(_, name)| name == field);
                                if let (Some((target, _)), None) = (params.next(), params.next())
                                    && let Some(left) = push(
                                        output,
                                        "thymeleaf",
                                        template,
                                        span,
                                        "thymeleaf_form_field",
                                        Some(field.clone()),
                                        None,
                                    )
                                    && let Some(right) = push(
                                        output,
                                        "spring",
                                        &class.file,
                                        target,
                                        "spring_request_parameter",
                                        Some(field.clone()),
                                        None,
                                    )
                                {
                                    link(output, &left, &right, "form_request_parameter");
                                }
                            }
                        }
                    } else {
                        gap(output, &src, "thymeleaf_form_route", !candidates.is_empty());
                    }
                } else {
                    gap(output, &src, "thymeleaf_form_route", false);
                }
            }
        }
        // Use the same verb, module and source-set constraints for JSP and
        // Thymeleaf. Arbitrary EL, relative paths and method overrides are not
        // interpreted. JSP forms outside a web module remain separate.
        let jsp_routes: Vec<_> = output
            .anchors
            .iter()
            .filter(|a| a.kind == "jsp_form_action")
            .filter_map(|a| {
                let key = (
                    a.source_set_id.clone(),
                    module(&a.relative_path, "src/main/webapp")?,
                    a.related_value.clone()?,
                    a.value.clone()?,
                );
                Some((a.anchor_id.clone(), route_index.get(&key)?))
            })
            .collect();
        for (src, routes) in jsp_routes {
            if let [key] = routes.as_slice()
                && let Some(dst) = self.method_node(output, &mut method_nodes, *key)
            {
                link(output, &src, &dst, "jsp_form_route");
                queue.push_back((*key, 0));
            } else {
                gap(output, &src, "jsp_form_route", routes.len() > 1);
            }
        }

        // Seed direct routes as well: an API-only service has no Thymeleaf
        // page. Link each declaration to its own method, never to every
        // method in the class or to another handler with the same path.
        for (c, j) in self.java.iter().enumerate() {
            for (m, method) in j.methods.iter().enumerate() {
                let Some(declaration) = method.declaration.as_ref() else {
                    continue;
                };
                let entry = if let Some((verb, path)) = &method.route {
                    (
                        "spring_route_entry",
                        format!("{verb} {path}"),
                        "spring_handler",
                    )
                } else if let Some(batch) = method.batch {
                    (
                        "java_batch_entry",
                        format!("{batch} — {}#{}", j.name, method.name),
                        "batch_handler",
                    )
                } else {
                    continue;
                };
                let Some(src) = push(
                    output,
                    "spring",
                    &j.file,
                    declaration,
                    entry.0,
                    Some(entry.1),
                    None,
                ) else {
                    return;
                };
                if let Some(dst) = self.method_node(output, &mut method_nodes, (c, m)) {
                    link(output, &src, &dst, entry.2);
                    queue.push_back(((c, m), 0));
                } else {
                    gap(output, &src, entry.2, false);
                }
            }
        }

        // Only explicitly mapped action classes, not every class named
        // *Action. Treat overloaded/inherited dispatch as unresolved.
        let actions: BTreeSet<_> = output
            .links
            .iter()
            .filter(|e| e.kind == "declared_action_class")
            .map(|e| e.to_anchor_id.as_str())
            .collect();
        let mut mapped = Vec::new();
        let mut persistence = BTreeMap::new();
        for a in &output.anchors {
            let Some(value) = &a.value else { continue };
            if actions.contains(a.anchor_id.as_str()) {
                mapped.push((a.anchor_id.clone(), a.source_set_id.clone(), value.clone()));
            }
            if matches!(
                a.kind,
                "jpa_method" | "jpa_query" | "mybatis_method" | "mybatis_annotation"
            ) {
                persistence
                    .entry((a.source_set_id.clone(), value.clone()))
                    .or_insert_with(Vec::new)
                    .push(a.anchor_id.clone());
            }
        }
        for (src, group, action) in mapped {
            let Some([c]) = by_class
                .get(&(group.as_str(), action.as_str()))
                .map(Vec::as_slice)
            else {
                gap(output, &src, "struts_handler", false);
                continue;
            };
            let mut targets = self.java[*c]
                .methods
                .iter()
                .enumerate()
                .filter(|(_, m)| matches!(m.name.as_str(), "execute" | "perform"));
            let first = targets.next();
            if let Some((m, _)) = first
                && targets.next().is_none()
                && let Some(dst) = self.method_node(output, &mut method_nodes, (*c, m))
            {
                link(output, &src, &dst, "struts_handler");
                queue.push_back(((*c, m), 0));
            } else {
                gap(output, &src, "struts_handler", first.is_some());
            }
        }

        let mut seen = BTreeSet::new();
        let mut visited_sql = BTreeMap::new();
        while let Some((key, depth)) = queue.pop_front() {
            if !seen.insert(key) {
                continue;
            }
            if output.truncated {
                return;
            }
            let Some(src) = self.method_node(output, &mut method_nodes, key) else {
                continue;
            };
            let j = &self.java[key.0];
            let method = &j.methods[key.1];
            if depth < 5 {
                for (receiver, name) in &method.calls {
                    let target_class = if let Some(field) = receiver {
                        let Some(ty) = j.field_types.get(field) else {
                            continue;
                        };
                        let explicit: Vec<_> = j
                            .imports
                            .iter()
                            .filter(|i| i.rsplit('.').next() == Some(ty))
                            .collect();
                        let fqn = match explicit.as_slice() {
                            [ty] => (*ty).clone(),
                            [] => format!("{}.{ty}", j.package),
                            _ => continue,
                        };
                        let classes = by_class
                            .get(&(j.file.source_set_id.as_str(), fqn.as_str()))
                            .map(Vec::as_slice)
                            .unwrap_or_default();
                        let declarations = persistence
                            .get(&(j.file.source_set_id.clone(), format!("{fqn}.{name}")))
                            .map(Vec::as_slice)
                            .unwrap_or_default();
                        match (classes, declarations) {
                            ([id], []) => *id,
                            ([], [dst]) => {
                                link(output, &src, dst, "java_persistence_call");
                                continue;
                            }
                            _ => {
                                gap(
                                    output,
                                    &src,
                                    "java_typed_call",
                                    !classes.is_empty() || !declarations.is_empty(),
                                );
                                continue;
                            }
                        }
                    } else {
                        key.0
                    };
                    let mut positions = self.java[target_class]
                        .methods
                        .iter()
                        .enumerate()
                        .filter(|(_, v)| v.name == *name);
                    let Some((index, _)) = positions.next() else {
                        if receiver.is_some() {
                            gap(output, &src, "java_typed_call", false);
                        }
                        continue;
                    };
                    if positions.next().is_some() {
                        gap(output, &src, "java_typed_call", true);
                        continue;
                    }
                    let child = (target_class, index);
                    if child == key {
                        continue;
                    }
                    if let Some(dst) = self.method_node(output, &mut method_nodes, child) {
                        link(output, &src, &dst, "java_typed_call");
                        queue.push_back((child, depth + 1));
                    } else {
                        gap(output, &src, "java_typed_call", false);
                    }
                }
            } else if !method.calls.is_empty() {
                gap(output, &src, "java_depth_limit", false);
            }
            for (span, table, access) in &method.sql {
                let sql_key = (
                    &j.file.source_id,
                    span.first,
                    span.last,
                    table.as_deref(),
                    access,
                );
                let id = if let Some(id) = visited_sql.get(&sql_key) {
                    Some(String::clone(id))
                } else {
                    let id = push(
                        output,
                        "spring",
                        &j.file,
                        span,
                        "spring_jdbc_sql",
                        table.clone(),
                        table.is_none().then_some("dynamic_sql"),
                    );
                    if let Some(id) = &id {
                        if let Some(a) = output.anchors.last_mut() {
                            a.access = *access;
                        }
                        visited_sql.insert(sql_key, id.clone());
                    }
                    id
                };
                if let Some(id) = id {
                    let Some(table) = table else {
                        gap(output, &id, "jdbc_literal_sql", false);
                        continue;
                    };
                    link(output, &src, &id, "jdbc_literal_sql");
                    let ddl = tables
                        .get(&(j.file.source_set_id.clone(), table.to_ascii_lowercase()))
                        .map(Vec::as_slice)
                        .unwrap_or_default();
                    if let [target] = ddl {
                        link(output, &id, target, "literal_sql_table");
                    } else {
                        gap(output, &id, "literal_sql_table", !ddl.is_empty());
                    }
                }
            }
        }
        for (c, j) in self.java.iter().enumerate() {
            let Some(root) = module(&j.file.relative_path, "src/main/java") else {
                continue;
            };
            for (m, method) in j.methods.iter().enumerate() {
                let Some(view) = &method.view else {
                    continue;
                };
                let path = format!(
                    "{}src/main/resources/templates/{view}.html",
                    if root.is_empty() {
                        String::new()
                    } else {
                        format!("{root}/")
                    }
                );
                let peers: Vec<_> = self
                    .templates
                    .iter()
                    .filter(|(f, _)| {
                        f.relative_path == path && f.source_set_id == j.file.source_set_id
                    })
                    .collect();
                if let ([peer], Some(src)) = (
                    peers.as_slice(),
                    self.method_node(output, &mut method_nodes, (c, m)),
                ) && let Some(dst) = push(
                    output,
                    "thymeleaf",
                    &peer.0,
                    &Span { first: 1, last: 1 },
                    "thymeleaf_template",
                    Some(view.clone()),
                    None,
                ) {
                    link(output, &src, &dst, "spring_returns_template");
                }
            }
        }
    }
    fn method_node(
        &self,
        output: &mut Structure,
        nodes: &mut BTreeMap<MethodKey, String>,
        key: MethodKey,
    ) -> Option<String> {
        if let Some(id) = nodes.get(&key) {
            return Some(id.clone());
        }
        let class = &self.java[key.0];
        let method = &class.methods[key.1];
        let suffix = method
            .route
            .as_ref()
            .map(|(verb, route)| format!(" — {verb} {route}"))
            .unwrap_or_default();
        let label = format!("{}#{}{suffix}", class.name, method.name);
        let id = push(
            output,
            "spring",
            &class.file,
            method.span.as_ref()?,
            "java_trace_method",
            Some(label),
            None,
        )?;
        nodes.insert(key, id.clone());
        Some(id)
    }
}
fn push(
    output: &mut Structure,
    profile: &'static str,
    file: &FileMeta,
    span: &Span,
    kind: &'static str,
    value: Option<String>,
    note: Option<&'static str>,
) -> Option<String> {
    if output.anchors.len() >= MAX_ANCHORS {
        output.truncated = true;
        output.link_candidates_partial = true;
        return None;
    }
    let at = output.anchors.len();
    output.push(
        profile,
        file,
        Match {
            first: span.first,
            last: span.last,
            kind,
            value,
            note,
            related_value: None,
        },
    );
    output.anchors.get(at).map(|a: &Anchor| a.anchor_id.clone())
}
fn link(output: &mut Structure, from: &str, to: &str, kind: &'static str) {
    let candidate_id = digest(format!(
        "genzu.structure.candidate.v1\0{}\0{from}\0{to}\0{kind}",
        output.snapshot_id
    ));
    if !output.trace_links.insert(candidate_id.clone()) {
        return;
    }
    if output.links.len() >= MAX_LINKS {
        output.truncated = true;
        output.link_candidates_partial = true;
        return;
    }
    output.links.push(super::Link {
        candidate_id,
        from_anchor_id: from.into(),
        to_anchor_id: to.into(),
        kind,
        status: "candidate",
    });
}
fn gap(output: &mut Structure, from: &str, kind: &'static str, ambiguous: bool) {
    if output.gaps.len() >= MAX_LINKS {
        output.truncated = true;
        output.link_candidates_partial = true;
        return;
    }
    output.gaps.push(super::Gap {
        anchor_id: from.into(),
        kind,
        reason: if ambiguous {
            "ambiguous_static_targets"
        } else {
            "no_unique_static_target"
        },
    });
}

#[cfg(test)]
mod tests {
    use super::super::Structure;
    use super::{form_path, forms, parse_java};
    use crate::{
        FileMeta, Import, InputFile, NewRun, ReadRequest, Repository, archive::decode_zip,
    };
    use std::{fs, path::PathBuf};

    struct Temp(PathBuf);
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn inventory(input: Import) -> (Temp, Repository, std::sync::Arc<Structure>) {
        let started = std::time::Instant::now();
        let dir =
            Temp(std::env::temp_dir().join(format!("genzu-spring-trace-{}", uuid::Uuid::new_v4())));
        let repo = Repository::open(dir.0.clone()).unwrap();
        let snap = repo.import("work", input).unwrap();
        let run = repo
            .create_run(
                "work",
                NewRun {
                    snapshot_id: snap.snapshot_id,
                    target: "公開判定".into(),
                    idempotency_key: "test-trace".into(),
                },
            )
            .unwrap();
        let output = repo.structure_index("work", &run.run_id, false).unwrap();
        eprintln!(
            "trace: {} files, {:?} excluded, {} scanned, {} anchors, {} links, {} gaps in {:?}",
            output.indexed_count,
            output.excluded_count,
            output.scanned_count,
            output.anchors.len(),
            output.links.len(),
            output.gaps.len(),
            started.elapsed()
        );
        (dir, repo, output)
    }
    fn assert_path(repo: &Repository, out: &Structure, names: &[&str], kinds: &[&str]) {
        let nodes: Vec<_> = names
            .iter()
            .map(|name| {
                out.anchors
                    .iter()
                    .find(|a| a.value.as_deref().is_some_and(|v| v.contains(name)))
                    .unwrap_or_else(|| {
                        panic!(
                            "missing {name}: {:?}",
                            out.anchors
                                .iter()
                                .filter_map(|a| a.value.as_deref())
                                .collect::<Vec<_>>()
                        )
                    })
            })
            .collect();
        for (pair, kind) in nodes.windows(2).zip(kinds) {
            let Some(edge) = out.links.iter().find(|l| {
                l.kind == *kind
                    && l.from_anchor_id == pair[0].anchor_id
                    && (l.to_anchor_id == pair[1].anchor_id
                        || pair[1].value == pair[0].value
                            && out
                                .anchors
                                .iter()
                                .any(|a| a.anchor_id == l.to_anchor_id && a.value == pair[1].value))
            }) else {
                panic!(
                    "missing {kind} link {} -> {}",
                    pair[0].value.as_deref().unwrap_or(""),
                    pair[1].value.as_deref().unwrap_or("")
                );
            };
            assert_eq!(edge.status, "candidate");
            for a in pair {
                let proof = repo
                    .evidence(
                        "work",
                        &out.snapshot_id,
                        ReadRequest {
                            source_id: a.source_id.clone(),
                            start_line: a.start_line,
                            end_line: a.end_line,
                        },
                    )
                    .unwrap();
                assert!(!proof.evidence_id.is_empty());
            }
        }
    }

    #[test]
    fn thymeleaf_routes_bind_only_supported_shapes() {
        assert_eq!(
            form_path("@{/changes/{id}/publication(id=${work.change.id})}").as_deref(),
            Some("/changes/{id}/publication")
        );
        assert!(form_path("@{${chosen}}").is_none());
        assert!(form_path("@{/changes/{id}/publication(other=${work.change.id})}").is_none());
        assert!(form_path("@{//other/changes}").is_none());
        let markup = r#"<!-- <form th:action="@{/fake}"> -->
        <SCRIPT>const t = '<form th:action="@{/fake}">';</SCRIPT>
        <form method='post' th:action="@{/saved}" th:method="${unresolved}">"#;
        let found = forms(markup);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].span.first, 3);
        assert!(found[0].method.is_none());
    }

    #[test]
    fn connects_template_controller_service_policy_and_sql_to_fixed_evidence() {
        let file = |path: &str, text: &str| InputFile {
            source_set_id: "sample".into(),
            relative_path: path.into(),
            text: text.into(),
            archive_origin: None,
        };
        let (_d, repo, out) = inventory(Import {
            vcs_origins: Vec::new(),
            excluded: Some(vec![]),
            files: vec![
                file(
                    "web/src/main/resources/templates/publication.html",
                    r#"<form th:action="@{/changes/{id}/publication(id=${work.id})}" method="post"></form>"#,
                ),
                file(
                    "web/src/main/java/demo/Controller.java",
                    r#"package demo;
import org.springframework.stereotype.Controller;
import org.springframework.web.bind.annotation.*;
import business.ReleaseService;
@Controller
@RequestMapping("/changes/{id}/publication")
public class Controller {
    private final ReleaseService service;
    @GetMapping
    public String page() {
        return "publication";
    }
    @PostMapping
    public String save(
        @PathVariable long id) {
        service.publish(id);
        return "redirect:/done";
    }
}"#,
                ),
                file(
                    "domain/src/main/java/business/ReleaseService.java",
                    r#"package business;
public class ReleaseService {
    private final ReleasePolicy policy;
    private final Records records;
    public void publish(long id) {
        if (allowed(id)) { records.write(id); }
    }
    boolean allowed(long id) {
        return policy.inspect(id);
    }
}"#,
                ),
                file(
                    "domain/src/main/java/business/ReleasePolicy.java",
                    r#"package business;
public class ReleasePolicy {
    boolean inspect(long id) {
        return id > 0;
    }
}"#,
                ),
                file(
                    "domain/src/main/java/business/Records.java",
                    r#"package business;
import org.springframework.jdbc.core.JdbcTemplate;
public class Records {
    private final JdbcTemplate jdbc;
    void write(long id) {
        jdbc.update("""
           INSERT INTO release_table (id) VALUES (?)
           """, id);
    }
}"#,
                ),
                file("db/schema.sql", "CREATE TABLE release_table (id BIGINT);"),
                file(
                    "other/src/main/java/demo/Unrelated.java",
                    r#"package demo;
import org.springframework.stereotype.Controller;
import org.springframework.web.bind.annotation.*;
@Controller
@RequestMapping("/changes/{id}/publication")
public class Unrelated {
    @PostMapping
    public String save() {
        return "unrelated";
    }
}"#,
                ),
            ],
        });
        assert_path(
            &repo,
            &out,
            &[
                "POST /changes/{id}/publication",
                "demo.Controller#save",
                "ReleaseService#publish",
                "ReleaseService#allowed",
                "ReleasePolicy#inspect",
            ],
            &[
                "thymeleaf_form_route",
                "java_typed_call",
                "java_typed_call",
                "java_typed_call",
            ],
        );
        assert_path(
            &repo,
            &out,
            &["ReleaseService#publish", "Records#write"],
            &["java_typed_call"],
        );
        assert_eq!(
            out.links
                .iter()
                .filter(|l| l.kind == "jdbc_literal_sql")
                .count(),
            1
        );
        assert_eq!(
            out.links
                .iter()
                .filter(|l| l.kind == "literal_sql_table")
                .count(),
            1
        );
        assert_eq!(
            out.links
                .iter()
                .filter(|l| l.kind == "spring_returns_template")
                .count(),
            1
        );
    }

    #[test]
    fn overloaded_or_shadowed_calls_are_not_invented() {
        let file = FileMeta {
            source_id: "j".into(),
            source_set_id: "sample".into(),
            relative_path: "src/main/java/demo/Web.java".into(),
            content_hash: "".into(),
            bytes: 0,
            lines: 0,
            archive_origin: None,
        };
        let src = r#"package demo;
public class Web {
    private final Helper service;
    void work(Helper service) {
        service.write();
    }
}"#;
        let parsed = parse_java(&file, src).unwrap();
        assert!(parsed.methods[0].calls.is_empty());
    }

    // GENZU_SHIRUBE_ZIP should point to git archive --format=zip <commit> samples/shirube.
    #[test]
    #[ignore = "requires an authorized local Shirube archive"]
    fn real_shirube_release_trace() {
        let zip =
            fs::read(std::env::var_os("GENZU_SHIRUBE_ZIP").expect("GENZU_SHIRUBE_ZIP")).unwrap();
        let (_d, repo, out) = inventory(decode_zip("shirube", &zip, false).unwrap());
        assert_path(
            &repo,
            &out,
            &[
                "POST /changes/{id}/publication",
                "ChangeReleaseController#publish",
                "ChangeReleaseService#publish",
                "ChangeReleaseService#blockers",
                "ReleasePolicy#inspect",
            ],
            &[
                "thymeleaf_form_route",
                "java_typed_call",
                "java_typed_call",
                "java_typed_call",
            ],
        );
        assert_path(
            &repo,
            &out,
            &["ChangeReleaseService#publish", "ChangeRepository#publish"],
            &["java_typed_call"],
        );
        for field in ["rev", "publisher"] {
            assert!(out.links.iter().any(|l| l.kind == "form_request_parameter"
                && out.anchors.iter().any(|a| a.anchor_id == l.from_anchor_id
                    && a.relative_path.ends_with("/changes/publication.html")
                    && a.value.as_deref() == Some(field))));
        }
        let table = out
            .anchors
            .iter()
            .find(|a| a.kind == "sql_create_table" && a.value.as_deref() == Some("change_release"))
            .unwrap();
        assert!(
            out.links
                .iter()
                .any(|l| l.kind == "literal_sql_table" && l.to_anchor_id == table.anchor_id)
        );
    }
    fn assert_chain(out: &Structure, start: (&str, &str), steps: &[(&str, &str, &str)]) {
        let mut nodes: Vec<_> = out
            .anchors
            .iter()
            .filter(|a| a.kind == start.0 && a.value.as_deref() == Some(start.1))
            .collect();
        for &(edge, kind, token) in steps {
            let targets: std::collections::BTreeSet<_> = out
                .links
                .iter()
                .filter(|l| {
                    l.kind == edge
                        && l.status == "candidate"
                        && nodes.iter().any(|a| a.anchor_id == l.from_anchor_id)
                })
                .map(|l| &l.to_anchor_id)
                .collect();
            let next: Vec<_> = out
                .anchors
                .iter()
                .filter(|a| {
                    targets.contains(&a.anchor_id)
                        && a.kind == kind
                        && a.value.as_deref().is_some_and(|s| s.contains(token))
                })
                .collect();
            assert!(
                !next.is_empty(),
                "missing {edge} -> {kind} {token} from {:?}, got {:?}",
                nodes.iter().map(|a| &a.value).collect::<Vec<_>>(),
                out.anchors
                    .iter()
                    .filter(|a| targets.contains(&a.anchor_id))
                    .map(|a| (&a.kind, &a.value))
                    .collect::<Vec<_>>()
            );
            nodes = next;
        }
    }

    #[test]
    #[ignore = "requires git archive of Apache Roller ca84e3c2b22d59ca48a3ea4fbd5a7dcf28c79e36"]
    fn roller_struts2_trace() {
        let zip = fs::read(std::env::var_os("GENZU_ROLLER_ZIP").unwrap()).unwrap();
        let (_d, _repo, out) = inventory(decode_zip("roller", &zip, false).unwrap());
        assert_chain(
            &out,
            ("jsp_struts_action", "entryEdit"),
            &[
                ("same_action_name", "struts_named_action", "entryEdit"),
                (
                    "declared_action_class",
                    "java_declared_class",
                    "editor.EntryEdit",
                ),
                ("struts_handler", "java_trace_method", "EntryEdit#execute"),
                (
                    "java_typed_call",
                    "java_trace_method",
                    "EntryEdit#requireEntry",
                ),
            ],
        );
        assert!(
            out.anchors
                .iter()
                .any(|a| a.relative_path.ends_with("EntryEdit.jsp")
                    && a.kind == "jsp_struts_action"
                    && a.value.is_none())
        );
        assert!(!out.truncated);
        assert!(out.link_candidates_partial);
    }

    #[test]
    #[ignore = "requires git archive of MyBatis JPetStore 015a0b4c074eaf139ebcbef9dbe80b99cf2841ae"]
    fn jpetstore_order_trace() {
        let zip = fs::read(std::env::var_os("GENZU_JPETSTORE_ZIP").unwrap()).unwrap();
        let (_d, _repo, out) = inventory(decode_zip("jpetstore", &zip, false).unwrap());
        for (statement, table) in [
            ("OrderMapper.insertOrder", "orders"),
            ("OrderMapper.insertOrderStatus", "orderstatus"),
            ("ItemMapper.updateInventoryQuantity", "inventory"),
            ("LineItemMapper.insertLineItem", "lineitem"),
        ] {
            assert_chain(
                &out,
                ("jsp_form_action", "/order/new"),
                &[
                    (
                        "jsp_form_route",
                        "java_trace_method",
                        "OrderController#newOrder — POST",
                    ),
                    (
                        "java_typed_call",
                        "java_trace_method",
                        "OrderService#insertOrder",
                    ),
                    ("java_persistence_call", "mybatis_method", statement),
                    ("mapper_binding", "mybatis_statement", statement),
                    (
                        "mapper_access",
                        "mybatis_table",
                        &table.to_ascii_uppercase(),
                    ),
                    // data.sql and schema.sql both declare the same tables:
                    // the trace must stop at the actual statement.
                ],
            );
            let target = out
                .anchors
                .iter()
                .find(|a| {
                    a.kind == "mybatis_table"
                        && a.access == Some("write")
                        && a.value.as_deref() == Some(&table.to_ascii_uppercase())
                        && a.related_value
                            .as_deref()
                            .is_some_and(|v| v.ends_with(statement))
                })
                .unwrap();
            assert!(out.gaps.iter().any(|g| g.anchor_id == target.anchor_id
                && g.kind == "table_definition"
                && g.reason == "ambiguous_static_targets"));
            assert!(
                !out.links
                    .iter()
                    .any(|l| l.from_anchor_id == target.anchor_id && l.kind == "table_definition")
            );
        }
        assert!(!out.truncated);
    }
}
