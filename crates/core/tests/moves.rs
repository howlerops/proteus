//! A change made on one version, moved to another. It may be kept, dropped as done, or flagged.
//! It must never land on anything else.

use std::collections::BTreeMap;

use proteus_core::*;

type Repo = BTreeMap<String, String>;
fn p() -> Policy {
    Policy::default()
}
fn one(src: &str) -> Repo {
    [("a.tsx".to_string(), src.to_string())].into()
}
fn loc(src: &str, value: &str, nth: usize) -> Loc {
    let s = scan(src, "a.tsx", &p()).unwrap();
    s.loc("a.tsx", s.sites.iter().filter(|x| x.value == value).nth(nth).unwrap())
}
/// Changes words in `old`, then moves on to `new`. Gives the status, if the change is still there, and the file.
fn moved(old: &str, new: &str, from: &str, nth: usize, to: &str) -> (Option<Status>, String) {
    let (o, n) = (one(old), one(new));
    let mut c = ChangeSet::new("a");
    c.add(Edit::Words { at: loc(old, from, nth), from: from.into(), to: to.into() }, "/", &o, &p()).unwrap();
    settle(c, &o, &n)
}
fn settle(mut c: ChangeSet, o: &Repo, n: &Repo) -> (Option<Status>, String) {
    c.rebase("b", o, n, &p());
    let r = c.render(n, &p(), None);
    assert!(r.skipped.is_empty());
    (c.changes.first().map(|c| c.status.clone()), r.over(n).read("a.tsx").unwrap())
}
const LOST: Option<Status> = Some(Status::Clash { now: None });

const ROWS: &str = "export function People() {
  return (
    <main>
      <p>Phones</p>
      <button onClick={removePhone}>Remove</button>
      <p>People</p>
      <button onClick={removePerson}>Remove</button>
      <table>{rows}</table>
    </main>
  )
}
";

#[test]
fn a_button_added_above_does_not_take_the_words_of_the_one_below() {
    let new = ROWS.replace("      <p>People</p>", "      <p>Notes</p>\n      <button onClick={removeNote}>Remove</button>\n      <p>People</p>");
    let (status, out) = moved(ROWS, &new, "Remove", 1, "Remove person");
    assert_eq!(status, Some(Status::Ready));
    assert_eq!(out, new.replace("{removePerson}>Remove<", "{removePerson}>Remove person<"));
    // All three do the same thing by name, so what stands beside them has to tell.
    let same = |s: &str| s.replace("removePhone", "remove").replace("removeNote", "remove").replace("removePerson", "remove");
    let (status, out) = moved(&same(ROWS), &same(&new), "Remove", 1, "Remove person");
    assert_eq!(status, Some(Status::Ready));
    assert_eq!(out.matches("Remove person").count(), 1);
    assert!(out.contains("<p>People</p>\n      <button onClick={remove}>Remove person<"), "{out}");
    // The one it was made on is gone, and another just like it is there.
    let gone = same(&new).replace("      <p>People</p>\n      <button onClick={remove}>Remove</button>\n", "");
    assert_eq!(moved(&same(ROWS), &gone, "Remove", 1, "Remove person"), (LOST, gone));
}

#[test]
fn never_somewhere_else() {
    let app = |body: &str| format!("export function A() {{ return <div>{body}</div> }}");
    for (what, old, new, from, nth) in [
        ("two that swapped", app("<p>Price</p><p>Terms</p>"), app("<p>Terms</p><p>Price</p>"), "Price", 0),
        ("a row replaced by another", app("<p>People</p><i>Remove</i><b/>"), app("<p>Phones</p><i>Remove</i><b/>"), "Remove", 0),
        ("one of two rows deleted", app("<p>A</p><i>Remove</i><p>B</p><i>Remove</i>"), app("<p>B</p><i>Remove</i>"), "Remove", 0),
        ("the same words under another condition", app("{a && <i>Remove</i>}"), app("{b && <i>Remove</i>}"), "Remove", 0),
        ("the same words in another list", app("{a.map((x) => <i>Remove</i>)}"), app("{b.map((x) => <i>Remove</i>)}"), "Remove", 0),
        ("another handler", app("<i onClick={a}>Remove</i>"), app("<i onClick={b}>Remove</i>"), "Remove", 0),
        ("another heading above the group", app("<h2>People</h2><div><i>Remove</i></div>"), app("<h2>Phones</h2><div><i>Remove</i></div>"), "Remove", 0),
        ("another title around it", app("<S title=\"People\"><i>Remove</i></S>"), app("<S title=\"Phones\"><i>Remove</i></S>"), "Remove", 0),
        ("a label that wasn't there", app("<i>Remove</i><b/>"), app("<p>Phones</p><i>Remove</i><b/>"), "Remove", 0),
        ("another label in between", app("<p>People</p><i>Remove</i>"), app("<p>People</p><Edit/><p>Phones</p><i>Remove</i>"), "Remove", 0),
        ("a picture in between", app("<p>People</p><i>Remove</i>"), app("<p>People</p><img src=\"phones.png\"/><i>Remove</i>"), "Remove", 0),
        ("a component in between", app("<p>People</p><i>Remove</i>"), app("<p>People</p><Card/><i>Remove</i>"), "Remove", 0),
        (
            "another label, and a plain attribute",
            app("<p>People</p><i id=\"x\">Remove</i>"),
            app("<p>People</p><b/><p>Phones</p><i id=\"x\">Remove</i>"),
            "Remove",
            0,
        ),
        ("moved to another component", app("<i>Remove</i>"), app("<i>Remove</i>").replace("function A", "function B"), "Remove", 0),
        ("a list item that goes elsewhere", "const t = [{ label: 'All', to: 1 }]".into(), "const t = [{ label: 'All', to: 2 }]".into(), "All", 0),
        ("a list under another name", "const t = [{ label: 'All' }]".into(), "const u = [{ label: 'All' }]".into(), "All", 0),
        (
            "rows all alike, and one more",
            app("<li><i>Remove</i></li><li><i>Remove</i></li>"),
            app("<li><i>Remove</i></li><li><i>Remove</i></li><li><i>Remove</i></li>"),
            "Remove",
            1,
        ),
        ("all alike, and one more", app("<i>Remove</i><i>Remove</i>"), app("<i>Remove</i><i>Remove</i><i>Remove</i>"), "Remove", 1),
    ] {
        let (status, out) = moved(&old, &new, from, nth, "Changed");
        assert_eq!((status, out), (LOST, new), "{what}");
    }
}

#[test]
fn stays_with_what_it_was_made_on() {
    let old = "const f = [{ label: 'All', to: 1 }], g = [{ label: 'All', to: 2 }]";
    let new = "const f = [{ label: 'All', to: 1 }], h = [{ label: 'All', to: 3 }], g = [{ label: 'All', to: 2 }]";
    assert_eq!(moved(old, new, "All", 1, "Everyone"), (Some(Status::Ready), new.replace("'All', to: 2", "'Everyone', to: 2")));
    let title = "export function App() { return <main><h1>Shop</h1></main> }";
    let fuller = title.replace("</h1>", "</h1><p>{open}</p>");
    assert_eq!(moved(title, &fuller, "Shop", 0, "Our shop"), (Some(Status::Ready), fuller.replace("Shop", "Our shop")));
    let tabs = "const t = [{ label: 'All', to: '/' }, { label: 'Late', to: '/late' }]";
    let more = "const t = [{ label: 'New', to: '/new' }, { label: 'All', to: '/' }, { label: 'Late', to: '/late' }, { label: 'Done', to: '/done' }]";
    assert_eq!(moved(tabs, more, "Late", 0, "Overdue"), (Some(Status::Ready), more.replace("Late", "Overdue")));
    for (what, new) in [
        ("a line above the first", ROWS.replace("<main>\n", "<main>\n      <h1>Shop</h1>\n")),
        ("something put in between", ROWS.replace("      <table>", "      <hr />\n      <table>")),
        ("more after the last one", ROWS.replace("    </main>", "      <p>More</p>\n    </main>")),
        ("code before the return", ROWS.replace("  return (", "  const x = useThing()\n  return (")),
        ("a style nearby", ROWS.replace("<p>", "<p className=\"text-sm\">")),
        ("indentation", ROWS.replace("\n      ", "\n        ")),
        ("a paragraph beside it, as what it does says which it is", ROWS.replace("      <table>", "      <p>More</p>\n      <table>")),
        ("another component above", format!("export function B() {{ return <button>Remove</button> }}\n{ROWS}")),
    ] {
        let (status, out) = moved(ROWS, &new, "Remove", 1, "Remove person");
        assert_eq!(status, Some(Status::Ready), "{what}");
        assert_eq!(out, new.replace("{removePerson}>Remove<", "{removePerson}>Remove person<"), "{what}");
    }
}

#[test]
fn done_only_if_it_is_done_there() {
    let old = "const A = () => <div><button>Save</button><button>Submit</button></div>";
    let done = old.replace("Submit", "Save");
    assert_eq!(moved(old, &done, "Submit", 0, "Save"), (None, done));
    // The words it asked for are on another button. Its own says something else by now.
    let other = old.replace("Submit", "Send");
    assert_eq!(moved(old, &other, "Submit", 0, "Save"), (Some(Status::Clash { now: Some("Send".into()) }), other));
    // Its own is gone altogether.
    let gone = "const A = () => <div><button>Save</button></div>";
    assert_eq!(moved(old, gone, "Submit", 0, "Save"), (LOST, gone.into()));
}

#[test]
fn looks_follow_the_same_rules() {
    let old = "const A = () => <div><p>Price</p><p>Terms</p></div>";
    let to = |new: &str| {
        let mut c = ChangeSet::new("a");
        let at = Loc { path: "a.tsx".into(), ord: Some(1), tag: Some("p".into()), place: Place::Class, slot: 0 };
        c.add(Edit::Look { at, look: "Text size".into(), from: None, to: Some("text-3xl".into()) }, "/", &one(old), &p()).unwrap();
        settle(c, &one(old), &one(new))
    };
    let swapped = "const A = () => <div><p>Terms</p><p>Price</p></div>";
    assert_eq!(to(swapped), (LOST, swapped.into()));
    let above = "const A = () => <div><hr /><p>Price</p><p>Terms</p></div>";
    assert_eq!(to(above), (Some(Status::Ready), above.replace("<p>Price", "<p className=\"text-3xl\">Price")));
    let done = "const A = () => <div><p className=\"text-3xl\">Price</p><p>Terms</p></div>";
    assert_eq!(to(done), (None, done.into()));
    let elsewhere = "const A = () => <div><p>Terms</p><p className=\"text-3xl\">Other</p></div>";
    assert_eq!(to(elsewhere), (LOST, elsewhere.into()));
}

#[test]
fn what_is_lost_stays_lost() {
    // Its position is from a version nobody has any more, so it can't point at whatever is there later.
    let (a, b) = ("const A = () => <div><i onClick={x}>Remove</i></div>", "const A = () => <div><i onClick={y}>Remove</i></div>");
    let mut c = ChangeSet::new("a");
    c.add(Edit::Words { at: loc(a, "Remove", 0), from: "Remove".into(), to: "Gone".into() }, "/", &one(a), &p()).unwrap();
    c.rebase("b", &one(a), &one(b), &p());
    c.rebase("c", &one(b), &one(b), &p());
    assert_eq!(Some(&c.changes[0].status), LOST.as_ref());
    assert!(!c.keep_mine(1));
}

#[test]
fn a_list_that_was_wrong_about_the_old_version_is_not_trusted_about_the_new_one() {
    let src = "const A = () => <p>Remove</p>";
    let next = format!("{src}\n");
    let mut c = ChangeSet::new("a");
    let edit = Edit::Words { at: loc(src, "Remove", 0), from: "Other".into(), to: "x".into() };
    c.changes.push(Change { id: 1, edit, route: "/".into(), status: Status::Ready, sent: None, cold: None, label: None });
    assert_eq!(settle(c, &one(src), &one(&next)), (LOST, next));
}

#[test]
fn what_a_reviewer_merged_instead_is_the_last_word() {
    let old = "const A = () => <p>Todays jobs</p>";
    let mut c = ChangeSet::new("a");
    c.add(Edit::Words { at: loc(old, "Todays jobs", 0), from: "Todays jobs".into(), to: "Jobs".into() }, "/", &one(old), &p()).unwrap();
    c.changes[0].sent = Some("x".into());
    // Until it lands nobody can change it underneath them.
    let again = Edit::Words { at: loc(old, "Todays jobs", 0), from: "Jobs".into(), to: "Work".into() };
    assert_eq!(c.add(again, "/", &one(old), &p()), Err(EditError::OnItsWay));
    let new = old.replace("Todays jobs", "Today");
    assert_eq!(settle(c, &one(old), &one(&new)), (None, new));
}

#[test]
fn the_rest_of_a_list_moves_on_when_part_of_it_lands() {
    let old = "const A = () => <div><h1>Todays jobs</h1><p>Bikes in the shop</p></div>";
    let mut c = ChangeSet::new("a");
    for (from, to) in [("Todays jobs", "Today's jobs"), ("Bikes in the shop", "Who is waiting")] {
        c.add(Edit::Words { at: loc(old, from, 0), from: from.into(), to: to.into() }, "/", &one(old), &p()).unwrap();
    }
    c.changes[0].sent = Some("x".into());
    let new = old.replace("Todays jobs", "Today's jobs");
    let (status, out) = settle(c, &one(old), &one(&new));
    assert_eq!((status, out), (Some(Status::Ready), new.replace("Bikes in the shop", "Who is waiting")));
}

#[test]
fn lists_saved_before_this_version_still_open() {
    let old = r#"{"base":"a","version":3,"next":2,"changes":[{"id":1,"edit":{"kind":"words","at":{"path":"a.tsx","ord":0,"tag":"p","place":{"in":"child"},"slot":0},"from":"One","to":"Two"},"route":"/","status":{"is":"ready"}}]}"#;
    let mut set: ChangeSet = serde_json::from_str(old).unwrap();
    let f = one("export const A = () => <p>One</p>");
    let build = Build { files: vec!["a.tsx".into()], near: vec![vec![]], ..Build::default() };
    let policy = p();
    let desk = Desk { build: &build, base: &f, policy: &policy };
    assert_eq!(set.changes[0].cold, None);
    assert!(!desk.views(&set)[0].cold);
    desk.settle(&mut set);
    assert_eq!(set.changes[0].cold, Some(false));
    let again: ChangeSet = serde_json::from_str(&serde_json::to_string(&set).unwrap()).unwrap();
    assert_eq!(again, set);
}

/// The sample app's front page, with a developer at work on another part of it.
#[test]
fn a_change_beside_a_large_part_of_the_page_does_not_lose_the_rest() {
    let old = include_str!("../../../examples/workshop/apps/web/src/routes/index.tsx");
    let new = old.replace("Tell people when their bike is done.", "Text people when their bike is ready.");
    assert_ne!(old, new);
    let mut c = ChangeSet::new("a");
    for (from, to) in [("Bikes in the workshop, and who is waiting for them.", "Who is waiting."), ("Tell people when their bike is done.", "Tell them.")] {
        c.add(Edit::Words { at: loc(old, from, 0), from: from.into(), to: to.into() }, "/", &one(old), &p()).unwrap();
    }
    c.rebase("b", &one(old), &one(&new), &p());
    assert_eq!(c.changes[0].status, Status::Ready);
    assert_eq!(c.changes[1].status, Status::Clash { now: Some("Text people when their bike is ready.".into()) });
    assert!(c.keep_mine(2));
    let out = c.render(&one(&new), &p(), None).files["a.tsx"].clone();
    assert_eq!(
        out,
        new.replace("Bikes in the workshop, and who is waiting for them.", "Who is waiting.").replace("Text people when their bike is ready.", "Tell them.")
    );
}
