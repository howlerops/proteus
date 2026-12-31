# Add Proteus to an app

For an existing Vite 8 and React 19 app that runs only in the browser, with or without TanStack Router. Nothing is published yet, so you build it from this repo.

## 1. Build Proteus

```sh
git clone https://github.com/howlerops/proteus && cd proteus
pnpm install && pnpm build
cargo build --release -p proteus-gate
(cd packages/vite && pnpm pack)       # makes howlerops-proteus-vite-0.0.0.tgz
```

## 2. Add the plugin

In your app:

```sh
pnpm add -D /path/to/proteus/packages/vite/howlerops-proteus-vite-0.0.0.tgz
```

```ts
// vite.config.ts
import { live } from '@howlerops/proteus-vite'

export default defineConfig({
  plugins: [live(), tanstackRouter({ target: 'react', autoCodeSplitting: true }), react(), tailwindcss()],
})
```

Put `live()` first. It does nothing except in the editor build below.

If a workspace package ships built files, name its source so its text can be edited too. Paths are from the repo root:

```ts
live({ sources: { '@acme/notices': 'packages/notices/src/index.ts' } })
```

If your app sends analytics or error reports, switch them off when `import.meta.env.MODE === 'live-edit'`.

## 3. Build it

```sh
PROTEUS_EDITOR_BUILD=yes vite build --mode live-edit
```

Both parts are needed, so no single typo or setting can make one. This writes `dist-live-edit`, and `dist-live-edit.manifest.json` beside it, never inside the folder your normal build goes to. Don't put either online yourself.

Then add a check to the pipeline that builds your normal site, before anything is uploaded:

```sh
proteus-gate trace dist        # fails if there is any sign of the editor
```

## 4. Try it on your own machine

```sh
proteus-gate local --repo . --editor apps/web/dist-live-edit \
  --overlay /path/to/proteus/packages/overlay/dist/overlay.js \
  --data /tmp/proteus --port 5173 \
  --proxy /graphql=http://localhost:4000
```

- It prints a link that signs you in once. Only this machine can open it, and **nothing can be sent**.
- Use the port your app normally runs on, so your sign-in provider accepts the address.
- Add a `--proxy` for each path your dev server passes on. Point it at test data, never production.
- It reads your working folder, so build again after you change code.

Open the link, press **Sign in**, **Edit the site** and then **Edit page**, and tap around. **Changes** shows your numbers so far: labels found, and the middle and slowest time from pressing Change to seeing the new words. If a label is shown as a record by mistake, press **No, it's a label** so it counts as missed. **Copy results** copies numbers only, never words or names.

## 5. Choose the approved styles

The defaults are common Tailwind classes. To use your own, add `proteus.json` at the root of the repo:

```json
{
  "looks": [
    { "name": "Text size", "options": [{ "name": "Small", "class": "text-sm" }, { "name": "Large", "class": "text-lg" }] }
  ],
  "words": ["title", "label", "placeholder", "description", "emptyText"],
  "classFunctions": ["cn", "clsx"]
}
```

`words` are the props and object keys whose strings people see. Leave out any your code also compares against, such as `value` or `type`. The gate reads this file from the deployed commit, so an edit can't change its own rules.

## 6. Serve it to a team

This part is new and hasn't been through a security review. Read [Safety](safety.md) first.

```sh
proteus-gate serve --repo /srv/app.git --editor dist-live-edit --site dist \
  --overlay overlay.js --data /var/lib/proteus \
  --app-origin https://app.example.com --gate-origin https://proteus.example.net \
  --github owner/repo --github-token-file /run/secrets/github
```

- `--repo` is a clone the gate can fetch from and push branches to. It never runs anything in it.
- The two addresses must be under two different domains, so the app's page can't act as the gate. It won't start otherwise.
- Whatever sits in front must pass on cookies, `Host` and the `Sec-Fetch-*` headers, and must not keep answers marked `no-store`. Check with `proteus-gate probe --data … --app-origin https://app.example.com`, after every change there. Name pages that have rules of their own with `--route /customers`.
- `proteus-gate invite --data … --gate-origin … --name "Ana" ana@example.com` prints a sign-in link. `proteus-gate remove --data … ana@example.com` ends their access at once, on every device, and `proteus-gate people --data …` says who is left.
- In a pipeline, `proteus-gate check <base> <head>` passes only if the change is words and approved styles. Run it from trusted code, not from the branch being checked.

## 7. Let people ask for bigger changes

Optional, and newer still. It needs Linux 6.12 or later on the gate's machine, a third domain, and any agent that speaks the [Agent Client Protocol](https://agentclientprotocol.com). Read [Requests to an AI agent](safety.md#requests-to-an-ai-agent) first.

```sh
proteus-gate serve … \
  --preview-origin https://preview.example.org \
  --preview-api https://api.example.com/graphql --preview-token-file /run/secrets/preview \
  --ask ask.json
```

The preview token should only be able to read, and only data every editor may see.

```json
{
  "agent": ["my-agent", "--acp"],
  "setup": ["pnpm", "install", "--frozen-lockfile"],
  "build": ["pnpm", "--filter", "web", "build"],
  "out": "apps/web/dist",
  "read": ["/usr/local/lib/node_modules"]
}
```

- `agent` starts the agent. It works in a copy of the code and sees none of the gate's variables.
- `setup` runs once per release in a clean copy of the main branch, and isn't held to anything.
- `build` makes your **normal** build with the change in it, with no network. `out` is where that lands, from the repo's root.
- `read` lists more folders the agent and the build may read. `env` sets variables for both. `ports` is where the agent may connect (`[443]` unless you say). `minutes`, `megabytes` and `atOnce` limit time, memory and how many run together (10, 4096 and 2).
- Names are looked up over TCP. An agent that can't do that, as some built without the system's own library can't, needs `"udp": true`, which lets it send UDP anywhere.

Each person uses their own agent sign-in. Run its sign-in command once for each of them, in the home folder the gate keeps for them:

```sh
proteus-gate as --data /var/lib/proteus ana@example.com -- my-agent login
```
