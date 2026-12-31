//! Rewrites one string in place and leaves every other byte alone.

use crate::{ParseError, Policy, Scan, scan::*};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditError {
    Parse(ParseError),
    /// The words are empty, too long, or hold invisible characters that could mislead a reviewer.
    BadWords(&'static str),
    /// The string or element is not where the edit expects it.
    Gone,
    /// The style is worked out by code, or isn't on the approved list.
    NotAllowed,
    /// The same text is already in a pull request.
    OnItsWay,
}

impl From<ParseError> for EditError {
    fn from(e: ParseError) -> Self {
        Self::Parse(e)
    }
}
impl std::fmt::Display for EditError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Parse(e) => e.fmt(f),
            Self::BadWords(w) => f.write_str(w),
            Self::Gone => f.write_str("that part of the page has changed since"),
            Self::NotAllowed => f.write_str("that style isn't on the approved list"),
            Self::OnItsWay => f.write_str("you've already sent a change to this, and it isn't live yet"),
        }
    }
}
impl std::error::Error for EditError {}

/// Refuses text that a reviewer would not see as it really is.
pub fn check_words(text: &str) -> Result<(), EditError> {
    if text.trim().is_empty() {
        return Err(EditError::BadWords("the words can't be empty"));
    }
    if text.chars().count() > 2000 {
        return Err(EditError::BadWords("that's too long for one piece of text"));
    }
    let hidden = |c: char| {
        c.is_control()
            || matches!(c, '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2028}' | '\u{2029}' | '\u{2060}'..='\u{2069}' | '\u{feff}' | '\u{61c}' | '\u{e0000}'..='\u{e007f}')
    };
    if text.chars().any(hidden) {
        return Err(EditError::BadWords("the words hold hidden characters"));
    }
    Ok(())
}

/// Replaces the words at a site.
pub fn set_words(source: &str, site: &Site, to: &str) -> Result<String, EditError> {
    check_words(to)?;
    if site.place == Place::Class {
        return Err(EditError::NotAllowed);
    }
    let raw = &source[site.start as usize..site.end as usize];
    let new = write(raw, site.quote, to.trim());
    Ok(format!("{}{new}{}", &source[..site.start as usize], &source[site.end as usize..]))
}

fn write(raw: &str, quote: Quote, to: &str) -> String {
    match quote {
        Quote::JsxText => {
            let lead = &raw[..raw.len() - raw.trim_start().len()];
            let trail = &raw[raw.trim_end().len()..];
            if !to.contains(['{', '}', '<', '>', '&']) {
                return format!("{lead}{to}{trail}");
            }
            // A space on the same line shows on the page. One that comes with a line break doesn't.
            let side = |s: &str| if s.contains('\n') || s.is_empty() { (s.to_string(), "") } else { (String::new(), " ") };
            let ((lead, a), (trail, b)) = (side(lead), side(trail));
            format!("{lead}{{{}}}{trail}", js_string(&format!("{a}{to}{b}"), '"'))
        }
        Quote::JsxAttr => {
            let q = raw.chars().next().unwrap_or('"');
            let t = to.replace('&', "&amp;").replace(q, if q == '"' { "&quot;" } else { "&#39;" });
            format!("{q}{t}{q}")
        }
        Quote::Js(q) => js_string(to, q),
    }
}

fn js_string(s: &str, q: char) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push(q);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            c if c == q => {
                out.push('\\');
                out.push(c);
            }
            '$' if q == '`' => out.push_str("\\$"),
            '\n' => out.push_str("\\n"),
            c => out.push(c),
        }
    }
    out.push(q);
    out
}

/// Turns one approved look on or off for an element. `None` removes it.
pub fn set_look(source: &str, scan: &Scan, ord: u32, policy: &Policy, look: &str, class: Option<&str>) -> Result<String, EditError> {
    let look = policy.look(look).ok_or(EditError::NotAllowed)?;
    if class.is_some_and(|c| !look.options.iter().any(|o| o.class == c)) {
        return Err(EditError::NotAllowed);
    }
    let el = scan.element(ord).ok_or(EditError::Gone)?;
    match el.class {
        ClassName::Code => Err(EditError::NotAllowed),
        ClassName::Missing => Ok(match class {
            Some(c) => format!("{} className=\"{c}\"{}", &source[..el.name_end as usize], &source[el.name_end as usize..]),
            None => source.into(),
        }),
        ClassName::Plain => {
            let mut left = class;
            let mut out = source.to_string();
            // Later strings win in a merge, so clear the look from all of them and write it to the first.
            let sites: Vec<&Site> = scan.sites.iter().filter(|s| s.ord == Some(ord) && s.place == Place::Class).collect();
            for (i, site) in sites.iter().enumerate().rev() {
                let tokens: Vec<&str> = site.value.split_whitespace().collect();
                let mut next: Vec<&str> = tokens.iter().copied().filter(|t| !look.options.iter().any(|o| o.class == *t)).collect();
                if i == 0
                    && let Some(c) = left.take()
                {
                    // Keep its old place, so a review shows one word changed.
                    let at = tokens.iter().position(|t| look.options.iter().any(|o| o.class == *t)).unwrap_or(next.len());
                    next.insert(at.min(next.len()), c);
                }
                if next == tokens {
                    continue;
                }
                if next.is_empty() && site.quote == Quote::JsxAttr {
                    out.replace_range(site.blank.0 as usize..site.blank.1 as usize, "");
                } else {
                    let raw = &source[site.start as usize..site.end as usize];
                    out.replace_range(site.start as usize..site.end as usize, &write(raw, site.quote, &next.join(" ")));
                }
            }
            Ok(out)
        }
    }
}
