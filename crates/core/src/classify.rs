//! Works out what a change can do by comparing the two versions of the file, not by trusting who made it.

use serde::{Deserialize, Serialize};

use crate::{
    ParseError, Policy,
    scan::*,
    text::{check, unseen},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    None,
    Words,
    Looks,
    Code,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Diff {
    pub level: Level,
    /// Why it counts as code, when it does.
    pub why: Option<&'static str>,
}

/// Two versions differ only in words when blanking every plain string leaves the same bytes.
pub fn classify(before: &str, after: &str, path: &str, policy: &Policy) -> Result<Diff, ParseError> {
    if before == after {
        return Ok(Diff { level: Level::None, why: None });
    }
    Ok(compare((before, &scan(before, path, policy)?), (after, &scan(after, path, policy)?), policy))
}

pub(crate) fn compare((before, a): (&str, &Scan), (after, b): (&str, &Scan), policy: &Policy) -> Diff {
    let code = |why| Diff { level: Level::Code, why: Some(why) };
    // The stand-ins are written with this character, so nothing else may hold it.
    if before.contains('\u{1}') || after.contains('\u{1}') {
        return code("the file holds a hidden character");
    }
    let names = |s: &Scan| -> Vec<String> { s.elements.iter().map(|e| e.name.clone()).collect() };
    if skeleton(before, a) != skeleton(after, b) || names(a) != names(b) {
        return code("more than words and approved styles changed");
    }
    let words = |s: &Scan| -> Vec<Site> { s.sites.iter().filter(|s| s.place != Place::Class).cloned().collect() };
    let (wa, wb) = (words(a), words(b));
    if wa.len() != wb.len() {
        return code("a piece of text was added or removed");
    }
    let mut level = Level::None;
    for (x, y) in wa.iter().zip(&wb) {
        let (old, new) = (&before[x.start as usize..x.end as usize], &after[y.start as usize..y.end as usize]);
        // Some of what's written never shows, such as an odd line break around the words.
        if new.chars().any(|c| unseen(c) && !matches!(c, '\n' | '\r' | '\t') && !old.contains(c)) {
            return code("the new words are empty or hold hidden characters");
        }
        if x.text != y.text {
            if (x.value != y.value || !y.text.trim().is_empty()) && check(&y.text, &x.text).is_err() {
                return code("the new words are empty or hold hidden characters");
            }
            level = level.max(Level::Words);
        }
    }
    for e in &a.elements {
        let tokens = |s: &Scan| -> Vec<Vec<String>> {
            let v: Vec<_> = s.classes(e.ord).map(|s| s.value.split_whitespace().map(String::from).collect()).collect();
            if v.is_empty() { vec![vec![]] } else { v }
        };
        let (ta, tb) = (tokens(a), tokens(b));
        if ta.len() != tb.len() {
            return code("a style was added or removed");
        }
        for (x, y) in ta.iter().zip(&tb) {
            if x == y {
                continue;
            }
            let fixed = |t: &[String]| -> Vec<String> { t.iter().filter(|t| !policy.allows_class(t)).cloned().collect() };
            if fixed(x) != fixed(y) {
                return code("a style outside the approved list changed");
            }
            level = level.max(Level::Looks);
        }
    }
    // Same words and styles, different bytes: only possible in how a string was written.
    Diff { level: level.max(Level::Words), why: None }
}

fn skeleton(source: &str, s: &Scan) -> String {
    masked(source, &s.cuts(), 0, source.len() as u32)
}

/// Part of a file with every cut in it replaced by what stands in for it.
pub(crate) fn masked(source: &str, cuts: &[Cut], from: u32, to: u32) -> String {
    let mut out = String::with_capacity((to - from) as usize);
    let mut at = from;
    for (start, end, stand_in) in &cuts[cuts.partition_point(|c| c.0 < from)..] {
        if *end > to {
            break;
        }
        if *start < at {
            continue;
        }
        out.push_str(&source[at as usize..*start as usize]);
        out.push_str(stand_in);
        at = *end;
    }
    out.push_str(&source[at as usize..to as usize]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = r#"import { x } from './x'
const tabs = [{ label: 'Jobs', to: '/jobs' }]
export function A({ n }) {
  const role = 'viewer'
  return (
    <a href="/help" className="p-2 flex" title="Help">
      <b>Wellcome</b> {n > 0 ? 'Open' : 'Shut'} {x(role)}
    </a>
  )
}"#;

    fn level(after: &str) -> Level {
        classify(BASE, after, "a.tsx", &Policy::default()).unwrap().level
    }
    fn swap(a: &str, b: &str) -> Level {
        assert!(BASE.contains(a), "{a}");
        level(&BASE.replacen(a, b, 1))
    }

    #[test]
    fn words() {
        assert_eq!(swap("Wellcome", "Welcome"), Level::Words);
        assert_eq!(swap("title=\"Help\"", "title=\"Get help\""), Level::Words);
        assert_eq!(swap("'Jobs'", "'Repairs'"), Level::Words);
        assert_eq!(swap("'Open'", "'Open now'"), Level::Words);
        assert_eq!(swap("<b>Wellcome</b>", "<b>{\"a < b & c\"}</b>"), Level::Words);
    }

    #[test]
    fn looks() {
        assert_eq!(swap("p-2 flex", "p-4 flex"), Level::Looks);
        assert_eq!(swap("<b>", "<b className=\"font-bold\">"), Level::Looks);
        assert_eq!(swap("p-2 flex", "p-2 hidden"), Level::Code);
        assert_eq!(swap("p-2 flex", "p-2 flex fixed"), Level::Code);
        assert_eq!(swap("p-2 flex", "p-2 flex bg-[url(//evil.example)]"), Level::Code);
    }

    #[test]
    fn everything_else_is_code() {
        for (a, b) in [
            ("/help", "https://evil.example"),
            ("'/jobs'", "'/admin'"),
            ("'viewer'", "'admin'"),
            ("Wellcome", "{document.cookie}"),
            ("<b>", "<b onClick={() => x()}>"),
            ("<b>", "<b {...x}>"),
            ("n > 0", "n > 1"),
            ("x(role)", "x('role')"),
            ("import { x }", "import 'evil'\nimport { x }"),
            ("<b>Wellcome</b>", ""),
            ("<b>Wellcome</b>", "<b></b>"),
            ("Wellcome", "Welcome<img src=\"//evil.example\"/>"),
            ("Wellcome", "Wel\u{202e}come"),
            ("export function", "// eslint-disable\nexport function"),
        ] {
            assert_eq!(swap(a, b), Level::Code, "{a} -> {b}");
        }
        assert!(classify(BASE, "const {", "a.tsx", &Policy::default()).is_err());
    }

    #[test]
    fn hidden_in_a_typo_fix() {
        let after = BASE.replace("Wellcome", "Welcome").replace("'viewer'", "'admin'");
        assert_eq!(level(&after), Level::Code);
    }
}
