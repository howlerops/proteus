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

Put `live()` first. It does nothing except in `vite build --mode live-edit`.

If a workspace package ships built files, name its source so its text can be edited too. Paths are from the repo root:

```ts
live({ sources: { '@acme/notices': 'packages/notices/src/index.ts' } })
```

If your app sends analytics or error reports, switch them off when `import.meta.env.MODE === 'live-edit'`.

## 3. Build it

```sh
vite build --mode live-edit
```

This writes `dist-live-edit`, and `dist-live-edit.manifest.json` beside it. The manifest lists source paths, so never serve it. Your normal build is untouched: compare a hash of every file with and without the plugin if you want to be sure.

## 4. Try it on your own machine

```sh
proteus-gate local --repo . --editor apps/web/dist-live-edit \
  --overlay /path/to/proteus/packages/overlay/dist/overlay.js \
  --data /tmp/proteus --port 5173 \
  --proxy /graphql=http://localhost:4000
```

- Only this machine can open it, there is no sign-in, and **nothing can be sent**.
- Use the port your app normally runs on, so your sign-in provider accepts the address.
- Add a `--proxy` for each path your dev server passes on. Point it at test data, never production.
- It reads your working folder, so build again after you change code.

Open the app, press **Edit page** and tap around. **Changes** shows your numbers so far: labels found, and the middle and slowest time from pressing Change to seeing the new words. If a label is shown as a record by mistake, press **No, it's a label** so it counts as missed. **Copy results** copies numbers only, never words or names.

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

- `--repo` is a clone the gate can fetch from and push branches to. It never checks files out or runs anything in it.
- The two addresses must be different sites, not two names under one domain, so the app's page can't act as the gate.
- `proteus-gate invite --data … --gate-origin … --name "Ana" ana@example.com` prints a sign-in link. `proteus-gate remove` ends someone's access at once.
- In a pipeline, `proteus-gate check <base> <head>` passes only if the change is words and approved styles. Run it from trusted code, not from the branch being checked.
