# Safety

What Proteus protects, how, and what it doesn't cover. It hasn't had an outside security review.

## Who is trusted

- **Trusted:** the repo's main branch, the gate and the machine it runs on, and the people who review pull requests.
- **Partly trusted:** signed-in editors. They may change words and approved styles, and nothing reaches the site without review.
- **Not trusted:** the app's page and every script on it, text in the app's data, and anyone who isn't signed in.

## What could go wrong, and what stops it

| Threat | What stops it |
| --- | --- |
| A visitor finds the editor | The normal build has no trace of it. The editor build, its scripts and its API answer only to a signed cookie, checked against the list of people on every request |
| Code hidden in a "typo fix" | The gate blanks every plain string and compares what's left, byte for byte, before and after. Links, handlers, conditions, imports and comments all count as code and are refused. It checks the finished branch again, from Git, before pushing |
| Words that turn into code | New words are written as a string where the markup would read them otherwise |
| Words that mislead a reviewer | Hidden and direction-changing characters are refused. In the pull request, people's words sit in code spans, so they can't tag anyone or draw links |
| A style that hides or covers things | Only classes on the approved list can be added or removed |
| A hostile script on the app's page adds changes | It can: it has the person's session on that page. The changes only reach that person's private list |
| A hostile script on the app's page presses Send | Send is on another site. It refuses to be framed, runs no scripts, and checks where the form came from, a token tied to the cookie, and that the list is exactly what was on screen |
| Two people change the same words | Each has their own list. Before sending, changes are moved onto the newest code, and stop if the same text has changed |
| A repo with hostile hooks or filters | The gate never checks files out, and turns hooks off |
| A stolen sign-in link | It works once, for 15 minutes, and opening it isn't enough to use it up |

## What it doesn't cover

- **What the app itself exposes.** The editor build includes the app's file structure and React's development version. Serve it only to people who may see that.
- **A wrong but harmless-looking change.** Someone can type something untrue. That's what review is for.
- **Strings your code also compares against.** If a listed key such as `label` is used in logic, changing it changes behaviour. Keep such keys off the `words` list.
- **The gate's own host.** Whoever controls it can push branches with its token. Give the token access to one repo, for contents and pull requests only.
- **Signing in.** One-time links are only as private as the channel you send them through. Single sign-on isn't built yet.

## Reporting a problem

Open an issue without the details, and ask for a private way to send them.
