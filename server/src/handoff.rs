use crate::{Error, Result, digest};
use rust_xlsxwriter::{Color, DocProperties, ExcelDateTime, Format, Url, Workbook};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Cursor, Write},
};
use zip::{ZipWriter, write::SimpleFileOptions};

#[path = "handoff_book.rs"]
mod book;
#[path = "handoff_templates.rs"]
mod templates;

pub(crate) fn author_fields(profile: &str) -> &'static [templates::TemplateField] {
    templates::select(profile, "main").map_or(&[], |s| s.fields)
}
pub fn template_schema() -> serde_json::Value {
    json!({
        "profiles": templates::PROFILES,
        "sourceRefLimits": {
            "default": crate::workflow::DEFAULT_SOURCE_REFS,
            "use_case": crate::workflow::USE_CASE_SOURCE_REFS
        }
    })
}

pub fn validate_template_fields(
    profile: &str,
    section: &str,
    fields: &BTreeMap<String, String>,
) -> Result<()> {
    templates::validate(profile, section, fields)
}

pub fn missing_template_fields(
    profile: &str,
    section: &str,
    fields: &BTreeMap<String, String>,
) -> Vec<&'static str> {
    templates::missing_required(profile, section, fields)
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputKind {
    Draft,
    Handoff,
}
impl OutputKind {
    fn label(self) -> &'static str {
        match self {
            Self::Draft => "草案（未交付）",
            Self::Handoff => "交付用（レビュー済み）",
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Package {
    pub project_id: String,
    pub run_id: String,
    pub snapshot_id: String,
    pub revision: u64,
    pub target: String,
    pub kind: OutputKind,
    pub reviewer: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delivery_scope: Option<DeliveryScope>,
    pub excluded_count: Option<usize>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub declared_vcs_origins: Vec<crate::VcsOrigin>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub resolved_vcs_origins: Vec<serde_json::Value>,
    pub sources: Vec<SourceRow>,
    pub statements: Vec<StatementRow>,
    pub citations: Vec<CitationRow>,
    pub reviews: Vec<ReviewRow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub generation: Option<GenerationSummary>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub graph: Option<Vec<u8>>,
}

impl Package {
    fn is_limited(&self) -> bool {
        self.delivery_scope
            .as_ref()
            .is_some_and(|s| s.mode == "limited")
    }

    // A limited package only contains approved statements. Counting its
    // filtered rows would incorrectly imply the full Run has no issues.
    // Report counts only; omitted narratives and evidence must stay omitted.
    fn limited_residual_summary(&self) -> Option<String> {
        let rows = &self
            .delivery_scope
            .as_ref()
            .filter(|s| s.mode == "limited")?
            .residuals;
        let outside = rows.iter().filter(|r| r.status == "outside_scope").count();
        let pending = rows.len() - outside;
        Some(format!(
            "未確認・留保等の記述：{pending} 件。確認済みで交付対象外の用例：{outside} 件。付録（appendix/residuals.csv）を参照。業務全体の網羅性は未確認。"
        ))
    }

    fn delivery_label(&self) -> &'static str {
        if self.is_limited() {
            "限定交付（確認済みの指定ユースケース）"
        } else if self
            .delivery_scope
            .as_ref()
            .is_some_and(|s| s.mode == "formal")
        {
            "正式交付（承認範囲内）"
        } else {
            self.kind.label()
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeliveryScope {
    pub mode: &'static str,
    pub use_case_ids: Vec<String>,
    pub discovery_complete: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub discovery_check: Option<crate::discovery::Check>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub discovery_entries: Option<Vec<crate::discovery::Entry>>,
    pub residuals: Vec<ResidualScopeRow>,
    pub reasons: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResidualScopeRow {
    pub statement_id: String,
    pub use_case_id: Option<String>,
    pub profile_id: String,
    pub status: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerationSummary {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan_revision: Option<usize>,
    pub source_set_ids: Vec<String>,
    pub indexed_count: usize,
    pub excluded_count: Option<usize>,
    pub unclassified_count: usize,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub file_dispositions: Vec<crate::generation::FileDisposition>,
    pub planned_profiles: Vec<String>,
    pub completed_units: usize,
    pub blocked_units: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceRow {
    pub source_id: Option<String>,
    pub source_set_id: String,
    pub relative_path: String,
    pub sha256: Option<String>,
    pub original_sha256: Option<String>,
    pub origin_encoding: Option<String>,
    pub status: String,
    pub reason: Option<String>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatementRow {
    pub id: String,
    pub profile_id: String,
    pub section_id: String,
    pub text: String,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub fields: BTreeMap<String, String>,
    pub status: String,
    pub reason: Option<String>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CitationRow {
    pub evidence_id: String,
    pub statement_id: String,
    pub side: String,
    pub source_role: &'static str,
    pub claim_fields: Vec<String>,
    pub source_id: String,
    pub source_set_id: String,
    pub relative_path: String,
    pub start_line: usize,
    pub end_line: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub locator: Option<String>,
    pub excerpt_sha256: String,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewRow {
    pub statement_id: String,
    pub decision: String,
    pub reason: Option<String>,
    pub next_owner: Option<String>,
    pub next_action: Option<String>,
}

type Row = Vec<String>;

const DESIGN: &[&str] = &[
    "記述 ID",
    "文書種別",
    "章",
    "設計記述",
    "根拠の区分",
    "調査上の留保",
    "レビュー判断",
];
const SOURCES: &[&str] = &[
    "資料 ID",
    "ソース群",
    "種別",
    "固定版",
    "相対パス",
    "位置",
    "索引本文 SHA-256",
    "原本 SHA-256",
    "原本文字コード",
    "状態",
    "対象範囲",
    "除外理由",
];
const EVIDENCE: &[&str] = &[
    "根拠 ID",
    "対象",
    "記述 ID",
    "資料／実装",
    "資料 ID",
    "ソース群",
    "相対パス",
    "開始行",
    "終了行",
    "原本の位置",
    "引用 SHA-256",
    "確認区分",
    "抜粋許可",
    "参照方法",
    "固定資料の区分",
    "対象項目",
    "対象項目キー",
];
const OPEN: &[&str] = &[
    "課題 ID",
    "記述 ID",
    "状態",
    "不明点・相違",
    "引継ぎ処置",
    "次担当",
    "次の確認",
    "根拠 ID",
];

fn nonempty(s: Option<&str>) -> bool {
    s.is_some_and(|s| !s.trim().is_empty())
}

fn validate(p: &Package) -> Result<()> {
    if p.statements.is_empty() {
        return Err(Error::Invalid("出力対象の記述がありません"));
    }
    let statements: BTreeMap<_, _> = p.statements.iter().map(|s| (s.id.as_str(), s)).collect();
    let reviews: BTreeMap<_, _> = p
        .reviews
        .iter()
        .map(|r| (r.statement_id.as_str(), r))
        .collect();
    let sources: BTreeMap<_, _> = p
        .sources
        .iter()
        .filter_map(|s| Some((s.source_id.as_deref()?, s)))
        .collect();
    if statements.len() != p.statements.len()
        || reviews.len() != p.reviews.len()
        || p.reviews
            .iter()
            .any(|r| !statements.contains_key(r.statement_id.as_str()))
        || p.citations.iter().any(|c| {
            !statements.contains_key(c.statement_id.as_str())
                || sources.get(c.source_id.as_str()).is_none_or(|s| {
                    s.relative_path != c.relative_path || s.source_set_id != c.source_set_id
                })
                || c.start_line == 0
                || c.end_line < c.start_line
        })
    {
        return Err(Error::Invalid("交付台帳の参照が一致しません"));
    }
    for s in &p.statements {
        if !s.fields.is_empty() {
            templates::validate(&s.profile_id, &s.section_id, &s.fields)?;
        }
    }
    if p.kind == OutputKind::Handoff {
        for s in &p.statements {
            let r = reviews
                .get(s.id.as_str())
                .ok_or(Error::Invalid("未レビューの記述があります"))?;
            if r.decision == "confirmed"
                && p.delivery_scope.is_some()
                && let Some(issue) = crate::quality::recovery_gap(&s.profile_id, &s.fields)
            {
                return Err(Error::Invalid(issue.action));
            }
            if r.decision == "confirmed"
                && !s.fields.is_empty()
                && !templates::missing_required(&s.profile_id, &s.section_id, &s.fields).is_empty()
            {
                return Err(Error::Invalid(
                    "確認済みの設計書行に必須項目の未入力があります",
                ));
            }
            if r.decision != "confirmed"
                && !(matches!(
                    r.decision.as_str(),
                    "deferred" | "carry_forward" | "carried_forward"
                ) && nonempty(r.reason.as_deref())
                    && nonempty(r.next_owner.as_deref())
                    && nonempty(r.next_action.as_deref()))
            {
                return Err(Error::Invalid("留保事項の理由・担当・次の確認が必要です"));
            }
        }
    }
    Ok(())
}

fn status_label(s: &str) -> &str {
    match s {
        "indexed" => "索引済み",
        "excluded" => "索引対象外",
        "observed" => "観測",
        "candidate" => "候補",
        "review_pending" => "照合待ち",
        "outside_scope" => "限定交付の範囲外",
        "unresolved" => "未確認",
        "conflict" => "不一致",
        "confirmed" => "確認済み",
        "deferred" | "carry_forward" | "carried_forward" => "留保・引継ぎ",
        "rejected" => "却下",
        "business" => "業務",
        "implementation" => "実装",
        "unsupported" => "形式非対応",
        "non_utf8_or_unreadable" => "UTF-8 以外または読取不可",
        "too_large" => "サイズ上限超過",
        "binary" => "バイナリ",
        s => s,
    }
}
fn claim_label(key: &str) -> &str {
    author_fields("use_case")
        .iter()
        .find(|f| f.key == key)
        .map_or(key, |f| f.label)
}

fn review_label(r: Option<&ReviewRow>) -> &str {
    r.map_or("未レビュー", |r| status_label(&r.decision))
}

fn csv(header: &[&str], rows: &[Row]) -> Vec<u8> {
    fn value(out: &mut String, cell: &str) {
        out.push('"');
        // Excel may discard initial whitespace before trying to interpret a formula.
        let trimmed = cell
            .trim_start_matches(|c: char| c.is_whitespace() || c.is_control() || c == '\u{feff}');
        if trimmed.starts_with(['=', '+', '-', '@', '＝', '＋', '－', '＠'])
            || cell.starts_with(['\t', '\r', '\n'])
        {
            out.push('\'');
        }
        for c in cell.chars() {
            if c == '"' {
                out.push('"');
            }
            out.push(c);
        }
        out.push('"');
    }
    let mut out = String::from("\u{feff}");
    for row in std::iter::once(header.to_vec())
        .chain(rows.iter().map(|r| r.iter().map(String::as_str).collect()))
    {
        for (i, s) in row.into_iter().enumerate() {
            if i != 0 {
                out.push(',');
            }
            value(&mut out, s);
        }
        out.push_str("\r\n");
    }
    out.into_bytes()
}

fn add_sheet(book: &mut Workbook, name: &str, header: &[&str], rows: &[Row]) -> Result<()> {
    let heading = Format::new()
        .set_bold()
        .set_font_color(Color::White)
        .set_background_color(Color::RGB(0x154357));
    let body = Format::new().set_text_wrap();
    let sheet = book.add_worksheet();
    sheet.set_name(name).map_err(|_| Error::Unavailable)?;
    sheet
        .set_freeze_panes(1, 0)
        .map_err(|_| Error::Unavailable)?;
    for (column, label) in header.iter().enumerate() {
        let width = match *label {
            "設計記述" | "不明点・相違" | "値" => 55,
            "相対パス" | "参照方法" | "次の確認" | "調査上の留保" => 38,
            _ => 22,
        };
        sheet
            .set_column_width(column as u16, width)
            .map_err(|_| Error::Unavailable)?;
        sheet
            .write_string_with_format(0, column as u16, *label, &heading)
            .map_err(|_| Error::Unavailable)?;
    }
    for (row, content) in rows.iter().enumerate() {
        for (column, cell) in content.iter().enumerate() {
            // Use literal cell storage, even for strings beginning with '+', '=' or '@'.
            sheet
                .write_string_with_format((row + 1) as u32, column as u16, cell, &body)
                .map_err(|_| Error::Unavailable)?;
        }
    }
    if !rows.is_empty() {
        sheet
            .autofilter(0, 0, rows.len() as u32, header.len() as u16 - 1)
            .map_err(|_| Error::Unavailable)?;
    }
    Ok(())
}

fn add_reading_sheet(
    book: &mut Workbook,
    name: &str,
    header: &[&str],
    rows: &[Row],
    overview: bool,
    evidence_rows: &BTreeMap<&str, usize>,
) -> Result<()> {
    let heading = Format::new()
        .set_font_name("Yu Gothic")
        .set_bold()
        .set_font_color(Color::White)
        .set_background_color(Color::RGB(0x14384D));
    let accent = Format::new()
        .set_font_name("Yu Gothic")
        .set_bold()
        .set_font_color(Color::RGB(0x14384D))
        .set_background_color(Color::RGB(0xE2F3EF))
        .set_text_wrap()
        .set_align(rust_xlsxwriter::FormatAlign::Top);
    let body = Format::new()
        .set_font_name("Yu Gothic")
        .set_font_size(11)
        .set_font_color(Color::RGB(0x203748))
        .set_text_wrap()
        .set_align(rust_xlsxwriter::FormatAlign::Top);
    let stripe = body.clone().set_background_color(Color::RGB(0xF3F7FA));
    let link = Format::new().set_font_name("Yu Gothic").set_hyperlink();
    let sheet = book.add_worksheet();
    sheet
        .set_landscape()
        .set_print_fit_to_pages(1, 0)
        .set_tab_color(Color::RGB(if overview { 0x128573 } else { 0x235573 }));
    sheet
        .set_repeat_rows(0, 0)
        .map_err(|_| Error::Unavailable)?;
    sheet
        .set_row_height(0, 30.0)
        .map_err(|_| Error::Unavailable)?;
    sheet.set_footer("&LGenzu&C&A&R&P / &N");
    sheet.set_name(name).map_err(|_| Error::Unavailable)?;
    sheet
        .set_freeze_panes(1, 0)
        .map_err(|_| Error::Unavailable)?;
    let widths: Vec<f64> = header
        .iter()
        .enumerate()
        .map(|(i, label)| {
            if overview && i == 1 {
                88.0
            } else if *label == "本文" {
                55.0
            } else if matches!(
                *label,
                "残っていること"
                    | "理由"
                    | "次の確認"
                    | "処理"
                    | "入力チェック"
                    | "条件"
                    | "例外・エラー"
                    | "開始条件"
                    | "判断条件"
                    | "完了条件"
                    | "例外時の対応"
                    | "参照対象"
                    | "更新対象・更新条件"
                    | "異常時の処理"
                    | "前提条件・操作"
                    | "期待結果"
            ) {
                36.0
            } else {
                23.0
            }
        })
        .collect();
    for (column, label) in header.iter().enumerate() {
        sheet
            .set_column_width(column as u16, widths[column])
            .map_err(|_| Error::Unavailable)?;
        sheet
            .write_string_with_format(0, column as u16, *label, &heading)
            .map_err(|_| Error::Unavailable)?;
    }
    for (idx, row) in rows.iter().enumerate() {
        let at = (idx + 1) as u32;
        let mut height = 25.0_f64;
        for (column, cell) in row.iter().enumerate() {
            let approx_chars = (widths[column] / 2.0).max(8.0) as usize;
            let lines: usize = cell
                .split('\n')
                .map(|s| s.chars().count().div_ceil(approx_chars).max(1))
                .sum();
            height = height.max(7.0 + lines as f64 * 16.0);
            let format = if overview && column == 0 {
                &accent
            } else if idx % 2 == 1 {
                &stripe
            } else {
                &body
            };
            if let Some(&row) = evidence_rows
                .get(cell.as_str())
                .filter(|_| header[column] == "照合番号")
            {
                let url = Url::new(format!("internal:'根拠'!A{row}")).set_text(cell);
                sheet
                    .write_url_with_format(at, column as u16, url, &link)
                    .map_err(|_| Error::Unavailable)?;
            } else {
                sheet
                    .write_string_with_format(at, column as u16, cell, format)
                    .map_err(|_| Error::Unavailable)?;
            }
        }
        sheet
            .set_row_height(at, height.min(400.0))
            .map_err(|_| Error::Unavailable)?;
    }
    if !overview && !rows.is_empty() {
        sheet
            .autofilter(0, 0, rows.len() as u32, header.len() as u16 - 1)
            .map_err(|_| Error::Unavailable)?;
    }
    Ok(())
}

fn sheet_name(profile: &str, index: usize) -> String {
    let label = match profile {
        "business_rule" => "業務ルール",
        "implementation_map" => "実装対応",
        "screen_spec" => "画面仕様・未分類",
        "event_processing" => "イベント処理",
        "database" => "DB処理",
        "external_interface" => "外部インターフェース",
        "batch" => "バッチ処理",
        _ => "文書種別",
    };
    format!("{:02}_{}", index + 1, label)
}

pub(crate) fn canonical_use_case_id(id: &str) -> bool {
    id.len() <= 40
        && id.strip_prefix("UC-").is_some_and(|tail| {
            tail.split('-').all(|part| {
                !part.is_empty()
                    && part
                        .bytes()
                        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
            })
        })
}

/// Index only links present in this package. This is intentionally not a
/// Run-wide join: restricted packages must never borrow a rule from another UC.
struct RuleUse<'a> {
    id: &'a str,
    cases: BTreeSet<&'a str>,
}
struct TraceScope<'a> {
    cases: BTreeMap<&'a str, &'a str>,
    rules: BTreeMap<&'a str, RuleUse<'a>>,
}
fn trace_scope<'a>(p: &'a Package, reviews: &BTreeMap<&str, &ReviewRow>) -> TraceScope<'a> {
    let mut cases = BTreeMap::new();
    let mut references: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for s in p.statements.iter().filter(|s| {
        s.profile_id == "use_case" && book::included(s, reviews.get(s.id.as_str()).copied(), p.kind)
    }) {
        let Some(id) = s
            .fields
            .get("useCaseId")
            .filter(|id| canonical_use_case_id(id))
        else {
            continue;
        };
        cases.insert(s.id.as_str(), id.as_str());
        for rule in s
            .fields
            .get("ruleIds")
            .into_iter()
            .flat_map(|ids| ids.split(','))
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            references.entry(rule).or_default().insert(id);
        }
    }
    let mut rules = BTreeMap::new();
    for s in p.statements.iter().filter(|s| {
        s.profile_id == "business_rule"
            && s.status == "observed"
            && reviews
                .get(s.id.as_str())
                .is_some_and(|r| r.decision == "confirmed")
    }) {
        if let Some(id) = s.fields.get("ruleId").map(|v| v.trim())
            && let Some(cases) = references.remove(id)
        {
            rules.insert(s.id.as_str(), RuleUse { id, cases });
        }
    }
    TraceScope { cases, rules }
}

fn trace_index(p: &Package) -> String {
    fn literal(s: &str) -> String {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace(['\r', '\n', '\t'], " ")
            .chars()
            .flat_map(|c| {
                if matches!(
                    c,
                    '\\' | '`'
                        | '*'
                        | '_'
                        | '['
                        | ']'
                        | '('
                        | ')'
                        | '#'
                        | '!'
                        | '|'
                        | '+'
                        | '~'
                        | '-'
                ) {
                    vec!['\\', c]
                } else {
                    vec![c]
                }
            })
            .collect()
    }
    fn link(id: &str, file: &str, name: &str) -> String {
        format!("[{name}](../{file}#{})", id.to_ascii_lowercase())
    }
    fn location(c: &CitationRow) -> String {
        c.locator.as_ref().map_or_else(
            || format!("{}–{} 行", c.start_line, c.end_line),
            |l| literal(l),
        )
    }
    let reviews = p
        .reviews
        .iter()
        .map(|r| (r.statement_id.as_str(), r))
        .collect();
    let scope = trace_scope(p, &reviews);
    // Keep direct and rule-mediated references distinct, even on the same file.
    type Source<'a> = (&'a str, &'a str);
    type Route<'a> = (&'a str, Option<&'a str>);
    let mut by_case: BTreeMap<&str, Vec<(&CitationRow, Option<&str>)>> = BTreeMap::new();
    let mut by_file: BTreeMap<Source<'_>, BTreeSet<Route<'_>>> = BTreeMap::new();
    for c in &p.citations {
        let mut record = |id, rule| {
            by_case.entry(id).or_default().push((c, rule));
            by_file
                .entry((&c.source_set_id, &c.relative_path))
                .or_default()
                .insert((id, rule));
        };
        if let Some(id) = scope.cases.get(c.statement_id.as_str()) {
            record(*id, None);
        } else if let Some(rule) = scope.rules.get(c.statement_id.as_str()) {
            for id in &rule.cases {
                record(*id, Some(rule.id));
            }
        }
    }
    let route = |rule: Option<&str>| {
        rule.map_or_else(
            || "直接".to_owned(),
            |id| format!("共通ルール {} 経由（間接）", literal(id)),
        )
    };
    let mut out = format!(
        "# 根拠の双方向索引

区分：{}

固定版：{}

本索引は本文に収録した用例と根拠の関係を示す。間接参照は確認済みの共通ルールの根拠であり、用例自体の直接の根拠ではない。未調査の依存関係および原資料の本文は収録対象外とする。

## 用例から資料へ

",
        p.delivery_label(),
        literal(&p.snapshot_id)
    );
    for (id, refs) in by_case {
        out.push_str(&format!(
            "### {}

{} / {}

",
            literal(id),
            link(id, "business-spec.md", "業務仕様書"),
            link(id, "technical-design.md", "システム詳細設計書")
        ));
        for (c, rule) in refs {
            out.push_str(&format!(
                "- {} / {} · {} · 根拠 ID {} · {} · {} · {}
",
                literal(&c.source_set_id),
                literal(&c.relative_path),
                location(c),
                literal(&c.evidence_id),
                literal(c.source_role),
                route(rule),
                if rule.is_some() {
                    "共通ルールの判断条件".to_owned()
                } else if c.claim_fields.is_empty() {
                    "用例全体".to_owned()
                } else {
                    c.claim_fields
                        .iter()
                        .map(|k| literal(claim_label(k)))
                        .collect::<Vec<_>>()
                        .join("、")
                }
            ));
        }
        out.push('\n');
    }
    out.push_str(
        "## 資料から用例へ

",
    );
    for ((set, path), ids) in by_file {
        out.push_str(&format!(
            "- {} / {}：{}
",
            literal(set),
            literal(path),
            ids.iter()
                .map(|(id, rule)| format!(
                    "{}（{}）",
                    link(id, "technical-design.md", &literal(id)),
                    route(*rule)
                ))
                .collect::<Vec<_>>()
                .join("、")
        ));
    }
    out
}

pub fn build(p: &Package) -> Result<Vec<u8>> {
    validate(p)?;
    let canonical = serde_json::to_vec(&("genzu.handoff.v2", p)).map_err(|_| Error::Unavailable)?;
    let delivery_id = digest(&canonical);
    let review_by_id: BTreeMap<_, _> = p
        .reviews
        .iter()
        .map(|r| (r.statement_id.as_str(), r))
        .collect();
    let indexed = p.sources.iter().filter(|s| s.status == "indexed").count();
    let scope = if p.is_limited() {
        format!(
            "指定ユースケースの根拠資料 {indexed} 件。固定版のうち、当該資料のみを照合対象とする。"
        )
    } else {
        p.excluded_count.map_or_else(
            || format!("索引済み {indexed} 件。旧版のため除外数不明。"),
            |n| format!("索引済み {indexed} 件、未検索（対象外）{n} 件。"),
        )
    };
    let source_rows: Vec<_> = p
        .sources
        .iter()
        .map(|s| {
            vec![
                s.source_id.clone().unwrap_or_default(),
                s.source_set_id.clone(),
                "ソース資料".into(),
                p.snapshot_id.clone(),
                s.relative_path.clone(),
                "ファイル".into(),
                s.sha256.clone().unwrap_or_default(),
                s.original_sha256.clone().unwrap_or_default(),
                s.origin_encoding.clone().unwrap_or_default(),
                status_label(&s.status).into(),
                (if s.status == "indexed" {
                    "索引対象"
                } else {
                    "未検索"
                })
                .into(),
                status_label(s.reason.as_deref().unwrap_or("")).into(),
            ]
        })
        .collect();
    let evidence_rows: Vec<_> = p
        .citations
        .iter()
        .map(|e| {
            vec![
                e.evidence_id.clone(),
                "statement".into(),
                e.statement_id.clone(),
                status_label(&e.side).into(),
                e.source_id.clone(),
                e.source_set_id.clone(),
                e.relative_path.clone(),
                e.start_line.to_string(),
                e.end_line.to_string(),
                e.locator.clone().unwrap_or_default(),
                e.excerpt_sha256.clone(),
                review_label(review_by_id.get(e.statement_id.as_str()).copied()).into(),
                "なし".into(),
                if e.locator.is_some() {
                    "別途保管の固定版原本をソース群・相対パスと原本の位置で照合".into()
                } else {
                    "別途保管の固定版原本をソース群・相対パスと行範囲で照合".into()
                },
                e.source_role.into(),
                e.claim_fields
                    .iter()
                    .map(|k| claim_label(k))
                    .collect::<Vec<_>>()
                    .join("、"),
                e.claim_fields.join(","),
            ]
        })
        .collect();
    let mut by_statement: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for e in &p.citations {
        by_statement
            .entry(&e.statement_id)
            .or_default()
            .insert(&e.evidence_id);
    }
    let mut open_rows = Vec::new();
    let mut profiles: BTreeMap<&str, Vec<Row>> = BTreeMap::new();
    let mut by_sheet: BTreeMap<&str, Vec<Row>> = BTreeMap::new();
    let has_screen = p
        .statements
        .iter()
        .any(|s| templates::is_screen(&s.profile_id));
    for s in &p.statements {
        let review = review_by_id.get(s.id.as_str()).copied();
        let disposition = review_label(review);
        let mut design_text = s.text.clone();
        if review.is_some_and(|r| r.decision == "rejected") {
            design_text = format!("【採用せず】{design_text}");
        }
        let base = vec![
            s.id.clone(),
            s.profile_id.clone(),
            s.section_id.clone(),
            design_text,
            status_label(&s.status).into(),
            s.reason.clone().unwrap_or_default(),
            disposition.into(),
        ];
        if let Some(section) = templates::select(&s.profile_id, &s.section_id) {
            let mut columns = vec![s.id.clone()];
            columns.extend(
                section
                    .fields
                    .iter()
                    .map(|f| s.fields.get(f.key).cloned().unwrap_or_default()),
            );
            columns.extend(base.into_iter().skip(1));
            columns.push(
                by_statement
                    .get(s.id.as_str())
                    .map(|ids| ids.iter().copied().collect::<Vec<_>>().join(";"))
                    .unwrap_or_default(),
            );
            columns.push(
                templates::missing_required(&s.profile_id, &s.section_id, &s.fields).join("、"),
            );
            by_sheet.entry(section.sheet).or_default().push(columns);
        } else {
            profiles.entry(&s.profile_id).or_default().push(base);
        }
        if review.is_none_or(|r| r.decision != "confirmed") {
            open_rows.push(vec![
                format!("OPEN-{}", s.id),
                s.id.clone(),
                disposition.into(),
                s.reason.clone().unwrap_or_else(|| s.text.clone()),
                review.and_then(|r| r.reason.clone()).unwrap_or_default(),
                review
                    .and_then(|r| r.next_owner.clone())
                    .unwrap_or_default(),
                review
                    .and_then(|r| r.next_action.clone())
                    .unwrap_or_default(),
                by_statement
                    .get(s.id.as_str())
                    .map(|ids| ids.iter().copied().collect::<Vec<_>>().join(";"))
                    .unwrap_or_default(),
            ]);
        }
    }
    let info = vec![
        vec!["交付区分".into(), p.delivery_label().into()],
        vec!["案件 ID".into(), p.project_id.clone()],
        vec!["調査対象".into(), p.target.clone()],
        vec!["Run ID".into(), p.run_id.clone()],
        vec!["Snapshot ID".into(), p.snapshot_id.clone()],
        vec!["文書版".into(), p.revision.to_string()],
        vec![
            "レビュー担当".into(),
            p.reviewer.clone().unwrap_or_else(|| "未記録".into()),
        ],
        vec!["交付 ID".into(), delivery_id.clone()],
        vec!["対象範囲".into(), scope.clone()],
        vec![
            "留保・未確認".into(),
            p.limited_residual_summary()
                .unwrap_or_else(|| format!("{} 件。残課題シートを参照。", open_rows.len())),
        ],
        vec![
            "原文の取扱い".into(),
            "原文・引用の本文は含めません。".into(),
        ],
    ];
    let dual = p.is_limited()
        || p.generation
            .as_ref()
            .is_some_and(|g| g.planned_profiles.iter().any(|v| v == "use_case"));
    let human = p
        .statements
        .iter()
        .any(|row| book::marker(row) || book::coverage(row));
    let human = (!dual && (human || p.generation.is_some()))
        .then(|| book::Book::from_package(p, &review_by_id, book::Edition::Legacy))
        .transpose()?;
    let mut book = Workbook::new();
    // The immutable revision, not the download clock, identifies this file.
    // Use a fixed OOXML metadata timestamp so the same revision re-exports byte-for-byte.
    let metadata_epoch = ExcelDateTime::from_ymd(2000, 1, 1).map_err(|_| Error::Unavailable)?;
    book.set_properties(&DocProperties::new().set_creation_datetime(&metadata_epoch));
    let mut extra_books = Vec::new();
    if dual {
        for (edition, md, xlsx) in [
            (
                book::Edition::Business,
                "business-spec.md",
                "business-spec.xlsx",
            ),
            (
                book::Edition::Technical,
                "technical-design.md",
                "technical-design.xlsx",
            ),
        ] {
            let view = book::Book::from_package(p, &review_by_id, edition)?;
            let mut workbook = Workbook::new();
            workbook.set_properties(&DocProperties::new().set_creation_datetime(&metadata_epoch));
            write_reading_book(p, &view, &mut workbook, &evidence_rows, &info)?;
            extra_books.push((md, view.markdown.into_bytes()));
            extra_books.push((
                xlsx,
                workbook.save_to_buffer().map_err(|_| Error::Unavailable)?,
            ));
        }
    } else if let Some(human) = &human {
        write_reading_book(p, human, &mut book, &evidence_rows, &info)?;
    } else {
        add_sheet(&mut book, "版情報", &["項目", "値"], &info)?;
        if has_screen {
            add_sheet(&mut book, "表紙", &["項目", "値"], &info)?;
            add_sheet(
                &mut book,
                "改訂履歴",
                &[
                    "文書版",
                    "対象範囲",
                    "作成・照合区分",
                    "レビュー担当",
                    "Run ID",
                    "注記",
                ],
                &[vec![
                    p.revision.to_string(),
                    p.target.clone(),
                    p.delivery_label().into(),
                    p.reviewer.clone().unwrap_or_default(),
                    p.run_id.clone(),
                    "この交付版の履歴行。過去の改訂は推定しません。".into(),
                ]],
            )?;
        }
        for profile in templates::PROFILES {
            for section in profile.sections {
                if !(by_sheet.contains_key(section.sheet)
                    || profile.profile_id == "screen_spec" && has_screen)
                {
                    continue;
                }
                let mut header = vec!["記述 ID"];
                header.extend(section.fields.iter().map(|f| f.label));
                header.extend_from_slice(&DESIGN[1..]);
                header.extend_from_slice(&["根拠 ID", "未入力の必須項目"]);
                add_sheet(
                    &mut book,
                    section.sheet,
                    &header,
                    by_sheet
                        .get(section.sheet)
                        .map(Vec::as_slice)
                        .unwrap_or(&[]),
                )?;
            }
        }
        for (index, (profile, rows)) in profiles.iter().enumerate() {
            add_sheet(&mut book, &sheet_name(profile, index), DESIGN, rows)?;
        }
        add_sheet(&mut book, "根拠", EVIDENCE, &evidence_rows)?;
        add_sheet(&mut book, "残課題", OPEN, &open_rows)?;
    }
    let legacy_workbook = if dual {
        None
    } else {
        Some(book.save_to_buffer().map_err(|_| Error::Unavailable)?)
    };
    let readme = if dual {
        format!(
            "# 設計成果物　引継ぎ要領

## 交付区分

{}

対象範囲：{}

## 成果物一覧

| 対象読者 | 文書 | 閲覧用 | 編集用 |
| --- | --- | --- | --- |
| 業務・受入担当者 | 業務仕様書 | [Markdown](business-spec.md) | [Excel](business-spec.xlsx) |
| 開発・保守担当者 | システム詳細設計書 | [Markdown](technical-design.md) | [Excel](technical-design.xlsx) |

## 照合・改訂手順

1. 各冊の概要で対象範囲を確認し、共通のユースケース ID で業務仕様と詳細設計を照合する。
2. 記載の根拠は照合番号から参照する。原資料の本文は同梱しない。未確認事項と対応方針は「残課題」を参照する。
3. 受領した ZIP を原本として保管し、改訂作業は展開したファイルの複製に対して行う。閲覧と編集に Genzu への接続は不要である。
",
            p.delivery_label(), scope
        )
    } else if human.is_some() {
        format!(
            "# Genzu 設計書・引継ぎ資料\n\n区分：{}\n\n対象範囲：{}\n\n\
            1. design-book.md または design.xlsx の先頭「業務概要」からお読みください。\n\
            2. 詳細設計と「残課題」を確認し、必要な場合だけ「根拠」「版情報」で照合してください。\n\
            3. 元 ZIP は保管し、受領後の手動更新はコピーに対して行ってください。\n\
            4. 証拠台帳・固定版情報・関係図データは本文と分離しています。原本・引用本文は同梱していません。\n",
            p.delivery_label(),
            scope
        )
    } else {
        format!(
            "# Genzu 設計書・引継ぎ資料\n\n区分：{}\n\n対象範囲：{}\n\n\
         1. ZIP を展開し、design.xlsx の「版情報」と「残課題」を先に確認してください。\n\
         2. 文書種別のシートを編集できます。根拠は記述 ID・固定版・相対パス・行範囲で照合します。\n\
         3. 保存用の元 ZIP は保管し、受領後の手動更新はコピーに対して行ってください。編集後のハッシュが変わるのは正常です。\n\
         4. 索引対象外・未確認・不一致を確認済みとして扱わないでください。\n\n\
         Genzu、ネット接続やアカウントは不要です。原本や引用本文は含めていません。CSV は UTF-8 BOM 付きです。\n",
            p.delivery_label(),
            scope
        )
    };
    let mut readme = readme;
    if let Some(delivery) = &p.delivery_scope {
        readme.push_str(
            "
## 交付範囲と逆引き

未調査の処理および交付範囲外の業務については、追加調査を要する。

",
        );
        readme.push_str("- [用例・根拠の双方向索引](appendix/trace-index.md)\n");
        readme.push_str("- [未確認・範囲外の一覧](appendix/residuals.csv)\n");
        if delivery
            .use_case_ids
            .iter()
            .all(|x| canonical_use_case_id(x))
        {
            readme.push_str(&format!(
                "
対象用例：{}
",
                delivery.use_case_ids.join("、")
            ));
        }
    }
    let mut files = vec![
        ("README-HANDOFF.md", readme.into_bytes()),
        ("source-register.csv", csv(SOURCES, &source_rows)),
        ("evidence.csv", csv(EVIDENCE, &evidence_rows)),
        ("open-items.csv", csv(OPEN, &open_rows)),
    ];
    if let Some(bytes) = legacy_workbook {
        files.push(("design.xlsx", bytes));
    }
    if let Some(human) = human {
        files.push(("design-book.md", human.markdown.into_bytes()));
    }
    files.extend(extra_books);
    if let Some(scope) = &p.delivery_scope {
        let trace = if dual {
            trace_index(p)
        } else {
            "# 根拠の双方向索引\n\n対になる用例を持つ二冊の草案はありません。\n".into()
        };
        files.push(("appendix/trace-index.md", trace.into_bytes()));
        let rows = scope
            .residuals
            .iter()
            .map(|r| {
                vec![
                    r.use_case_id.clone().unwrap_or_default(),
                    r.statement_id.clone(),
                    r.profile_id.clone(),
                    status_label(&r.status).into(),
                ]
            })
            .collect::<Vec<_>>();
        files.push((
            "appendix/residuals.csv",
            csv(&["ユースケース ID", "記述 ID", "文書種別", "状態"], &rows),
        ));
    }
    if let Some(graph) = &p.graph {
        files.push(("graph.json", graph.clone()));
    }
    let graph_revision = p
        .graph
        .as_ref()
        .map(|bytes| {
            let value: serde_json::Value =
                serde_json::from_slice(bytes).map_err(|_| Error::Unavailable)?;
            if value["runId"] != p.run_id || value["snapshotId"] != p.snapshot_id {
                return Err(Error::Invalid(
                    "Graph の Run／固定版が交付情報と一致しません",
                ));
            }
            value["revision"]
                .as_u64()
                .filter(|r| *r > 0)
                .ok_or(Error::Invalid("Graph の改訂を特定できません"))
        })
        .transpose()?;
    let file_info: Vec<_> = files
        .iter()
        .map(|(path, bytes)| json!({"path":path,"sha256":digest(bytes),"size":bytes.len()}))
        .collect();
    let mut manifest = json!({
        "schemaVersion":"genzu.handoff.v2",
        "deliveryId": delivery_id,
        "projectId":p.project_id, "runId":p.run_id, "snapshotId":p.snapshot_id,
        "documentVersion":p.revision, "outputKind":p.kind, "reviewer":p.reviewer, "graphRevision":graph_revision,
        "scope":{"target":p.target,"indexedCount":indexed,"excludedCount":p.excluded_count},
        "reviewSummary":{"confirmed":p.reviews.iter().filter(|r|r.decision=="confirmed").count(),"open":open_rows.len(),"total":p.statements.len()},
        "files":file_info
    });
    if let Some(scope) = &p.delivery_scope {
        manifest["deliveryScope"] = json!(scope);
        manifest["outputKind"] = json!(scope.mode);
        manifest["reviewSummary"]["residual"] = json!(scope.residuals.len());
    }
    if !p.declared_vcs_origins.is_empty() {
        manifest["scope"]["declaredVcsOrigins"] = json!(p.declared_vcs_origins);
    }
    if !p.resolved_vcs_origins.is_empty() {
        manifest["scope"]["resolvedVcsOrigins"] = json!(p.resolved_vcs_origins);
    }
    if dual {
        manifest["books"] = json!([
            {"title":"業務仕様書","markdown":"business-spec.md","workbook":"business-spec.xlsx"},
            {"title":"システム詳細設計書","markdown":"technical-design.md","workbook":"technical-design.xlsx"}
        ]);
    }
    if let Some(generation) = &p.generation {
        manifest["generationCoverage"] =
            serde_json::to_value(generation).map_err(|_| Error::Unavailable)?;
    }
    files.push((
        "delivery-manifest.json",
        serde_json::to_vec_pretty(&manifest).map_err(|_| Error::Unavailable)?,
    ));
    let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
    for (path, bytes) in files {
        // XLSX is already compressed. Stored ZIP entries are maximally portable.
        archive
            .start_file(
                path,
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored),
            )
            .map_err(|_| Error::Unavailable)?;
        archive.write_all(&bytes).map_err(|_| Error::Unavailable)?;
    }
    Ok(archive
        .finish()
        .map_err(|_| Error::Unavailable)?
        .into_inner())
}

fn write_reading_book(
    p: &Package,
    human: &book::Book<'_>,
    book: &mut Workbook,
    evidence_rows: &[Row],
    info: &[Row],
) -> Result<()> {
    let scoped = p
        .citations
        .iter()
        .zip(evidence_rows)
        .filter(|(citation, _)| human.contains_statement(&citation.statement_id))
        .collect::<Vec<_>>();
    let mut evidence_positions = BTreeMap::new();
    for (idx, (citation, _)) in scoped.iter().enumerate() {
        evidence_positions
            .entry(human.references[citation.statement_id.as_str()].as_str())
            .or_insert(idx + 2);
    }
    add_reading_sheet(
        book,
        human.edition.overview(),
        if human.edition == book::Edition::Legacy {
            &["確認すること", "本文"][..]
        } else {
            &["項目", "記載内容", "照合番号"][..]
        },
        &human.summary,
        true,
        &evidence_positions,
    )?;
    for m in &human.matrices {
        add_reading_sheet(
            book,
            m.title,
            &m.header,
            &m.rows,
            false,
            &evidence_positions,
        )?;
    }
    for chapter in &human.chapters {
        let mut header = vec!["本文"];
        header.extend(chapter.fields.iter().map(|f| f.label));
        header.extend_from_slice(&["レビュー", "照合番号"]);
        add_reading_sheet(
            book,
            chapter.title,
            &header,
            &human.render_rows(chapter),
            false,
            &evidence_positions,
        )?;
    }
    add_reading_sheet(
        book,
        "残課題",
        &[
            "状態",
            "残っていること",
            "理由",
            "担当",
            "次の確認",
            "照合番号",
        ],
        &human.open,
        false,
        &evidence_positions,
    )?;
    let evidence = scoped
        .iter()
        .map(|(citation, row)| {
            let mut result = vec![human.references[citation.statement_id.as_str()].clone()];
            result.extend(row.iter().cloned());
            result
        })
        .collect::<Vec<_>>();
    let mut headings = vec!["照合番号"];
    headings.extend_from_slice(EVIDENCE);
    add_sheet(book, "根拠", &headings, &evidence)?;
    if !human.relationships.is_empty() {
        add_reading_sheet(
            book,
            "関係と根拠",
            &[
                "起点",
                "関係",
                "相手",
                "確認区分",
                "理由",
                "根拠の位置",
                "関連する記述",
            ],
            &human.relationships,
            false,
            &evidence_positions,
        )?;
    }
    add_sheet(book, "版情報", &["項目", "値"], info)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    fn sample() -> Package {
        let id = "st-01".to_owned();
        let source = "source-a".to_owned();
        let source_set = "legacy".to_owned();
        let relative = "src/受注.java".to_owned();
        Package {
            project_id: "workspace".into(),
            run_id: "fixture-run".into(),
            snapshot_id: "fixture-snapshot".into(),
            revision: 3,
            target: "出荷条件".into(),
            kind: OutputKind::Handoff,
            delivery_scope: None,
            reviewer: Some("確認担当".into()),
            excluded_count: Some(1),
            declared_vcs_origins: Vec::new(),
            resolved_vcs_origins: Vec::new(),
            graph: None,
            generation: None,
            sources: vec![
                SourceRow {
                    source_id: Some(source.clone()),
                    source_set_id: source_set.clone(),
                    relative_path: relative.clone(),
                    sha256: Some("hash-a".into()),
                    original_sha256: Some("original-a".into()),
                    origin_encoding: Some("windows-31j".into()),
                    status: "indexed".into(),
                    reason: None,
                },
                SourceRow {
                    source_id: None,
                    source_set_id: source_set.clone(),
                    relative_path: "=除外.xls".into(),
                    sha256: None,
                    original_sha256: None,
                    origin_encoding: None,
                    status: "excluded".into(),
                    reason: Some("unsupported".into()),
                },
            ],
            statements: vec![
                StatementRow {
                    id: id.clone(),
                    profile_id: "business_rule".into(),
                    section_id: "出荷".into(),
                    text: "=HYPERLINK(\"https://invalid.example\",\"出荷\")".into(),
                    fields: BTreeMap::new(),
                    status: "observed".into(),
                    reason: None,
                },
                StatementRow {
                    id: "st-02".into(),
                    profile_id: "implementation_map".into(),
                    section_id: "例外".into(),
                    text: "実装経路の確認が必要".into(),
                    fields: BTreeMap::new(),
                    status: "unresolved".into(),
                    reason: Some("資料不足".into()),
                },
            ],
            citations: vec![CitationRow {
                evidence_id: "evidence-a".into(),
                statement_id: id.clone(),
                side: "implementation".into(),
                source_role: "実装資料",
                claim_fields: Vec::new(),
                source_id: source,
                source_set_id: source_set,
                relative_path: relative,
                start_line: 2,
                end_line: 3,
                locator: Some("画面項目!B11".into()),
                excerpt_sha256: "excerpt-hash".into(),
            }],
            reviews: vec![
                ReviewRow {
                    statement_id: id,
                    decision: "confirmed".into(),
                    reason: None,
                    next_owner: None,
                    next_action: None,
                },
                ReviewRow {
                    statement_id: "st-02".into(),
                    decision: "deferred".into(),
                    reason: Some("要件照合を継続".into()),
                    next_owner: Some("移管先".into()),
                    next_action: Some("承認資料を求める".into()),
                },
            ],
        }
    }

    #[test]
    fn verifies_manifest_and_rejects_unreviewed_delivery() {
        let mut p = sample();
        let result = build(&p).unwrap();
        let mut archive = zip::ZipArchive::new(Cursor::new(&result)).unwrap();
        let manifest: serde_json::Value =
            serde_json::from_reader(archive.by_name("delivery-manifest.json").unwrap()).unwrap();
        assert_eq!(archive.len(), 6);
        assert_eq!(manifest["scope"]["excludedCount"], 1);
        assert_eq!(manifest["reviewSummary"]["open"], 1);
        for item in manifest["files"].as_array().unwrap() {
            let mut bytes = Vec::new();
            archive
                .by_name(item["path"].as_str().unwrap())
                .unwrap()
                .read_to_end(&mut bytes)
                .unwrap();
            assert_eq!(digest(&bytes), item["sha256"].as_str().unwrap());
            assert_eq!(bytes.len(), item["size"].as_u64().unwrap() as usize);
        }
        let mut source = String::new();
        archive
            .by_name("source-register.csv")
            .unwrap()
            .read_to_string(&mut source)
            .unwrap();
        assert!(source.starts_with('\u{feff}'));
        assert!(source.contains("\"'=除外.xls\""));
        if let Some(path) = std::env::var_os("GENZU_HANDOFF_FIXTURE_OUT") {
            std::fs::write(path, result).unwrap();
        }
        p.reviews.pop();
        assert!(matches!(build(&p), Err(Error::Invalid(_))));
        p.kind = OutputKind::Draft;
        assert!(build(&p).is_ok());
    }
    #[test]
    fn offline_proofs_distinguish_same_path_and_lines_in_two_source_sets() {
        let mut p = sample();
        p.statements[0].profile_id = "screen_transition".into();
        p.citations[0].locator = None;
        p.sources.push(SourceRow {
            source_id: Some("source-b".into()),
            source_set_id: "renewal".into(),
            relative_path: "src/受注.java".into(),
            sha256: Some("hash-b".into()),
            original_sha256: None,
            origin_encoding: None,
            status: "indexed".into(),
            reason: None,
        });
        p.citations.push(CitationRow {
            evidence_id: "evidence-b".into(),
            statement_id: "st-01".into(),
            side: "implementation".into(),
            source_role: "実装資料",
            claim_fields: Vec::new(),
            source_id: "source-b".into(),
            source_set_id: "renewal".into(),
            relative_path: "src/受注.java".into(),
            start_line: 2,
            end_line: 3,
            locator: None,
            excerpt_sha256: "content-b".into(),
        });
        p.graph=Some(serde_json::to_vec(&json!({
            "revision":1,"runId":p.run_id,"snapshotId":p.snapshot_id,
            "nodes":[{"id":"impl","label":"受注処理","kind":"implementation"},{"id":"policy","label":"出荷条件","kind":"rule"}],
            "edges":[{"id":"link","from":"impl","to":"policy","relation":"implements","status":"observed",
                "evidence":[{"evidenceId":"evidence-b","sourceId":"source-b","startLine":2,"endLine":3,"side":"implementation"}]}]
        })).unwrap());
        let reviews = p
            .reviews
            .iter()
            .map(|r| (r.statement_id.as_str(), r))
            .collect();
        for edition in [book::Edition::Business, book::Edition::Technical] {
            let volume = book::Book::from_package(&p, &reviews, edition).unwrap();
            let (body, appendix) = volume.markdown.split_once("## 付録：根拠と固定版").unwrap();
            assert!(!body.contains("src/受注"));
            assert!(appendix.contains(r"legacy / src/受注\.java（2–3 行）"));
            assert!(appendix.contains(r"renewal / src/受注\.java（2–3 行）"));
            if edition == book::Edition::Technical {
                let graph = appendix.split_once("### 業務と実装の関係").unwrap().1;
                assert!(graph.contains(r"renewal / src/受注\.java（2–3 行）"));
                assert!(!graph.contains("legacy"));
                assert_eq!(
                    volume.relationships[0][5],
                    "renewal / src/受注.java（2–3 行）"
                );
            }
        }
    }

    #[test]
    fn generated_book_reads_as_business_before_evidence() {
        let mut p = sample();
        p.target = "Shirube 設計変更の品質審査".into();
        p.generation = Some(GenerationSummary {
            plan_revision: None,
            source_set_ids: vec!["legacy".into()],
            indexed_count: 1,
            excluded_count: Some(1),
            unclassified_count: 0,
            file_dispositions: vec![],
            planned_profiles: vec![
                "book_overview".into(),
                "screen_spec".into(),
                "interface".into(),
            ],
            completed_units: 2,
            blocked_units: 1,
        });
        let source = p.citations[0].source_id.clone();
        let source_set = p.citations[0].source_set_id.clone();
        let path = p.citations[0].relative_path.clone();
        for (id, profile, section, text, fields) in [
            (
                "overview",
                "book_overview",
                "main",
                "設計変更の流れのまとめ",
                BTreeMap::from([
                    (
                        "purpose".into(),
                        "設計変更の最新版を確認して公開する。".into(),
                    ),
                    (
                        "actors".into(),
                        "起案者は章を修訂し、確認担当が結果を照合する。".into(),
                    ),
                    (
                        "workflow".into(),
                        "章を修訂する。
検証後に評定を記録する。"
                            .into(),
                    ),
                    ("rules".into(), "未完了の指摘があると公開できない。".into()),
                    (
                        "exceptions".into(),
                        "再試験に失敗したら指摘を未対応に戻す。".into(),
                    ),
                ]),
            ),
            (
                "event",
                "screen_spec",
                "events",
                "指摘を閉じてから公開する。",
                BTreeMap::from([
                    ("screenId".into(), "公開・追跡".into()),
                    ("eventId".into(), "公開".into()),
                    ("trigger".into(), "この版を公開".into()),
                ]),
            ),
        ] {
            p.statements.push(StatementRow {
                id: id.into(),
                profile_id: profile.into(),
                section_id: section.into(),
                text: text.into(),
                fields,
                status: "observed".into(),
                reason: None,
            });
            p.citations.push(CitationRow {
                evidence_id: "proof".into(),
                statement_id: id.into(),
                side: "implementation".into(),
                source_role: "実装資料",
                claim_fields: Vec::new(),
                source_id: source.clone(),
                source_set_id: source_set.clone(),
                relative_path: path.clone(),
                start_line: 1,
                end_line: 2,
                locator: None,
                excerpt_sha256: "content".into(),
            });
            p.reviews.push(ReviewRow {
                statement_id: id.into(),
                decision: "confirmed".into(),
                reason: None,
                next_owner: None,
                next_action: None,
            });
        }
        p.statements.push(StatementRow {
            id: "blocked".into(),
            profile_id: "book_coverage".into(),
            section_id: "main".into(),
            text: "外部配布の経路を確認できない。".into(),
            fields: BTreeMap::new(),
            status: "unresolved".into(),
            reason: Some("実行環境が対象外".into()),
        });
        p.reviews.push(ReviewRow {
            statement_id: "blocked".into(),
            decision: "deferred".into(),
            reason: Some("配布資料が必要".into()),
            next_owner: Some("運用担当".into()),
            next_action: Some("配布手順を照合する。".into()),
        });
        p.graph = Some(
            serde_json::to_vec(&json!({
                "revision": 2,
                "runId": p.run_id,
                "snapshotId": p.snapshot_id,
                "nodes": [
                    {"id": "policy", "kind": "rule", "label": "公開判断"},
                    {"id": "controller", "kind": "implementation", "label": "公開処理"}
                ],
                "edges": [{
                    "id": "link", "from": "controller", "to": "policy", "relation": "implements",
                    "status": "candidate", "reason": "処理と判断の対応は原本で要確認"
                }]
            }))
            .unwrap(),
        );
        let bytes = build(&p).unwrap();
        assert_eq!(bytes, build(&p).unwrap());
        let mut archive = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap();
        let mut text = String::new();
        archive
            .by_name("design-book.md")
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        let (content, appendix) = text.split_once("## 付録：").unwrap();
        assert!(content.contains("未完了の指摘があると公開できない。"));
        assert!(content.contains("起案者は章を修訂し"));
        assert!(content.contains("配布手順を照合する。"));
        assert!(!content.contains("src/受注"));
        assert!(!content.contains("fixture-snapshot"));
        assert!(appendix.contains("src/受注"));
        assert!(appendix.contains("公開処理 → 実装する → 公開判断（候補・要照合）"));
        assert_eq!(archive.len(), 8);
        if let Some(path) = std::env::var_os("GENZU_HUMAN_BOOK_FIXTURE_OUT") {
            std::fs::write(path, &bytes).unwrap();
        }
        // A deferred overview is limited to the open-item discussion; it must
        // not be rendered as accepted workflow guidance.
        let r = p
            .reviews
            .iter_mut()
            .find(|x| x.statement_id == "overview")
            .unwrap();
        r.decision = "deferred".into();
        r.reason = Some("未照合".into());
        r.next_owner = Some("確認担当".into());
        r.next_action = Some("原本を読む".into());
        let alternate = build(&p).unwrap();
        let mut z = zip::ZipArchive::new(Cursor::new(&alternate)).unwrap();
        let mut md = String::new();
        z.by_name("design-book.md")
            .unwrap()
            .read_to_string(&mut md)
            .unwrap();
        assert!(!md.contains("起案者は章を修訂し"));
        assert!(md.contains("原本を読む"));
    }

    #[test]
    fn template_payloads_are_editable_and_preserve_required_field_gaps() {
        let mut p = sample();
        p.kind = OutputKind::Draft;
        type TemplateCase<'a> = (&'a str, &'a str, &'a str, &'a [(&'a str, &'a str)]);
        let cases: &[TemplateCase<'_>] = &[
            (
                "screen_spec",
                "image",
                "画面の配置",
                &[("screenId", "S-1"), ("screenName", "受注")],
            ),
            (
                "screen_spec",
                "io",
                "受注を送信",
                &[
                    ("screenId", "S-1"),
                    ("ioName", "受注"),
                    ("direction", "入力"),
                ],
            ),
            (
                "screen_spec",
                "items",
                "番号を記入",
                &[
                    ("screenId", "S-1"),
                    ("itemId", "order"),
                    ("itemName", "注文番号"),
                ],
            ),
            (
                "screen_spec",
                "events",
                "確定をクリック",
                &[
                    ("screenId", "S-1"),
                    ("eventId", "confirm"),
                    ("trigger", "確定ボタン"),
                ],
            ),
            (
                "screen_spec",
                "db",
                "受注を更新",
                &[
                    ("screenId", "S-1"),
                    ("operationId", "update"),
                    ("tableName", "orders"),
                ],
            ),
            (
                "api_spec",
                "main",
                "出荷取得",
                &[("method", "GET"), ("route", "/api/shipments")],
            ),
            (
                "database",
                "main",
                "主キー",
                &[
                    ("tableName", "orders"),
                    ("columnName", "id"),
                    ("dataType", "BIGINT"),
                ],
            ),
            (
                "screen_transition",
                "main",
                "一覧へ戻る",
                &[("fromScreen", "S-1"), ("toScreen", "S-2")],
            ),
            (
                "er",
                "main",
                "内訳",
                &[("fromEntity", "orders"), ("toEntity", "line_items")],
            ),
            (
                "batch",
                "main",
                "出荷日の計算",
                &[("jobId", "JOB-1"), ("jobName", "出荷日計算")],
            ),
            (
                "report",
                "main",
                "出荷集計表",
                &[("reportId", "R-1"), ("reportTitle", "出荷集計表")],
            ),
            (
                "interface",
                "main",
                "得意先受注受信",
                &[("interfaceId", "IF-1")],
            ),
        ];
        for (i, (profile, section, text, fields)) in cases.iter().enumerate() {
            p.statements.push(StatementRow {
                id: format!("template-{i}"),
                profile_id: (*profile).into(),
                section_id: (*section).into(),
                text: (*text).into(),
                fields: fields
                    .iter()
                    .map(|(k, v)| ((*k).into(), (*v).into()))
                    .collect(),
                status: "unresolved".into(),
                reason: Some("動作未確認".into()),
            });
        }
        assert_eq!(
            missing_template_fields("interface", "main", &p.statements.last().unwrap().fields),
            vec!["相手先"]
        );
        let graph = br#"{"revision":2,"runId":"fixture-run","snapshotId":"fixture-snapshot","nodes":[],"edges":[]}"#.to_vec();
        p.graph = Some(graph.clone());
        let result = build(&p).unwrap();
        assert_eq!(result, build(&p).unwrap());
        let mut archive = zip::ZipArchive::new(Cursor::new(&result)).unwrap();
        let manifest: serde_json::Value =
            serde_json::from_reader(archive.by_name("delivery-manifest.json").unwrap()).unwrap();
        assert_eq!(archive.len(), 7);
        assert!(
            manifest["files"]
                .as_array()
                .unwrap()
                .iter()
                .any(|x| x["path"] == "graph.json" && x["sha256"] == digest(&graph))
        );
        if let Some(path) = std::env::var_os("GENZU_HANDOFF_TEMPLATE_FIXTURE_OUT") {
            std::fs::write(path, result).unwrap();
        }
        p.statements
            .last_mut()
            .unwrap()
            .fields
            .insert("fakeField".into(), "ignored?".into());
        assert!(matches!(build(&p), Err(Error::Invalid(_))));
    }
}
