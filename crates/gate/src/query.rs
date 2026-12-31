//! Decides whether a preview may send a GraphQL request. Reads only, one at a time, within limits.

use std::collections::HashMap;

use apollo_parser::{Parser, cst};
use serde::Deserialize;
use serde_json::Value;

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub bytes: usize,
    pub tokens: usize,
    pub depth: usize,
    /// Counted with fragments spread out, so a small query can't unfold into a huge one.
    pub fields: usize,
}
impl Default for Limits {
    fn default() -> Self {
        Self { bytes: 256 * 1024, tokens: 5000, depth: 10, fields: 300 }
    }
}

/// The only parts passed on. Anything else in the request is dropped, not forwarded.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Ask {
    pub query: String,
    #[serde(default)]
    pub variables: Option<serde_json::Map<String, Value>>,
    #[serde(default)]
    pub operation_name: Option<String>,
}

pub fn allow(body: &[u8], limits: Limits) -> Result<Ask, &'static str> {
    if body.len() > limits.bytes {
        return Err("that request is too large");
    }
    // A list of requests, or a stored query named by its hash, doesn't fit this shape.
    let ask: Ask = serde_json::from_slice(body).map_err(|_| "send one request with its query text")?;
    let tree = Parser::new(&ask.query).recursion_limit(64).token_limit(limits.tokens).parse();
    if tree.errors().next().is_some() {
        return Err("that isn't a query this preview can read");
    }
    let mut ops = vec![];
    let mut fragments = HashMap::new();
    for d in tree.document().definitions() {
        match d {
            cst::Definition::OperationDefinition(o) => ops.push(o),
            cst::Definition::FragmentDefinition(f) => {
                let name = f.fragment_name().and_then(|n| n.name()).map(|n| n.text().to_string()).ok_or("a fragment has no name")?;
                if fragments.insert(name, f.selection_set().ok_or("a fragment is empty")?).is_some() {
                    return Err("two fragments share a name");
                }
            }
            _ => return Err("only queries are allowed"),
        }
    }
    let [op] = &ops[..] else { return Err("one query at a time") };
    if op.operation_type().is_some_and(|t| t.query_token().is_none()) {
        return Err("previews can read, but not change anything");
    }
    let mut left = limits.fields;
    walk(&op.selection_set().ok_or("the query is empty")?, &fragments, limits.depth, &mut left, &mut vec![])?;
    Ok(ask)
}

fn walk(
    set: &cst::SelectionSet,
    fragments: &HashMap<String, cst::SelectionSet>,
    depth: usize,
    left: &mut usize,
    inside: &mut Vec<String>,
) -> Result<(), &'static str> {
    if depth == 0 {
        return Err("that query goes too deep");
    }
    for s in set.selections() {
        *left = left.checked_sub(1).ok_or("that query asks for too much")?;
        match s {
            cst::Selection::Field(f) => {
                let name = f.name().map(|n| n.text().to_string()).unwrap_or_default();
                if name.starts_with("__") && name != "__typename" {
                    return Err("previews can't look up the API's schema");
                }
                if let Some(s) = f.selection_set() {
                    walk(&s, fragments, depth - 1, left, inside)?;
                }
            }
            cst::Selection::InlineFragment(f) => {
                if let Some(s) = f.selection_set() {
                    walk(&s, fragments, depth, left, inside)?;
                }
            }
            cst::Selection::FragmentSpread(f) => {
                let name = f.fragment_name().and_then(|n| n.name()).map(|n| n.text().to_string()).unwrap_or_default();
                if inside.contains(&name) {
                    return Err("a fragment uses itself");
                }
                let s = fragments.get(&name).ok_or("a fragment is missing")?;
                inside.push(name);
                walk(s, fragments, depth, left, inside)?;
                inside.pop();
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(query: &str) -> Result<Ask, &'static str> {
        allow(serde_json::json!({ "query": query }).to_string().as_bytes(), Limits::default())
    }

    #[test]
    fn reads_are_fine() {
        for q in [
            "{ jobs { id } }",
            "query Jobs($late: Boolean) { jobs(late: $late) { ...J __typename } } fragment J on Job { id customer { name } }",
            "query { a: jobs { ... on Job { id } } }",
        ] {
            assert!(ask(q).is_ok(), "{q}: {:?}", ask(q));
        }
    }

    #[test]
    fn everything_else_is_not() {
        for q in [
            "mutation { deleteCustomer(id: 1) }",
            "subscription { jobs { id } }",
            "query A { jobs { id } } mutation B { deleteCustomer(id: 1) }",
            "query A { jobs { id } } query B { jobs { id } }",
            "{ __schema { types { name } } }",
            "{ __type(name: \"Job\") { name } }",
            "{ jobs { ...A } } fragment A on Job { ...B } fragment B on Job { ...A }",
            "{ jobs { ...Missing } }",
            "type Job { id: ID }",
            "",
            "{",
            "query { }",
            // `mutation` written so a text search would miss it.
            "#query\nmutation\u{feff}M { deleteCustomer(id: 1) }",
        ] {
            assert!(ask(q).is_err(), "{q}");
        }
        let deep = format!("{}id{}", "{ customer ".repeat(12), "}".repeat(12));
        assert!(ask(&deep).is_err());
        let wide = format!("{{ {} }}", (0..400).map(|i| format!("a{i}: jobs {{ id }} ")).collect::<String>());
        assert!(ask(&wide).is_err());
        // Doubles at every step: 2^20 fields from a few hundred bytes.
        let bomb: String = (0..20).map(|i| format!("fragment F{i} on Job {{ ...F{n} ...F{n} }} ", n = i + 1)).collect();
        assert!(ask(&format!("{{ jobs {{ ...F0 }} }} {bomb} fragment F20 on Job {{ id }}")).is_err());
    }

    #[test]
    fn only_the_known_shape() {
        let q = |s: &str| allow(s.as_bytes(), Limits::default());
        assert!(q(r#"[{"query":"{ jobs { id } }"}]"#).is_err());
        assert!(q(r#"{"extensions":{"persistedQuery":{"sha256Hash":"x"}}}"#).is_err());
        assert!(q(r#"{"query":"{ jobs { id } }","variables":[1]}"#).is_err());
        // Two `query` keys: a parser further on might read the other one.
        assert!(q(r#"{"query":"{ jobs { id } }","query":"mutation { x }"}"#).is_err());
    }
}
