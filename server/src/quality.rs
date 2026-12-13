//! Deterministic editorial checks. These do not establish business correctness.
use crate::{Error, Result};
use serde::Serialize;
use std::collections::BTreeMap;
type Fields = BTreeMap<String, String>;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Finding {
    pub field: &'static str,
    pub label: &'static str,
    pub action: &'static str,
    pub blocking: bool,
}

pub const TESTS: [(&str, &str, &str); 3] = [
    ("正常系", "normalCondition", "normalExpected"),
    ("異常系", "errorCondition", "errorExpected"),
    ("境界値", "boundaryCondition", "boundaryExpected"),
];
fn filler(text: &str) -> bool {
    let simplified = text
        .trim()
        .trim_end_matches(['。', '！', '.', '…'])
        .trim()
        .to_ascii_lowercase();
    matches!(
        simplified.as_str(),
        "todo"
            | "tbd"
            | "fixme"
            | "xxx"
            | "-"
            | "—"
            | "..."
            | "後で記載"
            | "記載予定"
            | "仮置き"
            | "未記入"
            | "適切に処理する"
            | "適宜対応する"
            | "同上"
            | "省略"
            | "要記入"
            | "後述"
            | "未定"
    )
}
pub fn inspect(profile: &str, fields: &Fields) -> Vec<Finding> {
    if !crate::generation::DUAL_PROFILES.contains(&profile) {
        return vec![];
    }
    let mut out = Vec::new();
    let get = |name: &str| fields.get(name).map_or("", |s| s.trim());
    let mut seen = BTreeMap::new();
    for f in crate::handoff::author_fields(profile) {
        let v = get(f.key);
        if v.is_empty() || matches!(f.key, "useCaseId" | "ruleIds" | "businessBasis") {
            continue;
        }
        let mut add = |blocking, action| {
            out.push(Finding {
                field: f.key,
                label: f.label,
                action,
                blocking,
            })
        };
        if filler(v) {
            add(
                true,
                "仮置きの記載を原文で確認した内容に差し替える。確認できない場合は未確認として理由を記録する。",
            );
            continue;
        }
        let n = seen.entry(v).or_insert(0);
        *n += 1;
        if *n == 3 && !matches!(v, "対象外" | "該当なし" | "なし" | "未確認") {
            add(
                true,
                "同じ文が複数の項目で繰り返されている。項目ごとに条件・処理・結果を分けて記載する。",
            );
        }
        if [
            "未確認",
            "不明",
            "未調査",
            "確認できない",
            "確認が必要",
            "要確認",
        ]
        .iter()
        .any(|s| v.contains(s))
        {
            add(
                false,
                match f.key {
                    "transaction" => {
                        "更新処理の開始・終了、ロック対象、異常時の確定・取消条件を実装と設定で確認する。"
                    }
                    "failure" | "exceptions" => {
                        "エラー条件、更新の有無、利用者への通知と再実行の手順を照合する。"
                    }
                    _ => "根拠が不足している範囲を特定し、確認先と確認方法を記録する。",
                },
            );
        }
        if profile == "use_case"
            && matches!(f.key, "actors" | "workflow" | "rules" | "exceptions")
            && [
                "@Transactional",
                "JpaRepository",
                "SELECT *",
                "INSERT INTO",
                "Controller.",
                "Mapper.xml",
            ]
            .iter()
            .any(|s| v.contains(s))
        {
            add(
                false,
                "業務担当者が判断できる表現に直し、クラス名や SQL はシステム詳細設計書に記載する。",
            );
        }
    }
    if profile == "use_case" {
        for (_, cond, expected) in TESTS {
            let a = get(cond);
            let b = get(expected);
            if a.is_empty() != b.is_empty() || (!a.is_empty() && a == b) {
                out.push(Finding {
                    field: cond,
                    label: crate::handoff::author_fields(profile)
                        .iter()
                        .find(|f| f.key == cond)
                        .map_or(cond, |f| f.label),
                    action: "試験条件と期待結果を対で記載する。条件文を期待結果に転記しない。",
                    blocking: true,
                });
            }
        }
        if get("normalExpected").is_empty() || get("errorExpected").is_empty() {
            out.push(Finding{field:"regression",label:"回帰試験",action:"正常系と異常系のそれぞれについて、前提・操作と、判定可能な期待結果を分けて確認する。",blocking:false});
        }
    }
    out
}
pub fn validate(profile: &str, fields: &Fields) -> Result<()> {
    if let Some(issue) = inspect(profile, fields).into_iter().find(|f| f.blocking) {
        return Err(Error::Invalid(issue.action));
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn separates_placeholder_repetition_and_unsupported_claims() {
        let mut f = Fields::from([("rules".into(), " TBD。 ".into())]);
        assert!(validate("use_case", &f).is_err());
        for key in ["actors", "rules", "workflow"] {
            f.insert(key.into(), "すべての処理を確認する".into());
        }
        assert!(validate("use_case", &f).is_err());
        f.insert("actors".into(), "受付担当者".into());
        f.insert("transaction".into(), "実行時のロック範囲は未確認".into());
        assert!(validate("use_case", &f).is_ok());
        assert!(
            inspect("use_case", &f)
                .iter()
                .any(|f| f.field == "transaction" && !f.blocking)
        );
        f.insert("errorCondition".into(), "在庫数を超える注文".into());
        assert!(validate("use_case", &f).is_err());
        f.insert(
            "errorExpected".into(),
            "受付を拒否し、引当数量を変更しない。".into(),
        );
        assert!(validate("use_case", &f).is_ok());
    }
}
