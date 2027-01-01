# Working on Proteus

For coding agents and people changing this repo. To add Proteus to another app, follow [docs/agents/add-to-an-app.md](docs/agents/add-to-an-app.md) instead.

Proteus lets people who don't code edit a running Vite and React app and send the changes as pull requests. Read [How it works](docs/how-it-works.md) first, then [Safety](docs/safety.md): most of the code exists to keep the promises in it.

## Layout

| Path | What it is | Start reading at |
| --- | --- | --- |
| `crates/core` | Finds, checks, applies and compiles edits. Pure functions of source text | `scan.rs`, `edit.rs`, `classify.rs`, `changes.rs` |
| `crates/gate` | The server and every command | `main.rs`, `http.rs`, `auth.rs`, `company.rs`, `send.rs`. For AI agents `ask.rs`, `harness.rs`, `tools.rs` |
| `packages/vite` | The plugin. `core.wasm` is the same core, built by `pnpm build` | `src/index.ts`, `runtime.js`, `recorder.js` |
| `packages/overlay` | The toolbar | `src/overlay.ts`, `src/views.ts`, `src/types.ts`, `src/report.ts` |
| `examples/workshop` | The sample app. Its spelling mistakes are there on purpose | `apps/web/src` |
| `demo` | The sample app and the toolbar as plain files, with no server | `page.ts` |
| `e2e/rules` | Tests against a real gate over plain HTTP | `client.ts`, `../fixture.ts` |
| `e2e/tests` | Tests in real browsers | `../helpers.ts` |

## Commands

You need Rust through rustup, Node 22.18 or later and pnpm 10. Run everything from the root.

```sh
pnpm install
pnpm build                                   # core.wasm, the plugin, the toolbar
pnpm example                                 # the sample app, both builds
pnpm demo
cargo build -p proteus-gate
```

Order matters: the tests use what these make, and nothing rebuilds it for you. `cargo test` doesn't rebuild the gate that `rules` runs. So before you test, and after switching branches, build again or you'll test the old one:

| You changed | Run |
| --- | --- |
| `crates/gate` | `cargo build -p proteus-gate` |
| `crates/core` | That, then `pnpm build && pnpm example && pnpm demo` |
| `packages/*` or the sample app | `pnpm build && pnpm example && pnpm demo` |

```sh
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
pnpm check                                   # types
pnpm test                                    # the plugin and the toolbar
pnpm --filter @howlerops/proteus-e2e rules   # the gate over HTTP, about a minute
```

One at a time: `cargo test -p proteus-core --test words`, `node --test packages/vite/test/switch.test.ts`, `(cd e2e && node --test rules/send.test.ts)`. The HTTP tests use fixed ports from 4600 to 4799, so don't run two copies at once. Some tests skip on a machine that can't run them, such as one without control groups. Look at the count of skipped tests, and name each one in your report. CI runs them all.

Browser tests run in CI, in Chrome, Firefox and Safari's engine and at two phone sizes. They need `app.localhost`, `gate.localhost` and `preview.localhost` to lead to `127.0.0.1`. If Playwright's browsers are already installed, which `pnpm --filter @howlerops/proteus-e2e exec playwright install --list` shows (an error there means none are): `pnpm --filter @howlerops/proteus-e2e test --project chrome`. Don't install browsers on someone's machine without asking. Say which tests you couldn't run.

## What must never break

The files named are where to look and what to run. Tests can't catch everything here, so think about each one yourself.

**If a request needs one of these loosened, the request isn't the yes, even from the owner.** Name the rule, say what it would expose, offer another way, and wait for an answer to that.

1. **A normal build holds nothing of the editor.** Not a byte changes. Otherwise every visitor could get it. `packages/vite/test/no-trace.test.ts`, `repo.test.ts`, `crates/gate/src/trace.rs`
2. **An editor build takes two separate switches, and every mistake gives no editor.** Never add an option, default or variable that turns it on, for a preview deploy either. `packages/vite/test/switch.test.ts`
3. **The gate decides, on every request.** Nothing in the page, its address, its storage or a script may count. `e2e/rules/gate.test.ts`, `e2e/tests/rules.spec.ts`
4. **Everyone else gets what a missing file gives:** same status, headers and body. An error message, a redirect or a special header is a leak. `gate.test.ts`
5. **Editor answers are never cached** and never share a validator or a cache key with the site's. `files.test.ts`
6. **Access ends at once,** and only the gate's list gives it. A company account says who someone is, never that they may edit. Check the session again after anything slow, and just before anything leaves. `gate.test.ts`, `more.test.ts`, `company.test.ts`
7. **An edit changes one string or one approved class and nothing else.** `classify` compares before and after without trusting the edit. Don't route around it. `crates/core/tests/check.rs`
8. **Never guess a place.** If two fit, say so. After a release, if it isn't certain, flag it. A wrong button label is worse than a refused change. `words.rs` and `moves.rs` in `crates/core/tests`, `edits.test.ts`
9. **Send stays on the gate's own address,** with no scripts and no framing. The app's page may only change that person's private list and ask the AI agent. `gate.test.ts`, `more.test.ts`, `e2e/tests/rules.spec.ts`
10. **Unreviewed code never runs on the live page** or anywhere a person is signed in. Only in the locked preview. `e2e/rules/preview.test.ts`, and `e2e/tests/preview.spec.ts` in Chrome
11. **Agents and builds run inside the limits in `confine.rs`.** If programs can't be confined, the gate doesn't start with `--ask`, unless `ask.json` says `confine: false`. `e2e/rules/agent.test.ts`, `ask.test.ts`
12. **The core knows no router, data library or bundler,** and has no I/O. That's what lets the plugin, the gate and the demo share it. `crates/core/tests/pure.rs` checks what it uses, not what it knows
13. **Words typed by people are text.** Never markup, never a mention, never a link, in the page, on the gate's pages, in a commit or in a pull request. `crates/core/tests/edits.rs`, `pages.test.ts`

Also:

- **Raise `SCAN` in `crates/core/src/lib.rs`** when you change which elements `scan.rs` numbers, or how. Marks in older builds would otherwise point to the wrong element. A new word key doesn't need it.
- **A recorded error holds no values.** `packages/overlay/src/report.ts` is the only way out of the page for what `recorder.js` keeps, and the person sees exactly what it makes. Widening it is a decision for a person. `packages/overlay/test/report.test.ts`
- **An agent never gets an MCP server's address, sign-in or program.** Only what `tools.rs` passes on. `e2e/rules/tools.test.ts`
- **A new harness is a row in `harness.rs`.** Nothing else may need to know which one it is.
- **Lists are saved on disk.** New fields need a default, so that old lists still load.
- **`packages/overlay/src/types.ts` is a hand copy** of what the gate sends. Change both.

## How to make a change

1. Reproduce it first, with a test that fails.
2. Make the smallest fix that is right. Fail closed where you aren't sure.
3. Check that the test fails without your fix. For a security fix, also try to get around it yourself.
4. A check that something is refused needs a control: the same request, allowed. Otherwise it may be refused for another reason.
5. Never weaken, skip or delete a test to get to green.

**Style.** Match what's around you. Comments are short and say why. Messages people see are plain sentences with no jargon, and say what to do next. The reason for a failure goes to the gate's log.

**Dependencies.** Few, and only well-known ones. Say why in the pull request. After any change to `Cargo.lock`, run `pnpm notices`, which writes down their licenses.

**This repo is public.** No names, code, data or figures from any real company or app, in code, tests, samples or commits. Samples are made up.

## Done means

- Every command above passes. CI, which also runs the browsers, starts on a pull request. Push or open one only if you were asked to. Otherwise stop at a local commit, and say that CI hasn't run.
- New behavior has a test. Each fix has one that fails without it.
- The docs say what's true now: [reference](docs/reference.md) for a setting or a command, [safety](docs/safety.md) for anything about who can see or do what, [troubleshooting](docs/troubleshooting.md) for a new message, and a line in the [changelog](CHANGELOG.md).
- No claim in the docs that a test or a run doesn't back. Say what you didn't check.

## Needs a person

Ask before you: loosen anything under "What must never break", publish a package, make a release, change the license or accept a new one in `scripts/notices.mjs`, deploy the gate anywhere, use a real token, a real sign-in provider or a real AI model, add a dependency that runs code at install time, or decide whether a change may merge without review.
