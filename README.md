# Proteus

Edit a running Vite and React app from the browser, and send the changes back as pull requests.

Someone who doesn't code opens the real app, taps some text, types new words and sees them in place. Their changes collect in a private list. **Send** turns the ones they pick into one pull request, with a commit for each. Everyone else keeps getting the normal site.

> **Early work.** It runs on the sample app in this repo and on a few small test apps. Nobody has used it on a real product yet, and nothing is published to npm or crates.io.

**Who it's for:** teams with a Vite and React app where product, support or marketing people ask developers for small text and style fixes.

## What it does

- **Words:** plain text in the source: on the page, passed to a shared component, in a list in another file, or in a workspace package.
- **Looks:** a short list of approved styles that you choose.
- **The list:** only the person sees their changes until they send them. They can undo one, compare before and after, send some and keep the rest. The list survives a reload and a new release.
- **No AI for words and looks:** a parser finds and changes them.
- **Bigger changes, if you turn them on:** someone asks in plain words, and an AI agent you choose writes the code in a copy of the repo. It opens in a locked preview, never on the live page. They look at it, reply if it's nearly right, and add it to their list.
- **Errors, if you turn them on too:** when the app breaks for an editor, they press one button. The agent gets what led to it, with names, numbers and other values left out, and the fix goes the same way as any change.
- **The agent you like:** Teumi, Claude Code, Codex and oh-my-pi by name, or your own in a few lines. It can look things up with the MCP servers you allow, and you can copy those from an agent you already use.
- **Two ways in:** one-time links, or your company's sign-in, for the people on your list.

## Quick start

You need Linux or macOS, [Rust through rustup](https://rustup.rs), Node 22.18 or later, and pnpm 10. The first build takes a few minutes.

```sh
git clone https://github.com/howlerops/proteus && cd proteus
pnpm install
pnpm build                      # the core, the plugin and the toolbar
pnpm example                    # the sample app, both builds
cargo build -p proteus-gate
```

Start the sample app's API in one terminal:

```sh
node examples/workshop/api/server.ts
```

And the gate in another:

```sh
./target/debug/proteus-gate local --repo . \
  --editor examples/workshop/apps/web/dist-live-edit \
  --overlay packages/overlay/dist/overlay.js \
  --data .proteus --proxy /graphql=http://127.0.0.1:4401
```

Open the link it prints, press **Sign in**, **Edit the site** and **Edit page**, and tap "Todays jobs". In local mode nothing can be sent.

Next: [add it to your own app](docs/install.md), or have a coding agent do it with [this guide](docs/agents/add-to-an-app.md).

## How it works

```mermaid
flowchart LR
  subgraph build["Your pipeline"]
    V["vite build"] --> N["Normal build<br/>no trace of the editor"]
    E["vite build --mode live-edit<br/>PROTEUS_EDITOR_BUILD=yes"] --> M["Editor build<br/>elements marked with their place"]
  end
  N --> G{"The gate<br/>who is asking?"}
  M --> G
  G -- "everyone" --> S["The normal site"]
  G -- "a signed-in editor" --> T["The same site<br/>with a toolbar"]
  T -- "tap, type, Change" --> G
  G <-- "reads source,<br/>checks each edit" --> R[("Your repo")]
  G -- "Send" --> P["Pull request<br/>a developer reviews it"]
```

1. A second build marks each element with the place it came from. Your normal build doesn't change by a byte.
2. The gate, a small Rust server, gives that build only to people on its list.
3. A change is made to the exact string in the deployed commit, then the code before and after is compared. Anything beyond words or an approved style is refused.
4. Only the part that changed is compiled and swapped into the page, so open panels and typed text stay as they were.
5. Send happens on the gate's own address, out of reach of any script on your page. It checks the finished branch again before it's pushed.

More in [How it works](docs/how-it-works.md).

## What is proven, and what isn't

| | |
| --- | --- |
| **Tested on every pull request** | Editing, undo, Send and the access rules in Chrome, Firefox and Safari's engine, at desktop size, and at phone size in Chrome and Safari's engine. The locked preview in Chrome, and that other browsers are refused it. Most attacks listed in [Safety](docs/safety.md) |
| **Done once, outside the tests** | [A real pull request](https://github.com/howlerops/proteus/pull/3) on GitHub. AI agents set up two new apps, an npm one and a pnpm monorepo, from the docs alone |
| **Not tried yet** | A real product, a real phone, Safari itself, Edge, a CDN, a screen reader, a real AI model, or an outside security review |

## Limits

- React 19 and Vite 8, in apps that run only in the browser and sit at the top of their address. No server rendering, so no TanStack Start yet.
- Serving a team needs Linux, and requests to an AI agent need Linux 6.12. Local mode also runs on macOS, and is tested there on every pull request. Windows isn't tested.
- Pull requests open on GitHub only. Elsewhere, Send pushes a branch and names it.
- Requests to an AI agent need a GraphQL API, for the preview to read from. Their results can't be looked at on an iPhone or in Safari or Firefox, so they can't be added there.
- Words that code puts together, such as `` `Sent ${n} loaves` ``, or that come from translation files can't be changed. In `Late by {n} days`, the words around the number can.
- Some changes are saved but show only after the next build, and the toolbar says so. That goes for class components, components written inside a call, and code the gate can't compile by itself.
- Company sign-in works with providers that speak OpenID Connect, tested against a stand-in and no real one yet. SAML isn't there.

## Documentation

- [Install](docs/install.md): add it to your app and try it on your own machine
- [Run it for a team](docs/serve.md): the gate behind a real address, and requests to an AI agent
- [Reference](docs/reference.md): every setting, command and file
- [Safety](docs/safety.md): when the editor can appear, the attacks that were run, and what stays your job
- [How it works](docs/how-it-works.md) and [Troubleshooting](docs/troubleshooting.md)
- For coding agents: [working on Proteus](AGENTS.md) and [adding it to an app](docs/agents/add-to-an-app.md)
- [Contributing](CONTRIBUTING.md) and the [changelog](CHANGELOG.md)

## License

[MIT](LICENSE). What Proteus is built from keeps its own licenses, listed for [the plugin](packages/vite/THIRD-PARTY-NOTICES.txt) and [the gate](crates/gate/THIRD-PARTY-NOTICES.txt).
