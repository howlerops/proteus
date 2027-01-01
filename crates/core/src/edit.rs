//! Rewrites one string in place and leaves every other byte alone.

use crate::{
    ParseError, Policy, Scan,
    scan::*,
    text::{Spaces, check},
};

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
            Self::NotAllowed => f.write_str("that style can't be used here"),
            Self::OnItsWay => f.write_str("you've already sent a change to this, and it isn't live yet"),
        }
    }
}
impl std::error::Error for EditError {}

/// Replaces the words at a site. The spaces around them stay as they are.
pub fn set_words(source: &str, site: &Site, to: &str) -> Result<String, EditError> {
    let new = new_words(source, site, to)?;
    Ok(format!("{}{new}{}", &source[..site.start as usize], &source[site.end as usize..]))
}

/// What to put between `site.start` and `site.end`.
pub(crate) fn new_words(source: &str, site: &Site, to: &str) -> Result<String, EditError> {
    check(to, &site.text)?;
    if site.place == Place::Class {
        return Err(EditError::NotAllowed);
    }
    Ok(write(&source[site.start as usize..site.end as usize], site.quote, to.trim()))
}

fn write(raw: &str, quote: Quote, to: &str) -> String {
    match quote {
        Quote::JsxText => {
            let old = Spaces::of(raw, quote);
            if !to.contains(['{', '}', '<', '>', '&']) {
                return format!("{}{}{}", old.lead.raw, old.join(to, str::to_string, |s| space(s, quote)), old.trail.raw);
            }
            // A space on the same line shows on the page. One that comes with a line break doesn't.
            let plain = |c: char| c != '&' && c.is_whitespace();
            let lead = &raw[..raw.len() - raw.trim_start_matches(plain).len()];
            let trail = &raw[raw.trim_end_matches(plain).len()..];
            let outside = |s: &'_ str| if s.contains('\n') { s.to_string() } else { String::new() };
            format!("{}{{{}}}{}", outside(lead), js_string(&format!("{}{to}{}", old.lead.text, old.trail.text), '"'), outside(trail))
        }
        Quote::JsxAttr => {
            let q = raw.chars().next().unwrap_or('"');
            let old = Spaces::of(&raw[1..raw.len() - 1], quote);
            let word = |w: &str| w.replace('&', "&amp;").replace(q, if q == '"' { "&quot;" } else { "&#39;" });
            format!("{q}{}{}{}{q}", old.lead.raw, old.join(to, word, |s| space(s, quote)), old.trail.raw)
        }
        Quote::Js(q) => {
            let old = Spaces::of(&raw[1..raw.len() - 1], quote);
            format!("{q}{}{}{}{q}", old.lead.raw, old.join(to, |w| escaped(w, q), |s| space(s, quote)), old.trail.raw)
        }
    }
}

/// Writes a space so that a reviewer can tell what kind it is.
fn space(s: &str, quote: Quote) -> String {
    let one = |c: char| match (c, quote) {
        (' ', _) => " ".into(),
        ('\u{a0}', Quote::JsxText | Quote::JsxAttr) => "&nbsp;".into(),
        (c, Quote::JsxText | Quote::JsxAttr) => format!("&#x{:x};", c as u32),
        ('\n', _) => "\\n".into(),
        ('\t', _) => "\\t".into(),
        (c, _) => format!("\\u{:04x}", c as u32),
    };
    s.chars().map(one).collect()
}

fn escaped(s: &str, q: char) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            c if c == q => {
                out.push('\\');
                out.push(c);
            }
            '$' if q == '`' => out.push_str("\\$"),
            c if c.is_whitespace() => out.push_str(&space(c.encode_utf8(&mut [0; 4]), Quote::Js(q))),
            c => out.push(c),
        }
    }
    out
}
fn js_string(s: &str, q: char) -> String {
    format!("{q}{}{q}", escaped(s, q))
}

/// Turns one approved look on or off for an element. `None` removes it.
pub fn set_look(source: &str, scan: &Scan, ord: u32, policy: &Policy, look: &str, class: Option<&str>) -> Result<String, EditError> {
    let mut classes = Classes::of(scan, ord)?;
    classes.set(policy, look, class)?;
    Ok(splice(source, classes.write(source, scan)))
}

/// The plain class names on one element, string by string.
pub(crate) struct Classes {
    ord: u32,
    /// Empty when the element has no `className`.
    pub strings: Vec<Vec<String>>,
}

impl Classes {
    pub fn of(scan: &Scan, ord: u32) -> Result<Self, EditError> {
        if scan.element(ord).ok_or(EditError::Gone)?.class == ClassName::Code {
            return Err(EditError::NotAllowed);
        }
        Ok(Self { ord, strings: scan.classes(ord).map(|s| s.value.split_whitespace().map(String::from).collect()).collect() })
    }

    pub fn set(&mut self, policy: &Policy, look: &str, class: Option<&str>) -> Result<(), EditError> {
        let look = policy.look(look).ok_or(EditError::NotAllowed)?;
        if class.is_some_and(|c| !look.has(c)) {
            return Err(EditError::NotAllowed);
        }
        if self.strings.is_empty() && class.is_some() {
            self.strings.push(vec![]);
        }
        // Later strings win in a merge, so clear the look from all of them and write it to the first.
        for (i, tokens) in self.strings.iter_mut().enumerate() {
            // Keep its old place, so a review shows one word changed.
            let at = tokens.iter().position(|t| look.has(t));
            tokens.retain(|t| !look.has(t));
            if i == 0
                && let Some(c) = class
            {
                tokens.insert(at.unwrap_or(tokens.len()).min(tokens.len()), c.into());
            }
        }
        Ok(())
    }

    /// Pieces of source to replace: from, to, and the new text.
    pub fn write(&self, source: &str, scan: &Scan) -> Vec<(u32, u32, String)> {
        let sites: Vec<&Site> = scan.classes(self.ord).collect();
        if sites.is_empty() {
            let at = scan.element(self.ord).map_or(0, |e| e.name_end);
            return self.strings.iter().filter(|s| !s.is_empty()).map(|s| (at, at, format!(" className=\"{}\"", s.join(" ")))).collect();
        }
        let mut out = vec![];
        for (site, next) in sites.iter().zip(&self.strings) {
            if site.value.split_whitespace().eq(next.iter()) {
                continue;
            }
            if next.is_empty() && site.whole {
                out.push((site.blank.0, site.blank.1, String::new()));
            } else {
                let raw = &source[site.start as usize..site.end as usize];
                out.push((site.start, site.end, write(raw, site.quote, &next.join(" "))));
            }
        }
        out
    }
}

/// Replaces pieces that don't overlap.
pub(crate) fn splice(source: &str, mut with: Vec<(u32, u32, String)>) -> String {
    with.sort_by_key(|w| (w.0, w.1));
    let mut out = String::with_capacity(source.len());
    let mut at = 0;
    for (start, end, text) in with {
        out.push_str(&source[at..start as usize]);
        out.push_str(&text);
        at = end as usize;
    }
    out.push_str(&source[at..]);
    out
}
