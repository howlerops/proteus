# Add Proteus to an app

For a Vite 8 and React 19 app that runs only in the browser, with any router or none, in a Git repo. Steps 1 to 4 take about ten minutes, most of it the first build, and nothing can be sent or put online.

You need [Rust through rustup](https://rustup.rs), Node 22.18 or later, and pnpm 10 for Proteus itself. Your app can use any package manager.

On a Mac, `xcode-select --install` gives Rust the compiler it needs. Every pull request to Proteus runs local mode on a Mac with Apple silicon: the build, a change, a reload and an undo, in Chrome's and Safari's engines. Windows isn't tested.

## 1. Build Proteus

Nothing is published yet, so build it from the repo, in a folder next to your app rather than inside it.

```sh
git clone https://github.com/howlerops/proteus && cd proteus
export PROTEUS=$PWD
pnpm install && pnpm build
cargo build -p proteus-gate
(cd packages/vite && pnpm pack)       # makes howlerops-proteus-vite-0.0.0.tgz
```

The commands below use `$PROTEUS`, so stay in this terminal or set it again.

## 2. Add the plugin

In the folder with your app's `vite.config`:

```sh
npm install -D $PROTEUS/packages/vite/howlerops-proteus-vite-0.0.0.tgz
# or: pnpm add -D … / yarn add -D …
```

This writes a path on your machine into `package.json`. That's fine for a trial. Before anyone else installs it, copy the `.tgz` into your repo and point to it there.

```ts
// vite.config.ts
import { live } from '@howlerops/proteus-vite'

export default defineConfig({
  plugins: [live(), /* the plugins you already have */],
})
```

Add one line to the `.gitignore` at the root of the repo:

```
*-live-edit*
```

Two more things, if they apply:

- **A workspace package that ships built files.** Name its source, so its text can be edited too: `live({ sources: { '@acme/notices': 'packages/notices/src/index.ts' } })`. Paths are from the root of the repo.
- **Analytics or error reports.** Switch them off when `import.meta.env.MODE === 'live-edit'`.
- **Variables in `.env.production`.** They aren't read in this mode. Put what the app needs in `.env.live-edit`, with test values. The build names any that are missing.

## 3. Make the editor build

```sh
PROTEUS_EDITOR_BUILD=yes npx vite build --mode live-edit
```

It takes both parts on purpose, so that no single setting or typo can make one. It writes `dist-live-edit` and `dist-live-edit.manifest.json` next to your normal `dist`. Don't put either online yourself.

Check that your normal build is untouched:

```sh
npx vite build
$PROTEUS/target/debug/proteus-gate trace dist     # fails if there is any sign of the editor
```

## 4. Try it on your own machine

From the root of the repo, the folder that holds `.git`:

```sh
$PROTEUS/target/debug/proteus-gate local --repo . \
  --editor dist-live-edit \
  --overlay $PROTEUS/packages/overlay/dist/overlay.js \
  --data /tmp/proteus-data --port 5173
```

- If your app is in a subfolder, `--editor` is that folder's, such as `apps/web/dist-live-edit`. `--repo` stays the root.
- `--port`: use the one your dev server normally has, with that server stopped, so your sign-in provider accepts the address.
- `--proxy /api=http://localhost:4000`: add one for each path your dev server passes on. Point it at test data, never production.

It prints a link that signs you in once. Only this machine can open it, and **nothing can be sent**. Open it, press **Sign in**, **Edit the site** and then **Edit page**, and tap around. Stop it with Ctrl+C, and start it again for a new link.

It reads your working folder. After you change code, make the editor build again **and restart the gate**. When it starts, it warns if the code has changed since the build. It doesn't notice changes to `.env.live-edit`, the Vite config, CSS or `proteus.json`.

**Changes** shows your numbers: labels found, and the middle and slowest time from pressing Change to seeing the new words. If a label is counted as a record by mistake, press **No, it's a label**. **Copy results** copies numbers only, never words or names.

**Errors, if you like.** With `--errors`, the toolbar says when your app breaks. **See what**, then **Copy it**, gives you text for the coding agent you already use on this machine: what led to the error, and the places in the code. It starts no agent itself, and [names and numbers are left out](safety.md#what-a-recorded-error-holds).

## 5. Choose the approved styles

People can only pick styles your app's CSS really has. The built-in list is a few Tailwind and shadcn classes. In a Tailwind 4 app the editor build adds the ones that Tailwind knows; otherwise, and for your own design system, list your classes in a `proteus.json` at the root of the repo:

```json
{
  "looks": [
    {
      "name": "Text size",
      "options": [
        { "name": "Small", "class": "text-sm" },
        { "name": "Large", "class": "text-lg" }
      ]
    }
  ]
}
```

`looks` replaces the built-in list. For which strings count as words, see [`proteus.json`](reference.md#proteusjson). Make the editor build again after changing it.

## Take it out

Stop the gate, uninstall `@howlerops/proteus-vite`, and remove `live()` from the config and the line from `.gitignore`. Then delete `dist-live-edit`, `dist-live-edit.manifest.json`, `.env.live-edit` if you made one, and `/tmp/proteus-data`.

## Next

- [Run it for a team](serve.md), once you've read [Safety](safety.md).
- Something off? See [Troubleshooting](troubleshooting.md).
