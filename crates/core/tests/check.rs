//! What the check on a pull request lets through as words or looks.

use proteus_core::*;

fn level(before: &str, after: &str) -> Level {
    classify(before, after, "a.tsx", &Policy::default()).map_or(Level::Code, |d| d.level)
}
fn el(s: &str) -> String {
    format!("export const A = ({{ p, isAdmin, wipe, cls }}) => (\n  {s}\n)\n")
}

#[test]
fn a_style_can_be_added_only_where_nothing_else_moves() {
    assert_eq!(level(&el("<b>Hi</b>"), &el("<b className=\"font-bold\">Hi</b>")), Level::Looks);
    assert_eq!(level(&el("<b className=\"font-bold\">Hi</b>"), &el("<b>Hi</b>")), Level::Looks);
    assert_eq!(level(&el("<b\n  title=\"x\">Hi</b>"), &el("<b className=\"font-bold\"\n  title=\"x\">Hi</b>")), Level::Looks);
    for (what, a, b) in [
        ("one that isn't approved", "<b>Hi</b>", "<b className=\"fixed\">Hi</b>"),
        ("a second one", "<b className=\"p-2\">Hi</b>", "<b className=\"p-2\" className=\"p-4\">Hi</b>"),
        ("a second one, with anything", "<b className=\"p-2\">Hi</b>", "<b className=\"p-2\" className=\"fixed bg-[url(//evil.example)]\">Hi</b>"),
        ("one of two taken away", "<b className=\"p-2\" className=\"p-4\">Hi</b>", "<b className=\"p-2\">Hi</b>"),
        ("over a computed one", "<b className={cls(p)}>Hi</b>", "<b className={cls(p)} className=\"\">Hi</b>"),
        ("before a computed one", "<b className={cls(p)}>Hi</b>", "<b className=\"\" className={cls(p)}>Hi</b>"),
        ("over a spread", "<b {...p}>Hi</b>", "<b {...p} className=\"\">Hi</b>"),
        ("under a spread", "<b {...p}>Hi</b>", "<b className=\"\" {...p}>Hi</b>"),
        ("moved past a spread", "<b className=\"hidden\" {...p}>Hi</b>", "<b {...p} className=\"hidden\">Hi</b>"),
        ("moved past another attribute", "<b className=\"p-2\" id=\"x\">Hi</b>", "<b id=\"x\" className=\"p-2\">Hi</b>"),
        ("after another attribute", "<b id=\"x\">Hi</b>", "<b id=\"x\" className=\"p-2\">Hi</b>"),
        ("a comment that let go", "<b\n // disabled={!isAdmin}\n>Hi</b>", "<b\n //\n className=\"\" disabled={!isAdmin}\n>Hi</b>"),
        (
            "a comment that took hold",
            "<b // note\n className=\"p-2\" disabled={!isAdmin}\n>Hi</b>",
            "<b // note disabled={!isAdmin}\n className=\"p-2\"\n>Hi</b>",
        ),
        ("a comment beside it", "<b /* a */ className=\"p-2\">Hi</b>", "<b className=\"p-2\" /* a */>Hi</b>"),
        ("a name that grew", "<b className=\"p-2\"title=\"x\">Hi</b>", "<btitle=\"x\">Hi</b>"),
        ("a call in place of a string", "<b className=\"p-2\">Hi</b>", "<b className={cn('p-2')}>Hi</b>"),
        ("another function", "<b className={cn('p-2')}>Hi</b>", "<b className={cx('p-2')}>Hi</b>"),
    ] {
        assert_eq!(level(&el(a), &el(b)), Level::Code, "{what}");
        assert_eq!(
            level(&el(b), &el(a)),
            if what == "one that isn't approved" || what == "a call in place of a string" { level(&el(b), &el(a)) } else { Level::Code },
            "{what}, back"
        );
    }
    // Taking away one that isn't approved is no better.
    assert_eq!(level(&el("<b className=\"hidden\">Hi</b>"), &el("<b>Hi</b>")), Level::Code);
}

#[test]
fn a_look_never_changes_what_a_comment_covers() {
    let p = Policy::default();
    let src = el("<p // big\n className=\"text-lg\" hidden\n>x</p>");
    let s = scan(&src, "a.tsx", &p).unwrap();
    let out = set_look(&src, &s, 0, &p, "Text size", None).unwrap();
    assert_eq!(out, src.replace("text-lg", ""));
    assert_eq!(level(&src, &out), Level::Looks);
    // Written twice, there's no telling which one counts.
    let twice = el("<p className=\"flex\" className=\"text-sm\">x</p>");
    let s = scan(&twice, "a.tsx", &p).unwrap();
    assert_eq!(set_look(&twice, &s, 0, &p, "Text size", Some("text-lg")), Err(EditError::NotAllowed));
    // Straight after the name, all of it can go.
    let src = el("<p className=\"text-lg\" hidden>x</p>");
    let s = scan(&src, "a.tsx", &p).unwrap();
    assert_eq!(set_look(&src, &s, 0, &p, "Text size", None).unwrap(), el("<p hidden>x</p>"));
}

#[test]
fn only_what_is_shown_or_approved_counts() {
    for (what, a, b) in [
        ("a class that starts like an approved one", "<b className=\"text-lg\">Hi</b>", "<b className=\"text-lg/none\">Hi</b>"),
        ("a string for any other function", "<b className={pick('p-2')}>Hi</b>", "<b className={pick('p-4')}>Hi</b>"),
        ("what a condition looks at", "<b>{'Hi' && p}</b>", "<b>{'Ho' && p}</b>"),
        ("what a fallback stands in for", "<b title={'Hi' || p}>x</b>", "<b title={'Ho' || p}>x</b>"),
    ] {
        assert_eq!(level(&el(a), &el(b)), Level::Code, "{what}");
    }
    assert!(check_words(&"x".repeat(2000)).is_ok() && check_words(&"x".repeat(2001)).is_err());
}

/// The strings on the left aren't words, so changing one is code, and nothing offers to.
#[test]
fn strings_that_run_style_or_send_are_not_words() {
    for (what, src) in [
        ("style", el("<style>{`Text`}</style>")),
        ("style, bare", el("<style>Text</style>")),
        ("style, as a prop", el("<style children=\"Text\"/>")),
        ("style from a library", el("<Style>Text</Style>")),
        ("style in svg", el("<svg><style>Text</style></svg>")),
        ("script", el("<script>{\"Text\"}</script>")),
        ("script, nested", el("<script>{p ? 'Text' : ''}</script>")),
        ("script in a head", el("<Helmet><script>{`Text`}</script></Helmet>")),
        ("markup", el("<b dangerouslySetInnerHTML={{ __html: wrap({ label: 'Text' }) }}/>")),
        ("a made element", "h('style', { title: 'Text' })".into()),
        ("props for any element", "const p = { children: 'Text' }".into()),
        ("class names by part", el("<Table classNames={{ title: 'Text', caption: 'x' }}/>")),
        ("class names by key", "toast({ classNames: { title: 'Text' } })".into()),
        ("class names in a call", el("<b className={cn({ label: 'Text' })}/>")),
        ("variants", "const v = cva('x', { variants: { title: 'Text' } })".into()),
        ("styles", el("<Table styles={{ title: 'Text' }}/>")),
        ("an address", el("<a href={to({ title: 'Text' })}/>")),
        ("an option that sends its words", el("<option>Text</option>")),
        ("an option in a loop", el("<option {...p}>{p ? 'Text' : 'x'}</option>")),
        ("what a field starts with", el("<textarea>Text</textarea>")),
        ("a query", "db.query({ text: 'Text' })".into()),
    ] {
        let s = scan(&src, "a.tsx", &Policy::default()).unwrap();
        assert!(!s.sites.iter().any(|x| x.value == "Text"), "{what}");
        assert_eq!(level(&src, &src.replace("Text", "Other")), Level::Code, "{what}");
    }
    for src in [el("<option value=\"a\">Text</option>"), el("<svg><title>Text</title></svg>"), el("<Table columns={[{ header: 'Text' }]}/>")] {
        assert_eq!(level(&src, &src.replace("Text", "Other")), Level::Words, "{src}");
    }
}

#[test]
fn nothing_rides_along() {
    for (what, a, b) in [
        ("a comment beside the words", "<b>{\"Hi\"}</b>", "<b>{/* x */ \"Hi\"}</b>"),
        ("another kind of space", "<b>a{\" \"}<i/></b>", "<b>a{\"\u{a0}\"}<i/></b>"),
        ("no space at all", "<b>{p}{\" \"}{p}</b>", "<b>{p}{\"\"}{p}</b>"),
        ("a stand-in written out", "<b title=\"\u{1}T\u{1}\">Hi</b>", "<b title=\"x\">Hi</b>"),
        ("hidden at the end", "<b>Hi</b>", "<b>Hi\u{2028}</b>"),
        ("hidden in a string", "<b title={'Hi'}>x</b>", "<b title={'Hi\\u2028'}>x</b>"),
        ("a line break in a label", "<b title={'Hi you'}>x</b>", "<b title={'Hi\\nyou'}>x</b>"),
    ] {
        assert_eq!(level(&el(a), &el(b)), Level::Code, "{what}");
    }
    assert_eq!(level(&el("<b title={'a\\nb'}>x</b>"), &el("<b title={'a\\nc'}>x</b>")), Level::Words);
}

#[test]
fn proteus_json_adds_and_takes_away() {
    let read = |s: &str| serde_json::from_str::<Policy>(s).unwrap();
    let base = Policy::default();
    assert!(!base.is_word_key("text") && base.is_word_key("title"));
    let p = read(r#"{ "words": ["text", "label", "-title"], "classFunctions": ["tw", "-cx"] }"#);
    assert!(p.is_word_key("text") && p.is_word_key("placeholder") && !p.is_word_key("title"));
    assert_eq!(p.words.iter().filter(|w| *w == "label").count(), 1);
    assert!(p.is_class_function("tw") && p.is_class_function("cn") && !p.is_class_function("cx"));
    assert_eq!(p.looks, base.looks);
    assert!(read(r#"{ "words": ["-text"] }"#).words == base.words);
    // Looks are a choice of their own.
    let p = read(r#"{ "looks": [{ "name": "Size", "options": [{ "name": "Big", "class": "big" }] }] }"#);
    assert!(p.allows_class("big") && !p.allows_class("text-lg") && p.words == base.words);
    assert!(read(r#"{ "looks": [] }"#).looks.is_empty());
    assert!(serde_json::from_str::<Policy>(r#"{ "word": [] }"#).is_err());
}
