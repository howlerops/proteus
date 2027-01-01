# Run Proteus for a team

This part is new and hasn't been through an outside security review. Read [Safety](safety.md) first, and start with a staging copy of your app.

You need a Linux machine that can reach your Git host, and two addresses under two unrelated domains: your app's, such as `https://app.example.com`, and one for the gate, such as `https://proteus.example.net`. On the gate's own address people sign in and press Send, and no script on your app's page can reach it.

## 1. In your pipeline

Build the gate once, with `cargo build --release -p proteus-gate`, and put `proteus-gate` where both your pipeline and the gate's machine can run it. The toolbar is `packages/overlay/dist/overlay.js`. Keep the plugin, the gate and the toolbar on the same version of Proteus: the gate refuses an editor build that counts elements differently.

For each release, make both builds from the same commit:

```sh
npx vite build
proteus-gate trace dist                                       # stops the release on any sign of the editor
PROTEUS_EDITOR_BUILD=yes npx vite build --mode live-edit
```

Put `dist` online as you do now. Copy `dist-live-edit` and `dist-live-edit.manifest.json` to the gate's machine, and nowhere else. Set `PROTEUS_EDITOR_BUILD` only for that one command.

Variables in `.env.production` aren't read in the mode `live-edit`. Put what the app needs in `.env.live-edit`. The build names any that are missing.

## 2. Start the gate

```sh
git clone --bare https://github.com/owner/repo /srv/app.git

proteus-gate serve --repo /srv/app.git --editor dist-live-edit --site dist \
  --overlay overlay.js --data /var/lib/proteus \
  --app-origin https://app.example.com --gate-origin https://proteus.example.net \
  --github owner/repo --github-token-file /run/secrets/github
```

- `--repo` is a clone the gate can fetch from and push branches to, with Git's own sign-in on that machine, such as a deploy key that may write. It never runs anything in it.
- The GitHub token only opens the pull requests. Limit it to that repo and to pull requests. Without `--github`, Send pushes a branch and names it.
- `--site` is the normal build, for everyone who isn't editing. Add `--proxy` for each path that goes to your API.
- The gate speaks plain HTTP on `127.0.0.1:4400`. Put your usual front server in front, for https, and let nobody reach that port in another way. The gate has limits on connections, but keeping out a flood of them is the front server's job.

**For each later release,** replace both folders and the manifest on the gate's machine, then restart the gate. It fetches the new commit itself. Until the restart, visitors get the new site. An editor who opens a page is told that the editor isn't ready for it yet, and a page that was already open keeps working. Their lists are kept.

If the gate can't use the new editor build, it stops and says why, and then visitors get nothing from it either. Keep the last release's folders, so that you can start with those again.

## 3. Your front server or CDN

Send both addresses to the gate. Whatever sits in between must:

- pass on cookies, `Host` and the `Sec-Fetch-*` headers,
- never keep an answer marked `no-store`, whatever its other rules say,
- write the visitor's address at the end of `X-Forwarded-For`, so that one visitor can't hold up the rest, or keep others from signing in,
- stop using a connection to the gate that has been quiet for 2 minutes, because the gate closes it then. Most do so sooner.

Then check, and check again after every change there:

```sh
proteus-gate probe --data /var/lib/proteus --app-origin https://app.example.com
```

It asks for pages as an editor and then as a visitor, and fails if the visitor gets anything meant for the editor. Add `--route /customers` for pages with rules of their own, and `--through http://127.0.0.1:4400` to ask the gate itself before the address works. Run this, and the commands in step 4, on the gate's machine, since they need its data folder.

For an uptime check, ask for `/`. Other pages only answer requests that accept `text/html`, as a browser's do.

## 4. Let people in

People get in only if they're on the gate's list. There are two ways to prove who they are, and a gate uses one of them.

**With their company account.** Pick this if your company has a provider that speaks OpenID Connect, as most do. At the provider, register a web app with one address to send people back to, `https://proteus.example.net/signin/back`, and add this to `serve`:

```sh
  --oidc-issuer https://login.example.com \
  --oidc-client the-client-id --oidc-secret-file /run/secrets/oidc
```

The issuer is the address your provider gives for itself. People then go to the gate's own address and press **Sign in**. Links no longer work.

- **The list still decides.** A company account opens nothing by itself. `invite` adds someone by email address, and prints no link.
- **The provider has to say that it verified the address** (`email_verified`). If yours doesn't, which is how some big ones are set up, the gate refuses, and its log names the account. If you know whose it is, run `invite` again with `--account` and that id.
- **The first sign-in ties someone to their account.** If the address later passes to somebody else, that person isn't let in. To move someone to a new account, `remove` and `invite` them, which starts them with an empty list. A change of provider starts this over for everyone, and the gate says so when it starts.
- **Keep the same client id.** Another one signs everyone out. Some providers, Microsoft's among them, also give everyone a new account id for each client, so each person would have to be removed and invited again.
- **Use a provider, or a part of one, that only your company has.** If people from outside can have accounts there too, as with Google, add `--oidc-claim` with something only your company's accounts say, such as `--oidc-claim hd=example.com`. Otherwise an outsider who once had someone's address could sign in before they do. If you add it later, `remove` and `invite` whoever was tied to a wrong account.
- **Closing a company account** ends editing within 2 hours, which is how long a sign-in lasts. `remove` ends it at once.

**With a link.** The gate prints one for each person, and you send it to them. Good for a trial, or without a provider. Everyone needs a new one each time theirs runs out.

```sh
proteus-gate invite --data /var/lib/proteus --gate-origin https://proteus.example.net --name "Ana" ana@example.com
proteus-gate people --data /var/lib/proteus
proteus-gate remove --data /var/lib/proteus ana@example.com
```

Without company accounts, `invite` prints a link that works once, for 15 minutes. People stay signed in for 2 hours on the site and 8 on the gate's page, or until 30 minutes pass without work. After 2 hours on the site, pressing **Edit the site** on the gate's page is enough. After the rest, they need a new link. With company accounts both last 2 hours, and **Sign in** on the gate's page starts them again. `remove` ends their access at once, on every device. It also deletes their AI agent's sign-in. Their unsent changes stay in the data folder, but nobody gets them back, not even the same person invited again.

The list is `people.json` in the data folder. If you edit it by hand and something is wrong with it, nobody can edit, and every command says so and changes nothing until it's right again. Add people with `invite`, not by hand: someone who was typed in can't edit until they're invited.

One gate at a time can run on a data folder. Give a staging gate its own.

## 5. Check pull requests

In the pipeline that runs on pull requests, this passes only if a change is words and approved styles:

```sh
proteus-gate check origin/main HEAD
```

It prints `{"level": …, "why": …}` and ends with 0 for `none`, `words` or `looks`, 2 for `code`, and 1 if it can't tell. It needs the full history (`fetch-depth: 0` in GitHub's checkout action). Run it from your main branch's setup, not from the branch being checked. It looks at what changed, not at who wrote it, so an AI's change passes too if it's only words. Whether a typo fix may merge without a person is for you to decide.

## 6. Let people ask an AI agent for more

Optional, and newer still. Read [Requests to an AI agent](safety.md#requests-to-an-ai-agent) first. It needs:

- Linux 6.12 or later on the gate's machine, with Landlock and seccomp,
- a third address, under a third unrelated domain, for previews,
- a GraphQL API, and a token for it that can only read, and only data every editor may see,
- a coding agent: Teumi, Claude Code, Codex, oh-my-pi, or any other that speaks the [Agent Client Protocol](https://agentclientprotocol.com). `proteus-gate harnesses` says which of these are on the machine, and how to install the rest.

Add to `serve`:

```sh
  --preview-origin https://preview.example.org \
  --preview-api https://api.example.com/graphql --preview-token-file /run/secrets/preview \
  --ask ask.json
```

```json
{
  "harnesses": ["teumi", "claude"],
  "setup": ["pnpm", "install", "--frozen-lockfile"],
  "build": ["pnpm", "--filter", "web", "build"],
  "out": "apps/web/dist"
}
```

With more than one, people pick who does it. Every setting is in the [reference](reference.md#askjson). Try them before you start the gate. This starts each one under its limits, and asks no model for anything:

```sh
proteus-gate harnesses --ask ask.json
```

Each person uses their own agent sign-in. Run its sign-in command once for each of them, in the home folder the gate keeps for them. `proteus-gate harnesses` prints the command for each agent:

```sh
proteus-gate as --data /var/lib/proteus ana@example.com -- teumi auth login
```

If the gate runs under systemd, give its unit `Delegate=yes`. The kernel then holds each agent to its memory. Without it, memory is checked ten times a second, and a request can go over by about 2 GB in between.

People have to look at a result before they can add it to their changes, and that works only in Chrome or Edge 152 or later, on a computer or an Android phone. On an iPhone, they can ask but not add, and the toolbar tells them so. Edge uses the same engine and hasn't been tried. Other browsers can't lock a preview tightly enough.

### Errors on the page

When the app breaks for an editor, the toolbar says so, and **Get it fixed** asks the agent for a fix. What goes along is what led to the error: what was pressed, which requests were made and how they ended, the log, and the components involved. Names, numbers and other values are left out, and people can see the exact text before they send it. Nothing is sent before they press the button. Read [what a recorded error holds](safety.md#what-a-recorded-error-holds), and start the gate with `--no-errors` if you don't want this. Without an AI agent, people can still copy the text for a developer.

The fix is a request like any other: they try it in the preview, add it to their list and send it. **Copy it for a developer** gives the same text with the places in the code, for an agent of your own.

### Tools for the agent

An agent that fixes errors does better if it can look at your logs or your error tracker. Name a file in `ask.json`, `"tools": "tools.json"`, and list [MCP servers](reference.md#mcp-servers) in it. If you have them set up in a coding agent on that machine, copy them over:

```sh
proteus-gate tools --ask ask.json --from claude            # what's there
proteus-gate tools --ask ask.json --from claude errors     # copies that one
proteus-gate tools --ask ask.json                          # what agents will be offered
```

Agents get only tools that read, unless you name others. Everyone's agent uses the same servers with the same sign-in, so give them one that may see no more than every editor may. [Safety](safety.md#requests-to-an-ai-agent) says what that leaves open.
