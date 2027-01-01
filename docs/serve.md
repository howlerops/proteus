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
- The gate speaks plain HTTP on `127.0.0.1:4400`. Put your usual front server in front, for https.

**For each later release,** replace both folders and the manifest on the gate's machine, then restart the gate. It fetches the new commit itself. Until the restart, visitors get the new site. An editor who opens a page is told that the editor isn't ready for it yet, and a page that was already open keeps working. Their lists are kept.

If the gate can't use the new editor build, it stops and says why, and then visitors get nothing from it either. Keep the last release's folders, so that you can start with those again.

## 3. Your front server or CDN

Send both addresses to the gate. Whatever sits in between must:

- pass on cookies, `Host` and the `Sec-Fetch-*` headers,
- never keep an answer marked `no-store`, whatever its other rules say,
- add the visitor's address to `X-Forwarded-For`, so that one visitor with slow requests can't hold up the rest.

Then check, and check again after every change there:

```sh
proteus-gate probe --data /var/lib/proteus --app-origin https://app.example.com
```

It asks for pages as an editor and then as a visitor, and fails if the visitor gets anything meant for the editor. Add `--route /customers` for pages with rules of their own, and `--through http://127.0.0.1:4400` to ask the gate itself before the address works. Run this, and the commands in step 4, on the gate's machine, since they need its data folder.

For an uptime check, ask for `/`. Other pages only answer requests that accept `text/html`, as a browser's do.

## 4. Let people in

```sh
proteus-gate invite --data /var/lib/proteus --gate-origin https://proteus.example.net --name "Ana" ana@example.com
proteus-gate people --data /var/lib/proteus
proteus-gate remove --data /var/lib/proteus ana@example.com
```

`invite` prints a link that works once, for 15 minutes. People stay signed in for 2 hours on the site and 8 on the gate's page, or until 30 minutes pass without work. After 2 hours on the site, pressing **Edit the site** on the gate's page is enough. After the rest, they need a new link. `remove` ends their access at once, on every device.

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
- an agent that speaks the [Agent Client Protocol](https://agentclientprotocol.com).

Add to `serve`:

```sh
  --preview-origin https://preview.example.org \
  --preview-api https://api.example.com/graphql --preview-token-file /run/secrets/preview \
  --ask ask.json
```

```json
{
  "agent": ["my-agent", "--acp"],
  "setup": ["pnpm", "install", "--frozen-lockfile"],
  "build": ["pnpm", "--filter", "web", "build"],
  "out": "apps/web/dist",
  "read": ["/usr/local/lib/node_modules"]
}
```

Every setting is in the [reference](reference.md#askjson). Each person uses their own agent sign-in. Run its sign-in command once for each of them, in the home folder the gate keeps for them:

```sh
proteus-gate as --data /var/lib/proteus ana@example.com -- my-agent login
```

If the gate runs under systemd, give its unit `Delegate=yes`. The kernel then holds each agent to its memory. Without it, memory is checked ten times a second, and a request can go over by about 2 GB in between.

People see results only in Chrome or Edge 152 or later, on a computer or an Android phone. Edge uses the same engine and hasn't been tried. Other browsers can't lock a preview tightly enough.
