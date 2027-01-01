//! What a person reads, and how the source writes it: entities, escapes, and the spaces between words.

use oxc_allocator::Allocator;
use oxc_syntax::xml_entities::decode_entities;

use crate::{EditError, scan::Quote};

pub(crate) fn entities(s: &str, alloc: &Allocator) -> String {
    if !s.contains('&') {
        return s.into();
    }
    let mut acc = None;
    decode_entities(s, &mut acc, s.len(), alloc);
    acc.map_or_else(|| s.to_string(), |b| b.into_js_str().display().to_string())
}

/// JSX text as React renders it: trim each line, drop empty ones, join with a space.
pub(crate) fn cooked(raw: &str, alloc: &Allocator) -> String {
    let mut out = String::new();
    let lines: Vec<&str> = raw.split(['\n', '\r', '\u{2028}', '\u{2029}']).collect();
    let last = lines.len() - 1;
    for (i, line) in lines.iter().enumerate() {
        let ws = |c: char| c != '\u{a0}' && c.is_whitespace();
        let mut l = *line;
        if i != 0 {
            l = l.trim_start_matches(ws);
        }
        if i != last {
            l = l.trim_end_matches(ws);
        }
        if l.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&entities(l, alloc));
    }
    out
}

/// The space between two words.
#[derive(Debug, PartialEq, Eq)]
struct Gap {
    before: String,
    after: String,
    raw: String,
    text: String,
}

/// Everything about a string but its words.
#[derive(Debug, Default)]
pub(crate) struct Spaces {
    pub lead: Space,
    pub trail: Space,
    gaps: Vec<Gap>,
}
#[derive(Debug, Default)]
pub(crate) struct Space {
    pub raw: String,
    pub text: String,
}

/// Splits text into its words, and the space before each and after the last.
fn split(units: &[(char, &str)]) -> (Vec<String>, Vec<Space>) {
    let (mut words, mut spaces) = (vec![], vec![Space::default()]);
    let mut open = false;
    for (c, raw) in units {
        if c.is_whitespace() {
            if open {
                spaces.push(Space::default());
                open = false;
            }
            let s = spaces.last_mut().expect("never empty");
            s.raw.push_str(raw);
            s.text.push(*c);
        } else {
            if !open {
                words.push(String::new());
                open = true;
            }
            words.last_mut().expect("just pushed").push(*c);
        }
    }
    if open {
        spaces.push(Space::default());
    }
    (words, spaces)
}

fn chars(s: &str) -> Vec<(char, &str)> {
    s.char_indices().map(|(i, c)| (c, &s[i..i + c.len_utf8()])).collect()
}

impl Spaces {
    /// `raw` is the inside of the string, without its quotes.
    pub fn of(raw: &str, quote: Quote) -> Self {
        let (words, mut spaces) = split(&units(raw, quote));
        if quote == Quote::JsxText {
            // Line breaks don't show the way they're written.
            let a = Allocator::default();
            let last = spaces.len() - 1;
            for (i, s) in spaces.iter_mut().enumerate() {
                let (l, r) = (if i == 0 { "" } else { "x" }, if i == last { "" } else { "x" });
                let shown = cooked(&format!("{l}{}{r}", s.raw), &a);
                s.text = shown[l.len()..shown.len() - r.len()].into();
            }
        }
        Self::from(words, spaces)
    }

    fn from(words: Vec<String>, mut spaces: Vec<Space>) -> Self {
        let trail = if words.is_empty() { Space::default() } else { spaces.pop().unwrap_or_default() };
        let mut spaces = spaces.into_iter();
        let lead = spaces.next().unwrap_or_default();
        let gaps = spaces.zip(words.windows(2)).map(|(s, w)| Gap { before: w[0].clone(), after: w[1].clone(), raw: s.raw, text: s.text }).collect();
        Self { lead, trail, gaps }
    }

    /// For each pair of neighbouring words, the space that was between the same two before.
    fn find(&self, words: &[&str]) -> Vec<Option<&Gap>> {
        let mut from = 0;
        words
            .windows(2)
            .map(|w| {
                let i = from + self.gaps[from..].iter().position(|g| g.before == w[0] && g.after == w[1])?;
                from = i + 1;
                Some(&self.gaps[i])
            })
            .collect()
    }

    /// Writes words into the source, keeping the old spaces as they were written wherever they're the same.
    pub fn join(&self, text: &str, word: impl Fn(&str) -> String, space: impl Fn(&str) -> String) -> String {
        let (words, spaces) = split(&chars(text));
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        let mut out = String::new();
        for (i, (w, old)) in words.iter().zip(std::iter::once(None).chain(self.find(&words))).enumerate() {
            if i > 0 {
                let s = &spaces[i];
                out.push_str(&old.filter(|g| g.text == s.text).map_or_else(|| space(&s.text), |g| g.raw.clone()));
            }
            out.push_str(&word(w));
        }
        out
    }
}

/// New words as a person typed them, with any unusual space of the old ones, such as a line break or one
/// that doesn't wrap, kept where the words on both sides of it stayed.
pub(crate) fn carry(old: &str, new: &str) -> String {
    let (words, spaces) = split(&chars(old));
    let spaces = Spaces::from(words, spaces);
    let new: Vec<&str> = new.split_whitespace().collect();
    let mut out = String::new();
    for (i, (w, gap)) in new.iter().zip(std::iter::once(None).chain(spaces.find(&new))).enumerate() {
        if i > 0 {
            out.push_str(gap.map_or(" ", |g| &g.text));
        }
        out.push_str(w);
    }
    out
}

/// The same words, however they're spaced.
pub(crate) fn same(a: &str, b: &str) -> bool {
    a.split_whitespace().eq(b.split_whitespace())
}

/// Each character shown, with the source that writes it.
fn units(raw: &str, quote: Quote) -> Vec<(char, &str)> {
    let mut out = vec![];
    let alloc = Allocator::default();
    let mut at = 0;
    while let Some(c) = raw[at..].chars().next() {
        let rest = &raw[at..];
        let mut n = c.len_utf8();
        let mut shown = Some(c);
        match quote {
            Quote::JsxText | Quote::JsxAttr if c == '&' => {
                if let Some(end) = rest[1..].find([';', '&']).map(|e| e + 1).filter(|e| rest[*e..].starts_with(';')) {
                    let one = entities(&rest[..=end], &alloc);
                    let mut it = one.chars();
                    if let (Some(x), None) = (it.next(), it.next()) {
                        (n, shown) = (end + 1, Some(x));
                    }
                }
            }
            Quote::Js(_) if c == '\\' => (n, shown) = escape(rest),
            _ => {}
        }
        if let Some(x) = shown {
            out.push((x, &rest[..n]));
        }
        at += n;
    }
    out
}

/// Reads one JavaScript escape: how long it is, and what it stands for. An escaped line break stands for nothing.
fn escape(s: &str) -> (usize, Option<char>) {
    let Some(c) = s[1..].chars().next() else { return (1, None) };
    let short = 1 + c.len_utf8();
    let hex = |digits: Option<&str>, n: usize| (n, digits.and_then(|d| u32::from_str_radix(d, 16).ok()).and_then(char::from_u32));
    match c {
        'n' => (short, Some('\n')),
        't' => (short, Some('\t')),
        'r' => (short, Some('\r')),
        'v' => (short, Some('\u{b}')),
        'f' => (short, Some('\u{c}')),
        'b' => (short, Some('\u{8}')),
        '\n' | '\u{2028}' | '\u{2029}' => (short, None),
        '\r' => (short + usize::from(s[short..].starts_with('\n')), None),
        'x' if s.get(2..4).is_some() => hex(s.get(2..4), 4),
        'u' if s[2..].starts_with('{') => match s.find('}') {
            Some(end) => hex(s.get(3..end), end + 1),
            None => (short, Some(c)),
        },
        'u' if s.get(2..6).is_some() => hex(s.get(2..6), 6),
        c => (short, Some(c)),
    }
}

/// Characters a reviewer would not see, or would take for something else.
pub(crate) fn unseen(c: char) -> bool {
    c.is_control()
        || matches!(c,
            // Soft hyphen, joiners that show nothing, Arabic and Mongolian marks, spaces of no width, and text direction.
            '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180f}' | '\u{200b}' | '\u{200e}' | '\u{200f}'
            | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{fff0}'..='\u{fffc}'
            // Letters and signs that are drawn as nothing.
            | '\u{115f}' | '\u{1160}' | '\u{2800}' | '\u{3164}' | '\u{ffa0}'
            // Controls for other scripts, music and shorthand, and variants no font here will show.
            | '\u{13430}'..='\u{1345f}' | '\u{1bca0}'..='\u{1bca3}' | '\u{1d159}' | '\u{1d173}'..='\u{1d17a}' | '\u{fe00}'..='\u{fe0d}'
            // Tags, and the characters set aside beside them.
            | '\u{e0000}'..='\u{e0fff}')
}

/// On one line, without anything that doesn't show, and cut to length. For text that is only ever shown.
pub fn plain(text: &str, most: usize) -> String {
    let mut out = String::new();
    for w in text.split_whitespace() {
        let w = w.chars().filter(|c| !unseen(*c)).collect::<String>();
        if !w.is_empty() {
            out.push_str(if out.is_empty() { "" } else { " " });
            out.push_str(&w);
        }
    }
    out.chars().take(most).collect::<String>().trim_end().into()
}

/// Refuses text that a reviewer would not see as it really is. A line break or a tab is fine if `old` had one.
pub(crate) fn check(text: &str, old: &str) -> Result<(), EditError> {
    if text.trim().is_empty() {
        return Err(EditError::BadWords("the words can't be empty"));
    }
    if text.chars().count() > 2000 {
        return Err(EditError::BadWords("that's too long for one piece of text"));
    }
    let all: Vec<char> = text.chars().collect();
    let joins = |c: Option<char>| c.is_some_and(|c| !c.is_ascii() && !c.is_whitespace() && !matches!(c, '\u{200c}' | '\u{200d}'));
    let bad = all.iter().enumerate().any(|(i, c)| {
        let (before, after) = (i.checked_sub(1).map(|b| all[b]), all.get(i + 1).copied());
        match c {
            // These join letters in some scripts, and the parts of some emoji. Between plain letters they only hide.
            '\u{200c}' | '\u{200d}' => !(joins(before) && joins(after)),
            // Picks how the character before it is drawn, so there has to be one.
            '\u{fe0e}' | '\u{fe0f}' => {
                !(joins(before) && !matches!(before, Some('\u{fe0e}' | '\u{fe0f}')) || before.is_some_and(|b| b.is_ascii_digit() || matches!(b, '#' | '*')))
            }
            c => unseen(*c) && !(c.is_whitespace() && old.contains(*c)),
        }
    });
    if bad { Err(EditError::BadWords("something odd was pasted in. Type the words instead")) } else { Ok(()) }
}

/// Refuses text that a reviewer would not see as it really is.
pub fn check_words(text: &str) -> Result<(), EditError> {
    check(text, "")
}
