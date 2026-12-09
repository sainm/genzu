//! Read-first layout for a generated book. Technical ledgers remain separate.
use super::{OutputKind, Package, ReviewRow, Row, StatementRow, review_label, templates};
use crate::{
    Error, Result,
    business_graph::{Graph, Relation, RelationStatus},
};
use std::collections::BTreeMap;

pub(super) fn marker(row: &StatementRow) -> bool {
    row.profile_id == "book_overview" && row.section_id == "main"
}

pub(super) fn coverage(row: &StatementRow) -> bool {
    row.profile_id == "book_coverage"
}

fn included(row: &StatementRow, review: Option<&ReviewRow>, kind: OutputKind) -> bool {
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

pub(super) struct Book<'a> {
    pub summary: Vec<Row>,
    pub chapters: Vec<Chapter<'a>>,
    pub references: BTreeMap<&'a str, String>,
    pub open: Vec<Row>,
    pub relationships: Vec<Row>,
    pub markdown: String,
}

pub(super) struct Chapter<'a> {
    pub title: &'static str,
    pub fields: &'static [templates::TemplateField],
    pub rows: Vec<(&'a StatementRow, &'a str)>,
}

const TEXT_EMPTY: &str = "この項目を説明できる確認済みの記述はありません。";

impl<'a> Book<'a> {
    pub fn from_package(p: &'a Package, reviews: &BTreeMap<&str, &'a ReviewRow>) -> Result<Self> {
        let mut summary = vec![
            vec!["対象".into(), p.target.clone()],
            vec![
                "読み方".into(),
                match p.kind {
                    OutputKind::Draft => "照合前の草案です。根拠をレビューしてから利用してください。",
                    OutputKind::Handoff => "レビュー済みの内容です。未確認・採用外・資料範囲の留保は本文と区別しています。",
                }.into(),
            ],
        ];
        let approved_overview: Vec<_> = p
            .statements
            .iter()
            .filter(|s| marker(s) && included(s, reviews.get(s.id.as_str()).copied(), p.kind))
            .collect();
        for (key, label, _) in OVERVIEW {
            let texts = approved_overview
                .iter()
                .filter_map(|s| s.fields.get(*key).filter(|x| !x.trim().is_empty()))
                .map(String::as_str)
                .collect::<Vec<_>>();
            summary.push(vec![
                (*label).into(),
                if texts.is_empty() {
                    TEXT_EMPTY.into()
                } else {
                    texts.join("\n\n")
                },
            ]);
        }

        let mut chapters: Vec<Chapter<'_>> = Vec::new();
        let mut open = Vec::new();
        let references: BTreeMap<_, _> = p
            .statements
            .iter()
            .enumerate()
            .map(|(i, s)| (s.id.as_str(), format!("記述 {:03}", i + 1)))
            .collect();
        for s in &p.statements {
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
                    s.text.clone(),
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
            if marker(s) {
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
                    fields: template.map_or(&[], |t| t.fields),
                    rows: Vec::new(),
                });
                chapters.len() - 1
            };
            chapters[i].rows.push((s, review_label(review)));
        }
        const ORDER: &[&str] = &[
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
        chapters.sort_by_key(|c| ORDER.iter().position(|title| *title == c.title));
        let scope = p.excluded_count.map_or_else(
            || "索引対象外の件数は不明です。".to_owned(),
            |count| format!("索引対象外の資料：{count} 件。"),
        );
        if let Some(generation) = &p.generation {
            summary.push(vec![
                "調査の範囲".into(),
                format!(
                    "対象ファイル {} 件。調査単位のうち結果あり {} 件、留保 {} 件。自動分類できなかった対象ファイル {} 件。単位の完了は記述の網羅性を保証しません。",
                    generation.indexed_count, generation.completed_units,
                    generation.blocked_units, generation.unclassified_count
                ),
            ]);
        }
        summary.push(vec![
            "重要な残課題".into(),
            format!(
                "{scope} 本文に採用していない事項：{} 件。「残課題」で理由と次の確認を読めます。",
                open.len()
            ),
        ]);
        if !open.is_empty() {
            summary.push(vec![
                "最初に確認すること".into(),
                open.iter()
                    .take(3)
                    .map(|row| format!("・{}（{}）", row[1], row[4]))
                    .collect::<Vec<_>>()
                    .join("\n"),
            ]);
        }
        let mut result = Self {
            summary,
            chapters,
            relationships: relationship_rows(p, &references)?,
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
                let mut row = vec![s.text.clone()];
                row.extend(
                    chapter
                        .fields
                        .iter()
                        .map(|f| s.fields.get(f.key).cloned().unwrap_or_default()),
                );
                row.push((*review).into());
                row.push(self.references[s.id.as_str()].clone());
                row
            })
            .collect()
    }

    fn render_markdown(&self, p: &Package) -> String {
        let mut out = String::from("# 設計書\n\n");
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
            let title = if i >= 2 && i < 2 + OVERVIEW.len() {
                format!("{} / {}", OVERVIEW[i - 2].2, row[0])
            } else {
                row[0].clone()
            };
            out.push_str("## ");
            block(&mut out, &title);
            block(&mut out, &row[1]);
        }
        if !self.chapters.is_empty() {
            out.push_str("## 詳細設計\n\n");
        }
        for chapter in &self.chapters {
            out.push_str("### ");
            block(&mut out, chapter.title);
            for (s, _review) in &chapter.rows {
                block(&mut out, &s.text);
                for f in chapter.fields {
                    if let Some(v) = s.fields.get(f.key).filter(|v| !v.trim().is_empty()) {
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
        out.push_str("資料を照合する場合だけ参照します。引用本文は同梱しません。\n\n");
        for row in p.statements.iter().filter(|s| {
            marker(s) && included(s, p.reviews.iter().find(|r| r.statement_id == s.id), p.kind)
        }) {
            out.push_str("業務概要の根拠：");
            block(&mut out, &self.references[row.id.as_str()]);
        }
        for e in &p.citations {
            out.push_str("- ");
            out.push_str(&self.references[e.statement_id.as_str()]);
            out.push_str("：");
            out.push_str(&literal(&e.relative_path.replace(['\r', '\n'], " ")));
            let location = e
                .locator
                .clone()
                .unwrap_or_else(|| format!("{}–{} 行", e.start_line, e.end_line));
            out.push_str("（");
            out.push_str(&literal(&location.replace(['\r', '\n'], " ")));
            out.push_str("）\n");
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
            }
        }
        out.push_str("\n索引資料・固定版・技術 ID の対応は design.xlsx の「根拠」「版情報」と同梱台帳を参照してください。");
        if p.graph.is_some() {
            out.push_str(" 関係図の固定データは graph.json です。");
        }
        out.push('\n');
        out
    }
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
        .filter_map(|s| Some((s.source_id.as_deref()?, s.relative_path.as_str())))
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
                    "{source}（{}–{} 行）",
                    proof.start_line, proof.end_line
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
