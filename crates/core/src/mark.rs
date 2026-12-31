//! Adds a mark to every JSX element, so a tap on the page leads back to its source.

use crate::{ParseError, Policy, scan};

/// Real elements get a `data-le` attribute. Components are noted by a call that returns them unchanged.
/// A mark is the file's number and the element's place in it: it says nothing about the code.
pub fn mark(source: &str, path: &str, file: u32) -> Result<String, ParseError> {
    let s = scan(source, path, &Policy { words: vec![], class_functions: vec![], looks: vec![] })?;
    // Closing pieces sort before opening ones at the same position.
    let mut add: Vec<(u32, u8, String)> = Vec::with_capacity(s.elements.len() * 2);
    for e in &s.elements {
        if e.host {
            add.push((e.name_end, 1, format!(" data-le=\"{file}.{}\"", e.ord)));
        } else if !e.fragment {
            let (open, close) = if e.braces { ("{", "}") } else { ("", "") };
            add.push((e.start, 1, format!("{open}__LE__.c(\"{file}.{}\",", e.ord)));
            add.push((e.end, 0, format!("){close}")));
        }
    }
    Ok(splice(source, add))
}

/// Inserts text at byte positions.
pub(crate) fn splice(source: &str, mut add: Vec<(u32, u8, String)>) -> String {
    add.sort_by_key(|a| (a.0, a.1));
    let mut out = String::with_capacity(source.len() + add.iter().map(|a| a.2.len()).sum::<usize>());
    let mut at = 0;
    for (pos, _, text) in add {
        out.push_str(&source[at..pos as usize]);
        out.push_str(&text);
        at = pos as usize;
    }
    out.push_str(&source[at..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_elements_and_components() {
        let src = "const A = () => <div><B x={<i/>}>hi</B><C/><C/></div>";
        assert_eq!(
            mark(src, "a.tsx", 7).unwrap(),
            "const A = () => <div data-le=\"7.0\">{__LE__.c(\"7.1\",<B x={<i data-le=\"7.2\"/>}>hi</B>)}{__LE__.c(\"7.3\",<C/>)}{__LE__.c(\"7.4\",<C/>)}</div>"
        );
    }

    #[test]
    fn handles_generics_fragments_and_bare_attribute_elements() {
        let src = "const A = () => <><List<Job> icon=<Star/> /><Fragment key=\"a\"><p/></Fragment></>";
        assert_eq!(
            mark(src, "a.tsx", 0).unwrap(),
            "const A = () => <>{__LE__.c(\"0.0\",<List<Job> icon={__LE__.c(\"0.1\",<Star/>)} />)}<Fragment key=\"a\"><p data-le=\"0.3\"/></Fragment></>"
        );
    }
}
