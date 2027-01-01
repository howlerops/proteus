//! The gate's few pages. Plain HTML, with no scripts at all.

use axum::response::Html;
use proteus_core::{View, plain};

use crate::{
    ask::{Ask, Step},
    auth::Person,
    send::{Done, short},
    store::List,
};

pub const STYLE: &str = include_str!("style.css");

pub fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}

pub fn page(title: &str, body: String) -> Html<String> {
    Html(format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>{}</title><link rel=\"icon\" href=\"data:,\"><link rel=\"stylesheet\" href=\"/style.css\"></head><body><main>{body}</main></body></html>",
        esc(title)
    ))
}

/// The same for a stranger and for someone whose link or sign-in ran out, so it has to help the one
/// without telling the other anything.
pub fn nothing(company: bool) -> String {
    let next = if company { "If you expected something, ask whoever sent you here." } else { "If you were sent a link, ask for a new one." };
    format!("<h1>Nothing here</h1><p>{next}</p>")
}

/// For everyone, so it doesn't say what signing in is good for.
pub fn company(note: Option<&str>) -> String {
    let note = note.map(|n| format!("<p role=\"alert\">{}</p>", esc(n))).unwrap_or_default();
    format!("<h1>Sign in</h1>{note}<p>Use your company account.</p><a class=\"button\" href=\"/signin/company\">Sign in</a>")
}

pub fn signin(who: &Person, token: &str) -> String {
    format!(
        "<h1>Sign in</h1><p>You're signing in as <strong>{}</strong>. If that isn't you, close this page.</p><form method=\"post\" action=\"/signin\"><input type=\"hidden\" name=\"token\" value=\"{}\"><button>Sign in</button></form>",
        esc(&who.name),
        esc(token)
    )
}

/// What to call a page, from its address. An address that holds no words is shown as it is.
fn place(route: &str) -> String {
    let path = route.split(['?', '#']).next().unwrap_or("");
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    if parts.is_empty() {
        return "Home page".into();
    }
    // A number or an id says nothing. What it's under does.
    let words = |p: &&&str| p.chars().all(|c| c.is_alphabetic() || "-_".contains(c)) && p.chars().any(char::is_alphabetic);
    match parts.iter().rev().find(words) {
        Some(p) => {
            let p = plain(&p.replace(['-', '_'], " "), 40);
            let mut c = p.chars();
            format!("{}{} page", c.next().map(|c| c.to_uppercase().to_string()).unwrap_or_default(), c.as_str())
        }
        None => plain(path, 60),
    }
}

/// Up to this many are listed in words. The rest are counted.
const LISTED: usize = 8;
fn listed(all: &[String]) -> String {
    let more = all.len().saturating_sub(LISTED);
    let rows: String = all.iter().take(LISTED).map(|s| format!("<li>{}</li>", esc(s))).collect();
    let more = if more > 0 { format!("<li class=\"more\">and {more} more</li>") } else { String::new() };
    format!("<ul class=\"plain\">{rows}{more}</ul>")
}

/// A style, and what it's on if that is known.
fn style(v: &View) -> Option<String> {
    let look = v.look.as_ref()?;
    Some(v.label.as_ref().map_or_else(|| look.clone(), |l| format!("{look} of “{}”", short(l))))
}

/// One change as a short sentence.
pub fn sentence(v: &View) -> String {
    match style(v) {
        None => format!("“{}” is now “{}”", short(&v.from), short(&v.to)),
        Some(s) if v.to == "None" => format!("{s} is taken off"),
        Some(s) => format!("{s} is now {}", v.to),
    }
}
pub fn asked(text: &str) -> String {
    format!("You asked an AI: “{}”", plain(text, 120))
}

/// One line to tick. The box is named by what it's for, and described by the rest.
fn row(id: u32, on: bool, off: bool, name: &str, more: &[&str], after: &str) -> String {
    let more: String = more.iter().filter(|m| !m.is_empty()).map(|m| format!("<small>{}</small>", esc(m))).collect();
    format!(
        "<li><label><input type=\"checkbox\" name=\"pick\" value=\"{id}\"{}{} aria-labelledby=\"n{id}\" aria-describedby=\"d{id}{}\"><span><span class=\"what\" id=\"n{id}\">{name}</span><span class=\"what\" id=\"d{id}\">{more}</span></span></label>{after}</li>",
        if on { " checked" } else { "" },
        if off { " disabled" } else { "" },
        if after.is_empty() { String::new() } else { format!(" e{id}") },
    )
}

/// Why a line can't be ticked, and where to do something about it.
fn stuck(id: u32, why: &str, go: &str, app: &str) -> String {
    format!("<div class=\"err\" id=\"e{id}\">{why}<br><a class=\"link\" href=\"{}\">{go}</a></div>", esc(app))
}

/// Crossed-out and added words sound like any others, so what they are is said as well.
fn what(v: &View) -> String {
    let style = style(v).map(|s| format!("<span class=\"look\">{}</span> ", esc(&s))).unwrap_or_default();
    format!("{style}<del><span class=\"said\">was </span>{}</del> <ins><span class=\"said\">now </span>{}</ins>", esc(&v.from), esc(&v.to))
}

pub fn send(views: &[View], asks: &[&Ask], pick: Option<&[u32]>, version: u64, token: &str, app: &str, note: Option<&str>) -> String {
    let note = note.map(|n| format!("<p class=\"note\" role=\"alert\">{}</p>", esc(n))).unwrap_or_default();
    let back = format!("<a class=\"button plain\" href=\"{}\">Back to the site</a>", esc(app));
    if views.is_empty() && asks.is_empty() {
        return format!("<h1>Nothing to send</h1>{note}<p>Changes you make on the site are listed here.</p>{back}");
    }
    let on = |id: u32| pick.is_none_or(|p| p.contains(&id));
    let mut rows = String::new();
    for v in views {
        let clash = v.clash.is_some();
        let after = match (v.clash.as_deref(), &v.look) {
            (None, _) => String::new(),
            // There is nothing to choose from: what it was on can't be told from the rest any more.
            (Some(""), _) => stuck(v.id, "This part of the page has changed. Undo this one, and make it again if you still want it.", "Go to the site", app),
            (_, None) => stuck(v.id, "Someone else changed this too. Choose which wording to use first.", "Choose on the site", app),
            (_, Some(_)) => stuck(v.id, "Someone else changed this too. Choose which style to use first.", "Choose on the site", app),
        };
        rows += &row(v.id, !clash && on(v.id), clash, &what(v), &[&place(&v.route), if v.shared { "Other places use this too" } else { "" }], &after);
    }
    for a in asks {
        let name = format!("<span class=\"look\">You asked an AI</span> <ins>{}</ins>", esc(&plain(&a.text, 2000)));
        let then: Vec<String> = a.replies.iter().map(|r| format!("Then: {}", plain(r, 2000))).collect();
        let on_page = place(&a.route);
        let more: Vec<&str> = then.iter().map(String::as_str).chain([on_page.as_str()]).collect();
        rows += &row(a.id, on(a.id), false, &name, &more, "");
    }
    format!(
        "<h1>Send your changes</h1>{note}<p>A developer checks them before they go live.</p><form method=\"post\" action=\"/send\"><input type=\"hidden\" name=\"token\" value=\"{}\"><input type=\"hidden\" name=\"version\" value=\"{version}\"><ul>{rows}</ul><div class=\"row\"><button>Send</button>{back}</div></form>",
        esc(token)
    )
}

pub fn sent(n: usize, asks: usize, done: &Done, app: &str) -> (&'static str, String) {
    let (it, all) = if n == 1 { ("it", "your change".into()) } else { ("them", format!("your {n} changes")) };
    // Words and styles show to whoever made them. What an AI wrote never runs on the site before it's live.
    let see = if asks == n {
        format!("You'll see {it} on the site once {}.", if n == 1 { "it's live" } else { "they're live" })
    } else if asks > 0 {
        "You keep seeing your words and styles until they're live. What the AI made shows once it's live.".into()
    } else {
        "You keep seeing your version until it's live.".into()
    };
    let (title, told) = match &done.url {
        Some(u) => (
            "Sent",
            format!("<p>A developer checks {all}. {see}</p><p><a class=\"link\" href=\"{}\" rel=\"noopener noreferrer\">See it on GitHub</a></p>", esc(u)),
        ),
        None => (
            "Ready for a developer",
            format!(
                "<p>{} saved as a branch called <strong>{}</strong>. Nobody has been told yet, so give a developer that name.</p><p>{see}</p>",
                if n == 1 { "Your change is".into() } else { format!("Your {n} changes are") },
                esc(&done.branch)
            ),
        ),
    };
    (title, format!("<h1>{title}</h1>{told}<a class=\"button\" href=\"{}\">Back to the site</a>", esc(app)))
}

pub fn home(who: &Person, list: &List, views: &[View], sends: bool, app: &str, pass: &str) -> String {
    let asks = list.asks.iter().filter(|a| a.step == Step::Kept && a.sent.is_none()).map(|a| asked(&a.text));
    let open: Vec<String> = views.iter().filter(|v| v.sent.is_none()).map(sentence).chain(asks).collect();
    let waiting = if open.is_empty() {
        String::new()
    } else {
        let go = if sends { "<a class=\"button plain\" href=\"/send\">Look over and send</a>" } else { "" };
        format!("<section><h2>Not sent yet</h2>{}{go}</section>", listed(&open))
    };
    let sent: String = list
        .sends
        .iter()
        .rev()
        .take(10)
        .map(|s| {
            let link =
                s.url.as_ref().map(|u| format!("<a class=\"link\" href=\"{}\" rel=\"noopener noreferrer\">See it on GitHub</a>", esc(u))).unwrap_or_default();
            let now = match (list.live(s), &s.url) {
                (true, _) => "Live now".into(),
                (_, Some(_)) => "With a developer".into(),
                _ => format!("On the branch {}. Give a developer that name", esc(&s.branch)),
            };
            format!("<h3>{now}</h3>{}{link}", listed(&s.items()))
        })
        .collect();
    let sent = if sent.is_empty() { String::new() } else { format!("<section><h2>Sent</h2>{sent}</section>") };
    format!(
        "<h1>Hello, {}</h1><p>Change words and looks right on the site. Only you see them until you send them and a developer has checked them.</p><form method=\"post\" action=\"{}/__live/enter\"><input type=\"hidden\" name=\"pass\" value=\"{}\"><button>Edit the site</button></form>{waiting}{sent}<section><h2>Finished?</h2><p>This ends editing on every device you've signed in on.</p><form method=\"post\" action=\"/signout\"><button class=\"plain\">Sign out</button></form></section>",
        esc(&who.name),
        esc(app),
        esc(pass)
    )
}

#[cfg(test)]
mod tests {
    use super::place;

    #[test]
    fn a_page_is_called_by_its_words() {
        for (route, name) in [
            ("/", "Home page"),
            ("", "Home page"),
            ("/?q=x", "Home page"),
            ("/customers", "Customers page"),
            ("/customers/c1", "Customers page"),
            ("/settings/my-team/?tab=2#x", "My team page"),
            ("/2024/17", "/2024/17"),
            ("/<b>x", "/<b>x"),
            ("/--", "/--"),
            ("/a\u{202e}b", "/ab"),
        ] {
            assert_eq!(place(route), name, "{route:?}");
        }
    }
}
