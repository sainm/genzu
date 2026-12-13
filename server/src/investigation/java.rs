//! Lexical observations, never assertions about runtime control flow.
use crate::structure::spring_trace::{Token, pairs, tokens};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub(super) struct Fact {
    pub kind: String,
    pub start_line: usize,
    pub end_line: usize,
    pub condition: String,
    pub action: String,
}
#[derive(Default, Serialize, Deserialize)]
pub(super) struct Parsed {
    pub facts: Vec<Fact>,
    pub types: BTreeSet<String>,
    pub uses: BTreeSet<String>,
    pub partial: bool,
}
fn phrase(t: &[Token]) -> String {
    let mut s = String::new();
    for a in t {
        if s.len() > 360 || a.text.len() > 360 {
            s.push('…');
            break;
        }
        if !s.is_empty()
            && !matches!(
                a.text.as_str(),
                "." | "(" | ")" | "," | ";" | "[" | "]" | "=" | "&" | "|"
            )
            && !s.ends_with(['.', '(', '['])
        {
            s.push(' ')
        }
        s.push_str(&a.text);
    }
    s
}
fn statement_end(t: &[Token], p: &[usize], start: usize) -> Option<usize> {
    let mut i = start;
    while i < t.len() && i - start < 256 {
        match t[i].text.as_str() {
            ";" => return Some(i),
            "{" | "}" | "if" | "switch" | "for" | "while" | "try" => return None,
            "(" | "[" => i = p[i],
            _ => {}
        }
        i += 1;
    }
    None
}
pub(super) fn parse(source: &str) -> Option<Parsed> {
    let t = tokens(source)?;
    let pairs = pairs(&t)?;
    let mut result = Parsed::default();
    let word = |i: usize| t.get(i).map_or("", |x| x.text.as_str());
    let mut covered = BTreeSet::new();
    for (i, a) in t.iter().enumerate() {
        if a.literal {
            continue;
        }
        if a.text
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_uppercase)
            && a.text.len() <= 160
        {
            if i > 0 && matches!(word(i - 1), "class" | "interface" | "record" | "enum") {
                result.types.insert(a.text.clone());
            } else if result.uses.len() < 512 {
                result.uses.insert(a.text.clone());
            } else {
                result.partial = true
            }
        }
        let mut emit = |kind: &str, end: usize, condition: String, action: String| {
            if result.facts.len() >= 512 || t[end].end - a.line >= crate::MAX_LINES {
                result.partial = true;
                return;
            }
            result.facts.push(Fact {
                kind: kind.into(),
                start_line: a.line,
                end_line: t[end].end,
                condition,
                action,
            });
        };
        match a.text.as_str() {
            "if" | "switch" | "catch" if word(i + 1) == "(" => {
                let end = pairs[i + 1];
                let cond = phrase(&t[i + 2..end]);
                let start = end + 1 + usize::from(word(end + 1) == "{");
                let kind = if word(i) == "catch" {
                    "exception"
                } else {
                    "branch"
                };
                if word(i) != "switch"
                    && let Some(last) = statement_end(&t, &pairs, start)
                {
                    covered.insert(start);
                    emit(kind, last, cond, phrase(&t[start..last]));
                } else {
                    emit(kind, end, cond, String::new());
                }
            }
            "else" if word(i + 1) != "if" => {
                let start = i + 1 + usize::from(word(i + 1) == "{");
                if let Some(last) = statement_end(&t, &pairs, start) {
                    emit("branch", last, "else".into(), phrase(&t[start..last]));
                    covered.insert(start);
                }
            }
            "case" | "default" if word(i + 1) != ":" || word(i) == "default" => {
                if let Some(j) = (i + 1..t.len().min(i + 18))
                    .find(|&j| word(j) == ":" || (word(j) == "-" && word(j + 1) == ">"))
                {
                    emit("case", j, phrase(&t[i..j]), String::new());
                }
            }
            "return" | "throw" if !covered.contains(&i) => {
                if let Some(end) = statement_end(&t, &pairs, i) {
                    emit(
                        if word(i) == "throw" {
                            "exception"
                        } else {
                            "result"
                        },
                        end,
                        String::new(),
                        phrase(&t[i..end]),
                    );
                }
            }
            "Transactional" if i > 0 && matches!(word(i - 1), "@" | ".") => {
                let end = if word(i + 1) == "(" { pairs[i + 1] } else { i };
                emit("transaction", end, String::new(), phrase(&t[i..=end]));
            }
            _ if i >= 2 && word(i - 1) == "." && word(i + 1) == "(" => {
                let write = [
                    "save",
                    "update",
                    "insert",
                    "delete",
                    "persist",
                    "merge",
                    "remove",
                    "executeUpdate",
                    "publish",
                    "setStatus",
                    "setState",
                ];
                let read = [
                    "find", "select", "fetch", "query", "getBy", "load", "existsBy", "countBy",
                ];
                let prefix = |prefixes: &[&str]| {
                    prefixes.iter().any(|p| {
                        a.text
                            .strip_prefix(p)
                            .is_some_and(|s| s.is_empty() || s.as_bytes()[0].is_ascii_uppercase())
                    })
                };
                let kind = if prefix(&write) {
                    "write"
                } else if prefix(&read) {
                    "read"
                } else {
                    continue;
                };
                let end = pairs[i + 1];
                emit(kind, end, String::new(), phrase(&t[i - 2..=end]));
            }
            _ => {}
        }
    }
    Some(result)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn separates_guard_actions_and_literals() {
        let src = r#"class Pay { void apply(){
      // if (paid) throw ignored;
      String label="if (paid) return 9;";
      if (amount <=
          0) { throw new Invalid("金額"); }
      else { repo.save(order); }
      if (ok) { if (nested) return; }
      }}"#;
        let f = parse(src).unwrap().facts;
        assert_eq!(f.len(), 5);
        assert_eq!(f[0].start_line, 4);
        assert_eq!(f[0].end_line, 5);
        assert!(f[0].action.contains("Invalid"));
        assert_eq!(f[1].condition, "else");
        assert_eq!(f[2].kind, "write");
        assert_eq!(f[3].action, "");
        assert!(parse("class Bad {").is_none());
    }
}
