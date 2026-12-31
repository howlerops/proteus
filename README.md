# Proteus

Edit a running Vite and React app from the browser, and send the changes back as pull requests.

Someone who isn't a developer opens the real app, taps some text, types new words and sees them in place. Their changes collect in a private list. **Send** turns the ones they pick into one pull request, with a commit for each. Everyone else keeps getting the normal site.

> Early work. It runs on the sample app in this repo and hasn't been used on a real one. Nothing is published to npm or crates.io.

## What it does today

- **Words:** any plain text in the source, wherever it was written: in the page, passed to a shared component, in a list in another file, or in a workspace package.
- **Looks:** a short list of approved styles that you choose.
- **The list:** undo one, compare before and after, send some and keep the rest. It survives a reload, and a new release.
- **No AI for words and looks:** a parser finds and changes them. No model sees anything.

- **Bigger changes:** ask in plain words, and an AI agent you choose writes the code in a copy of the repo. It opens in a locked preview, never on the live page, and goes with the next Send if you keep it. Tested only with a scripted stand-in so far, not a real model.

## How it works

1. `PROTEUS_EDITOR_BUILD=yes vite build --mode live-edit` makes a second build, with each element marked. Your normal `vite build` doesn't change by a single byte, and [a test](packages/vite/test/no-trace.test.ts) keeps it that way.
2. The gate, a small Rust server, gives that build only to people who are signed in as editors.
3. When someone changes some words, the gate finds the exact string in the deployed commit, changes it in memory, and compares the code before and after. If anything but plain words or an approved style changed, it refuses.
4. It compiles only the function that changed and swaps it into the page with React's own refresh tool, so open panels and typed text stay as they were.
5. Send happens on the gate's own address, where no script on your page can reach it. It checks the finished branch again before opening the pull request.

## Try it

You need Rust, Node 22.18 or later, and pnpm.

```sh
pnpm install
pnpm build                      # the core, the plugin and the toolbar
pnpm example                    # the sample app, both builds
cargo build -p proteus-gate
node examples/workshop/api/server.ts &
./target/debug/proteus-gate local --repo . \
  --editor examples/workshop/apps/web/dist-live-edit \
  --overlay packages/overlay/dist/overlay.js \
  --data .proteus --proxy /graphql=http://127.0.0.1:4401
```

Then open the link it prints, press **Sign in**, **Edit the site** and **Edit page**.

To add it to your own app, see [Install](docs/install.md). For when the editor can appear, the attacks that were run, and what isn't covered, see [Safety](docs/safety.md).

## What's here

| Folder | What it is |
| --- | --- |
| `crates/core` | Finds, checks, applies and compiles small edits. Pure functions, no knowledge of any router or bundler |
| `crates/gate` | Signs people in, keeps their lists, serves the editor build, runs agents, locks previews and opens pull requests |
| `packages/vite` | The Vite plugin. Uses the same core, compiled to WebAssembly |
| `packages/overlay` | The toolbar people see on the page |
| `examples/workshop` | A made-up bike workshop app: TanStack Router and Query, typed GraphQL, and shared packages |
| `demo` | The sample app and the toolbar as plain files, with no server |
| `e2e` | Tests in Chrome, Firefox and Safari's engine, at desktop and phone sizes |

## Limits

- React 19 and Vite 8, client-only apps. Server-rendered pages, such as TanStack Start, aren't supported yet.
- A component written inside a call, such as `createFileRoute('/')({ component: () => … })`, can be changed but not shown in place. The toolbar says so. Give the component a name and it works.
- Words that code puts together, or that come from translation files, can't be changed yet.
- Sign-in is by one-time links. There is no single sign-on yet.
