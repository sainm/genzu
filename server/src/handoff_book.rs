//! Read-first layout for a generated book. Technical ledgers remain separate.
use super::{OutputKind, Package, ReviewRow, Row, StatementRow, review_label, templates};
use crate::{
    Error, Result,
    business_graph::{Graph, Relation, RelationStatus},
};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn marker(row: &StatementRow) -> bool {
    row.profile_id == "book_overview" && row.section_id == "main"
}

pub(super) fn coverage(row: &StatementRow) -> bool {
    row.profile_id == "book_coverage"
}

pub(super) fn included(row: &StatementRow, review: Option<&ReviewRow>, kind: OutputKind) -> bool {
    !coverage(row)
        && row.status == "observed"
        && match kind {
            OutputKind::Draft => review.is_none_or(|r| r.decision == "confirmed"),
            OutputKind::Handoff => review.is_some_and(|r| r.decision == "confirmed"),
        }
}

const OVERVIEW: &[(&str, &str, usize)] = &[
    ("purpose", "目的・対象範囲", 1),
    ("actors", "担当と役割", 2),
    ("workflow", "業務の流れ", 3),
    ("rules", "判断条件", 4),
    ("exceptions", "例外時の対応", 5),
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Edition {
    Legacy,
    Business,
    Technical,
}

impl Edition {
    pub(super) fn title(self) -> &'static str {
        match self {
            Self::Legacy => "設計書",
            Self::Business => "業務仕様書",
            Self::Technical => "システム詳細設計書",
        }
    }
    pub(super) fn overview(self) -> &'static str {
        if self == Self::Technical {
            "システム概要"
        } else {
            "業務概要"
        }
    }
    fn overview_profile(self) -> &'static str {
        if self == Self::Technical {
            "technical_overview"
        } else {
            "book_overview"
        }
    }
    fn fields(self) -> &'static [(&'static str, &'static str, usize)] {
        if self != Self::Technical {
            return OVERVIEW;
        }
        &[
            ("architecture", "システム構成", 1),
            ("components", "モジュールと責務", 2),
            ("sharedServices", "共通処理・外部連携", 3),
            ("boundaries", "稼働・確認の前提と境界", 4),
        ]
    }
    fn accepts(self, row: &StatementRow) -> bool {
        let profile = row.profile_id.as_str();
        match self {
            Self::Legacy => true,
            Self::Business => matches!(
                profile,
                "book_overview"
                    | "use_case"
                    | "business_rule"
                    | "screen_transition"
                    | "book_coverage"
            ),
            Self::Technical => !matches!(profile, "book_overview" | "business_rule"),
        }
    }
    fn case_field(self, key: &str) -> bool {
        match self {
            Self::Legacy => true,
            Self::Business => matches!(
                key,
                "useCaseId"
                    | "businessBasis"
                    | "actors"
                    | "preconditions"
                    | "postconditions"
                    | "workflow"
                    | "rules"
                    | "exceptions"
                    | "writeOutcome"
                    | "reconcileBy"
                    | "reconcileAt"
                    | "retryPolicy"
                    | "retryWhen"
                    | "ruleIds"
            ),
            Self::Technical => matches!(
                key,
                "useCaseId"
                    | "entry"
                    | "processing"
                    | "data"
                    | "readSet"
                    | "writeSet"
                    | "transaction"
                    | "failure"
                    | "regression"
                    | "writeOutcome"
                    | "reconcileBy"
                    | "reconcileAt"
                    | "retryPolicy"
                    | "retryWhen"
                    | "ruleIds"
            ),
        }
    }
}

pub(super) struct Matrix {
    pub title: &'static str,
    pub header: Vec<&'static str>,
    pub rows: Vec<Row>,
}

pub(super) struct Book<'a> {
    pub matrices: Vec<Matrix>,
    accepted: BTreeSet<&'a str>,
    pub edition: Edition,
    pub summary: Vec<Row>,
    pub chapters: Vec<Chapter<'a>>,
    pub references: BTreeMap<&'a str, String>,
    pub open: Vec<Row>,
    pub relationships: Vec<Row>,
    pub markdown: String,
}

pub(super) struct Chapter<'a> {
    pub title: &'static str,
    pub fields: Vec<templates::TemplateField>,
    pub rows: Vec<(&'a StatementRow, &'a str)>,
}

const TEXT_EMPTY: &str = "未確認（本項の記載に必要な根拠が不足しているため）";

impl<'a> Book<'a> {
    pub fn from_package(
        p: &'a Package,
        reviews: &BTreeMap<&str, &'a ReviewRow>,
        edition: Edition,
    ) -> Result<Self> {
        let mut summary = vec![
            vec!["対象".into(), p.target.clone()],
            vec![
                "文書の位置付け".into(),
                match p.kind {
                    OutputKind::Draft => "レビュー用草案。原資料との照合および担当者による承認を経て確定する。",
                    OutputKind::Handoff if p.is_limited() => "限定交付。確認済みの指定ユースケースを対象とする。対象外の業務および設計の妥当性は未確認である。",
                    OutputKind::Handoff => "レビュー済みの記述を本文に収録する。未確認事項、採用を見送った記述および調査範囲の制約は、本文と区別して記載する。",
                }.into(),
            ],
        ];
        let approved_overview: Vec<_> = p
            .statements
            .iter()
            .filter(|s| {
                s.profile_id == edition.overview_profile()
                    && included(s, reviews.get(s.id.as_str()).copied(), p.kind)
            })
            .collect();
        for (key, label, _) in edition.fields().iter().filter(|_| !p.is_limited()) {
            let texts = approved_overview
                .iter()
                .filter_map(|s| s.fields.get(*key).filter(|x| !x.trim().is_empty()))
                .map(String::as_str)
                .collect::<Vec<_>>();
            let mut value = vec![
                (*label).into(),
                if texts.is_empty() {
                    TEXT_EMPTY.into()
                } else {
                    texts.join("\n\n")
                },
            ];
            if edition != Edition::Legacy {
                let reference = p
                    .statements
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| {
                        s.profile_id == edition.overview_profile()
                            && included(s, reviews.get(s.id.as_str()).copied(), p.kind)
                            && s.fields.get(*key).is_some_and(|x| !x.trim().is_empty())
                    })
                    .map(|(index, _)| format!("記述 {:03}", index + 1))
                    .collect::<Vec<_>>()
                    .join("\n");
                value.push(reference);
            }
            summary.push(value);
        }

        if edition != Edition::Legacy {
            summary.push(vec!["参照方法".into(),match edition {
                Edition::Business=>"利用者の役割、処理手順および判断条件を業務単位で示す。実装上の処理は、別冊「システム詳細設計書」の同一ユースケース ID を参照する。",
                _=>"処理の起点、データの入出力、異常時の動作および回帰試験の観点を示す。適用する確認済み共通ルールの範囲・条件・結果は本冊の「業務規則」に示す。",
            }.into(),String::new()]);
        }
        let mut chapters: Vec<Chapter<'_>> = Vec::new();
        let mut open = Vec::new();
        let references: BTreeMap<_, _> = p
            .statements
            .iter()
            .enumerate()
            .map(|(i, s)| (s.id.as_str(), format!("記述 {:03}", i + 1)))
            .collect();
        let scope = super::trace_scope(p, reviews);
        let accepts = |s: &&StatementRow| {
            edition.accepts(s)
                || (edition == Edition::Technical && scope.rules.contains_key(s.id.as_str()))
        };
        for s in p.statements.iter().filter(accepts) {
            let review = reviews.get(s.id.as_str()).copied();
            if !included(s, review, p.kind) {
                let decision = if review.is_none() {
                    super::status_label(&s.status)
                } else {
                    review_label(review)
                };
                let issue = s.reason.as_deref().unwrap_or_default();
                let disposition = review.and_then(|r| r.reason.as_deref()).unwrap_or_default();
                let action = review
                    .and_then(|r| r.next_action.as_deref())
                    .unwrap_or("レビューで内容と根拠を照合する");
                open.push(vec![
                    if coverage(s) {
                        "調査範囲の留保".into()
                    } else {
                        decision.into()
                    },
                    if s.profile_id == "use_case" && edition != Edition::Legacy {
                        format!(
                            "{} {}",
                            s.fields.get("useCaseId").map(String::as_str).unwrap_or(""),
                            Self::case_title(s)
                        )
                    } else {
                        s.text.clone()
                    },
                    [issue, disposition]
                        .into_iter()
                        .filter(|v| !v.is_empty())
                        .collect::<Vec<_>>()
                        .join("／"),
                    review
                        .and_then(|r| r.next_owner.clone())
                        .unwrap_or_default(),
                    action.into(),
                    references[s.id.as_str()].clone(),
                ]);
                continue;
            }
            if s.profile_id == edition.overview_profile() {
                continue;
            }
            let template = templates::select(&s.profile_id, &s.section_id);
            let title = template
                .map(|t| t.sheet)
                .unwrap_or(match s.profile_id.as_str() {
                    "business_rule" => "業務ルール",
                    "implementation_map" => "実装上の補足",
                    _ => "設計上の補足",
                });
            let i = if let Some(i) = chapters.iter().position(|c| c.title == title) {
                i
            } else {
                chapters.push(Chapter {
                    title,
                    fields: template
                        .map_or(&[][..], |t| t.fields)
                        .iter()
                        .copied()
                        .filter(|f| s.profile_id != "use_case" || edition.case_field(f.key))
                        .collect(),
                    rows: Vec::new(),
                });
                chapters.len() - 1
            };
            chapters[i].rows.push((s, review_label(review)));
        }
        const ORDER: &[&str] = &[
            "ユースケース",
            "業務規則",
            "業務ルール",
            "画面遷移",
            "画面イメージ",
            "画面項目",
            "IO関連",
            "イベント処理",
            "DB処理",
            "API仕様",
            "外部IF定義",
            "バッチジョブ",
            "帳票定義",
            "DB定義",
            "ER関係",
            "実装上の補足",
            "設計上の補足",
        ];
        for chapter in chapters.iter_mut().filter(|c| c.title == "ユースケース") {
            chapter.rows.sort_by(|(a, _), (b, _)| {
                a.fields.get("useCaseId").cmp(&b.fields.get("useCaseId"))
            });
        }
        chapters.sort_by_key(|c| ORDER.iter().position(|title| *title == c.title));
        let scope = p.excluded_count.map_or_else(
            || "索引対象外の資料数は未確認。".to_owned(),
            |count| format!("索引対象外の資料：{count} 件。"),
        );
        if let Some(generation) = &p.generation {
            summary.push(vec![
                "調査の範囲".into(),
                format!(
                    "対象ファイル {} 件。調査完了 {} 単位、保留 {} 単位。自動分類できなかった対象ファイル {} 件。うち未判定 {} 件。調査の完了件数は、仕様の網羅性を示すものではない。",
                    generation.indexed_count, generation.completed_units,
                    generation.blocked_units, generation.unclassified_count + generation.file_dispositions.len(), generation.unclassified_count
                ),
            ]);
        }
        summary.push(vec![
            "重要な残課題".into(),
            p.limited_residual_summary()
                .unwrap_or_else(|| format!("{scope} 本文への未採用事項：{} 件。", open.len())),
        ]);
        if !open.is_empty() {
            summary.push(vec![
                "優先確認事項".into(),
                open.iter()
                    .take(3)
                    .map(|row| format!("・{}（{}）", row[1], row[4]))
                    .collect::<Vec<_>>()
                    .join("\n"),
            ]);
        }
        let mut matrices = Vec::new();
        if edition != Edition::Legacy {
            let mut decisions = Matrix {
                title: "業務判断一覧",
                header: vec![
                    "ユースケース ID",
                    "業務名",
                    "開始条件",
                    "判断条件",
                    "完了条件",
                    "例外時の対応",
                    "照合番号",
                ],
                rows: vec![],
            };
            let mut data = Matrix {
                title: "データ入出力一覧",
                header: vec![
                    "ユースケース ID",
                    "処理名",
                    "参照対象",
                    "更新対象・更新条件",
                    "トランザクション・ロック",
                    "異常時の処理",
                    "照合番号",
                ],
                rows: vec![],
            };
            let mut reconciliation = Matrix {
                title: "更新結果の照合",
                header: vec![
                    "ユースケース ID",
                    "更新結果の確認区分",
                    "照合キー・版",
                    "更新結果の照合先",
                    "再実行方針",
                    "再実行の条件・中止基準",
                    "照合番号",
                ],
                rows: vec![],
            };
            let mut tests = Matrix {
                title: "回帰試験観点",
                header: vec![
                    "ユースケース ID",
                    "区分",
                    "前提条件・操作",
                    "期待結果",
                    "照合番号",
                ],
                rows: vec![],
            };
            let mut notes = Matrix {
                title: "記載内容の確認事項",
                header: vec!["ユースケース ID", "項目", "次の確認", "照合番号"],
                rows: vec![],
            };
            for (s, _) in chapters
                .iter()
                .flat_map(|c| &c.rows)
                .filter(|(s, _)| s.profile_id == "use_case")
            {
                let text = |key: &str| Self::field_value(s, key).trim();
                let val = |key: &str| {
                    if text(key).is_empty() {
                        "記載なし".to_owned()
                    } else {
                        text(key).to_owned()
                    }
                };
                let reference = &references[s.id.as_str()];
                let id = val("useCaseId");
                let gap = crate::quality::recovery_gap("use_case", &s.fields);
                if gap.is_some()
                    || s.fields
                        .get("writeOutcome")
                        .is_none_or(|v| v != "read_only")
                {
                    reconciliation.rows.push(vec![
                        id.clone(),
                        val("writeOutcome"),
                        val("reconcileBy"),
                        val("reconcileAt"),
                        val("retryPolicy"),
                        val("retryWhen"),
                        reference.clone(),
                    ]);
                }
                if edition == Edition::Business {
                    decisions.rows.push(vec![
                        id.clone(),
                        val("title"),
                        val("preconditions"),
                        val("rules"),
                        val("postconditions"),
                        val("exceptions"),
                        reference.clone(),
                    ]);
                } else {
                    if !text("readSet").is_empty() || !text("writeSet").is_empty() {
                        data.rows.push(vec![
                            id.clone(),
                            val("title"),
                            val("readSet"),
                            val("writeSet"),
                            val("transaction"),
                            val("failure"),
                            reference.clone(),
                        ]);
                    }
                    for (label, cond, expected) in crate::quality::TESTS {
                        if !text(cond).is_empty()
                            && !text(expected).is_empty()
                            && text(cond) != text(expected)
                        {
                            tests.rows.push(vec![
                                id.clone(),
                                label.into(),
                                val(cond),
                                val(expected),
                                reference.clone(),
                            ]);
                        }
                    }
                }
                for issue in crate::quality::inspect("use_case", &s.fields)
                    .into_iter()
                    .chain(gap)
                {
                    if edition.case_field(issue.field) {
                        notes.rows.push(vec![
                            id.clone(),
                            issue.label.into(),
                            issue.action.into(),
                            reference.clone(),
                        ]);
                    }
                }
            }
            if !reconciliation.rows.is_empty() {
                summary.push(vec!["応答が途絶えた場合の注意（運用上の推奨）".into(),"応答がないだけで未登録と判断しない。再送を止め、「更新結果の照合」に示すキー・版で記録を照合する。登録済みなら再送しない。照合できなければ担当者に照会する。未登録でも再実行条件を満たすまでは再送しない。".into(),String::new()]);
            }
            matrices.extend(
                [decisions, data, reconciliation, tests, notes]
                    .into_iter()
                    .filter(|m| !m.rows.is_empty()),
            );
        }
        let mut result = Self {
            matrices,
            accepted: p
                .statements
                .iter()
                .filter(accepts)
                .map(|s| s.id.as_str())
                .collect(),
            edition,
            summary,
            chapters,
            relationships: if edition == Edition::Business {
                Vec::new()
            } else {
                relationship_rows(p, &references)?
            },
            references,
            open,
            markdown: String::new(),
        };
        result.markdown = result.render_markdown(p);
        Ok(result)
    }

    pub fn render_rows(&self, chapter: &Chapter<'a>) -> Vec<Row> {
        chapter
            .rows
            .iter()
            .map(|(s, review)| {
                let mut row = vec![
                    if s.profile_id == "use_case" && self.edition != Edition::Legacy {
                        Self::case_title(s).to_owned()
                    } else {
                        s.text.clone()
                    },
                ];
                row.extend(
                    chapter
                        .fields
                        .iter()
                        .map(|f| Self::field_value(s, f.key).to_owned()),
                );
                row.push((*review).into());
                row.push(self.references[s.id.as_str()].clone());
                row
            })
            .collect()
    }

    fn case_title(row: &StatementRow) -> &str {
        row.fields.get("title").map_or("", String::as_str)
    }

    fn field_value<'b>(row: &'b StatementRow, key: &str) -> &'b str {
        // The chapter and its worksheet must agree with the safety notice
        // in the reconciliation matrix, including pre-contract drafts.
        if matches!(key, "writeOutcome" | "retryPolicy" | "retryWhen")
            && crate::quality::recovery_gap(&row.profile_id, &row.fields).is_some()
        {
            return match key {
                "writeOutcome" => "未確認",
                "retryPolicy" => "再送保留（安全上の注意）",
                _ => "照合結果と手順が確定するまで再送しない。",
            };
        }
        match (
            key,
            row.fields.get(key).map(String::as_str).unwrap_or_default(),
        ) {
            ("businessBasis", "documented") => "提供された業務資料あり（根拠付録を参照）",
            ("businessBasis", "implementation") => "現行実装の観測（正式な業務要件ではない）",
            ("writeOutcome", "read_only") => "参照専用",
            ("writeOutcome", "verified") => "更新結果の判定方法を確認済み",
            ("retryPolicy", "verified") => "条件付きで再実行可",
            ("retryPolicy", "prohibited") => "再実行禁止",
            ("writeOutcome" | "retryPolicy", v) if !v.is_empty() => "未確認",
            (_, value) => value,
        }
    }

    pub fn contains_statement(&self, id: &str) -> bool {
        self.edition == Edition::Legacy || self.accepted.contains(id)
    }

    fn render_markdown(&self, p: &Package) -> String {
        let available_rules = self
            .chapters
            .iter()
            .flat_map(|c| &c.rows)
            .filter(|(s, _)| s.profile_id == "business_rule")
            .map(|(s, _)| Self::field_value(s, "ruleId").trim())
            .collect::<BTreeSet<_>>();
        let mut out = if p.is_limited() {
            format!("# {}（限定交付）\n\n", self.edition.title())
        } else {
            format!("# {}\n\n", self.edition.title())
        };
        // Treat generated strings as prose, never as trusted Markdown or HTML.
        fn literal(s: &str) -> String {
            let mut out = String::new();
            let mut line_start = true;
            for c in s.chars() {
                match c {
                    '\r' => continue,
                    '\n' => {
                        out.push('\n');
                        line_start = true;
                        continue;
                    }
                    '&' => out.push_str("&amp;"),
                    '<' => out.push_str("&lt;"),
                    '>' => out.push_str("&gt;"),
                    '\t' => out.push(' '),
                    ' ' if line_start => out.push_str("&#32;"),
                    '\\' | '`' | '*' | '_' | '[' | ']' | '|' | '~' | '#' | '!' | '-' | '+'
                    | '.' => {
                        out.push('\\');
                        out.push(c);
                    }
                    _ => out.push(c),
                }
                line_start = false;
            }
            out
        }
        fn block(out: &mut String, s: &str) {
            out.push_str(&literal(s));
            out.push_str("\n\n");
        }
        for (i, row) in self.summary.iter().enumerate() {
            let fields = self.edition.fields();
            let title = if !p.is_limited() && i >= 2 && i < 2 + fields.len() {
                format!("{} / {}", fields[i - 2].2, row[0])
            } else {
                row[0].clone()
            };
            out.push_str("## ");
            block(&mut out, &title);
            block(&mut out, &row[1]);
            if let Some(ids) = row.get(2).filter(|v| !v.is_empty()) {
                out.push_str("> 照合番号　");
                block(&mut out, &ids.replace('\n', "、"));
            }
        }
        for matrix in &self.matrices {
            out.push_str(&format!("## {}\n\n", matrix.title));
            out.push_str(&format!(
                "| {} |\n|{}\n",
                matrix.header.join(" | "),
                " --- |".repeat(matrix.header.len())
            ));
            for row in &matrix.rows {
                out.push_str("| ");
                out.push_str(
                    &row.iter()
                        .map(|cell| literal(&cell.replace(['\r', '\n'], " ")))
                        .collect::<Vec<_>>()
                        .join(" | "),
                );
                out.push_str(" |\n");
            }
            out.push('\n');
        }
        if !self.chapters.is_empty() {
            out.push_str(if self.edition == Edition::Business {
                "## 業務詳細\n\n"
            } else {
                "## 詳細設計\n\n"
            });
        }
        for chapter in &self.chapters {
            out.push_str("### ");
            block(&mut out, chapter.title);
            for (s, _review) in &chapter.rows {
                if s.profile_id == "use_case" && self.edition != Edition::Legacy {
                    let id = Self::field_value(s, "useCaseId");
                    out.push_str("#### ");
                    block(&mut out, id);
                    block(&mut out, Self::case_title(s));
                    let other = if self.edition == Edition::Business {
                        "technical-design.md"
                    } else {
                        "business-spec.md"
                    };
                    // Only canonical IDs are written into relative Markdown links.
                    if id.starts_with("UC-")
                        && id
                            .bytes()
                            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'-')
                    {
                        out.push_str(&format!(
                            "[別冊の同じユースケース]({other}#{})\n\n",
                            id.to_ascii_lowercase()
                        ));
                    }
                } else {
                    let id = Self::field_value(s, "ruleId");
                    if s.profile_id == "business_rule" && id.starts_with("BR-") {
                        out.push_str("#### ");
                        block(&mut out, id);
                    }
                    block(&mut out, &s.text);
                }
                if s.profile_id == "use_case" && self.edition != Edition::Legacy {
                    let raw = Self::field_value(s, "ruleIds");
                    for id in raw.split(',').map(str::trim).filter(|id| {
                        id.starts_with("BR-")
                            && id
                                .bytes()
                                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'-')
                    }) {
                        if available_rules.contains(id) {
                            out.push_str(&format!(
                                "[共通ルール {id}](#{})  \n",
                                id.to_ascii_lowercase()
                            ));
                        } else {
                            out.push_str(&format!("共通ルール {id}（未照合）  \n"));
                        }
                    }
                }
                for f in &chapter.fields {
                    let v = Self::field_value(s, f.key);
                    let is_heading = s.profile_id == "use_case"
                        && f.key == "useCaseId"
                        && self.edition != Edition::Legacy;
                    if !v.trim().is_empty() && !is_heading {
                        if s.profile_id == "use_case" && self.edition != Edition::Legacy {
                            out.push_str("**");
                            out.push_str(&literal(f.label));
                            out.push_str("**\n\n");
                            block(&mut out, v);
                            continue;
                        }
                        out.push_str("- **");
                        out.push_str(&literal(f.label));
                        out.push_str("**：");
                        out.push_str(&literal(&v.replace(['\r', '\n'], " ")));
                        out.push('\n');
                    }
                }
                out.push_str("\n（");
                out.push_str(&self.references[s.id.as_str()]);
                out.push_str("）\n\n");
            }
        }
        if !self.open.is_empty() {
            out.push_str("## 残課題・確認事項\n\n");
            for row in &self.open {
                out.push_str("### ");
                block(&mut out, &row[0]);
                block(&mut out, &row[1]);
                if let Some(id) = row.get(5).filter(|v| !v.is_empty()) {
                    out.push_str("> 照合番号　");
                    block(&mut out, id);
                }
                if !row[2].is_empty() {
                    out.push_str("理由：");
                    block(&mut out, &row[2]);
                }
                if !row[3].is_empty() {
                    out.push_str("担当：");
                    block(&mut out, &row[3]);
                }
                out.push_str("次の確認：");
                block(&mut out, &row[4]);
            }
        }
        out.push_str("## 付録：根拠と固定版\n\n");
        out.push_str("照合番号を起点に「ソース群 / 相対パス」と参照箇所を示す。引用元の本文は収録対象外とする。\n\n");
        if self.edition != Edition::Legacy {
            block(
                &mut out,
                &format!(
                    "文書版 {} ／ {} ／ Run ID: {} ／ Snapshot ID: {}",
                    p.revision,
                    p.delivery_label(),
                    p.run_id,
                    p.snapshot_id
                ),
            );
        }
        for row in p.statements.iter().filter(|s| {
            s.profile_id == self.edition.overview_profile()
                && included(s, p.reviews.iter().find(|r| r.statement_id == s.id), p.kind)
        }) {
            out.push_str(self.edition.overview());
            out.push_str("の根拠：");
            block(&mut out, &self.references[row.id.as_str()]);
        }
        for e in p
            .citations
            .iter()
            .filter(|e| self.contains_statement(&e.statement_id))
        {
            out.push_str("- ");
            out.push_str(&self.references[e.statement_id.as_str()]);
            out.push('：');
            out.push_str(&literal(&scoped_path(&e.source_set_id, &e.relative_path)));
            let location = e
                .locator
                .clone()
                .unwrap_or_else(|| format!("{}–{} 行", e.start_line, e.end_line));
            out.push('（');
            out.push_str(&literal(&location.replace(['\r', '\n'], " ")));
            out.push('）');
            out.push_str(e.source_role);
            let fields = e
                .claim_fields
                .iter()
                .filter(|k| {
                    self.edition.case_field(k)
                        || self.edition == Edition::Technical
                            && crate::quality::TESTS
                                .iter()
                                .any(|(_, a, b)| *a == *k || *b == *k)
                })
                .map(|k| super::claim_label(k))
                .collect::<Vec<_>>();
            if !fields.is_empty() {
                out.push_str(" ／ 対象項目：");
                out.push_str(&literal(&fields.join("、")));
            }
            out.push('\n');
        }
        if !self.relationships.is_empty() {
            out.push_str("\n### 業務と実装の関係\n\n");
            for row in &self.relationships {
                out.push_str("- ");
                block(
                    &mut out,
                    &format!("{} → {} → {}（{}）", row[0], row[1], row[2], row[3]),
                );
                if !row[4].is_empty() {
                    out.push_str("  理由：");
                    block(&mut out, &row[4]);
                }
                for location in row[5].lines() {
                    out.push_str("  根拠の位置：");
                    block(&mut out, location);
                }
            }
        }
        let workbook = match self.edition {
            Edition::Legacy => "design.xlsx",
            Edition::Business => "business-spec.xlsx",
            Edition::Technical => "technical-design.xlsx",
        };
        out.push_str(&format!("\n索引資料・固定版・技術 ID の対応は {workbook} の「根拠」「版情報」と同梱台帳を参照してください。"));
        if p.graph.is_some() {
            out.push_str(" 関係図の固定データは graph.json です。");
        }
        out.push('\n');
        out
    }
}

// Relative paths and line numbers are unique only within a frozen source set.
fn scoped_path(group: &str, path: &str) -> String {
    format!("{group} / {path}").replace(['\r', '\n', '\t'], " ")
}

fn relationship_rows(p: &Package, references: &BTreeMap<&str, String>) -> Result<Vec<Row>> {
    let Some(bytes) = &p.graph else {
        return Ok(Vec::new());
    };
    let graph: Graph = serde_json::from_slice(bytes).map_err(|_| Error::Unavailable)?;
    let nodes: BTreeMap<_, _> = graph
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.label.as_str()))
        .collect();
    let sources: BTreeMap<_, _> = p
        .sources
        .iter()
        .filter_map(|s| Some((s.source_id.as_deref()?, s)))
        .collect();
    graph
        .edges
        .into_iter()
        .map(|edge| {
            let from = nodes
                .get(edge.from.as_str())
                .ok_or(Error::Invalid("関係の参照元がありません"))?;
            let to = nodes
                .get(edge.to.as_str())
                .ok_or(Error::Invalid("関係の参照先がありません"))?;
            let relation = match edge.relation {
                Relation::HasState => "状態を持つ",
                Relation::TransitionsTo => "遷移する",
                Relation::Governs => "規定する",
                Relation::Implements => "実装する",
                Relation::References => "参照する",
                Relation::Contradicts => "不一致",
            };
            let status = match edge.status {
                RelationStatus::Candidate => "候補・要照合",
                RelationStatus::Observed => "観測・根拠あり",
                RelationStatus::Unresolved => "未確認",
                RelationStatus::Conflict => "不一致・要確認",
            };
            let mut evidence = Vec::new();
            for proof in &edge.evidence {
                let source = sources
                    .get(proof.source_id.as_str())
                    .ok_or(Error::Invalid("関係の根拠が交付範囲にありません"))?;
                evidence.push(format!(
                    "{}（{}–{} 行）",
                    scoped_path(&source.source_set_id, &source.relative_path),
                    proof.start_line,
                    proof.end_line
                ));
            }
            let labels = edge
                .statement_refs
                .iter()
                .filter_map(|r| references.get(r.statement_id.as_str()))
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join("、");
            Ok(vec![
                (*from).into(),
                relation.into(),
                (*to).into(),
                status.into(),
                edge.reason,
                evidence.join("\n"),
                labels,
            ])
        })
        .collect()
}
