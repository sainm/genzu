//! Deterministic repository inventory and explainable chapter plan for a fixed source scope.
//! No build, runtime evaluation, network, external tools or AI calls take place here.

use crate::{Error, FileMeta, Repository, Result, digest, slug};
use quick_xml::{Reader, events::Event};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    time::SystemTime,
};

const SCANNER: &str = "project-profile-v3";
const CATALOG: &str = "reconstruction-v0.4";
const MAX_EXAMPLES: usize = 8;
// The web client pages modules and edges. Limit the expensive evidence payload only,
// not the number of source groups inspected, the total count, or the generation plan.
const MAX_RELATIONS: usize = 4096;
const MAX_MANIFEST_ENTRIES: usize = 4096;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectProfile {
    pub snapshot_id: String,
    pub scanner_version: String,
    pub status: String,
    pub coverage: ProfileCoverage,
    pub file_kinds: Vec<FileKind>,
    pub modules: Vec<ProjectModule>,
    pub relations: Vec<ModuleRelation>,
    pub relation_count: usize,
    pub claims: Vec<ProfileClaim>,
    pub gaps: Vec<ProfileGap>,
    pub plan: BookPlan,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileCoverage {
    pub indexed_count: usize,
    pub excluded_count: Option<usize>,
    pub unclassified_count: usize,
    pub unavailable_count: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileKind {
    pub kind: String,
    pub label: String,
    pub count: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectModule {
    pub module_id: String,
    pub label: String,
    pub path: String,
    pub source_set_id: String,
    pub roles: Vec<String>,
    pub source_count: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModuleRelation {
    pub from_module_id: String,
    pub to_module_id: String,
    pub kind: String,
    pub status: String,
    pub evidence: Vec<ProfileEvidence>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileEvidence {
    pub source_id: String,
    pub source_set_id: String,
    pub relative_path: String,
    pub start_line: usize,
    pub end_line: usize,
    pub evidence_id: String,
    pub excerpt_hash: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileClaim {
    pub claim_id: String,
    pub kind: String,
    pub label: String,
    pub status: String,
    pub reason: String,
    pub evidence: Vec<ProfileEvidence>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileGap {
    pub kind: String,
    pub reason: String,
    pub count: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BookPlan {
    pub catalog_version: String,
    pub entries: Vec<PlanEntry>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanEntry {
    pub catalog_id: String,
    pub book: String,
    pub title: String,
    pub status: String,
    pub reason: String,
    pub evidence: Vec<ProfileEvidence>,
}

type ModuleKey = (String, String);
type SignalMap = BTreeMap<&'static str, Vec<ProfileEvidence>>;

const KINDS: &[(&str, &str)] = &[
    ("application_code", "アプリケーションコード"),
    ("build", "ビルド・依存定義"),
    ("configuration", "設定"),
    ("ddl", "SQL・データ定義"),
    ("document", "設計・参照資料"),
    ("screen", "画面・クライアント画面"),
    ("test", "テスト"),
    ("other", "その他・未分類"),
];

fn basename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}
fn dirname(path: &str) -> &str {
    path.rsplit_once('/').map(|(d, _)| d).unwrap_or("")
}
fn extension(path: &str) -> &str {
    basename(path)
        .rsplit_once('.')
        .map(|(_, e)| e)
        .unwrap_or("")
}
fn is_build_manifest(name: &str) -> bool {
    matches!(
        name,
        "pom.xml"
            | "build.gradle"
            | "build.gradle.kts"
            | "settings.gradle"
            | "settings.gradle.kts"
            | "package.json"
            | "cargo.toml"
            | "go.mod"
            | "pyproject.toml"
            | "composer.json"
            | "gemfile"
            | "build.sbt"
            | "makefile"
            | "cmakelists.txt"
    ) || name.ends_with(".csproj")
}

pub(crate) fn classification(path: &str) -> &'static str {
    let name = basename(path);
    if path
        .split('/')
        .any(|p| matches!(p, "test" | "tests" | "__tests__" | "spec"))
        || [".test.", ".spec.", "test_"]
            .iter()
            .any(|s| name.contains(s))
    {
        return "test";
    }
    if is_build_manifest(name)
        || matches!(
            name,
            "gradlew"
                | "gradlew.bat"
                | "package-lock.json"
                | "cargo.lock"
                | "requirements.txt"
                | "yarn.lock"
                | "pnpm-lock.yaml"
                | "gemfile.lock"
        )
    {
        return "build";
    }
    match extension(path) {
        "sql" | "ddl" => "ddl",
        "jsp" | "jspx" | "html" | "htm" | "vue" | "svelte" | "ftl" | "mustache" | "erb"
        | "razor" | "cshtml" => "screen",
        "md" | "adoc" | "rst" | "txt" | "doc" | "docx" | "xls" | "xlsx" | "pdf" | "rtf" => {
            "document"
        }
        "java" | "kt" | "scala" | "groovy" | "go" | "rust" | "rs" | "py" | "js" | "jsx" | "ts"
        | "tsx" | "rb" | "php" | "cs" | "c" | "cc" | "cpp" | "h" | "hpp" | "swift" | "vb"
        | "sh" | "ps1" | "bat" | "ksh" | "job" | "mjs" | "cjs" => "application_code",
        "xml" | "yml" | "yaml" | "json" | "toml" | "ini" | "cfg" | "conf" | "properties" => {
            "configuration"
        }
        _ if name == "dockerfile" => "configuration",
        _ => "other",
    }
}

struct Source<'a> {
    snapshot_id: &'a str,
    file: &'a FileMeta,
    body: &'a str,
    lines: std::cell::OnceCell<Vec<&'a str>>,
}

impl Source<'_> {
    fn proof(&self, start: usize, end: usize) -> Option<ProfileEvidence> {
        let first = start.max(1);
        let last = end.min(self.file.lines);
        if first > last || last - first >= crate::MAX_LINES {
            return None;
        }
        // A manifest may supply thousands of edges. Never rescan the first N
        // lines of the same file for every single declaration.
        let excerpt = self
            .lines
            .get_or_init(|| self.body.lines().collect())
            .get(first - 1..last)?
            .join("\n");
        let excerpt_hash = digest(excerpt);
        let evidence_id = digest(format!(
            "genzu.evidence.v1\0{}\0{}\0{first}\0{last}\0{excerpt_hash}",
            self.snapshot_id, self.file.source_id
        ));
        Some(ProfileEvidence {
            source_id: self.file.source_id.clone(),
            source_set_id: self.file.source_set_id.clone(),
            relative_path: self.file.relative_path.clone(),
            start_line: first,
            end_line: last,
            evidence_id,
            excerpt_hash,
        })
    }

    fn find(&self, needle: &str) -> Option<ProfileEvidence> {
        self.body
            .lines()
            .position(|l| l.contains(needle))
            .and_then(|i| self.proof(i + 1, i + 1))
    }
}

fn put(map: &mut SignalMap, k: &'static str, value: Option<ProfileEvidence>) {
    if let Some(value) = value {
        let items = map.entry(k).or_default();
        if items.len() < MAX_EXAMPLES && !items.contains(&value) {
            items.push(value);
        }
    }
}

#[derive(Default)]
struct ModuleAccum {
    source_count: usize,
    roles: BTreeSet<String>,
    signals: SignalMap,
    forms: BTreeMap<String, ProfileEvidence>,
    routes: BTreeMap<String, Vec<ProfileEvidence>>,
}

#[derive(Default)]
struct BuildScan {
    maven: Option<ProfileEvidence>,
    maven_declared_children: Vec<(String, ProfileEvidence)>,
    maven_identity: Option<(String, String)>,
    maven_dependencies: Vec<(String, String, ProfileEvidence)>,
    maven_parent: Option<(String, String, ProfileEvidence)>,
    omitted_declarations: usize,
}
#[derive(Default)]
struct Pom {
    project: bool,
    group: String,
    artifact: String,
    parent_group: String,
    parent: Option<(String, String, usize, usize)>,
    omitted: usize,
    children: Vec<(String, usize)>,
    // A parent contributes inherited settings, not an application dependency.
    coordinates: Vec<(String, String, usize, usize)>,
}

// Read manifest declarations without evaluating XML entities, external DTDs or builds.
fn pom(body: &str) -> Option<Pom> {
    let mut reader = Reader::from_str(body);
    reader.config_mut().trim_text(true);
    let mut chain = Vec::<String>::new();
    let mut current = None;
    let mut out = Pom::default();
    let mut last_pos = 0usize;
    let mut last_line = 1usize;
    let mut text_line = 1usize;
    loop {
        let ev = reader.read_event().ok()?;
        let at = reader.buffer_position() as usize;
        let line = last_line;
        let end_line = last_line
            + body
                .as_bytes()
                .get(last_pos..at)?
                .iter()
                .filter(|&&b| b == b'\n')
                .count();
        last_pos = at;
        last_line = end_line;
        match ev {
            Event::Start(e) => {
                let name = std::str::from_utf8(e.local_name().as_ref())
                    .ok()?
                    .to_owned();
                if chain.is_empty() && name != "project" {
                    return None;
                }
                chain.push(name);
                match chain.last()?.as_str() {
                    "project" if chain.len() == 1 => out.project = true,
                    "parent" if chain.len() == 2 => {
                        current = Some((String::new(), String::new(), line))
                    }
                    "dependency" if chain.len() == 3 && chain[1] == "dependencies" => {
                        current = Some((String::new(), String::new(), line))
                    }
                    _ => (),
                }
                text_line = end_line;
            }
            Event::Text(e) => {
                // Coordinates and module declarations cannot be expressions we resolve.
                let val = std::str::from_utf8(e.as_ref()).ok()?.trim();
                if val.is_empty() || val.len() > 240 || val.contains(['$', '&']) {
                    continue;
                }
                let val = val.to_owned();
                let last = chain.last().map(String::as_str).unwrap_or("");
                let prev = chain.iter().rev().nth(1).map(String::as_str).unwrap_or("");
                match (chain.len(), last, prev) {
                    (2, "groupId", "project") => out.group = val,
                    (2, "artifactId", "project") => out.artifact = val,
                    (3, "module", "modules") => {
                        if out.children.len() < MAX_MANIFEST_ENTRIES {
                            out.children.push((val, text_line))
                        } else {
                            out.omitted += 1;
                        }
                    }
                    (3, "groupId", "parent") => {
                        out.parent_group = val.clone();
                        if let Some((g, _, _)) = &mut current {
                            *g = val;
                        }
                    }
                    (4, "groupId", "dependency") => {
                        if let Some((g, _, _)) = &mut current {
                            *g = val;
                        }
                    }
                    (3, "artifactId", "parent") | (4, "artifactId", "dependency") => {
                        if let Some((_, a, _)) = &mut current {
                            *a = val;
                        }
                    }
                    _ => (),
                }
            }
            Event::End(e) => {
                let n = chain.pop()?;
                if n.as_bytes() != e.local_name().as_ref() {
                    return None;
                }
                if ((n == "parent" && chain.len() == 1)
                    || (n == "dependency" && chain.len() == 2 && chain[1] == "dependencies"))
                    && let Some((g, a, begin)) = current.take()
                    && !g.is_empty()
                    && !a.is_empty()
                {
                    if n == "parent" {
                        out.parent = Some((g, a, begin, end_line));
                    } else if out.coordinates.len() < MAX_MANIFEST_ENTRIES {
                        out.coordinates.push((g, a, begin, end_line));
                    } else {
                        out.omitted += 1;
                    }
                }
            }
            Event::DocType(_) => return None,
            Event::Eof => break,
            _ => (),
        }
        if chain.len() > 48 {
            return None;
        }
    }
    (out.project && chain.is_empty()).then_some(out)
}

fn add_roles(path: &str, roles: &mut BTreeSet<String>, kind: &str) {
    for part in path.split('/') {
        let role = match part {
            "action" | "actions" | "Action" => "Action",
            "blogic" | "BLogic" => "BLogic",
            "datafunc" | "DataFunc" => "DataFunc",
            "dbaccess" | "DBAccess" => "DBAccess",
            "controller" | "controllers" => "Controller",
            "service" | "services" => "Service",
            "repository" | "repositories" => "Repository",
            "templates" => "テンプレート",
            "webapp" => "Web アプリケーション",
            "ddl" | "migration" => "データ定義",
            _ => continue,
        };
        roles.insert(role.to_owned());
    }
    if kind == "screen" {
        roles.insert("画面".into());
    }
    if kind == "ddl" {
        roles.insert("データ定義".into());
    }
}

fn classify_artifact(group: &str, artifact: &str) -> Option<&'static str> {
    match (group, artifact) {
        (
            "org.springframework.boot",
            "spring-boot-starter-parent"
            | "spring-boot-starter"
            | "spring-boot-starter-web"
            | "spring-boot-starter-webmvc",
        ) => Some("spring_boot"),
        ("org.springframework.boot", "spring-boot-starter-thymeleaf")
        | ("org.thymeleaf", "thymeleaf" | "thymeleaf-spring5" | "thymeleaf-spring6") => {
            Some("thymeleaf")
        }
        ("org.springframework", "spring-webmvc") => Some("spring_mvc"),
        ("org.apache.struts", a) if a.starts_with("struts-") || a.starts_with("struts2-") => {
            Some("struts")
        }
        ("struts", "struts") => Some("struts"),
        ("org.springframework.batch", "spring-batch-core")
        | ("org.springframework.boot", "spring-boot-starter-batch") => Some("spring_batch"),
        _ => None,
    }
}

// Comment masking that retains line numbers and protects quoted literals in JS/Java/Gradle.
fn source_lines(body: &str) -> Vec<(usize, String)> {
    let mut block = false;
    let mut html = false;
    let mut out = Vec::new();
    for (i, line) in body.lines().enumerate() {
        let mut safe = String::new();
        let mut quote = '\0';
        let mut escaped = false;
        let mut iter = line.chars().peekable();
        while let Some(c) = iter.next() {
            if html {
                if c == '-' && iter.peek() == Some(&'-') {
                    iter.next();
                    if iter.peek() == Some(&'>') {
                        iter.next();
                        html = false;
                    }
                }
                continue;
            }
            if block {
                if c == '*' && iter.peek() == Some(&'/') {
                    iter.next();
                    block = false;
                    safe.push(' ');
                }
                continue;
            }
            if quote != '\0' {
                safe.push(c);
                if escaped {
                    escaped = false;
                } else if c == '\\' {
                    escaped = true;
                } else if c == quote {
                    quote = '\0';
                }
                continue;
            }
            if c == '\'' || c == '"' {
                quote = c;
            } else if c == '/' && iter.peek() == Some(&'/') {
                break;
            } else if c == '/' && iter.peek() == Some(&'*') {
                iter.next();
                block = true;
                continue;
            } else if c == '<' && iter.peek() == Some(&'!') {
                let mut ahead = iter.clone();
                if [ahead.next(), ahead.next(), ahead.next()] == [Some('!'), Some('-'), Some('-')] {
                    iter = ahead;
                    html = true;
                    continue;
                }
            }
            safe.push(c);
        }
        out.push((i + 1, safe));
    }
    out
}

fn quoted_path(line: &str) -> Option<String> {
    let start = line.find(['"', '\''])?;
    let opener = line.as_bytes()[start] as char;
    let raw = &line[start + 1..];
    let path = raw.split_once(opener)?.0;
    static_path(path)
}

fn static_path(raw: &str) -> Option<String> {
    let path = raw.strip_suffix(".do").unwrap_or(raw);
    (path.starts_with('/')
        && path.len() <= 240
        && !path.starts_with("//")
        && path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/_.-{}:".contains(&b)))
    .then(|| path.to_owned())
}

fn form_path(line: &str) -> Option<String> {
    let (_, raw) = line.split_once("action=")?;
    let start = raw.find(['"', '\''])?;
    let opening = raw.as_bytes()[start] as char;
    let val = raw[start + 1..].split_once(opening)?.0;
    if let Some(template) = val.strip_prefix("@{").and_then(|v| v.strip_suffix('}')) {
        let path = template.split_once('(').map_or(template, |(p, _)| p);
        static_path(path)
    } else {
        static_path(val)
    }
}

fn remember_route(
    routes: &mut BTreeMap<String, Vec<ProfileEvidence>>,
    path: String,
    proof: ProfileEvidence,
) {
    if !path.is_empty() && (routes.len() < 1024 || routes.contains_key(&path)) {
        let routes = routes.entry(path).or_default();
        if !routes.contains(&proof) && routes.len() < 2 {
            routes.push(proof);
        }
    }
}

fn inspect(src: &Source<'_>, path: &str, kind: &str, out: &mut ModuleAccum, build: &mut BuildScan) {
    let file = basename(path);
    let signals = &mut out.signals;
    if kind == "test" || kind == "document" || kind == "other" {
        return;
    }
    if let Some(language) = match extension(path) {
        "java" => Some("java"),
        "kt" => Some("kotlin"),
        "scala" => Some("scala"),
        "ts" | "tsx" => Some("type_script"),
        "js" | "jsx" => Some("java_script"),
        "py" => Some("python"),
        "rs" => Some("rust"),
        "go" => Some("go"),
        "rb" => Some("ruby"),
        "php" => Some("php"),
        "cs" => Some("dotnet_csharp"),
        _ => None,
    } {
        put(signals, language, src.proof(1, 1));
    }
    if file == "pom.xml" {
        if let Some(p) = pom(src.body) {
            let xml = src.find("<project").or_else(|| src.proof(1, 1));
            put(signals, "maven", xml.clone());
            build.maven = xml;
            if !p.artifact.is_empty() {
                let group = if p.group.is_empty() {
                    p.parent_group
                } else {
                    p.group
                };
                if !group.is_empty() {
                    build.maven_identity = Some((group, p.artifact));
                }
            }
            build.omitted_declarations += p.omitted;
            if let Some((g, a, first, last)) = p.parent {
                if let Some(proof) = src.proof(first, last) {
                    if let Some(k) = classify_artifact(&g, &a) {
                        put(signals, k, Some(proof.clone()));
                    }
                    build.maven_parent = Some((g, a, proof));
                } else {
                    build.omitted_declarations += 1;
                }
            }
            for (child, line) in p.children {
                if let Some(proof) = src.proof(line, line) {
                    build.maven_declared_children.push((child, proof));
                }
            }
            for (g, a, first, last) in p.coordinates {
                if let Some(k) = classify_artifact(&g, &a) {
                    put(signals, k, src.proof(first, last));
                }
                if let Some(proof) = src.proof(first, last) {
                    build.maven_dependencies.push((g, a, proof));
                } else {
                    build.omitted_declarations += 1;
                }
            }
        } else {
            put(signals, "unreadable_manifest", src.proof(1, 1));
        }
        return;
    }
    if file == "package.json" {
        match serde_json::from_str::<serde_json::Value>(src.body) {
            Ok(v) if v.is_object() => {
                put(
                    signals,
                    "node",
                    src.find("\"name\"").or_else(|| src.proof(1, 1)),
                );
                for (pkg, signal) in [
                    ("react", "react"),
                    ("vue", "vue"),
                    ("@angular/core", "angular"),
                    ("express", "express"),
                    ("next", "next"),
                ] {
                    if ["dependencies", "devDependencies", "peerDependencies"]
                        .iter()
                        .any(|k| v[k].get(pkg).is_some())
                    {
                        put(signals, signal, src.find(&format!("\"{pkg}\"")));
                    }
                }
            }
            _ => put(signals, "unreadable_manifest", src.proof(1, 1)),
        };
        return;
    }
    if matches!(
        file,
        "build.gradle" | "build.gradle.kts" | "settings.gradle" | "settings.gradle.kts"
    ) {
        put(signals, "gradle", src.proof(1, 1));
    }
    for (name, signal) in [
        ("cargo.toml", "cargo"),
        ("pyproject.toml", "pyproject"),
        ("go.mod", "go_modules"),
        ("composer.json", "composer"),
        ("gemfile", "bundler"),
        ("build.sbt", "sbt"),
        ("cmakelists.txt", "cmake"),
        ("makefile", "make"),
    ] {
        if file == name {
            put(signals, signal, src.proof(1, 1));
        }
    }
    if file.ends_with(".csproj") {
        put(
            signals,
            "dotnet",
            src.find("<Project").or_else(|| src.proof(1, 1)),
        );
    }
    let mapstruct = src.body.contains("import org.mapstruct.Mapper;")
        || src.body.contains("@org.mapstruct.Mapper");
    let mut route_pending = false;
    let mut class_seen = false;
    let mut class_prefix = String::new();
    let mut prev = String::new();
    for (line_no, line) in source_lines(src.body) {
        let line = line.trim();
        if line.is_empty()
            || line.starts_with("--")
            || line.starts_with('#') && extension(path) != "cs"
        {
            continue;
        }
        let lower = line.to_ascii_lowercase();
        let proof = || src.proof(line_no, line_no);
        let ext = extension(path);
        if (ext == "xml"
            && line.starts_with("<mapper")
            && (line.contains("namespace") || line == "<mapper"))
            || (ext == "java"
                && (line.starts_with("import org.apache.ibatis.")
                    || (!mapstruct && (line == "@Mapper" || line.starts_with("@Mapper ")))))
        {
            put(signals, "mybatis", proof());
        }
        if ext == "java"
            && (line.starts_with("import jakarta.persistence.")
                || line.starts_with("import javax.persistence.")
                || line.contains("extends JpaRepository<")
                || line == "@Entity"
                || line.starts_with("@Entity(")
                || line.starts_with("@Entity ")
                || line.starts_with("import org.springframework.data.jpa."))
        {
            put(signals, "jpa", proof());
        }
        if matches!(ext, "jsp" | "jspx")
            && (lower.contains("<html:form") || lower.contains("<%@ taglib"))
        {
            put(signals, "jsp", proof());
        }
        if matches!(
            ext,
            "jsp"
                | "jspx"
                | "html"
                | "htm"
                | "vue"
                | "svelte"
                | "ftl"
                | "mustache"
                | "erb"
                | "cshtml"
        ) {
            if (lower.contains("<form")
                || lower.contains("<html:form")
                || lower.contains("<main")
                || lower.starts_with("<!doctype")
                || lower.contains("<body")
                || lower.contains("<template"))
                && !lower.starts_with("<template src=")
            {
                put(signals, "screen", proof());
            }
            if lower.contains("th:action=")
                || lower.contains("<html:form") && lower.contains("action=")
                || lower.contains("<form") && lower.contains("action=")
                || lower.contains("@submit=")
            {
                put(signals, "form", proof());
                if out.forms.len() < 1024
                    && let Some(path) = form_path(line)
                    && let Some(proof) = proof()
                {
                    out.forms.entry(path).or_insert(proof);
                }
            }
            if lower.contains(" th:") || lower.starts_with("th:") {
                put(signals, "thymeleaf_template", proof());
                put(signals, "screen", proof());
            }
        }
        if matches!(ext, "java" | "kt" | "scala") {
            if line.starts_with("@SpringBootApplication")
                || line.starts_with("import org.springframework.boot.")
            {
                put(signals, "spring_boot", proof());
            }
            if line.starts_with("@Controller")
                || line.starts_with("@RestController")
                || line.starts_with("import org.springframework.web.bind.annotation.")
            {
                put(signals, "spring_mvc", proof());
            }
            if [
                "@GetMapping",
                "@PostMapping",
                "@PutMapping",
                "@DeleteMapping",
                "@PatchMapping",
                "@RequestMapping",
            ]
            .iter()
            .any(|x| line.starts_with(x))
            {
                put(signals, "route", proof());
                route_pending = true;
                let mapping = line.split_once('(').map_or(line, |(n, _)| n).trim();
                let literal = match line.split_once('(') {
                    None => Some(String::new()),
                    Some((_, args)) if args.trim_start().starts_with(')') => Some(String::new()),
                    Some(_) => quoted_path(line),
                };
                if let Some(path) = literal {
                    if !class_seen && mapping == "@RequestMapping" {
                        class_prefix = path;
                    } else if class_seen && let Some(proof) = proof() {
                        remember_route(&mut out.routes, format!("{class_prefix}{path}"), proof);
                    }
                }
            }
            if line
                .split(|c: char| c.is_whitespace() || c == '<' || c == '{')
                .any(|p| p == "class")
            {
                class_seen = true;
            }
            if line.starts_with("@Scheduled")
                || line.starts_with("@EnableBatchProcessing")
                || (line.contains(" Job ")
                    && line.contains('(')
                    && (line.starts_with("public ") || line.starts_with("protected ")))
            {
                put(signals, "batch", proof());
            }
            if [
                "@FeignClient(",
                "@KafkaListener(",
                "@JmsListener(",
                "@RabbitListener(",
            ]
            .iter()
            .any(|prefix| line.starts_with(prefix))
            {
                put(signals, "external_interface", proof());
            }
            if line.starts_with("@Entity") || line.starts_with("@Table(") {
                put(signals, "orm", proof());
            }
            if line.contains("extends Action") && !line.starts_with('"') {
                out.roles.insert("Action".into());
            }
            if line.starts_with("@Controller") || line.starts_with("@RestController") {
                out.roles.insert("Controller".into());
            }
            if line.starts_with("@Service") {
                out.roles.insert("Service".into());
            }
            if line.starts_with("@Repository") {
                out.roles.insert("Repository".into());
            }
        }
        if matches!(ext, "js" | "ts" | "tsx" | "jsx") {
            if line.starts_with("createRoot(")
                || line.starts_with("ReactDOM.createRoot(")
                || line.starts_with("createApp(")
                || line.starts_with("bootstrapApplication(")
                || ((line.starts_with("import ") || line.starts_with("export "))
                    && line.contains("react-router"))
            {
                put(signals, "client_entry", proof());
                put(signals, "screen", proof());
            }
            if line.contains("fetch(") || line.contains("axios.") {
                put(signals, "client_http", proof());
            }
            if [
                "app.get(",
                "app.post(",
                "app.use(",
                "router.get(",
                "router.post(",
            ]
            .iter()
            .any(|x| line.starts_with(x))
            {
                put(signals, "route", proof());
                if let Some(path) = quoted_path(line)
                    && let Some(proof) = proof()
                {
                    remember_route(&mut out.routes, path, proof);
                }
            }
        }
        if matches!(ext, "xml")
            && file.contains("struts")
            && lower.starts_with("<action")
            && lower.contains("path=")
        {
            put(signals, "struts", proof());
            put(signals, "route", proof());
            if let Some(path) = line
                .split_once("path=")
                .and_then(|(_, args)| quoted_path(args))
                && let Some(proof) = proof()
            {
                remember_route(&mut out.routes, path, proof);
            }
        }
        if matches!(ext, "py")
            && ["@app.route(", "@app.get(", "@router.get(", "@app.post("]
                .iter()
                .any(|x| line.starts_with(x))
        {
            put(signals, "route", proof());
            if let Some(path) = quoted_path(line)
                && let Some(proof) = proof()
            {
                remember_route(&mut out.routes, path, proof);
            }
        }
        if matches!(ext, "sql" | "ddl") {
            let normalized = lower.split_whitespace().collect::<Vec<_>>().join(" ");
            let ddl = ["create table ", "create temporary table ", "create view "]
                .iter()
                .any(|x| normalized.starts_with(x));
            if ddl {
                put(signals, "ddl", proof());
            } else if lower.starts_with("table ") && prev == "create" {
                put(
                    signals,
                    "ddl",
                    src.proof(line_no.saturating_sub(1), line_no),
                );
            }
        }
        if matches!(ext, "yaml" | "yml" | "json")
            && ["openapi:", "swagger:", "\"openapi\":", "\"swagger\":"]
                .iter()
                .any(|x| lower.starts_with(x))
            && (lower.contains("'3.")
                || lower.contains("\"3.")
                || lower.contains(" 3.")
                || lower.contains("'2.")
                || lower.contains("\"2.")
                || lower.contains(" 2."))
        {
            put(signals, "api_contract", proof());
        } else if ext == "json"
            && line_no == 1
            && line.starts_with('{')
            && let Ok(json) = serde_json::from_str::<serde_json::Value>(src.body)
            && json.get("paths").is_some()
            && ["openapi", "swagger"].iter().any(|k| {
                json.get(k)
                    .and_then(|v| v.as_str())
                    .is_some_and(|v| v.starts_with("3.") || v.starts_with("2."))
            })
        {
            put(
                signals,
                "api_contract",
                src.find("\"openapi\"").or_else(|| src.find("\"swagger\"")),
            );
        }
        if matches!(file, "build.gradle" | "build.gradle.kts")
            && [
                "id(\"org.springframework.boot\")",
                "id('org.springframework.boot')",
                "id 'org.springframework.boot'",
                "id \"org.springframework.boot\"",
            ]
            .iter()
            .any(|x| line.starts_with(x))
        {
            put(signals, "spring_boot", proof());
        }
        if extension(path) == "jrxml" && lower.contains("<jasperreport") {
            put(signals, "report", proof());
        }
        if lower.starts_with("spring.config.import=")
            || (lower.starts_with("spring.datasource.url=") && !lower.ends_with('='))
        {
            put(signals, "boundary_config", proof());
        }
        if matches!(
            file,
            "dockerfile"
                | "compose.yml"
                | "compose.yaml"
                | "docker-compose.yml"
                | "docker-compose.yaml"
        ) && (lower.starts_with("from ")
            || lower.starts_with("services:")
            || lower.starts_with("entrypoint:"))
        {
            put(signals, "deployment", proof());
        }
        prev = lower;
    }
    if route_pending {
        out.roles.insert("Web 入口".into());
    }
}

fn claim(
    snapshot_id: &str,
    kind: &'static str,
    label: &'static str,
    status: &'static str,
    reason: &'static str,
    evidence: Vec<ProfileEvidence>,
) -> ProfileClaim {
    ProfileClaim {
        claim_id: digest(format!("{SCANNER}\0{snapshot_id}\0{kind}\0{label}")),
        kind: kind.into(),
        label: label.into(),
        status: status.into(),
        reason: reason.into(),
        evidence,
    }
}

fn select_evidence(signals: &SignalMap, keys: &[&str]) -> Vec<ProfileEvidence> {
    let mut result = Vec::new();
    for k in keys {
        if let Some(e) = signals.get(k) {
            for p in e {
                if !result.contains(p) {
                    result.push(p.clone());
                }
                if result.len() >= MAX_EXAMPLES {
                    return result;
                }
            }
        }
    }
    result
}

struct PlanRule {
    id: &'static str,
    book: &'static str,
    title: &'static str,
    required: bool,
    signals: &'static [&'static str],
    accepted: &'static str,
    pending: &'static str,
}

const PLAN: &[PlanRule] = &[
    PlanRule {
        id: "business_overview",
        book: "business",
        title: "業務の全体像・用例・共通ルール",
        required: true,
        signals: &[],
        accepted: "業務仕様書の本文。現行実装と資料上の仕様を区別して復元します。",
        pending: "",
    },
    PlanRule {
        id: "system_overview",
        book: "technical",
        title: "システム構成・モジュール・実装対応",
        required: true,
        signals: &[],
        accepted: "技術冊の本文。構成と実装対応を記載し、確認限界を明示します。",
        pending: "",
    },
    PlanRule {
        id: "evidence_register",
        book: "appendix",
        title: "根拠・未確認一覧",
        required: true,
        signals: &[],
        accepted: "二冊で共有する固定版の根拠と残課題です。",
        pending: "",
    },
    PlanRule {
        id: "screen",
        book: "technical",
        title: "画面仕様・画面遷移",
        required: false,
        signals: &["screen"],
        accepted: "画面テンプレートまたはクライアント入口を確認したため、画面仕様を対象にします。",
        pending: "対象範囲内で操作画面を確認できませんでした。画面の不存在は確定していません。",
    },
    PlanRule {
        id: "event",
        book: "technical",
        title: "イベント処理定義",
        required: false,
        signals: &["matched_event"],
        accepted: "同一モジュール内の画面イベントとルートの静的照合候補を確認しました。動作を実証したものではありません。",
        pending: "同一モジュールの画面イベントと処理入口の対応を確認できませんでした。動的参照などは調査候補です。",
    },
    PlanRule {
        id: "api",
        book: "technical",
        title: "API 仕様",
        required: false,
        signals: &["api_contract"],
        accepted: "OpenAPI／Swagger 契約の宣言を確認したため候補に採用します。実装と公開範囲は別途照合します。",
        pending: "独立した API 契約を確認できませんでした。Web の内部ルートだけでは外部公開を断定しません。",
    },
    PlanRule {
        id: "batch",
        book: "technical",
        title: "バッチ処理設計",
        required: false,
        signals: &["batch"],
        accepted: "定期処理またはバッチジョブに関わるコード宣言を確認しました。実行時刻・再開条件は別途検証します。",
        pending: "起動定義やスケジュール・ジョブの宣言を確認できませんでした。",
    },
    PlanRule {
        id: "external_interface",
        book: "technical",
        title: "外部インターフェース仕様",
        required: false,
        signals: &["external_interface"],
        accepted: "明示された外部連携定義を確認しました。",
        pending: "外部連携の境界・通信相手・異常時処理を確定できる根拠がありません。",
    },
    PlanRule {
        id: "data",
        book: "technical",
        title: "データ設計・テーブル定義",
        required: false,
        signals: &["ddl", "orm", "mybatis", "jpa"],
        accepted: "データ定義またはデータアクセスの記述を検出しました。テーブル定義がない場合、物理列・制約は別途確認します。",
        pending: "DDL、マイグレーションまたは明示的なテーブル定義を確認できませんでした。",
    },
    PlanRule {
        id: "important_class",
        book: "technical",
        title: "重要クラス・共通部品仕様",
        required: false,
        signals: &["important_class"],
        accepted: "利用実績のある重要な共通部品を根拠付きで確認しました。",
        pending: "利用実績と業務上の重要性は用例の実装経路から判断します。全クラス仕様は既定で生成しません。",
    },
    PlanRule {
        id: "report",
        book: "technical",
        title: "帳票・出力編集仕様",
        required: false,
        signals: &["report"],
        accepted: "帳票テンプレートを確認したため採用します。出力形式・項目の加工規則は別途照合します。",
        pending: "帳票の定義や出力形式を確定する資料を確認できませんでした。",
    },
];

const TECHNOLOGIES: &[(&str, &str, &str)] = &[
    ("maven", "build_tool", "Maven"),
    ("gradle", "build_tool", "Gradle"),
    ("node", "build_tool", "Node.js パッケージ構成"),
    ("cargo", "build_tool", "Cargo"),
    ("pyproject", "build_tool", "Python プロジェクト設定"),
    ("go_modules", "build_tool", "Go Modules"),
    ("composer", "build_tool", "Composer"),
    ("bundler", "build_tool", "Gemfile"),
    ("sbt", "build_tool", "sbt"),
    ("cmake", "build_tool", "CMake"),
    ("make", "build_tool", "Make"),
    ("java", "language", "Java"),
    ("kotlin", "language", "Kotlin"),
    ("scala", "language", "Scala"),
    ("type_script", "language", "TypeScript"),
    ("java_script", "language", "JavaScript"),
    ("python", "language", "Python"),
    ("rust", "language", "Rust"),
    ("go", "language", "Go"),
    ("ruby", "language", "Ruby"),
    ("php", "language", "PHP"),
    ("dotnet_csharp", "language", "C#"),
    ("dotnet", "build_tool", ".NET プロジェクト"),
    ("spring_boot", "framework", "Spring Boot"),
    ("spring_mvc", "framework", "Spring MVC"),
    ("thymeleaf", "framework", "Thymeleaf"),
    ("struts", "framework", "Struts"),
    ("jsp", "framework", "JSP"),
    ("react", "framework", "React"),
    ("vue", "framework", "Vue"),
    ("angular", "framework", "Angular"),
    ("express", "framework", "Express"),
    ("next", "framework", "Next.js"),
    ("spring_batch", "framework", "Spring Batch"),
    ("mybatis", "framework", "MyBatis"),
    ("jpa", "framework", "JPA／Spring Data JPA"),
    ("ddl", "data_definition", "DDL 宣言"),
    ("api_contract", "interface", "OpenAPI／Swagger 宣言"),
    (
        "boundary_config",
        "system_boundary",
        "データソース／外部設定の宣言",
    ),
];

fn module_id(key: &ModuleKey) -> String {
    digest(format!("{SCANNER}\0module\0{}\0{}", key.0, key.1))
}

fn ancestor(roots: &BTreeSet<ModuleKey>, group: &str, p: &str) -> ModuleKey {
    let mut path = dirname(p);
    loop {
        let candidate = (group.to_owned(), path.to_owned());
        if roots.contains(&candidate) || path.is_empty() {
            return candidate;
        }
        path = dirname(path);
    }
}

struct ProfileInputs {
    unavailable: usize,
    unclassified: usize,
    invalid_manifests: usize,
    missing_proof_manifests: usize,
    module_roots: BTreeSet<ModuleKey>,
    modules: BTreeMap<ModuleKey, ModuleAccum>,
    build: BTreeMap<ModuleKey, BuildScan>,
    kinds: BTreeMap<&'static str, usize>,
}

fn make_relations(build: &BTreeMap<ModuleKey, BuildScan>) -> (Vec<ModuleRelation>, usize) {
    let mut relations = vec![];
    let mut count = 0;
    let mut identities = BTreeMap::<(&str, &str, &str), Option<&ModuleKey>>::new();
    for (key, build) in build {
        if let Some((g, a)) = &build.maven_identity {
            identities
                .entry((&key.0, g, a))
                .and_modify(|x| *x = None)
                .or_insert(Some(key));
        }
    }
    for (from, origin) in build {
        let mut seen = BTreeSet::new();
        let mut add = |to: &ModuleKey, k: &'static str, p: &ProfileEvidence| {
            if from == to || !seen.insert((to.clone(), k)) {
                return;
            }
            count += 1;
            if relations.len() < MAX_RELATIONS {
                relations.push(ModuleRelation {
                    from_module_id: module_id(from),
                    to_module_id: module_id(to),
                    kind: k.into(),
                    status: "declared".into(),
                    evidence: vec![p.clone()],
                });
            }
        };
        for (rel, proof) in &origin.maven_declared_children {
            let rel = rel.strip_prefix("./").unwrap_or(rel);
            if rel.is_empty()
                || rel.contains(['\\', ':'])
                || rel.split('/').any(|p| matches!(p, "" | "." | ".."))
            {
                continue;
            }
            let local = if from.1.is_empty() {
                rel.to_owned()
            } else {
                format!("{}/{rel}", from.1)
            };
            let child = (from.0.clone(), local);
            if build.get(&child).is_some_and(|b| b.maven.is_some()) {
                add(&child, "contains_module", proof);
            }
        }
        if let Some((g, a, proof)) = &origin.maven_parent
            && let Some(Some(to)) = identities.get(&(from.0.as_str(), g, a))
        {
            add(to, "inherits_parent", proof);
        }
        for (g, a, proof) in &origin.maven_dependencies {
            if let Some(Some(to)) = identities.get(&(from.0.as_str(), g, a)) {
                add(to, "declared_dependency", proof);
            }
        }
    }
    (relations, count)
}

fn architecture(snapshot: &str, modules: &BTreeMap<ModuleKey, ModuleAccum>) -> Vec<ProfileClaim> {
    let server_rendered: Vec<_> = modules
        .iter()
        .filter(|(_, m)| {
            (m.signals.contains_key("thymeleaf_template")
                && (m.signals.contains_key("spring_mvc") || m.signals.contains_key("route")))
                || m.signals.contains_key("jsp")
                    && (m.signals.contains_key("struts") || m.signals.contains_key("route"))
        })
        .collect();
    let frontend: Vec<_> = modules
        .iter()
        .filter(|(_, m)| m.signals.contains_key("client_entry"))
        .collect();
    let backend: Vec<_> = modules
        .iter()
        .filter(|(_, m)| m.signals.contains_key("route"))
        .collect();
    let separated = frontend.iter().find_map(|(front_key, front)| {
        backend
            .iter()
            .find(|(back_key, _)| *front_key != *back_key && front_key.0 == back_key.0)
            .map(|(_, back)| (front, back))
    });
    let view = match (server_rendered.first(), separated) {
        (Some((_, server)), Some((client, back))) => claim(
            snapshot,
            "architecture",
            "サーバー描画と別フロントエンド構成が混在する候補",
            "candidate",
            "サーバー描画と別モジュールのクライアント入口・Web 入口を検出しました。実行経路や配備形態は確定していません。",
            [
                select_evidence(&server.signals, &["thymeleaf_template", "jsp", "route"])
                    .into_iter()
                    .take(2)
                    .collect::<Vec<_>>(),
                select_evidence(&client.signals, &["client_entry"])
                    .into_iter()
                    .take(1)
                    .collect(),
                select_evidence(&back.signals, &["route"])
                    .into_iter()
                    .take(1)
                    .collect(),
            ]
            .concat(),
        ),
        (Some((_, server)), None) => claim(
            snapshot,
            "architecture",
            "サーバー側描画の構成",
            "candidate",
            "同一モジュールでサーバーテンプレートと Web 入口を検出しました。稼働時の配備は未確認です。",
            [
                select_evidence(&server.signals, &["thymeleaf_template", "jsp"])
                    .into_iter()
                    .take(1)
                    .collect::<Vec<_>>(),
                select_evidence(&server.signals, &["spring_mvc", "route"])
                    .into_iter()
                    .take(1)
                    .collect(),
            ]
            .concat(),
        ),
        (None, Some((client, back))) => claim(
            snapshot,
            "architecture",
            "別フロントエンドの構成候補",
            "candidate",
            "同一ソース群の別モジュールにクライアント入口と Web 入口を確認しました。連携経路と独立配備は未確認です。",
            [
                select_evidence(&client.signals, &["client_entry"])
                    .into_iter()
                    .take(1)
                    .collect::<Vec<_>>(),
                select_evidence(&back.signals, &["route"])
                    .into_iter()
                    .take(1)
                    .collect(),
            ]
            .concat(),
        ),
        _ => claim(
            snapshot,
            "architecture",
            "前後端の構成は未確認",
            "unresolved",
            "テンプレートと Web 入口、または独立したクライアント入口の組合せを確認できません。依存ファイルの存在だけでは前後端分離としません。",
            vec![],
        ),
    };
    let deploy = claim(
        snapshot,
        "deployment",
        "独立した配備は未確認",
        "unresolved",
        "構成の分離と独立配備は別です。実際の起動・配備情報の根拠を確認してください。",
        modules
            .values()
            .filter_map(|m| m.signals.get("deployment").and_then(|v| v.first()))
            .take(MAX_EXAMPLES)
            .cloned()
            .collect(),
    );
    vec![view, deploy]
}

// Separate acquisition from scanning. A changed or missing blob invalidates the cache
// so freshness never masks the normal content/hash validation during recomputation.
fn cache_key(
    root: &Path,
    snapshot_id: &str,
    files: &[&FileMeta],
    groups: &BTreeSet<&str>,
) -> Option<String> {
    let mut key = format!("{SCANNER}\0{CATALOG}\0{snapshot_id}\0");
    for group in groups {
        key.push_str(group);
        key.push('\0');
    }
    for f in files {
        let m = fs::symlink_metadata(root.join("blobs").join(&f.content_hash)).ok()?;
        if !m.is_file() || m.len() != f.bytes as u64 {
            return None;
        }
        let t = m
            .modified()
            .ok()?
            .duration_since(SystemTime::UNIX_EPOCH)
            .ok()?;
        use std::fmt::Write;
        write!(key, "{}:{}:{};", f.source_id, t.as_secs(), t.subsec_nanos()).ok()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            write!(key, "{}:{}:{};", m.ino(), m.ctime(), m.ctime_nsec()).ok()?;
        }
    }
    Some(digest(key))
}

impl Repository {
    pub fn project_profile(&self, project: &str, snapshot_id: &str) -> Result<ProjectProfile> {
        self.project_profile_for_groups(project, snapshot_id, &[])
    }

    pub fn project_profile_for_groups(
        &self,
        project: &str,
        snapshot_id: &str,
        source_set_ids: &[String],
    ) -> Result<ProjectProfile> {
        let snapshot = self.snapshot(project, snapshot_id)?;
        let group_ids: BTreeSet<&str> = source_set_ids.iter().map(String::as_str).collect();
        for &g in &group_ids {
            slug(g)?;
            if !snapshot.files.iter().any(|f| f.source_set_id == g)
                && !snapshot
                    .excluded
                    .iter()
                    .flatten()
                    .any(|f| f.source_set_id == g)
            {
                return Err(Error::Invalid("索引済みの資料群に含まれない範囲です。"));
            }
        }
        let included = |group: &str| group_ids.is_empty() || group_ids.contains(group);
        let all_files: Vec<_> = snapshot
            .files
            .iter()
            .filter(|f| included(&f.source_set_id))
            .collect();
        if all_files.is_empty() && !group_ids.is_empty() {
            return Err(Error::Invalid(
                "索引済みの資料を含む範囲を選択してください。",
            ));
        }
        let excluded_count = snapshot
            .excluded
            .as_ref()
            .map(|e| e.iter().filter(|f| included(&f.source_set_id)).count());
        let project_root = self.project(project)?;
        let cached = cache_key(&project_root, snapshot_id, &all_files, &group_ids)
            .map(|key| project_root.join("project-profiles").join(key));
        if let Some(path) = &cached
            && let Ok(profile) = crate::read_json::<ProjectProfile>(path)
            && profile.snapshot_id == snapshot_id
            && profile.scanner_version == SCANNER
            && profile.coverage.indexed_count == all_files.len()
            && profile.coverage.excluded_count == excluded_count
            && profile.coverage.unavailable_count == 0
        {
            return Ok(profile);
        }
        let mut data = ProfileInputs {
            unavailable: 0,
            unclassified: 0,
            invalid_manifests: 0,
            missing_proof_manifests: 0,
            module_roots: BTreeSet::new(),
            modules: BTreeMap::new(),
            build: BTreeMap::new(),
            kinds: BTreeMap::new(),
        };
        for f in &all_files {
            let path = f.relative_path.to_ascii_lowercase();
            if classification(&path) != "test" && is_build_manifest(basename(&path)) {
                data.module_roots.insert((
                    f.source_set_id.clone(),
                    dirname(&f.relative_path).to_owned(),
                ));
            }
        }
        for f in &all_files {
            let path = f.relative_path.to_ascii_lowercase();
            let kind = classification(&path);
            *data.kinds.entry(kind).or_default() += 1;
            if kind == "other" {
                data.unclassified += 1;
            }
            let key = ancestor(&data.module_roots, &f.source_set_id, &f.relative_path);
            let module = data.modules.entry(key.clone()).or_default();
            module.source_count += 1;
            if kind != "test" {
                add_roles(&f.relative_path, &mut module.roles, kind);
            }
            let body = match self.content(project, f) {
                Ok(b) => b,
                Err(Error::Unavailable | Error::Missing) => {
                    data.unavailable += 1;
                    continue;
                }
                Err(error) => return Err(error),
            };
            if matches!(kind, "test" | "document" | "other") {
                continue;
            }
            let source = Source {
                snapshot_id,
                file: f,
                body: &body,
                lines: std::cell::OnceCell::new(),
            };
            if is_build_manifest(basename(&path)) && body.trim().is_empty() {
                data.missing_proof_manifests += 1;
            }
            let mut build = BuildScan::default();
            inspect(&source, &path, kind, module, &mut build);
            if build.maven.is_some() {
                data.build.insert(key, build);
            }
        }

        let mut signals = SignalMap::new();
        for module in data.modules.values() {
            for (signal, evidence) in &module.signals {
                for p in evidence {
                    put(&mut signals, signal, Some(p.clone()));
                }
            }
            for (path, form) in &module.forms {
                if let Some(routes) = module.routes.get(path)
                    && let Some(first) = routes.first()
                    && routes
                        .iter()
                        .all(|route| route.source_id == first.source_id)
                {
                    put(&mut signals, "matched_event", Some(form.clone()));
                    put(&mut signals, "matched_event", Some(first.clone()));
                }
            }
        }
        data.invalid_manifests = signals
            .get("unreadable_manifest")
            .map(Vec::len)
            .unwrap_or(0);

        let modules = data
            .modules
            .iter()
            .map(|(key, m)| ProjectModule {
                module_id: module_id(key),
                label: if key.1.is_empty() {
                    key.0.clone()
                } else {
                    basename(&key.1).into()
                },
                path: if key.1.is_empty() {
                    ".".into()
                } else {
                    key.1.clone()
                },
                source_set_id: key.0.clone(),
                roles: m.roles.iter().cloned().collect(),
                source_count: m.source_count,
            })
            .collect();
        let (relations, relation_count) = make_relations(&data.build);
        let mut claims = vec![];
        for &(key, kind, label) in TECHNOLOGIES {
            if let Some(proofs) = signals.get(key) {
                let (status, reason) = if kind == "language" {
                    ("observed", "該当する拡張子のソースファイルが索引済みです。")
                } else {
                    (
                        "declared",
                        "対象のファイル・設定・コードに宣言があります。ビルド／実行の成立は確認していません。",
                    )
                };
                claims.push(claim(
                    snapshot_id,
                    kind,
                    label,
                    status,
                    reason,
                    proofs.clone(),
                ));
            }
        }
        claims.extend(architecture(snapshot_id, &data.modules));
        let mut gaps = vec![];
        let mut gap = |kind, reason, count| {
            gaps.push(ProfileGap {
                kind: String::from(kind),
                reason: String::from(reason),
                count,
            });
        };
        if data.unavailable > 0 {
            gap(
                "unavailable",
                "索引済み資料を再読込できませんでした。破損や保管場所を確認してください。",
                data.unavailable,
            );
        }
        if data.unclassified > 0 {
            gap(
                "unclassified",
                "分類できない資料があります。業務上の対象外とは限りません。",
                data.unclassified,
            );
        }
        if let Some(n) = excluded_count {
            if n > 0 {
                gap(
                    "excluded",
                    "取込対象外の資料は鳥瞰・採否の調査対象に含まれません。",
                    n,
                );
            }
        } else {
            gap(
                "exclusion_receipt_unknown",
                "既存固定版の除外履歴がありません。未把握の範囲として扱います。",
                0,
            );
        }
        if relation_count > relations.len() {
            gap(
                "relation_display_limit",
                "参照候補の一部は表示上限を超えています。資料群を絞って確認してください。",
                relation_count - relations.len(),
            );
        }
        let omitted = data.build.values().map(|b| b.omitted_declarations).sum();
        if omitted > 0 {
            gap(
                "manifest_relation_limit",
                "宣言件数または根拠範囲の上限により、集計できなかった宣言があります。",
                omitted,
            );
        }
        if data.invalid_manifests + data.missing_proof_manifests > 0 {
            gap(
                "manifest_incomplete",
                "解析不能または空の宣言ファイルがあります。詳細を確認してください。",
                data.invalid_manifests + data.missing_proof_manifests,
            );
        }
        if signals.contains_key("form") && !signals.contains_key("matched_event") {
            gap(
                "event_link_pending",
                "画面イベントは存在しますが、同一モジュールの処理入口を静的に対応付けられませんでした。",
                0,
            );
        }

        let entries = PLAN
            .iter()
            .map(|r| {
                let mut evidence = select_evidence(&signals, r.signals);
                let accepted = r.required || !evidence.is_empty();
                if r.id == "system_overview" && evidence.is_empty() {
                    evidence = select_evidence(
                        &signals,
                        &[
                            "maven",
                            "gradle",
                            "node",
                            "cargo",
                            "pyproject",
                            "go_modules",
                            "route",
                            "ddl",
                        ],
                    );
                }
                if r.id == "event" && !accepted {
                    evidence = select_evidence(&signals, &["form"]);
                }
                if r.id == "api" && !accepted {
                    evidence = select_evidence(&signals, &["client_http", "route"]);
                }
                PlanEntry {
                    catalog_id: r.id.into(),
                    book: r.book.into(),
                    title: r.title.into(),
                    status: if accepted { "adopted" } else { "pending" }.into(),
                    reason: if accepted { r.accepted } else { r.pending }.into(),
                    evidence,
                }
            })
            .collect();
        let profile = ProjectProfile {
            snapshot_id: snapshot_id.to_owned(),
            scanner_version: SCANNER.into(),
            status: if gaps.is_empty() { "ready" } else { "partial" }.into(),
            coverage: ProfileCoverage {
                indexed_count: all_files.len(),
                excluded_count,
                unclassified_count: data.unclassified,
                unavailable_count: data.unavailable,
            },
            file_kinds: KINDS
                .iter()
                .filter_map(|&(kind, label)| {
                    data.kinds.get(kind).map(|&count| FileKind {
                        kind: kind.into(),
                        label: label.into(),
                        count,
                    })
                })
                .collect(),
            modules,
            relations,
            relation_count,
            claims,
            gaps,
            plan: BookPlan {
                catalog_version: CATALOG.into(),
                entries,
            },
        };
        if profile.coverage.unavailable_count == 0
            && let Some(path) = cached
        {
            // A cache write is an optimization, not a requirement for providing the result.
            let _ = crate::write_json(&path, &profile);
        }
        Ok(profile)
    }
}

/// Resolve only the requested source groups, independent of the UI preview.
pub(crate) fn module_paths<'a>(
    files: impl IntoIterator<Item = &'a FileMeta>,
) -> BTreeMap<String, String> {
    let files: Vec<_> = files.into_iter().collect();
    let roots = files
        .iter()
        .filter(|f| {
            let path = f.relative_path.to_ascii_lowercase();
            classification(&path) != "test" && is_build_manifest(basename(&path))
        })
        .map(|f| {
            (
                f.source_set_id.clone(),
                dirname(&f.relative_path).to_owned(),
            )
        })
        .collect();
    files
        .iter()
        .map(|f| {
            let (group, path) = ancestor(&roots, &f.source_set_id, &f.relative_path);
            (
                f.source_id.clone(),
                if path.is_empty() {
                    group
                } else {
                    format!("{group}/{path}")
                },
            )
        })
        .collect()
}
