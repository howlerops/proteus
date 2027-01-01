# Reference

## The Vite plugin

```ts
live({ sources: { '@acme/notices': 'packages/notices/src/index.ts' } })
```

| Option | What it does |
| --- | --- |
| `sources` | For packages that ship built files: the source file to use in the editor build, so its text can be edited. Exact file name, from the root of the repo |

That's the only option. Nothing in the config can turn the editor on.

An editor build needs **both** of these:

| | |
| --- | --- |
| `--mode live-edit` | On its own, the build stops and says what's missing |
| `PROTEUS_EDITOR_BUILD=yes` | On its own, you get your normal build and a warning |

Files for other modes aren't read, such as `.env.production`. Use `.env.live-edit`. The build names any variable that the code reads and that has no value.

It writes, next to your normal output folder:

| | |
| --- | --- |
| `dist-live-edit/` | The build, for the gate only. Its pages end in `.editor`, so that a web server doesn't take them for pages. If your output is `dist/client`, it's `dist-live-edit/client`, with `dist-live-edit/client.manifest.json` |
| `dist-live-edit.manifest.json` | Which source files the marks stand for, and the commit. Never serve it |

It stops, and makes nothing, if: `base` isn't `/`, something turns source maps back on (the plugin turns `build.sourcemap` off), `output.dir` or `output.file` is set, `sources` names a package the app never imports, the plugin is in the config twice, it's a server, library or watch build, Git or the commit can't be read, or `proteus.json` is broken.

## `proteus.json`

Optional, at the root of the repo. The gate reads it from the deployed commit, so an edit can't change its own rules. In local mode it's read from your working folder.

| Key | What it does | If you leave it out |
| --- | --- | --- |
| `looks` | The styles people can pick. A list of `{ "name", "options": [{ "name", "class" }] }`. **Replaces** the built-in list. `[]` turns styles off | Text size, weight, color, alignment, space inside and corners, in Tailwind and shadcn class names |
| `words` | More props and object keys whose strings people see. **Added** to the built-in list. `"-message"` takes one out | `title` `alt` `placeholder` `aria-label` `aria-description` `label` `heading` `header` `subtitle` `description` `caption` `message` `hint` `helperText` `emptyText` `tooltip` `children` |
| `classFunctions` | More functions whose strings are class names. **Added** to the built-in list, with `-` to take one out | `cn` `clsx` `cx` `twMerge` |

- Text between tags always counts as words. Text in `<style>`, `<script>`, `<textarea>`, and in an `<option>` without a `value`, never does.
- Leave out any key your code also compares against, such as `value` or `type`.
- At most one option of each look is on at a time, and only options that your app's CSS has a rule for are offered.
- Any other key is an error.

## Gate commands

`proteus-gate <command> --help` lists every flag.

| Command | What it does |
| --- | --- |
| `local` | Try the editor on this machine only. Nothing can be sent |
| `serve` | Serve the site to everyone and the editor to signed-in people |
| `invite` `people` `remove` | Let someone edit, list who can, and end someone's access at once. `invite --account <id>` names their company account, for a provider that doesn't verify addresses |
| `trace <folder>` | Fails if there's any sign of the editor in a folder that's about to go online, or a script, style or page it can't read |
| `probe` | Asks the live address for pages as an editor and then as a visitor. Fails if a visitor gets anything meant for the editor. `--route /page` adds a page, and `--through http://host:port` asks that server instead of looking the address up |
| `check <base> <head>` | Says what kind of change `head` makes since it parted from `base`, as JSON. Exit code 0 for nothing, words or looks, 2 for anything more, 1 if it can't tell |
| `preview` | Makes a build you already have openable in the locked preview, for two hours |
| `as <email> -- <command>` | Runs a command with the home folder that person's AI agent uses, to sign it in. The limits on agents don't hold here |
| `harnesses` | Lists the coding agents known by name, whether each is on this machine, and how to install it and sign someone in. `--ask ask.json` starts each one in that file as a request would, and says how it went. No model is asked |
| `tools --ask ask.json` | Asks each MCP server in the file behind `tools` what it has, and says what agents are offered, what's left out, and why |
| `tools --ask ask.json --from <agent> [names]` | Lists the MCP servers that `claude`, `codex`, `omp` or `teumi` has on this machine, or those in a file, and copies the ones you name. `--repo` is the project whose own servers count too |

### `local`

| Flag | |
| --- | --- |
| `--repo` | The folder that holds `.git`. Read from the working folder |
| `--editor` | The editor build's folder |
| `--overlay` | `packages/overlay/dist/overlay.js` from Proteus |
| `--data` | A folder for lists and keys. Made if it isn't there |
| `--port` | 4400 unless you say |
| `--errors` | Records what happens on the page, to copy for a coding agent when the app breaks. [What's in it](safety.md#what-a-recorded-error-holds) |
| `--proxy /path=http://host:port` | Pass requests under a path to another server. The path is kept. Repeat it for more |
| `--proxy-body` | The most one of those requests may bring, in MB (1) |
| `--app-csp` | A Content-Security-Policy to send with the app's pages |

### `serve`

The flags above except `--port` and `--errors`, and:

| Flag | |
| --- | --- |
| `--app-origin` `--gate-origin` | The two addresses, with `https://`. They can't be under one domain |
| `--site` | The normal build, for everyone who isn't editing. Without it they get an empty 404 |
| `--listen` | `127.0.0.1:4400` unless you say |
| `--remote` `--branch` | Where changes are sent, `origin` and `main` unless you say |
| `--github owner/name` `--github-token-file` | Opens pull requests there. Without them, Send pushes a branch |
| `--github-api` | Another address for GitHub's API |
| `--oidc-issuer` `--oidc-client` `--oidc-secret-file` | Company accounts in place of links. Register `GATE_ORIGIN/signin/back` with the provider. All three go together |
| `--oidc-claim <name=value>` | Something every company account has to say, such as `hd=example.com`. Text only, and not about the address. Can be given more than once, each about something else |
| `--preview-origin` `--preview-api` `--preview-token-file` `--preview-path` | The locked preview: its address, the GraphQL endpoint it reads from, a read-only token for that, and the path your app uses for GraphQL |
| `--ask` | The file below. Needs previews |

Here `--repo` is read at the commit the editor build was made from, which must be clean.

## `ask.json`

For [requests to an AI agent](serve.md#6-let-people-ask-an-ai-agent-for-more). It names commands to run, so keep it outside the repo.

| Key | What it does | If you leave it out |
| --- | --- | --- |
| `harnesses` | Who can be asked, the usual one first: [names or your own](#harnesses). With more than one, people pick. Required, unless there's an `agent` | |
| `agent` | In place of `harnesses`: one command that starts an agent that speaks the Agent Client Protocol | |
| `tools` | A file with the [MCP servers](#mcp-servers) that agents may use, next to this one | None |
| `errors` | `true` lets editors record an error on the page and send the recording to the agent. [What's in it](safety.md#what-a-recorded-error-holds) | `false` |
| `build` | Makes your **normal** build with the change in it, with no network. Required | |
| `out` | Where that build lands, from the root of the repo. Required | |
| `setup` | Gets a clean copy of the release ready, such as installing packages. Runs once per release and isn't held to any limits | Nothing runs |
| `read` | More folders the agent and the build may read | None |
| `env` | Variables for both. They see none of the gate's own, except `PATH` | None |
| `ports` | TCP ports the agent may connect to | `[443]` |
| `udp` | Lets the agent send UDP anywhere. Only for agents that can't look up names over TCP | `false` |
| `minutes` `megabytes` | Limits for each request | 10 and 4096 |
| `atOnce` | How many run together | 2 |
| `confine` | `false` only if the commands start a container or machine of their own | `true` |

### Harnesses

Known by name are `teumi`, `claude` (Claude Code), `codex` and `omp` (oh-my-pi). The gate finds them on its `PATH`. Anything else that speaks the [Agent Client Protocol](https://agentclientprotocol.com) is a few lines:

```json
"harnesses": ["claude", { "id": "mine", "name": "My agent", "command": ["my-agent", "--acp"] }]
```

| Key | |
| --- | --- |
| `id` | Small letters, digits and hyphens. It's kept with each request, so don't change it later |
| `name` | What people see. The `id` if you leave it out |
| `command` | Starts it. One that is known by name can go without |
| `env` | Variables for this one alone |
| `read` | More folders it may read |

An entry with a known `id` changes how that one is started, such as `{ "id": "codex", "command": ["/opt/codex-acp"] }`.

### MCP servers

The file has the shape that Claude Code, Cursor and others use, and takes one more key, `tools`:

```json
{
  "mcpServers": {
    "errors": { "type": "http", "url": "https://mcp.example.com/mcp", "headers": { "Authorization": "Bearer ${ERRORS_TOKEN}" } },
    "database": { "command": "database-mcp", "args": ["--read-only"], "tools": ["describe_table"] }
  }
}
```

- `tools` names the tools that agents get. Without it, they get the ones that the server marks as only reading (`readOnlyHint`), and no others.
- `${NAME}` is read from the gate's own variables, and `${NAME:-other}` has something to fall back on. One that isn't set stops the gate.
- A server with a `url` needs a key or token in `headers`. Signing in through a browser doesn't work here, nor does the old SSE transport. The `url` starts with `https://`, except on the gate's own machine.
- A server with a `command` runs under the same limits as an agent, in a folder of its own.
- The agent has to be able to use MCP servers over HTTP. All four that are known by name can. `proteus-gate harnesses --ask ask.json` says so if one can't.

## Limits that aren't settings

| | |
| --- | --- |
| Sign-in | A link works once, for 15 minutes. 2 hours on the site, 8 on the gate's page, 30 minutes without work. A new cookie every 5 minutes. With company accounts, 2 hours on both, and 10 minutes to get through the provider's page |
| One change | 2,000 characters |
| One AI request | 2,000 characters asked, 40 files and 512 KB a file changed, 400 programs |
| MCP servers, for one AI request | 200 calls, 8 at once with 64 more waiting, 2 minutes each, and 256 KB an answer |
| A recorded error | What happened last on the page, 120 things at most. 60 of them and about 20 KB go along |
| Previews | Two hours, for the person who asked |
| API requests passed on | 256 at once, 64 for one visitor, 5 minutes each. What a visitor sends has to arrive in 10 seconds, and an answer may be quiet for 30, so let an event stream say something more often |
| Sign-ins with a company account that come to nothing | 10 a minute for one visitor |
| A connection | Ends after 2 minutes without a request, or 2 minutes in which nothing of an answer is taken |
| Lines in the log that strangers can cause | 20 a minute of each kind |
| An agent's home folder | Emptied after a request that leaves more than 2 GB in it, sign-in included |

## The data folder

Nobody but the gate's user can open what's in it. Back it up if people's unsent lists matter to you, and never share it between machines.

| | |
| --- | --- |
| `people.json` | Who can edit, and the company account each belongs to at each provider you've used. It can be a link to a file elsewhere |
| `company` | The provider and client id in use. Changing them signs everyone out |
| `lists/` | Each person's changes, and those of people who were removed |
| `sessions/` `invites/` `epochs/` `key` | Sign-ins. Only hashes of cookies and links are kept |
| `previews/` `ask/` | Previews, agents' home folders, folders for MCP servers that are programs, and copies of the code |
