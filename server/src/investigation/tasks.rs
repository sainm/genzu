//! Recompute from the current revision. Suggestions are navigation targets,
//! never observations, approvals, or edits to the current draft.
use super::*;
use crate::workflow::{DecisionKind, Statement, Status};

fn candidates(index: &Index, row: &Statement, field: &str) -> Vec<Value> {
    let mut queue: VecDeque<_> = row
        .source_refs
        .iter()
        .map(|r| (&r.source_id, 0usize))
        .collect();
    let mut seen = Set::new();
    let mut result = vec![];
    while let Some((id, distance)) = queue.pop_front() {
        if !seen.insert(id) {
            continue;
        }
        if seen.len() > 64 {
            break;
        }
        let Some(node) = index.nodes.get(id) else {
            continue;
        };
        let mut hits = 0;
        for fact in node.facts() {
            let useful = match field {
                "transaction" => fact.kind == "transaction",
                "readSet" => matches!(fact.kind.as_str(), "read" | "data"),
                "writeSet" => matches!(fact.kind.as_str(), "write" | "data"),
                "data" => {
                    matches!(fact.kind.as_str(), "write" | "read" | "data")
                }
                "exceptions" | "failure" => {
                    matches!(fact.kind.as_str(), "exception" | "branch" | "case")
                }
                "entry" => fact.kind == "entry",
                "rules" | "regression" | "preconditions" | "postconditions" => matches!(
                    fact.kind.as_str(),
                    "branch" | "case" | "exception" | "result"
                ),
                _ => true,
            };
            if !useful {
                continue;
            }
            let cited = row.source_refs.iter().any(|r| {
                r.source_id == *id && r.start_line <= fact.start_line && r.end_line >= fact.end_line
            });
            result.push((cited,distance,json!({"sourceId":id,"path":node.path(),"distance":distance,"alreadyCited":cited,"fact":fact})));
            hits += 1;
            if hits >= 8 {
                break;
            }
        }
        if distance < 3 {
            queue.extend(node.deps.keys().take(64).map(|t| (t, distance + 1)));
        }
    }
    result.sort_by_key(|v| (v.0, v.1));
    result.into_iter().map(|v| v.2).take(5).collect()
}

pub(super) fn diagnose(index: &Index, flow: &Workflow, q: &Query, search: &str, page: &mut Page) {
    let decisions: Map<_, _> = flow
        .review
        .iter()
        .flat_map(|r| &r.decisions)
        .map(|d| (&d.statement_id, d))
        .collect();
    let empty = Map::new();
    for row in flow.draft.iter().flat_map(|d| &d.statements) {
        if q.statement_id.as_ref().is_some_and(|id| id != &row.id) {
            continue;
        }
        let fields = row.fields.as_ref().unwrap_or(&empty);
        let title = fields.get("title").unwrap_or(&row.text);
        let uc = fields.get("useCaseId").map_or("", String::as_str);
        let mut seen = Set::new();
        let mut task = |field: &str, label: &str, reason: &str, priority: &str| {
            if !seen.insert(field.to_owned())
                || (!search.is_empty()
                    && ![title.as_str(), uc, label, reason, &row.id]
                        .iter()
                        .any(|s| s.to_lowercase().contains(search)))
            {
                return;
            }
            page.push(||json!({"statementId":row.id,"useCaseId":uc,"title":title.chars().take(160).collect::<String>(),
                "field":field,"label":label,"action":reason,"priority":priority,
                "candidates":candidates(index,row,field)}));
        };
        if let Some(d) = decisions.get(&row.id)
            && d.decision != DecisionKind::Confirmed
        {
            task(
                "review",
                "再調査",
                d.next_action
                    .as_deref()
                    .or(d.reason.as_deref())
                    .unwrap_or("差戻し理由に沿って根拠を再確認する。"),
                "review",
            );
        }
        if row.status != Status::Observed {
            task(
                "status",
                "根拠不足・不一致",
                row.reason.as_deref().unwrap_or("関連する原文を照合する。"),
                "review",
            );
            continue;
        }
        for issue in crate::quality::inspect(&row.profile_id, fields) {
            task(
                issue.field,
                issue.label,
                issue.action,
                if issue.blocking { "review" } else { "check" },
            );
        }
        if row.profile_id != "use_case" {
            continue;
        }
        for (key, label, reason) in [
            (
                "preconditions",
                "開始条件",
                "対象者・操作前の状態と実行可能な条件を照合する。",
            ),
            (
                "postconditions",
                "完了条件",
                "終了時の状態、登録件数または通知内容を照合する。",
            ),
            (
                "readSet",
                "参照条件",
                "参照対象と抽出条件を確認する。参照しない場合も根拠を記載する。",
            ),
            (
                "writeSet",
                "更新条件",
                "更新条件、更新件数および異常時に更新されない範囲を確認する。",
            ),
        ] {
            if fields.get(key).is_none_or(|v| v.trim().is_empty()) {
                task(key, label, reason, "check");
            }
        }
        let uncited = row.source_refs.iter().any(|r| {
            index.nodes.get(&r.source_id).is_some_and(|n| {
                n.facts().any(|f| {
                    matches!(f.kind.as_str(), "branch" | "case")
                        && !row.source_refs.iter().any(|rr| {
                            rr.source_id == r.source_id
                                && rr.start_line <= f.start_line
                                && rr.end_line >= f.end_line
                        })
                })
            })
        });
        if uncited {
            task(
                "rules",
                "未引用の分岐",
                "同一ファイルに引用範囲外の分岐がある。この用例に関連するかを判定し、関連する場合のみ条件と結果を追記する。",
                "check",
            );
        }
    }
}
