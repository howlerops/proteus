//! New words, however the old ones were written, and what may not be in them.

use std::collections::BTreeMap;

use proteus_core::*;

type Repo = BTreeMap<String, String>;
fn one(src: &str) -> Repo {
    [("a.tsx".to_string(), src.to_string())].into()
}

/// Taps the element with the first mark, and changes the words the page shows there.
fn edit(src: &str, marks: &[&str], shown: &str, to: &str) -> Result<String, String> {
    let (f, p) = (one(src), Policy::default());
    let tap = Tapped { marks: marks.iter().map(|m| m.to_string()).collect(), texts: vec![shown.into()] };
    let i = inspect(&tap, &f, &["a.tsx".into()], &|_: &str| vec![], &p).unwrap();
    let TextState::Words { at, text } = &i.texts[0] else { return Err(format!("{:?}", i.texts[0])) };
    let mut set = ChangeSet::new("a");
    set.add(Edit::Words { at: at.clone(), from: text.clone(), to: to.into() }, "/", &f, &p).map_err(|e| e.to_string())?;
    let r = set.render(&f, &p, None);
    assert!(r.skipped.is_empty());
    let out = r.over(&f).read("a.tsx").unwrap();
    // Whatever was written, a pipeline has to agree that these are only words.
    assert_eq!(classify(src, &out, "a.tsx", &p).unwrap().level, Level::Words, "{out}");
    Ok(out)
}

/// Every way to write a string, with the odd spaces that code puts around and inside one.
#[test]
fn every_way_to_write_it_keeps_its_spaces() {
    let el = |s: &str| format!("const A = ({{ n }}) => <p{s}</p>");
    for (what, old, shown, to, new) in [
        ("text", ">Helo you", "Helo you", "Hello you", ">Hello you"),
        ("before a value", ">Total: {n}", "Total:", "Sum:", ">Sum: {n}"),
        ("after a value", ">{n} bikes", "bikes", "cycles", ">{n} cycles"),
        ("entity at the end", ">Total:&nbsp;{n}", "Total:", "Sum:", ">Sum:&nbsp;{n}"),
        ("entity by number", ">Total:&#160;{n}", "Total:", "Sum:", ">Sum:&#160;{n}"),
        ("a real one", ">Total:\u{a0}{n}", "Total:", "Sum:", ">Sum:\u{a0}{n}"),
        ("entity inside", ">Up to 10&nbsp;km a dya", "Up to 10 km a dya", "Up to 10 km a day", ">Up to 10&nbsp;km a day"),
        ("entity next to a new word", ">10&nbsp;km", "10 km", "10 miles", ">10 miles"),
        ("two spaces", ">Hello.  Good  bye now", "Hello. Good bye now", "Hello. Good bye then", ">Hello.  Good  bye then"),
        ("over lines", ">\n    One two\n    three fuor\n  ", "One two three fuor", "One two three four", ">\n    One two\n    three four\n  "),
        ("over lines, windows", ">\r\n    One\r\n    tow\r\n  ", "One tow", "One two", ">\r\n    One two\r\n  "),
        ("signs", ">Total: {n}", "Total:", "A & B:", ">{\"A & B: \"}{n}"),
        ("signs, with an entity", ">Total:&nbsp;{n}", "Total:", "A < B:", ">{\"A < B:\\u00a0\"}{n}"),
        ("signs, over lines", ">\n    Total\n  ", "Total", "{all}", ">\n    {\"{all}\"}\n  "),
        ("in braces", ">{\"Helo you \"}{n}", "Helo you", "Hello you", ">{\"Hello you \"}{n}"),
        ("single quotes", ">{n}{n > 9 ? ' bikes' : ' bike'}", "bikes", "it's", ">{n}{n > 9 ? ' it\\'s' : ' bike'}"),
        ("one side", ">{n}{n > 9 && \" (many)\"}", "(many)", "(\"lots\")", ">{n}{n > 9 && \" (\\\"lots\\\")\"}"),
        ("a template", ">{n}{` bikes`}", "bikes", "`${x}`", ">{n}{` \\`\\${x}\\``}"),
        ("a line break in a string", ">{'Line one\\nLine tow'}", "Line one Line tow", "Line one Line two", ">{'Line one\\nLine two'}"),
        ("one that doesn't wrap", ">{'10\\u00a0km a dya'}", "10 km a dya", "10 km a day", ">{'10\\u00a0km a day'}"),
        ("written short", ">{'10\\xa0km a dya'}", "10 km a dya", "10 km a day", ">{'10\\xa0km a day'}"),
        ("a line break in a template", ">{`One\n  tow three`}", "One tow three", "One tow four", ">{`One\n  tow four`}"),
        ("attribute", " title=\"  Helo  \">", "Helo", "Say \"hello\" & go", " title=\"  Say &quot;hello&quot; &amp; go  \">"),
        ("attribute, single quotes", " title='Helo&nbsp;'>", "Helo", "It's \"on\"", " title='It&#39;s \"on\"&nbsp;'>"),
        ("attribute, braces", " title={'Helo '}>", "Helo", "Hello", " title={'Hello '}>"),
        ("backslashes", " title={'Helo'}>", "Helo", "C:\\new", " title={'C:\\\\new'}>"),
    ] {
        assert_eq!(edit(&el(old), &["0.0"], shown, to), Ok(el(new)), "{what}");
    }
    let list = "const l = [{ label: 'from ' }]\nconst A = () => <b>{l.map((x) => x.label)}</b>";
    assert_eq!(edit(list, &["0.0"], "from", "since"), Ok(list.replace("from", "since")));
}

#[test]
fn going_back_to_the_old_words_leaves_nothing() {
    let (f, p) = (one("const A = () => <p>10&nbsp;km  away</p>"), Policy::default());
    let s = scan(&f["a.tsx"], "a.tsx", &p).unwrap();
    let at = s.loc("a.tsx", &s.sites[0]);
    let mut set = ChangeSet::new("a");
    let words = |set: &mut ChangeSet, from: &str, to: &str| set.add(Edit::Words { at: at.clone(), from: from.into(), to: to.into() }, "/", &f, &p).unwrap();
    assert_eq!(words(&mut set, "10 km away", "9 miles"), Some(1));
    assert_eq!(words(&mut set, "9 miles", "10 km off"), Some(1));
    assert_eq!(set.render(&f, &p, None).files["a.tsx"], "const A = () => <p>10&nbsp;km off</p>");
    assert_eq!(words(&mut set, "10 km off", "10 km away"), None);
    assert!(set.changes.is_empty());
    // The same words with other spaces are the same words.
    assert_eq!(words(&mut set, "10 km away", "10   km away "), None);
}

#[test]
fn hidden_characters_are_refused_wherever_they_are() {
    let ranges = [
        0x00..=0x08,
        0x0b..=0x1f,
        0x7f..=0x84,
        0x86..=0x9f,
        0xad..=0xad,
        0x34f..=0x34f,
        0x61c..=0x61c,
        0x115f..=0x1160,
        0x17b4..=0x17b5,
        0x180b..=0x180f,
        0x200b..=0x200b,
        0x200e..=0x200f,
        0x2028..=0x202e,
        0x2060..=0x206f,
        0x2800..=0x2800,
        0x3164..=0x3164,
        0xfe00..=0xfe0d,
        0xfeff..=0xfeff,
        0xffa0..=0xffa0,
        0xfff0..=0xfffb,
        0x13430..=0x1345f,
        0x1bca0..=0x1bca3,
        0x1d159..=0x1d159,
        0x1d173..=0x1d17a,
        0xe0000..=0xe0fff,
    ];
    let p = Policy::default();
    let src = "const A = () => <p title={'Helo'}>x</p>";
    for c in ranges.into_iter().flatten().filter_map(char::from_u32) {
        for bad in [format!("pay{c}pal"), format!("{c}pay"), format!("pay{c}")] {
            assert!(check_words(&bad).is_err(), "{:x} in {bad:?}", c as u32);
        }
        // Written as an escape, so it can't be seen in a review at all.
        let after = src.replace("Helo", &format!("He\\u{{{:x}}}lo", c as u32));
        assert_eq!(classify(src, &after, "a.tsx", &p).unwrap().level, Level::Code, "{:x}", c as u32);
    }
    // On their own these hide too. Where they belong they don't.
    for bad in [
        "pay\u{200d}pal",
        "pay\u{200c}pal",
        "é\u{200d}\u{200d}é",
        "\u{200d}é",
        "é\u{200c}",
        "a\u{fe0f}",
        "\u{fe0f}é",
        "é\u{fe0f}\u{fe0f}",
        "\u{3164}",
        "\u{2800} \u{2800}",
    ] {
        assert!(check_words(bad).is_err(), "{bad:?}");
    }
    for good in [
        "Ünïcode",
        "👩\u{200d}🔧 at work",
        "🏳\u{fe0f}\u{200d}🌈",
        "❤\u{fe0f}",
        "1\u{fe0f}\u{20e3}",
        "می\u{200c}خواهم",
        "क्\u{200d}ष",
        "שלום",
        "日本語　です",
        "10\u{a0}km",
        "🇫🇷",
    ] {
        assert!(check_words(good).is_ok(), "{good:?}");
    }
}

/// `near` is what `a.tsx` imports from.
fn tap(files: &[(&str, &str)], near: &[(&str, &[&str])], marks: &[&str], text: &str) -> String {
    let f: Repo = files.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
    let paths: Vec<String> = files.iter().map(|x| x.0.to_string()).collect();
    let near = |p: &str| near.iter().filter(|n| n.0 == p).flat_map(|n| n.1.iter().map(|x| x.to_string())).collect();
    let tap = Tapped { marks: marks.iter().map(|m| m.to_string()).collect(), texts: vec![text.into()] };
    match &inspect(&tap, &f, &paths, &near, &Policy::default()).unwrap().texts[0] {
        TextState::Words { at, .. } => format!("{} {:?}", at.path, at.place),
        TextState::Data { .. } => "data".into(),
        TextState::Unsure { .. } => "unsure".into(),
        TextState::Code { .. } => "code".into(),
    }
}

#[test]
fn two_equal_texts_are_never_guessed_between() {
    let t = |src: &str| tap(&[("a.tsx", src)], &[], &["0.0"], "Save");
    assert_eq!(t("const A = () => <button title=\"Save\">Save</button>"), "unsure");
    assert_eq!(t("const A = () => <button>{x ? 'Save' : 'Save'}</button>"), "unsure");
    assert_eq!(t("const l = [{ label: 'Save' }, { label: 'Save' }]\nconst A = () => <b>{l.map((x) => x.label)}</b>"), "unsure");
    assert_eq!(t("const A = () => <button>Save</button>"), "a.tsx Child");
}

#[test]
fn a_record_is_not_a_label_that_says_the_same() {
    let label = "a.tsx Prop(\"label\")";
    let tabs = "const tabs = [{ label: 'Open' }]\n";
    for (what, src, marks, want) in [
        ("a record beside the list", "const A = ({ jobs }) => <ul>{jobs.map((j) => <li>{j.status}</li>)}</ul>", vec!["0.1", "0.0"], "unsure"),
        ("one with a field of the same name", "const A = ({ jobs }) => <ul>{jobs.map((j) => <li>{j.label}</li>)}</ul>", vec!["0.1", "0.0"], "unsure"),
        ("a record from a hook", "const A = () => { const { data } = useJobs(); return <b>{data.label}</b> }", vec!["0.0"], "unsure"),
        ("another field of the list", "const A = () => <ul>{tabs.map((t) => <li>{t.to}</li>)}</ul>", vec!["0.1", "0.0"], "unsure"),
        ("the list", "const A = () => <ul>{tabs.map((t) => <li>{t.label}</li>)}</ul>", vec!["0.1", "0.0"], label),
        ("taken apart", "const A = () => <ul>{tabs.map(({ label }) => <li>{label}</li>)}</ul>", vec!["0.1", "0.0"], label),
        ("by way of a name", "const A = () => { const first = tabs[0]; return <b>{first?.label}</b> }", vec!["0.0"], label),
        ("sorted first", "const A = () => { const s = useMemo(() => [...tabs].sort(), []); return s.map((t) => <b>{t.label}</b>) }", vec!["0.0"], label),
        ("through a component", "const T = ({ text }) => <b>{text}</b>\nconst A = () => tabs.map((t) => <T text={t.label}/>)", vec!["0.0", "0.1"], label),
        (
            "a record through a component",
            "const T = ({ text }) => <b>{text}</b>\nconst A = ({ jobs }) => jobs.map((t) => <T text={t.status} x={tabs}/>)",
            vec!["0.0", "0.1"],
            "unsure",
        ),
        ("all of an item", "const T = ({ label }) => <b>{label}</b>\nconst A = () => tabs.map((t) => <T {...t}/>)", vec!["0.0", "0.1"], label),
        ("the whole list", "const L = (p) => p.items.map((i) => <b>{i.label}</b>)\nconst A = () => <L items={tabs}/>", vec!["0.0", "0.1"], label),
        (
            "a table made by a hook",
            "const L = ({ cols }) => { const t = useTable({ cols }); return t.heads().map((h) => <b>{draw(h.def.label)}</b>) }\nconst A = () => <L cols={tabs}/>",
            vec!["0.0", "0.1"],
            label,
        ),
        ("a library's own element", "const A = () => <Grid cols={tabs}/>", vec!["0.0"], label),
        ("a helper", "const show = (t) => <b>{t.label}</b>\nconst A = () => <p>{tabs.map(show)}{show(tabs[0])}</p>", vec!["0.0", "0.1"], label),
    ] {
        assert_eq!(tap(&[("a.tsx", &format!("{tabs}{src}"))], &[], &marks, "Open"), want, "{what}");
    }
    let imported = "import { tabs } from './nav'\nconst A = ({ jobs }) => <ul>{jobs.map((j) => <li>{j.status}</li>)}</ul>";
    assert_eq!(
        tap(&[("a.tsx", imported), ("nav.ts", "export const tabs = [{ label: 'Open' }]")], &[("a.tsx", &["nav.ts"])], &["0.1", "0.0"], "Open"),
        "unsure"
    );
    // Words on something around the tap can't be what it shows either.
    let around = "const A = ({ jobs }) => <Box title=\"Open\">{jobs.map((j) => <li aria-label=\"Shut\">{j.status}</li>)}</Box>";
    assert_eq!(tap(&[("a.tsx", around)], &[], &["0.1", "0.0"], "Open"), "data");
    let apart = "const T = ({ s }) => <b>{s}</b>\nconst A = ({ j }) => <div aria-label=\"Open\"><T s={j.status}/></div>";
    assert_eq!(tap(&[("a.tsx", apart)], &[], &["0.0", "0.2", "0.1"], "Open"), "data");
}

#[test]
fn follows_a_list_through_files_that_pass_it_on() {
    let app = "import { tabs } from './config'\nconst A = () => tabs.map((t) => <b>{t.label}</b>)";
    let nav = "export const tabs = [{ label: 'Open' }]";
    let near: &[(&str, &[&str])] = &[("a.tsx", &["index.ts"]), ("index.ts", &["nav.ts"])];
    for barrel in ["export { tabs } from './nav'", "export * from './nav'", "import { tabs } from './nav'\nexport { tabs }"] {
        assert_eq!(tap(&[("a.tsx", app), ("index.ts", barrel), ("nav.ts", nav)], near, &["0.0"], "Open"), "nav.ts Prop(\"label\")", "{barrel}");
    }
    let (app, nav) = (app.replace("{ tabs }", "tabs"), "const tabs = [{ label: 'Open' }]\nexport default tabs");
    assert_eq!(tap(&[("a.tsx", &app), ("nav.ts", nav)], &[("a.tsx", &["nav.ts"])], &["0.0"], "Open"), "nav.ts Prop(\"label\")");
    // Not one that says the same under another name.
    let two = "export const tabs = [{ label: 'Open' }]\nexport const states = [{ label: 'Open' }]";
    let app = "import { tabs } from './nav'\nconst A = () => tabs.map((t) => <b>{t.label}</b>)";
    assert_eq!(tap(&[("a.tsx", app), ("nav.ts", two)], &[("a.tsx", &["nav.ts"])], &["0.0"], "Open"), "nav.ts Prop(\"label\")");
}

#[test]
fn words_that_code_puts_together_are_not_records() {
    for (what, src, text, want) in [
        ("with a number in it", "const A = ({ n }) => <b>{`Late by ${n} days`}</b>", "Late by 3 days", "code"),
        ("with two", "const A = ({ n, d }) => <b>{`Late by ${n} ${d}, sorry`}</b>", "Late by 3 days, sorry", "code"),
        ("added up", "const A = ({ n }) => <b>{'Late by ' + n + ' days'}</b>", "Late by 3 days", "code"),
        ("other words", "const A = ({ n }) => <b>{n ? `Late by ${n} days` : n}</b>", "Bring Friday", "data"),
        ("parts in another order", "const A = ({ n }) => <b>{`days ${n} Late by`}</b>", "Late by 3 days", "data"),
        ("no words of its own", "const A = ({ p }) => <b>{`${p.first} ${p.last}`}</b>", "Ines Okafor", "data"),
        ("no words of its own, added up", "const A = ({ p }) => <b>{p.first + ' ' + p.last}</b>", "Ines Okafor", "data"),
    ] {
        assert_eq!(tap(&[("a.tsx", src)], &[], &["0.0"], text), want, "{what}");
    }
}

#[test]
fn says_when_it_is_in_the_code_but_cannot_be_changed_here() {
    for (what, src, want) in [
        ("handed to a function", "const A = () => <b>{t('Open')}</b>", "code"),
        ("a default", "const A = ({ label = 'Open' }) => <b>{label}</b>", "code"),
        ("a plain constant", "const word = 'Open'\nconst A = () => <b>{word}</b>", "code"),
        ("an option that sends it", "const A = () => <option>Open</option>", "code"),
        ("nowhere", "const A = ({ job }) => <b>{job.status}</b>", "data"),
        ("only compared with", "const A = ({ job }) => <b>{job.status === 'Open' ? job.status : 0}</b>", "data"),
        ("only a case", "const f = (s) => { switch (s) { case 'Open': return 1 } }\nconst A = ({ job }) => <b>{job.status}</b>", "data"),
        ("only a type", "type S = 'Open' | 'Shut'\nconst A = ({ s }: { s: S }) => <b>{s}</b>", "data"),
        ("only a key", "const n = { Open: 1 }\nconst A = ({ s }) => <b>{s}</b>", "data"),
    ] {
        assert_eq!(tap(&[("a.tsx", src)], &[], &["0.0"], "Open"), want, "{what}");
    }
    // Two files further on.
    let files = [("a.tsx", "import { B } from './b'\nconst A = () => <B/>"), ("b.ts", "import './c'"), ("c.ts", "export const text = pick(\"Open\")")];
    assert_eq!(tap(&files, &[("a.tsx", &["b.ts"]), ("b.ts", &["c.ts"])], &["0.0"], "Open"), "code");
}
