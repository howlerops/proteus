//! Many random edits, the same ones each time. After each run the source has to say exactly what was asked
//! for and nothing else, and the page has to be handed the same words as the next build would hold.

use std::collections::{BTreeMap, HashSet};

use oxc_allocator::Allocator;
use oxc_ast::ast::{StringLiteral, TemplateElement};
use oxc_ast_visit::Visit;
use oxc_parser::Parser;
use oxc_span::SourceType;
use proteus_core::*;

struct Dice(u64);
impl Dice {
    fn roll(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 33) as usize % n
    }
    fn pick<'a, T>(&mut self, of: &'a [T]) -> &'a T {
        &of[self.roll(of.len())]
    }
}

const ATOMS: &[&str] = &[
    "word",
    "Ünïcode",
    "👩\u{200d}🔧",
    "🇫🇷",
    "שלום",
    "مرحبا",
    "{",
    "}",
    "<",
    ">",
    "&",
    "&amp;",
    "&nbsp;",
    "&#39;",
    "\"",
    "'",
    "`",
    "\\",
    "\\n",
    "\\u0041",
    "${x}",
    "$",
    "//",
    "/*",
    "*/",
    "{/*",
    "</script>",
    "</p>",
    "<!--",
    "-->",
    "|",
    "@you",
    "%s",
    "=>",
    ";",
    ",",
    ".",
    "…",
    "’",
    "“",
    "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxx",
    "1",
    "日本語",
    "{\" \"}",
    "&lt;",
    "\\x41",
    "#{",
    "javascript:",
    "\\'",
    "\\\"",
    "\\`",
    "=",
    "?",
];
/// `T` is where the words go, and `D` a line above that holds them instead.
const FORMS: &[(&str, &str)] = &[
    ("<p>T</p>", ""),
    ("<p>T {n}</p>", ""),
    ("<p>{n} T</p>", ""),
    ("<p>\n      {n}\n      T\n    </p>", ""),
    ("<p>\n\t\tT\t\n\t</p>", ""),
    ("<p>{n}T{n}</p>", ""),
    ("<p><b>a</b> T <i>b</i></p>", ""),
    ("<p>&nbsp;T&nbsp;{n}</p>", ""),
    ("<p>{n > 1 ? n > 2 ? 'T' : 'no' : \"nope\"}</p>", ""),
    ("<p>{n}{n > 1 && \" T \"}</p>", ""),
    ("<p>{`T`}</p>", ""),
    ("<p>{\"T\"}</p>", ""),
    ("<p>{('T')}</p>", ""),
    ("<p title=\"T\">z</p>", ""),
    ("<img alt='T'/>", ""),
    ("<input placeholder={\"T\"}/>", ""),
    ("<p aria-label={n ? '\\tT\\u00a0' : 'q'}>z</p>", ""),
    ("<Btn className=\"p-2\">T</Btn>", ""),
    ("<ul>{L.map((x) => <li key={x.id}>{x.label}</li>)}</ul>", "const L = [{ id: 1, label: 'one' }, { id: 2, label: 'T' }]\n"),
    ("<ul>{[{ label: 'T' }].map((x) => <li key={x.label}>{x.label}</li>)}</ul>", ""),
];

fn words(d: &mut Dice) -> String {
    let mut s = String::new();
    for i in 0..1 + d.roll(6) {
        if i > 0 && d.roll(10) < 6 {
            s.push(' ');
        }
        s.push_str(d.pick(ATOMS));
    }
    s
}

/// Every string in a piece of JavaScript, read by a parser that knows nothing of ours.
fn strings(js: &str) -> HashSet<String> {
    struct All(HashSet<String>);
    impl<'a> Visit<'a> for All {
        fn visit_string_literal(&mut self, it: &StringLiteral<'a>) {
            self.0.extend(it.value.as_str().map(String::from));
        }
        fn visit_template_element(&mut self, it: &TemplateElement<'a>) {
            self.0.extend(it.value.cooked.and_then(|c| c.as_str().map(String::from)));
        }
    }
    let a = Allocator::default();
    let r = Parser::new(&a, js, SourceType::script()).parse();
    assert!(r.diagnostics.is_empty(), "{js}");
    let mut v = All(HashSet::new());
    v.visit_program(&r.program);
    v.0
}

#[test]
fn random_edits_do_what_they_say() {
    let policy = Policy::default();
    for seed in 0..400 {
        let mut d = Dice(seed * 7919 + 1);
        let (mut above, mut body) = (String::new(), String::new());
        let count = 1 + d.roll(4);
        for i in 0..count {
            let (form, line) = d.pick(FORMS);
            let named = |s: &str| s.replace("{L.", &format!("{{list{i}.")).replace("const L", &format!("const list{i}")).replace('T', &format!("Tok{i}x"));
            above.push_str(&named(line));
            body.push_str(&format!("\n    {}", named(form)));
        }
        let mut src = format!(
            "const n = 3\nconst Btn = ({{ children }}: any) => <button>{{children}}</button>\n{above}export function A() {{\n  return (\n    <section>{body}\n    </section>\n  )\n}}\n"
        );
        if d.roll(3) == 0 {
            src = src.replace('\n', "\r\n");
        }
        if d.roll(5) == 0 {
            src.insert(0, '\u{feff}');
        }
        let files: BTreeMap<String, String> = [("a.tsx".to_string(), src.clone())].into();
        let first = scan(&src, "a.tsx", &policy).unwrap();
        let tokens: Vec<usize> = (0..count).map(|i| first.sites.iter().position(|s| s.value == format!("Tok{i}x")).unwrap()).collect();
        let mut set = ChangeSet::new("a");
        let mut asked: BTreeMap<usize, (u32, String)> = BTreeMap::new();
        for _ in 0..1 + d.roll(6) {
            let i = d.roll(count);
            if d.roll(3) == 0 {
                if let Some((id, _)) = asked.remove(&i) {
                    assert!(set.undo(id));
                }
                continue;
            }
            let at = first.loc("a.tsx", &first.sites[tokens[i]]);
            let from = asked.get(&i).map_or_else(|| format!("Tok{i}x"), |a| a.1.clone());
            let to = words(&mut d);
            if let Some(id) = set.add(Edit::Words { at, from, to: to.clone() }, "/", &files, &policy).unwrap_or_else(|e| panic!("{e}: {to:?} in\n{src}")) {
                asked.insert(i, (id, to));
            }
        }
        let r = set.render(&files, &policy, None);
        assert!(r.skipped.is_empty());
        if asked.is_empty() {
            assert!(r.files.is_empty(), "{src}");
            continue;
        }
        let out = &r.files["a.tsx"];
        assert_eq!(classify(&src, out, "a.tsx", &policy).unwrap().level, Level::Words);
        // Every text says what it did, spaces included, but for the words that were asked for.
        let now = scan(out, "a.tsx", &policy).unwrap();
        assert_eq!(now.sites.len(), first.sites.len());
        let mut want = vec![];
        for (n, (a, b)) in first.sites.iter().zip(&now.sites).enumerate() {
            let new = tokens.iter().position(|t| *t == n).and_then(|i| Some((i, asked.get(&i)?)));
            let text = new.map_or_else(|| a.text.clone(), |(i, (_, to))| a.text.replace(&format!("Tok{i}x"), to));
            assert_eq!(b.text, text, "{src}\n{out}");
            want.extend(new.map(|_| text));
        }
        let ends = |s: &str| (s.starts_with('\u{feff}'), s.matches('\n').count(), s.matches("\r\n").count());
        assert_eq!(ends(&src), ends(out));
        // What the page is sent, compiled by React's rules rather than ours, holds the same words.
        let p = patch(&src, out, "a.tsx", 0, &[]).unwrap();
        assert!(p.cold.is_empty() && !p.names.is_empty(), "{src}");
        let sent = strings(&format!("(S)=>{{{}\n}}", p.code));
        for w in want {
            assert!(sent.contains(&w), "{w:?} in\n{}", p.code);
        }
    }
}
