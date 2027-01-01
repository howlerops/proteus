# Safety

What Proteus protects, how, and what it doesn't cover. Several separate AI reviewers have attacked it. No outside security firm has.

## When the editor can appear

Four rules. Each fails closed: a mistake gives no editor, never one too many.

1. **Off unless asked for twice.** A normal build holds nothing of the editor. An editor build needs both `--mode live-edit` and `PROTEUS_EDITOR_BUILD=yes`. With one missing or misspelled you get no editor build. A second copy of the plugin, source maps that something turns back on, or an output folder that could mix with the normal build stops it. Its pages are named so that a web server doesn't take them for pages, its scripts won't start without the gate, and `proteus-gate trace` fails a pipeline on any sign of it.
2. **The gate decides, on every request.** Nothing in the page counts: no address, storage, script or plugin option. The build's own files, the person's changes and every edit need a session the gate issued, asked for by the page itself.
3. **Named people only.** The list starts empty, and a company account alone opens nothing. Signing in lasts 2 hours on the site and 8 on the gate's own page, or 2 on both with company accounts, and both end after 30 minutes without work. While someone works, their cookie is swapped for a new one every 5 minutes. `proteus-gate remove` works on the next request, stops a Send that hasn't left yet, and takes the toolbar off an open page within a few seconds.
4. **Everyone else gets what a missing file gives:** the same status, headers and body. The gate's own address does answer, and says "Nothing here" to anyone without a good link. With company accounts it shows a **Sign in** button to anyone, without saying what for. Pressing it leads to your provider's page, which usually names your company. Someone who knows Proteus can tell that this address is one, though not which app it's for.

### Attacks run

By the author, and then by a separate reviewer who was given the code and the four rules. The results are tests that run on each pull request, over plain HTTP (`e2e/rules`), in Chrome, Firefox and Safari's engine (`e2e/tests/rules.spec.ts`), on the build itself (`packages/vite/test`), or next to the code in `crates/gate`.

| Attack | Result |
| --- | --- |
| Cookies that are forged, cut, swapped between the two addresses, expired, idle, copied after sign-out, or made by a staging gate | No editor. Sessions are kept on the gate, so there's nothing to forge |
| Sign-in links and passes used twice, late, after a removal, or from another site to sign a visitor in | Refused. *Got through at first:* an editor could sign a visitor in from a page of their own, and a pass outlived signing out. Later, so did someone with a copied cookie who kept pressing **Edit the site** while its owner signed out |
| Company sign-in answers that are forged, unsigned, signed with a key both sides know, old, from another provider, meant for another app, used twice, or given to another browser | Refused, and no session is made. The gate fetches the answer itself, and checks its signature, issuer, audience, age and one-time numbers. Answers from before the gate was restarted don't count either |
| A stranger floods the company sign-in | The gate asks the provider at most 32 things at once, and at most 4 for one visitor. After 10 sign-ins that came to nothing, it asks nothing more for that visitor until the next minute. The site keeps going. *Got through at first:* requests that hung up didn't count, so 700 of them slowed the whole site to 7 seconds a page. Junk answers kept real people from signing in, and one visitor could use up the provider's own limit, with thousands a minute. Many visitors together can still do the last two, and so can someone behind the same address as the people they want to keep out |
| A company account whose address isn't verified, or has another person's address | Refused. An account is tied to someone on the list at their first sign-in, and from then on, at that provider, the address counts for nothing. *Got through at first:* after a change of provider and back, someone else with the address could be tied in their place |
| Words on the address that read like the gate's advice in its log, and lines without end | They are put in quotes and cut short, and each kind of line that strangers can cause has room for 20 a minute. *Got through at first:* both |
| An address that now belongs to someone else, invited again | They get a list of their own. What the last one had isn't theirs: their changes stay out of reach, and `remove` deletes their AI agent's sign-in and results. *Got through at first:* all of it was passed on |
| A list of people with a slip in it, a full disk, or a second gate started by mistake | Nobody gets in by it, and nothing is written over. Signing out works in each case. So does `remove`, except with a slip in the list, when it says so and nobody can edit anyway. A second gate on the same data folder doesn't start. *Got through at first:* after a stray comma, the next `invite` wiped the list and **Sign out** did nothing, with a full disk nobody could be removed, and a second gate signed everyone out |
| Someone removed from the list but not at the company, or the other way round | Out at once, or within 2 hours, and no way back in. *Got through at first:* an open preview went on for up to 2 hours more |
| Someone removed mid-session: open page, back button, held-open request, a Send under way | Ends at once. *Got through at first:* the held request, the Send, and a mistyped `remove` that said nothing |
| A cookie copied off an editor's device | Whichever of the two moves on first, the other's copy is then an old one. When it comes back, that person is signed out everywhere and the log says so. The site's cookie can't press Send: that takes another one, on another site |
| A shared cache, a cache that ignores its rules, and a site's own service worker | Editor answers are never to be kept, workers are cleared out, and a visitor who is sent an editor's page gets no toolbar. `probe` catches a cache that breaks the rules. *Got through at first:* the probe itself filled such a cache |
| The editor build put online, over the normal one, renamed, in part, or compressed | Not served, and found by `trace`, which also refuses any script, style or page it can't read. *Got through at first:* files written over the site while the gate ran, and compressed ones, Zstandard last of all |
| An editor build next to the normal one | The normal build stays the same. *Got through at first:* Tailwind read the editor build's folder and added its styles to the normal CSS |
| The plugin added twice, misconfigured, or with the bundler's own output settings | Stops. *Got through at first:* the bundler's folder and source map settings, and pages added by other plugins |
| Guessed names, path tricks, odd methods and hosts, and timing | The same answer as for a missing file. *Got through at first:* a request that stopped halfway was waited for at one address only, which told someone who knew the gate's address that this app has an editor |
| Another site, or another name under the same domain, using an editor's cookie in a script, frame or form | Refused |
| A hostile script on the app's page switching the editor on, or pressing Send | Neither works. Send can't be framed, scripted, or pressed by a double click it was opened under |
| Bad or stalled answers from the API behind the gate, and a visitor who sends slowly or a lot | A bare error, and one visitor gets at most a quarter of the places. With IPv6, one network counts as one visitor. All those of one home together get at most half, and those of 256 homes three quarters. The same goes for the limits on signing in. *Got through at first:* the wording gave the gate away, a stalled API could take the site down, and so could one visitor who opened quiet streams and hung up |
| A visitor who opens many connections and sends or takes nothing | A connection ends after 2 minutes without a request, or after 2 in which nothing of an answer was taken. There's a most, which depends on the machine's limit for open files. *Got through at first:* about 1,000 of them stopped the site. Someone who can reach the gate's port without going through your front server can still get in the way of others |
| Paths, headers and cookies meant to fool the API behind the gate | Paths that some servers would read as leading elsewhere are refused, headers that claim who is asking are left out, and the API can't set a cookie with the editor's name. *Got through at first:* `..;`, doubly written dots, `x_forwarded_for`, and a very long path that kept the gate busy for everyone |

### What stays your job

- **Your CDN or front server.** Proteus marks every editor answer `private, no-store`, and a CDN can be told to ignore that. Leave this site out of any "cache everything" rule, pass cookies and the `Host` and `Sec-Fetch-*` headers through, and run `proteus-gate probe` after each change there. If it fails, turn editing off and empty the cache.
- **Your front server** has to add each visitor's address to `X-Forwarded-For`. If it passes on what visitors write there themselves, anyone can pretend to be many. Without the header, a front server on the gate's own machine leaves nobody limited, and one elsewhere, or a CDN that hides visitors, makes many people share one visitor's limit: then a stranger can keep everyone from signing in.
- **Your pipeline.** Run `proteus-gate trace dist` on every build before it goes online, and set `PROTEUS_EDITOR_BUILD` only in the job that makes the editor build.
- **Two unrelated domains** for the app and the gate. The gate refuses to start with two names under one.
- **The devices editors use.** Someone who copies a cookie off an editor's device can use it until the editor's own browser next asks for something, which an open page does every half minute, once the cookie has been swapped. If the editor has stopped for the day, that can be up to 2 hours on the site, or 8 with the gate's cookie. Signing out ends it at once.

### Still open

- A sign-in isn't tied to the device itself. Browsers are only starting to offer that. A second check at Send would need a second factor, such as a passkey, and there isn't one yet: Send checks again that the person is still on the list and signed in, when it's pressed and just before anything leaves.
- Tested on real browser engines, on Linux. Not on a real phone, on Safari itself, or behind a real CDN.
- A malicious *editor* who also has a hostile script on your site could give a visitor their own session, in browsers that don't yet know the `__Host-Http-` cookie prefix. The visitor would see that editor's private word changes and could not send anything.
- Anyone who has been sent the editor's files has them. Taking someone off the list can't take back what their browser already loaded.

## Who is trusted

- **Trusted:** the repo's main branch, the gate and the machine it runs on, and the people who review pull requests.
- **Partly trusted:** signed-in editors. They may change words and approved styles, and nothing reaches the site without review.
- **Not trusted:** the app's page and every script on it, text in the app's data, anyone who isn't signed in, and any AI agent along with everything it writes.

## What could go wrong, and what stops it

| Threat | What stops it |
| --- | --- |
| A visitor finds the editor | The normal build has no trace of it. The editor build, its scripts and its API answer only to a session kept on the gate, checked against the list of people on every request. See above |
| Code hidden in a "typo fix" | The gate blanks the words people see and the class names, and compares what's left, byte for byte, before and after. Links, handlers, conditions, imports and comments all count as code and are refused. So do file modes, links and submodules. It checks the finished branch again, from Git, before pushing. *Got through at first:* a second `className`, one moved past a spread, comments that swallowed a property, and text inside `<style>` and `<script>` |
| A change lands on the wrong element after a release | A change moves to newer code only where exactly one place fits, by its words and what's around it. Otherwise it's flagged. *Got through at first:* with three "Remove" buttons, Send could change the wrong one |
| A change that can't run takes the page down | Each part is swapped in on its own, and the page comes up without one that fails. *Got through at first:* one bad part left that editor with a blank page |
| Words that turn into code | New words are written as a string where the markup would read them otherwise |
| Words that mislead a reviewer | Hidden and direction-changing characters are refused. In the pull request, people's words sit in code spans, so they can't tag anyone or draw links. In its title and its commits, which have no code spans, `@`, `#` and links are broken up with a space. *Got through at first:* words like "fixes #12" reached the commit as typed, and GitHub could have closed that issue on merging |
| A style that hides or covers things | Only classes on the approved list can be added or removed |
| A hostile script on the app's page adds or removes changes | It can: it has the person's session on that page. That only reaches the person's private list and, if they're on, requests to the AI agent, whose code runs nowhere but in the lock |
| A hostile script on the app's page presses Send | Send is on another site. It refuses to be framed, runs no scripts, and checks where the form came from, a token tied to the cookie, and that the list is exactly what was on screen |
| Two people change the same words | Each has their own list. Before sending, changes are moved onto the newest code, and stop if the same text has changed. Someone can take back a change they've sent, which frees the words for them. The pull request stays open until a developer closes it |
| A customer's name ends up in a pull request | The words around a style change are only included if they're in the code, or the person typed them |
| A repo with hostile hooks or filters | The gate turns hooks off, and works on Git's own data without writing files out. Requests to an AI agent are the exception: they get a copy of the files, which runs any filter set in that clone's own Git settings |
| A stolen sign-in link | It works once, for 15 minutes, and opening it isn't enough to use it up |

## Requests to an AI agent

Off unless you start the gate with `--ask`. What someone asks for may be fine and what the agent writes may still be hostile, because it can be talked into things by text it reads. So its code never runs on the live page, and never where someone is signed in.

| Threat | What stops it |
| --- | --- |
| The agent reads secrets on the gate's machine | It runs with a cleared environment, held by the Linux kernel (Landlock and seccomp) to a copy of the code, its own home folder and system files. The gate's data, tokens and repo are out of reach, and so are other programs on the machine: only the ports you list, over plain TCP. *Got through at first:* UDP, multipath TCP, and programs reached through a file, as Docker is. The gate doesn't start with `--ask` on a machine that can't do this |
| The agent sees customers' data | It is told the request, the page's address, and the source lines of what was tapped and what's on screen. Never the text of records. With `errors` on, a recording can go along, which [leaves values out](#what-a-recorded-error-holds). An MCP server you add shows it whatever that server answers |
| It uses an MCP server for more than it should | It never gets the server's address, sign-in or program. It asks the gate, which passes on calls to the tools that were allowed and refuses the rest. The way to it has a key that ends with the request. An answer isn't passed on if it holds a sign-in from the server's settings: whatever came from a variable, goes by a name such as `token`, or looks like one. A server that is a program runs apart from the agent, under the same limits, without the gate's variables. At most 8 calls are dealt with at once. *Got through at first:* an agent that asked for 1,300 things at once stopped the whole site, a program that never stopped writing used up the gate's memory, one that stopped reading outlived its request, and a sign-in in a tool's description reached the agent |
| It leaves traps in its folders for the gate, which reads and clears them | The gate goes from folder to folder and never through a link, waits for no pipe, and gives up on folders that go too deep or hold too much. *Got through at first:* an agent that swapped a folder for a link at the right moment could get a source file from elsewhere on the machine into its result, and change who may open a folder there. With pipes it could hold up everyone's requests for good, and with folders in folders it could crash the gate |
| It keeps running, or uses up the machine | Everything it starts ends with the request, whatever group or session it moves to. Memory, programs, time and disk have limits, and going over ends the request. No program can write a file over 1 GB. Without a control group, memory is checked ten times a second, and a request can go over by about 2 GB in between. With `Delegate=yes` under systemd, the kernel holds the limit. *Got through at first:* the reviewers left a program running, and used shared memory that nothing counted |
| It runs commands, fetches pages or changes settings | It's offered no terminal, and of what it asks permission for, only reading, searching and changing files is allowed, once each time. A hostile agent needn't ask, and can run programs inside its limits. The limits are what holds it |
| It changes packages, build settings, pipelines or tests of the rules | Only source files are kept, and only in the folders that the app's own code is in, such as `apps/web/src`. Files that builds make, such as those in `dist` or `node_modules`, are ignored. Anything else fails the whole request |
| Its code attacks the machine while being built | The build runs in a clean copy, held the same way, with no network |
| Its code sends out what the page shows | It opens only in the locked preview: a third site, a sandboxed frame, no sign-in, and a browser rule that allows no connection except to the gate. Links, forms, new windows, images, sockets, WebRTC, `preconnect` and `prefetch` were each tried, with control runs that show such attempts working outside the lock |
| Its code changes data | The gate reads the API for it with a read-only token it never sees, and refuses anything but a single GraphQL query |
| It's sent without anyone looking at it | The gate refuses to add a result to someone's list until its preview was opened, whatever the page says. Each reply makes a new result, which has to be opened too |
| A reviewer mistakes it for a typo fix | The pull request and the commit say that an AI agent wrote it. `proteus-gate check` fails it if it changes more than words and approved styles. If it doesn't, `check` passes it, so don't merge on `check` alone |

- The lock needs Chrome or Edge 152 or later. Other browsers, which includes every one on an iPhone, are told so and shown nothing. People there can ask, but not add the result.
- That someone looked means that the preview was opened in a window, not that they understood it. A hostile script on your app's page could open one too.
- The preview opens at the page the person asked from.
- **The preview's token decides what an agent's code can show to the person looking.** Give it test data, or no more than every editor may see.
- **The agent can reach the internet** on the ports you allow, and on the one for looking up names, since it has to reach its model. The code it was given could be sent there. It holds nothing else.
- **MCP servers are as safe as you choose them.** "Only reads" is the server's own word for a tool. What a tool answers may hold customers' data, which the agent's maker then sees, and may hold text that was written to talk the agent into something. Everyone's agent has the same sign-in there. The log names each call.
- **Its home folder stays** between one person's requests, since it holds their sign-in. Over 2 GB it's emptied. An agent that was talked into something could leave notes there for that person's next request.
- Two requests run at once unless you say otherwise, so two slow ones hold up everyone else for up to 10 minutes.
- **The setup command isn't held.** It runs your own main branch.
- Each person's agent is signed in from their own home folder on the gate. Whoever controls the gate's machine can read those sign-ins.
- Tested with a scripted stand-in that does as it's told, good and bad. Teumi, Claude Code, Codex and oh-my-pi have each been started under these limits, and Teumi has made a change with a scripted model in place of a real one. No real model has been used yet.

## What a recorded error holds

Off, unless `ask.json` says `"errors": true`, or local mode is started with `--errors`. Then the editor build keeps the last 120 things that happened, in the memory of that page and nowhere else. Visitors never have it, since the normal build holds nothing of it. In local mode nothing leaves the machine unless you copy it.

Nothing is sent until the person presses **Ask for a fix** or **Copy it**. Then text is made from it, in the page. **See what goes along** shows that text, to the letter. It goes to the gate, which adds the places in the code, and then to the agent and its model.

**One rule decides what gets in: a word has to be in the app's own scripts.** Anything else becomes "…". On top of that:

| | |
| --- | --- |
| Errors | The message, the names of the functions, and the components with the kinds of values they were given, such as `{id: string, customer: null}` |
| The page's address | As it is, for the page the error happened on. Any request to the agent has it |
| Requests | The method, the path, as far as its parts are in the code, the names of the parameters, the status and how long it took. For GraphQL the query, without any text in it. What was sent and answered only as kinds |
| The log | The app's own lines, by the same rule |
| The person | That something was pressed, filled in or sent, and which element. Never what was typed |
| Left out, also if the word is in the code | Every text in an answer, in what was sent, in an address or in a field, since the page was opened. Names from those, by their capital letter, and in small letters too if they're in an email address, a login or a field such as `name`. Amounts, dates, and numbers of 4 digits or more |
| Never kept | Cookies, headers, storage, passwords in a password field, and requests to the gate |

- Words are checked one by one, so a name that is also a word in the code is the hard case. It can still get through in small letters, if nothing says that it's a name, or if it came from neither a request nor a field, such as from the browser's storage. Where something couldn't be looked at, such as a web socket, a file or an answer over 1 MB or one that took more than 2 seconds to arrive, every word with a capital letter is left out of messages and the log, apart from names like `JobRow`. *Got through at first:* names in addresses, forms, long texts, server errors and older requests.
- Empty and zero are shown as they are, and so is a yes or no that a component holds, because errors are mostly about those.
- The agent gets it as a quote, and is told that it's no instruction. It may still be talked into something by it, as by any text. The [limits above](#requests-to-an-ai-agent) are what holds it.
- The recording stays with the request on the gate until it's sent or removed. The pull request says that it was about an error, and not what the error said.

## What it doesn't cover

- **What the app itself exposes.** The editor build includes the app's file structure and React's development version. Serve it only to people who may see that.
- **A wrong but harmless-looking change.** Someone can type something untrue. That's what review is for.
- **Strings your code also compares against.** If a listed key such as `label` is used in logic, changing it changes behaviour. Keep such keys off the `words` list.
- **The gate's own host.** Whoever controls it can push branches with its token. Give its Git sign-in and its token access to one repo only.
- **Signing in.** One-time links are only as private as the channel you send them through. The page shows whose link it is before it's used. With company accounts, the gate trusts what your provider says about who someone is, second factor included. If outsiders can have accounts there too, `--oidc-claim` has to tell them apart. Signing out of the gate doesn't sign anyone out at the provider, so on a shared computer they have to do that too.

## Reporting a problem

Open an issue without the details, and ask for a private way to send them.
