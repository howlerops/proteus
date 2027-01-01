use std::collections::BTreeMap;

use proteus_core::*;

const JOBS: &str = r#"import { useState } from 'react'
import { Button } from '@workshop/ui'
import { tabs } from '../nav'

export const columns = [{ header: 'Customer', id: 'customer' }, { header: 'Bike', id: 'bike' }]

export function Jobs({ jobs }: { jobs: { id: string; name: string }[] }) {
  const [open, setOpen] = useState<boolean>(false)
  return (
    <section className="p-4">
      <h1 className="text-2xl font-bold">Todays jobs</h1>
      <p>
        Bikes in the workshop,
        and who is waiting.
      </p>
      <Button onClick={() => setOpen(!open)}>Submit</Button>
      <p>{jobs.length} bikes &amp; counting</p>
      {tabs.map((t) => <a key={t.to} href={t.to}>{t.label}</a>)}
      {columns.map((c) => <b key={c.id}>{c.header}</b>)}
      {jobs.map((j) => <i key={j.id}>{j.name}</i>)}
    </section>
  )
}
"#;
const NAV: &str = "export const tabs = [{ label: 'Jobs', to: '/' }, { label: 'Reports', to: '/reports' }]\n";
const UI: &str = r#"import { cn } from './cn'
export function Button({ className, children, ...rest }: React.ComponentProps<'button'>) {
  return <button {...rest} className={cn('rounded-md px-3', className)}>{children}</button>
}
"#;

fn files() -> BTreeMap<String, String> {
    [("src/jobs.tsx", JOBS), ("src/nav.ts", NAV), ("ui/button.tsx", UI)].map(|(a, b)| (a.to_string(), b.to_string())).into()
}
fn paths() -> Vec<String> {
    ["src/jobs.tsx", "src/nav.ts", "ui/button.tsx"].map(String::from).to_vec()
}
fn look(files: &impl Files, marks: &[&str], texts: &[&str]) -> Inspect {
    let tap = Tapped { marks: marks.iter().map(|s| s.to_string()).collect(), texts: texts.iter().map(|s| s.to_string()).collect() };
    let near = |p: &str| if p == "src/jobs.tsx" { vec!["src/nav.ts".to_string()] } else { vec![] };
    inspect(&tap, files, &paths(), &near, &Policy::default()).unwrap()
}
fn at(i: &Inspect) -> Loc {
    match &i.texts[0] {
        TextState::Words { at, .. } => at.clone(),
        other => panic!("{other:?}"),
    }
}
fn words(set: &mut ChangeSet, base: &impl Files, marks: &[&str], from: &str, to: &str) -> Option<u32> {
    let shown = set.render(base, &Policy::default(), None);
    let at = at(&look(&shown.over(base), marks, &[from]));
    set.add(Edit::Words { at, from: from.into(), to: to.into() }, "/", base, &Policy::default()).unwrap()
}
fn src(set: &ChangeSet, base: &BTreeMap<String, String>, path: &str) -> String {
    let r = set.render(base, &Policy::default(), None);
    assert!(r.skipped.is_empty(), "{:?}", r.skipped);
    r.over(base).read(path).unwrap()
}

#[test]
fn traces_each_kind_of_text() {
    let f = files();
    // Straight JSX text, including text that spans lines and text with entities.
    assert_eq!(at(&look(&f, &["0.1", "0.0"], &["Todays jobs"])).place, Place::Child);
    at(&look(&f, &["0.2", "0.0"], &["Bikes in the workshop, and who is waiting."]));
    at(&look(&f, &["0.4", "0.0"], &["bikes & counting"]));
    // Text handed to a shared component is edited where it was handed over.
    let l = at(&look(&f, &["2.0", "0.3", "0.0"], &["Submit"]));
    assert_eq!((l.path.as_str(), l.tag.as_deref()), ("src/jobs.tsx", Some("Button")));
    // Labels in a list, here and in an imported file.
    assert_eq!(at(&look(&f, &["0.6", "0.0"], &["Bike"])).place, Place::Prop("header".into()));
    assert_eq!(at(&look(&f, &["0.5", "0.0"], &["Reports"])).path, "src/nav.ts");
    // Records from the database, even when a row happens to match nothing.
    assert!(matches!(look(&f, &["0.7", "0.0"], &["Ines"]).texts[0], TextState::Data { .. }));
    assert!(matches!(look(&f, &["0.4", "0.0"], &["4"]).texts[0], TextState::Data { .. }));
}

#[test]
fn a_record_that_matches_a_heading_is_not_the_heading() {
    // `<h1>` is not above the row, so its words can't be what was tapped.
    let f = files();
    assert!(matches!(look(&f, &["0.7", "0.0"], &["Todays jobs"]).texts[0], TextState::Data { .. }));
}

#[test]
fn edits_only_the_words() {
    let f = files();
    let mut s = ChangeSet::new("a");
    words(&mut s, &f, &["0.1", "0.0"], "Todays jobs", "Today's jobs");
    words(&mut s, &f, &["0.5", "0.0"], "Reports", "What's done");
    words(&mut s, &f, &["0.4", "0.0"], "bikes & counting", "bikes < {all} & more");
    assert_eq!(src(&s, &f, "src/jobs.tsx"), JOBS.replace("Todays jobs", "Today's jobs").replace(" bikes &amp; counting", "{\" bikes < {all} & more\"}"));
    assert_eq!(src(&s, &f, "src/nav.ts"), NAV.replace("'Reports'", "'What\\'s done'"));
}

#[test]
fn hostile_words_stay_words() {
    let f = files();
    for bad in ["{alert(1)}", "</h1><script>x()</script>", "`${document.cookie}`", "\"};fetch(\"//e\")//", "{/* */}", "\\\"}{x}", "a &lt; b"] {
        let mut s = ChangeSet::new("a");
        words(&mut s, &f, &["0.1"], "Todays jobs", bad);
        let out = src(&s, &f, "src/jobs.tsx");
        assert_eq!(classify(JOBS, &out, "src/jobs.tsx", &Policy::default()).unwrap().level, Level::Words, "{bad}");
        let sc = scan(&out, "src/jobs.tsx", &Policy::default()).unwrap();
        assert!(sc.sites.iter().any(|x| x.value == bad), "{bad}\n{out}");
        let mut s = ChangeSet::new("a");
        words(&mut s, &f, &["0.5"], "Reports", bad);
        assert!(scan(&src(&s, &f, "src/nav.ts"), "src/nav.ts", &Policy::default()).unwrap().sites.iter().any(|x| x.value == bad), "{bad}");
    }
}

#[test]
fn editing_twice_is_one_change_and_editing_back_is_none() {
    let f = files();
    let mut s = ChangeSet::new("a");
    let a = words(&mut s, &f, &["0.1"], "Todays jobs", "Today");
    let b = words(&mut s, &f, &["0.1"], "Today", "Jobs today");
    assert_eq!((a, b, s.changes.len()), (Some(1), Some(1), 1));
    assert_eq!(words(&mut s, &f, &["0.1"], "Jobs today", "Todays jobs"), None);
    assert!(s.changes.is_empty());
}

#[test]
fn looks_change_add_and_clear() {
    let f = files();
    let p = Policy::default();
    let mut s = ChangeSet::new("a");
    let i = look(&f, &["0.1"], &["Todays jobs"]);
    assert_eq!(i.looks[0].now.as_deref(), Some("text-2xl"));
    let set = |s: &mut ChangeSet, look: &str, to: Option<&str>| {
        s.add(Edit::Look { at: i.look_at.clone().unwrap(), look: look.into(), from: None, to: to.map(Into::into) }, "/", &f, &p)
    };
    let size = set(&mut s, "Text size", Some("text-lg")).unwrap().unwrap();
    set(&mut s, "Alignment", Some("text-center")).unwrap();
    assert!(src(&s, &f, "src/jobs.tsx").contains(r#"<h1 className="text-lg font-bold text-center">"#));
    // Undoing the first leaves the second alone.
    s.undo(size);
    assert!(src(&s, &f, "src/jobs.tsx").contains(r#"<h1 className="text-2xl font-bold text-center">"#));
    // Not on the list.
    assert_eq!(set(&mut s, "Text size", Some("hidden")), Err(EditError::NotAllowed));
    // An element with no styles yet.
    let i = look(&f, &["0.7"], &["x"]);
    s.add(Edit::Look { at: i.look_at.unwrap(), look: "Text weight".into(), from: None, to: Some("font-bold".into()) }, "/", &f, &p).unwrap();
    assert!(src(&s, &f, "src/jobs.tsx").contains(r#"<i className="font-bold" key={j.id}>"#));
}

#[test]
fn a_style_change_keeps_what_its_element_says() {
    let (f, p, mut s) = (files(), Policy::default(), ChangeSet::new("a"));
    let at = look(&f, &["0.1"], &[]).look_at.unwrap();
    let id = s.add(Edit::Look { at, look: "Text size".into(), from: None, to: Some("text-lg".into()) }, "/", &f, &p).unwrap().unwrap();
    let word = words(&mut s, &f, &["0.1"], "Todays jobs", "Today's jobs").unwrap();
    let of = |s: &ChangeSet, id| s.get(id).unwrap().label.clone();
    s.label(id, " Todays\n\u{202e}jobs\u{0} ");
    assert_eq!(of(&s, id).as_deref(), Some("Todays jobs"));
    s.label(id, "\u{200b} ");
    assert_eq!(of(&s, id).as_deref(), Some("Todays jobs"), "nothing to see is no label");
    s.label(id, &"é".repeat(200));
    assert_eq!(of(&s, id).unwrap().chars().count(), 80);
    // Words say what they are about by themselves.
    s.label(word, "x");
    s.label(99, "x");
    assert_eq!(of(&s, word), None);
    // Lists from before this was kept, and back again.
    let old = serde_json::to_string(&s).unwrap().replace(&format!(",\"label\":\"{}\"", "é".repeat(80)), "");
    assert!(!old.contains("label\":\"é"));
    assert_eq!(of(&serde_json::from_str(&old).unwrap(), id), None);
    assert_eq!(serde_json::from_str::<ChangeSet>(&serde_json::to_string(&s).unwrap()).unwrap(), s);
}

#[test]
fn plain_text_is_one_line_of_what_shows() {
    for (text, want) in [("  a \t b\r\nc ", "a b c"), ("a\u{200b}b \u{feff} c", "ab c"), ("\u{e0041}\u{2066}", ""), ("👩‍👧 naïve", "👩‍👧 naïve"), ("a b", "a")]
    {
        assert_eq!(plain(text, if text == "a b" { 2 } else { 99 }), want);
    }
}

#[test]
fn sends_some_and_moves_to_a_new_release() {
    let f = files();
    let p = Policy::default();
    let mut s = ChangeSet::new("a");
    let title = words(&mut s, &f, &["0.1"], "Todays jobs", "Today's jobs").unwrap();
    let button = words(&mut s, &f, &["2.0", "0.3"], "Submit", "Save").unwrap();
    let some = s.render(&f, &p, Some(&[button]));
    assert!(some.files["src/jobs.tsx"].contains("Todays jobs") && some.files["src/jobs.tsx"].contains(">Save<"));

    // Someone adds a line above, and the button's change has landed.
    let mut next = f.clone();
    next.insert("src/jobs.tsx".into(), JOBS.replace("      <h1", "      <hr />\n      <h1").replace(">Submit<", ">Save<"));
    s.rebase("b", &f, &next, &p);
    assert_eq!(s.changes.iter().map(|c| c.id).collect::<Vec<_>>(), [title]);
    assert!(src(&s, &next, "src/jobs.tsx").contains("Today's jobs"));

    // Someone else changed the same words.
    let mut third = next.clone();
    third.insert("src/jobs.tsx".into(), next["src/jobs.tsx"].replace("Todays jobs", "Jobs for today"));
    s.rebase("c", &next, &third, &p);
    assert_eq!(s.changes[0].status, Status::Clash { now: Some("Jobs for today".into()) });
    assert!(s.render(&third, &p, None).files.is_empty());
    assert!(s.keep_mine(title));
    assert!(src(&s, &third, "src/jobs.tsx").contains("Today's jobs"));
}

#[test]
fn refuses_a_stale_or_forged_edit() {
    let f = files();
    let mut s = ChangeSet::new("a");
    let l = at(&look(&f, &["0.1"], &["Todays jobs"]));
    let p = Policy::default();
    assert_eq!(s.add(Edit::Words { at: l.clone(), from: "Other".into(), to: "x".into() }, "/", &f, &p), Err(EditError::Gone));
    assert_eq!(
        s.add(Edit::Words { at: Loc { path: "../../etc/passwd".into(), ..l.clone() }, from: "Todays jobs".into(), to: "x".into() }, "/", &f, &p),
        Err(EditError::Gone)
    );
    assert!(matches!(s.add(Edit::Words { at: l, from: "Todays jobs".into(), to: "a\u{202e}b".into() }, "/", &f, &p), Err(EditError::BadWords(_))));
}

#[test]
fn an_edit_for_one_element_never_reaches_another() {
    let f = files();
    let p = Policy::default();
    let mut s = ChangeSet::new("a");
    // Number 1 is the heading. An edit that says it is for something else there is out of date.
    let heading = at(&look(&f, &["0.1"], &["Todays jobs"]));
    let other = Loc { tag: Some("p".into()), ..heading.clone() };
    assert_eq!(s.add(Edit::Words { at: other.clone(), from: "Todays jobs".into(), to: "x".into() }, "/", &f, &p), Err(EditError::Gone));
    let size = |at: Loc| Edit::Look { at: Loc { place: Place::Class, ..at }, look: "Text size".into(), from: None, to: Some("text-lg".into()) };
    assert_eq!(s.add(size(other), "/", &f, &p), Err(EditError::Gone));
    assert!(s.add(size(heading), "/", &f, &p).is_ok());
    // A component decides for itself what to do with a style, so none is offered.
    assert!(look(&f, &["0.3"], &[]).look_at.is_none());
    // What's spread onto an element may bring a style of its own.
    let spread = BTreeMap::from([("src/jobs.tsx".to_string(), "const A = (p) => <b {...p}>x</b>".to_string())]);
    assert!(look(&spread, &["0.0"], &[]).look_at.is_none());
}

#[test]
fn says_when_other_places_use_it_too() {
    let f = files();
    let policy = Policy::default();
    let build = Build { app: "src".into(), files: paths(), near: vec![vec![1, 2], vec![], vec![]], ..Build::default() };
    let desk = Desk { build: &build, base: &f, policy: &policy };
    let tap = |marks: &[&str], text: &str| {
        desk.inspect(&ChangeSet::new("a"), &Tapped { marks: marks.iter().map(|m| m.to_string()).collect(), texts: vec![text.into()] }).unwrap()
    };
    let own = tap(&["2.0", "0.3", "0.0"], "Submit");
    assert_eq!((own["texts"][0]["shared"].as_bool(), own["shared"].as_bool()), (Some(false), Some(true)));
    let build = Build { app: "ui".into(), ..build.clone() };
    let desk = Desk { build: &build, base: &f, policy: &policy };
    let other = desk.inspect(&ChangeSet::new("a"), &Tapped { marks: vec!["0.1".into()], texts: vec!["Todays jobs".into()] }).unwrap();
    assert_eq!(other["texts"][0]["shared"], true);
}

#[test]
fn patches_only_what_changed() {
    let after = JOBS.replace("Todays jobs", "Today");
    let p = patch(JOBS, &after, "src/jobs.tsx", 0, &[]).unwrap();
    println!("{}", p.code);
    assert_eq!(p.names, ["Jobs"]);
    assert!(!p.data && !p.code.contains("Customer"));
    assert!(p.code.contains("(0,S.useState)(false)") && p.code.contains("S.Button") && p.code.contains("S.tabs.map"));
    assert!(p.code.contains("data-le\": \"0.1\"") && p.code.contains("Today") && !p.code.contains("require"));

    let p = patch(NAV, &NAV.replace("Reports", "Done"), "src/nav.ts", 1, &[]).unwrap();
    assert!(p.data && p.names == ["tabs"]);
    assert_eq!(patch(JOBS, JOBS, "src/jobs.tsx", 0, &[]).unwrap(), Patch::default());
    // Undone, but the page still shows it.
    assert_eq!(patch(JOBS, JOBS, "src/jobs.tsx", 0, &["Jobs".into()]).unwrap().names, ["Jobs"]);
}

/// React keeps a component's state only if its hooks have the same signature before and after.
#[test]
fn a_patch_keeps_the_signature_of_the_build() {
    let src = "import { useState } from 'react'\nimport { useQuery } from 'q'\nconst useMine = () => useState(1)\nexport function A() {\n  const [open] = useState<boolean>(false)\n  const q = useQuery({ key: ['a'] })\n  useMine()\n  return <b title={String(open)}>Hi{q}</b>\n}\n";
    // What the bundler hands to the plugin: the same module with types and JSX compiled away.
    let js = "import { useState } from 'react'\nimport { useQuery } from 'q'\nimport { jsxs } from 'react/jsx-runtime'\nconst useMine = () => useState(1)\nexport function A() {\n  const [open] = useState(false)\n  const q = useQuery({ key: ['a'] })\n  useMine()\n  return jsxs('b', { title: String(open), children: ['Hi', q] })\n}\n";
    let built = instrument(js, "a.tsx", 0, "rt").unwrap();
    let patched = patch(src, &src.replace("Hi", "Hello"), "a.tsx", 0, &[]).unwrap().code;
    let signature = |code: &str| {
        let at = code.find("(A, \"").expect(code);
        let end = at + code[at..].find("return [").unwrap();
        code[at..end].split_whitespace().collect::<String>()
    };
    assert_eq!(signature(&built), signature(&patched), "{built}\n----\n{patched}");
    assert!(patched.contains("return [S.useQuery, S.useMine]"), "{patched}");
}

#[test]
fn says_when_a_new_build_is_needed() {
    let r = "import { createFileRoute } from '@tanstack/react-router'\nexport const Route = createFileRoute('/')({ component: () => <h1>Hi</h1> })\n";
    assert_eq!(patch(r, &r.replace("Hi", "Hello"), "r.tsx", 0, &[]).unwrap().cold, ["Route"]);
    assert_eq!(patch(JOBS, &format!("import x from 'x'\n{JOBS}"), "src/jobs.tsx", 0, &[]).unwrap().cold, ["imports"]);
}
