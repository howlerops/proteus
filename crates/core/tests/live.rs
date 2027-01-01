//! What shows on the open page, and what has to wait for a new build.

use std::collections::BTreeMap;

use proteus_core::*;

type Repo = BTreeMap<String, String>;
fn repo(files: &[(&str, &str)]) -> Repo {
    files.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
}

/// Changes "Bike" in `src`. The parts swapped in, and those that can't be.
fn swap(src: &str) -> Patch {
    assert!(src.contains("Bike"));
    patch(src, &src.replace("Bike", "Cycle"), "a.tsx", 0, &[]).unwrap()
}

#[test]
fn waits_for_a_build_if_only_the_build_can_make_it() {
    for (what, src) in [
        ("import.meta", "export function A() { return <p title={import.meta.env.MODE}>Bike</p> }"),
        ("a dynamic import", "export function A() { return <p onClick={() => import('./x')}>Bike</p> }"),
        ("a constant from the config", "export function A() { return <p title={__VERSION__}>Bike</p> }"),
        ("a name nobody imported", "export function A() { const [n] = useState(0); return <p>Bike{n}</p> }"),
        ("a component nobody imported", "export function A() { return <Box>Bike</Box> }"),
        ("process.env", "export function A() { return <p>Bike{process.env.API}</p> }"),
        ("another way to make JSX", "/** @jsxImportSource theirs */\nexport function A() { return <p>Bike</p> }"),
        ("another way, by pragma", "/** @jsx h */\nimport { h } from 'h'\nexport function A() { return <p>Bike</p> }"),
        ("the older way", "/* @jsxRuntime classic */\nimport React from 'react'\nexport function A() { return <p>Bike</p> }"),
    ] {
        let p = swap(src);
        assert_eq!((p.names.len(), p.cold, p.code), (0, vec!["A".to_string()], String::new()), "{what}");
    }
    // Every one of these is there on any page, or says the same as leaving it out.
    for src in [
        "export function A() { const x = new Map(); return <p title={String(window.innerWidth)} onClick={() => fetch('/x')}>Bike{x.size}</p> }",
        "type Props = { a: Missing }\nexport function A(p: Props) { const x: Other<typeof p> = p; return <p>Bike{x.a as Third}</p> }",
        "/** @jsxImportSource react */\nexport function A() { return <p>Bike</p> }",
        "// see @jsxed\nexport function A() { return <p>Bike</p> }",
    ] {
        assert_eq!(swap(src).names, ["A"], "{src}");
    }
}

#[test]
fn waits_if_something_has_kept_a_copy() {
    let end = "\nexport function A() { return <b>x</b> }";
    for (what, src) in [
        ("a list made from it", "const base = [{ label: 'Bike' }]\nexport const tabs = base.map((t) => ({ ...t }))"),
        ("a list that holds it", "const bike = { label: 'Bike' }\nexport const tabs = [bike]"),
        ("a function called at the start", "function cols() { return [{ header: 'Bike' }] }\nexport const columns = cols()"),
        ("one called by another", "const one = () => ({ header: 'Bike' })\nfunction cols() { return [one()] }\nexport const columns = cols()"),
        ("one run over a list", "const base = [1]\nconst col = (n) => ({ n, header: 'Bike' })\nexport const columns = base.map(col)"),
        ("used inside such a function", "const words = { title: 'Bike' }\nexport const all = [1].map((n) => ({ n, title: words.title }))"),
        ("run on the spot", "const words = { title: 'Bike' }\nexport const all = (() => words.title)()"),
        ("the default export", "const tabs = [{ label: 'Bike' }]\nexport default tabs"),
        ("state that code changes", "const store = { n: 1, label: 'Bike' }\nstore.n = 2"),
        ("state changed later on", "export const session = { label: 'Bike', token: null }\nexport function signIn() { session.token = 'x' }"),
        ("state deep down", "const s = { label: 'Bike', a: { b: 1 } }\nexport const f = () => { s.a.b++ }"),
        ("a list that grows", "const items = [{ label: 'Bike' }]\nexport const add = (x) => items.push(x)"),
        ("a registry", "const s = { label: 'Bike' }\nObject.assign(s, { x: 1 })"),
    ] {
        let p = swap(&format!("{src}{end}"));
        assert!(p.names.is_empty() && p.cold.len() == 1, "{what}: {p:?}");
    }
    for (what, src, name) in [
        ("only read while drawing", "const tabs = [{ label: 'Bike' }]\nexport function A() { return tabs.map((t) => <b>{t.label}</b>) }", "tabs"),
        ("read in a handler in a list", "const words = { title: 'Bike' }\nexport const all = [{ run: () => alert(words.title) }]", "words"),
        ("passed on by name", "const tabs = [{ label: 'Bike' }]\nexport { tabs }", "tabs"),
        (
            "a component given to a route",
            "export const Route = createRoute({ component: Page })\nimport { createRoute } from 'r'\nfunction Page() { return <p>Bike</p> }",
            "Page",
        ),
        ("a component as the default", "const App = () => <p>Bike</p>\nexport default App", "App"),
        ("a component others wrap", "import { wrap } from 'w'\nfunction App() { return <p>Bike</p> }\nexport default wrap(App)", "App"),
        ("a component with parts", "export function Card() { return <p>Bike</p> }\nCard.Title = () => <b/>\nCard.displayName = 'Card'", "Card"),
    ] {
        let p = swap(src);
        assert_eq!((p.names, p.cold.len()), (vec![name.to_string()], 0), "{what}");
    }
}

#[test]
fn a_function_that_gives_labels_draws_everything_again() {
    // Nothing but the parts that call it know its words, and React doesn't know which those are.
    assert!(swap("const useCols = () => [{ header: 'Bike' }]\nexport function A() { return useCols()[0].header }").data);
    assert!(!swap("export function A() { return <p>Bike</p> }").data);
}

#[test]
fn a_spread_before_a_key_is_made_as_react_makes_it() {
    let p = swap("export function A({ rows }) { return rows.map((r) => <li {...r} key={r.id}>Bike</li>) }");
    assert!(p.code.contains("createElement:_createElement}=__LE__.jsx(0)"), "{}", p.code);
}

#[test]
fn undo_puts_back_what_the_page_had() {
    let src = "export function Card() { return <p title=\"Bike\"/> }\nCard.Title = () => <h2>t</h2>\n";
    let p = patch(src, src, "a.tsx", 0, &["Card".into()]).unwrap();
    assert!(p.names == ["Card"] && p.cold.is_empty() && p.code.contains("Bike"));
}

fn desk_says(files: &[(&str, &str)], near: &[&[u32]], path: &str, from: &str) -> bool {
    let f = repo(files);
    let policy = Policy::default();
    let build =
        Build { id: "b".into(), files: files.iter().map(|x| x.0.into()).collect(), near: near.iter().map(|n| n.to_vec()).collect(), ..Build::default() };
    let desk = Desk { build: &build, base: &f, policy: &policy };
    let s = scan(&f[path], path, &policy).unwrap();
    let at = s.loc(path, s.sites.iter().find(|x| x.value == from).unwrap());
    let mut set = ChangeSet::new("a");
    set.add(Edit::Words { at, from: from.into(), to: "Other".into() }, "/", &f, &policy).unwrap();
    desk.settle(&mut set);
    desk.views(&set)[0].cold
}

#[test]
fn another_file_may_have_kept_a_copy() {
    let tabs = ("tabs.ts", "export const tabs = [{ label: 'Bike' }]");
    let draws = "import { tabs } from './tabs'\nexport function A() { return tabs.map((t) => <b>{t.label}</b>) }";
    assert!(!desk_says(&[tabs, ("a.tsx", draws)], &[&[], &[0]], "tabs.ts", "Bike"));
    let makes = "import { tabs as all } from './tabs'\nexport const paths = all.map((t) => t.label)";
    assert!(desk_says(&[tabs, ("a.tsx", makes)], &[&[], &[0]], "tabs.ts", "Bike"));
    // Through a file that only passes it on, in each of the ways to do that.
    for barrel in ["export { tabs } from './tabs'", "export * from './tabs'", "import { tabs } from './tabs'\nexport { tabs }"] {
        assert!(desk_says(&[tabs, ("index.ts", barrel), ("a.tsx", makes)], &[&[], &[0], &[1]], "tabs.ts", "Bike"), "{barrel}");
        assert!(!desk_says(&[tabs, ("index.ts", barrel), ("a.tsx", draws)], &[&[], &[0], &[1]], "tabs.ts", "Bike"), "{barrel}");
    }
}

#[test]
fn the_page_starts_whatever_a_change_holds() {
    let f = repo(&[("a.tsx", "export function A() { return <p>Bike</p> }")]);
    let policy = Policy::default();
    let build = Build { id: "b1".into(), files: vec!["a.tsx".into()], near: vec![vec![]], ..Build::default() };
    let desk = Desk { build: &build, base: &f, policy: &policy };
    assert_eq!(desk.start(), "(globalThis.__LEQ__??=[]).push([0,[],\"b1\"]);\n");
    // Without that first script, this one does nothing.
    let code = desk.script(&ChangeSet::new("a"), &BTreeMap::new(), None).unwrap().0;
    assert!(code.starts_with("globalThis.__LEQ__?.push(") && !code.contains("??="), "{code}");
}

/// An app whose JSX isn't made by React gets its changes made the same way as the rest.
#[test]
fn a_build_hands_over_its_own_jsx() {
    let own = instrument("import { jsx } from 'theirs/jsx-runtime';\nexport function A() { return jsx('p', {}) }\n", "a.tsx", 3, "rt").unwrap();
    assert!(own.contains("import * as $LE_JSX$ from \"theirs/jsx-runtime\"") && own.contains("},$LE_JSX$);"), "{own}");
    let react = instrument("import { jsx } from 'react/jsx-runtime';\nexport function A() { return jsx('p', {}) }\n", "a.tsx", 3, "rt").unwrap();
    assert!(!react.contains("$LE_JSX$"));
}
