//! From a tap on the page to the string in the source.

use serde::{Deserialize, Serialize};

use crate::{Files, Loc, ParseError, Policy, Scan, scan::*};

/// `file.element`, as written by [`crate::mark`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MarkId {
    pub file: u32,
    pub ord: u32,
}

impl std::str::FromStr for MarkId {
    type Err = ();
    fn from_str(s: &str) -> Result<Self, ()> {
        let (f, o) = s.split_once('.').ok_or(())?;
        Ok(Self { file: f.parse().map_err(|_| ())?, ord: o.parse().map_err(|_| ())? })
    }
}

/// What the page knows about a tap: marks from the element outwards, and the text it shows.
#[derive(Debug, Clone, Deserialize)]
pub struct Tapped {
    pub marks: Vec<String>,
    #[serde(default)]
    pub texts: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Inspect {
    pub texts: Vec<TextState>,
    pub looks: Vec<LookState>,
    /// The element whose looks can change.
    pub look_at: Option<Loc>,
    /// Folder of the file the element lives in, for telling shared parts from this app's own.
    pub path: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase", tag = "state")]
pub enum TextState {
    /// Written in the source as exactly these words.
    Words { text: String, at: Loc },
    /// Not in the source: it comes from data, or code puts it together.
    Data { text: String },
    /// The same words sit in more than one place this could have come from.
    Unsure { text: String },
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LookState {
    pub name: String,
    pub now: Option<String>,
}

fn same(a: &str, b: &str) -> bool {
    a.split_whitespace().eq(b.split_whitespace())
}

/// `files` holds the version the page is showing. `paths` is the build's file list, and `near` the files each one imports.
pub fn inspect(tap: &Tapped, files: &impl Files, paths: &[String], near: &impl Fn(&str) -> Vec<String>, policy: &Policy) -> Result<Inspect, ParseError> {
    let mut scans: Vec<(String, Scan)> = vec![];
    let mut load = |path: &str, scans: &mut Vec<(String, Scan)>| -> Result<Option<usize>, ParseError> {
        if let Some(i) = scans.iter().position(|s| s.0 == path) {
            return Ok(Some(i));
        }
        let Some(src) = files.read(path) else { return Ok(None) };
        scans.push((path.into(), scan(&src, path, policy)?));
        Ok(Some(scans.len() - 1))
    };
    let mut chain = vec![];
    for m in tap.marks.iter().take(64) {
        let Ok(id) = m.parse::<MarkId>() else { continue };
        let Some(path) = paths.get(id.file as usize) else { continue };
        if let Some(i) = load(path, &mut scans)?
            && scans[i].1.element(id.ord).is_some()
        {
            chain.push((i, id.ord));
        }
    }

    let mut texts = vec![];
    for text in tap.texts.iter().take(20) {
        texts.push(find(text, &chain, &mut scans, &mut load, near)?);
    }

    let mut out = Inspect { texts, looks: vec![], look_at: None, path: String::new() };
    if let Some(&(i, ord)) = chain.first() {
        let (path, s) = &scans[i];
        out.path = path.clone();
        let el = s.element(ord).expect("checked above");
        if el.host && el.class != ClassName::Code {
            let on: Vec<&str> = s.sites.iter().filter(|x| x.ord == Some(ord) && x.place == Place::Class).flat_map(|x| x.value.split_whitespace()).collect();
            out.look_at = Some(Loc { path: path.clone(), ord: Some(ord), tag: Some(el.name.clone()), place: Place::Class, slot: 0 });
            out.looks = policy
                .looks
                .iter()
                .map(|l| LookState { name: l.name.clone(), now: l.options.iter().rev().find(|o| on.contains(&o.class.as_str())).map(|o| o.class.clone()) })
                .collect();
        }
    }
    Ok(out)
}

type Load<'l> = dyn FnMut(&str, &mut Vec<(String, Scan)>) -> Result<Option<usize>, ParseError> + 'l;

fn find(
    text: &str,
    chain: &[(usize, u32)],
    scans: &mut Vec<(String, Scan)>,
    load: &mut Load,
    near: &impl Fn(&str) -> Vec<String>,
) -> Result<TextState, ParseError> {
    let hit = |i: usize, s: &Site, scans: &[(String, Scan)]| TextState::Words { text: text.into(), at: scans[i].1.loc(&scans[i].0, s) };
    // Outwards from the tap: the first element that holds these words wins.
    for (n, &(i, ord)) in chain.iter().enumerate() {
        let own: Vec<&Site> = scans[i]
            .1
            .sites
            .iter()
            .filter(|s| s.ord == Some(ord) && s.place != Place::Class && same(&s.value, text))
            // Further out, bare text belongs to that element itself and can't have reached the tap.
            .filter(|s| n == 0 || s.place != Place::Child || !scans[i].1.element(ord).is_some_and(|e| e.host))
            .collect();
        match own[..] {
            [] => {}
            [s] => return Ok(hit(i, s, scans)),
            _ => return Ok(TextState::Unsure { text: text.into() }),
        }
    }
    // Lists such as `const tabs = [{ label: 'Jobs' }]`, in the files involved and then in what they import.
    let mut involved: Vec<usize> = vec![];
    for &(i, _) in chain {
        if !involved.contains(&i) {
            involved.push(i);
        }
    }
    let lists = |i: usize, scans: &[(String, Scan)]| -> Vec<Site> {
        scans[i].1.sites.iter().filter(|s| matches!(s.place, Place::Prop(_)) && same(&s.value, text)).cloned().collect()
    };
    let pick = |found: Vec<(usize, Site)>, scans: &[(String, Scan)]| match &found[..] {
        [] => None,
        [(i, s)] => Some(hit(*i, s, scans)),
        _ => Some(TextState::Unsure { text: text.into() }),
    };
    for &i in &involved {
        if let Some(r) = pick(lists(i, scans).into_iter().map(|s| (i, s)).collect(), scans) {
            return Ok(r);
        }
    }
    let mut found = vec![];
    let mut seen = involved.clone();
    for i in involved {
        for p in near(&scans[i].0.clone()) {
            if let Some(j) = load(&p, scans)?
                && !seen.contains(&j)
            {
                seen.push(j);
                found.extend(lists(j, scans).into_iter().map(|s| (j, s)));
            }
        }
    }
    Ok(pick(found, scans).unwrap_or(TextState::Data { text: text.into() }))
}

/// One element on the screen, described from the source alone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Spot {
    pub path: String,
    pub line: usize,
    pub name: String,
    /// Words written in the source. What comes from records is left out, and never asked for.
    pub words: Vec<String>,
}

/// Where these marks are in the source. Unknown marks are dropped.
pub fn describe(marks: &[String], files: &impl Files, paths: &[String], policy: &Policy) -> Vec<Spot> {
    let mut scans: std::collections::HashMap<u32, Option<(String, Scan)>> = std::collections::HashMap::new();
    marks
        .iter()
        .filter_map(|m| m.parse::<MarkId>().ok())
        .filter_map(|id| {
            let path = paths.get(id.file as usize)?;
            let (src, s) = scans
                .entry(id.file)
                .or_insert_with(|| {
                    let src = files.read(path)?;
                    let s = scan(&src, path, policy).ok()?;
                    Some((src, s))
                })
                .as_ref()?;
            let el = s.element(id.ord)?;
            let words = s.sites.iter().filter(|x| x.ord == Some(id.ord) && x.place != Place::Class && !x.value.is_empty()).map(|x| x.value.clone()).collect();
            Some(Spot { path: path.clone(), line: src[..el.start as usize].matches('\n').count() + 1, name: el.name.clone(), words })
        })
        .collect()
}
