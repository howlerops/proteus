//! The gate's few pages. Plain HTML, with no scripts at all.

use axum::response::Html;
use proteus_core::View;

use crate::{auth::Person, store::List};

pub const STYLE: &str = include_str!("style.css");

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}

pub fn page(title: &str, body: String) -> Html<String> {
    Html(format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>{}</title><link rel=\"icon\" href=\"data:,\"><link rel=\"stylesheet\" href=\"/style.css\"></head><body><main>{body}</main></body></html>",
        esc(title)
    ))
}

pub fn signed_out() -> String {
    "<h1>Sign in</h1><p>Open your sign-in link to start editing. If you don't have one, ask whoever looks after the site.</p>".into()
}

pub fn signin(who: &Person, token: &str) -> String {
    format!(
        "<h1>Edit the site</h1><p>You're signing in as <strong>{}</strong>. If that isn't you, close this page.</p><p>You'll see the site as usual, with a small toolbar for changing words and looks. Nothing goes live until you send it and someone checks it.</p><form method=\"post\" action=\"/signin\"><input type=\"hidden\" name=\"token\" value=\"{}\"><button>Start editing</button></form>",
        esc(&who.name),
        esc(token)
    )
}

pub fn expired() -> String {
    "<h1>This link has been used</h1><p>Sign-in links work once, for 15 minutes. Ask for a new one.</p>".into()
}

fn what(v: &View) -> String {
    let look = v.look.as_ref().map(|l| format!("<span class=\"look\">{}</span>", esc(l))).unwrap_or_default();
    let shared = if v.shared { "<small>Other places use this too</small>" } else { "" };
    format!("{look}<del>{}</del><ins>{}</ins><small>{}</small>{shared}", esc(&v.from), esc(&v.to), esc(&v.route))
}

pub fn send(views: &[View], pick: Option<&[u32]>, version: u64, token: &str, app: &str, note: Option<&str>) -> String {
    let note = note.map(|n| format!("<p class=\"note\" role=\"alert\">{}</p>", esc(n))).unwrap_or_default();
    if views.is_empty() {
        return format!(
            "<h1>Nothing to send</h1>{note}<p>Changes you make on the site are listed here.</p><p><a class=\"button\" href=\"{}\">Back to the site</a></p>",
            esc(app)
        );
    }
    let rows: String = views
        .iter()
        .map(|v| {
            let clash = v.clash.is_some();
            let on = !clash && pick.is_none_or(|p| p.contains(&v.id));
            format!(
                "<li><label><input type=\"checkbox\" name=\"pick\" value=\"{}\"{}{}><span>{}{}</span></label></li>",
                v.id,
                if on { " checked" } else { "" },
                if clash { " disabled" } else { "" },
                what(v),
                if clash { "<small class=\"err\">Someone else changed this too. Settle it on the site first.</small>" } else { "" }
            )
        })
        .collect();
    format!(
        "<h1>Send your changes</h1>{note}<p>A developer checks them before they go live.</p><form method=\"post\" action=\"/send\"><input type=\"hidden\" name=\"token\" value=\"{}\"><input type=\"hidden\" name=\"version\" value=\"{version}\"><ul>{rows}</ul><button>Send</button> <a href=\"{}\">Not yet</a></form>",
        esc(token),
        esc(app)
    )
}

pub fn sent(n: usize, url: Option<&str>, app: &str) -> String {
    let link = url.map(|u| format!(" <a href=\"{}\" rel=\"noopener noreferrer\">See the request</a>.", esc(u))).unwrap_or_default();
    format!(
        "<h1>Sent</h1><p>{} with a developer now.{link}</p><p>You'll keep seeing your version until it's live for everyone.</p><p><a class=\"button\" href=\"{}\">Back to the site</a></p>",
        if n == 1 { "Your change is".into() } else { format!("Your {n} changes are") },
        esc(app)
    )
}

pub fn home(who: &Person, list: &List, views: &[View]) -> String {
    let open = views.iter().filter(|v| v.sent.is_none()).count();
    let send = if open > 0 { format!(" <a href=\"/send\">Send {open}</a>") } else { String::new() };
    let sends: String = list
        .sends
        .iter()
        .rev()
        .take(20)
        .map(|s| {
            let live = !views.iter().any(|v| v.sent.as_deref() == Some(&s.id));
            let link = s.url.as_ref().map(|u| format!(" <a href=\"{}\" rel=\"noopener noreferrer\">See the request</a>", esc(u))).unwrap_or_default();
            format!(
                "<li>{} {}, {}.{link}</li>",
                s.changes.len(),
                if s.changes.len() == 1 { "change" } else { "changes" },
                if live { "live" } else { "with a developer" }
            )
        })
        .collect();
    let sends = if sends.is_empty() { String::new() } else { format!("<h2>Sent before</h2><ul class=\"plain\">{sends}</ul>") };
    format!(
        "<h1>Hello, {}</h1><form method=\"post\" action=\"/open\"><button>Edit the site</button>{send}</form>{sends}<form method=\"post\" action=\"/signout\"><h2>Finished?</h2><p>This ends editing on every device you've signed in on.</p><button class=\"plain\">Sign out</button></form>",
        esc(&who.name)
    )
}
