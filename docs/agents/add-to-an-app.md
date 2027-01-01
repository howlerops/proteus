# Add Proteus to an app: a guide for coding agents

Follow this to set Proteus up in someone's Vite and React app, on their machine, for a trial. Work in order, and don't go on until a step's check passes. The person's guide is [install.md](../install.md).

## Hard stops

Stop and ask the person if a step would need any of these. Don't work around them.

- **Local mode only, with test data.** Never run `proteus-gate serve`, and never point anything at production data, tokens or addresses. Running it for a team is a person's decision, with [serve.md](../serve.md).
- **Never put the editor build online.** Don't add `PROTEUS_EDITOR_BUILD` or `--mode live-edit` to a pipeline, a deploy script, a Dockerfile or a shared `.env`. Don't copy `dist-live-edit` into a folder that's deployed.
- **Never loosen the access rules.** Don't patch Proteus, remove a check, rename the switches, or make the gate listen on a public address.
- **Don't commit, push or open a pull request** unless the person asked. Leave your changes uncommitted.
- **Don't install system software.** If Rust, Node or pnpm is missing or too old, say which and let the person install it. Rustup downloads the version of Rust that Proteus names by itself, in step 1, so tell them that first.
- **Nothing private goes into an issue or anywhere public.** If you find a bug in Proteus, tell the person and let them report it.

## 0. Does it fit?

Run from the root of the app's repo:

```sh
git rev-parse --show-toplevel && git log -1 --oneline
git status --short                                    # keep this, to compare with at the end
node --version && rustup show && pnpm --version
```

Find the app's folder, the one with `vite.config.*`. Call it APP, and the root of the repo ROOT. They may be the same. Then read its `package.json` and Vite config.

| Needs | If not |
| --- | --- |
| Vite 8 and React 19 | Stop. Tell the person the versions you found |
| Runs only in the browser: no TanStack Start, no server rendering | Stop |
| `base` is `/` or not set | Stop, unless only the files come from elsewhere. Then set `base` to `/` for the mode `live-edit` only |
| A normal build works. Use the repo's own build script, which may build its workspace packages first | Fix nothing. Tell the person |
| Linux or macOS. Local mode is tested on both, on a Mac with Apple silicon. Windows isn't tested | Tell the person before you go on |
| On a Mac, `xcode-select -p` prints a folder | Ask the person to run `xcode-select --install` |
| Node 22.18 or later, Rust through rustup, pnpm 10 | Ask the person to install what's missing |

**Check:** you can state ROOT, APP, the output folder, the package manager, what the dev server proxies, and every variable the app reads:

```sh
grep -rhoE 'import\.meta\.env\.\w+' APP/src | sort -u; ls APP/.env*
```

Before you change anything, keep a copy of the normal build to compare with later. Put it outside the repo, in a new folder. If that one exists, pick another name and use it in every command below:

```sh
mkdir /tmp/proteus-trial && cp -r APP/dist /tmp/proteus-trial/before
```

## 1. Build Proteus

In a folder outside ROOT:

```sh
git clone https://github.com/howlerops/proteus && cd proteus
pnpm install && pnpm build
cargo build -p proteus-gate
(cd packages/vite && pnpm pack)
```

Call this folder PROTEUS. The Rust build takes a few minutes the first time.

**Check:** these three exist: `PROTEUS/target/debug/proteus-gate`, `PROTEUS/packages/overlay/dist/overlay.js`, `PROTEUS/packages/vite/howlerops-proteus-vite-0.0.0.tgz`.

## 2. Add the plugin

1. In APP, with the app's own package manager: `npm install -D PROTEUS/packages/vite/howlerops-proteus-vite-0.0.0.tgz` (or `pnpm add -D`, `yarn add -D`).
2. In the Vite config, add `import { live } from '@howlerops/proteus-vite'` and put `live()` first in `plugins`. Change nothing else.
3. Add the line `*-live-edit*` to `ROOT/.gitignore`.

Tell the person that `package.json` now points to a file on this machine, which is fine for a trial and has to change before anyone else installs it.

### Workspace packages that ship built files

Text in these can't be edited until the editor build uses their source. To find them, run this in the folder of each workspace package that the app imports:

```sh
node -p "const p=require('./package.json');JSON.stringify({name:p.name,main:p.main,module:p.module,exports:p.exports},null,1)"
```

If its entry points into `dist`, `build` or `lib`, and the source is in the repo, add it. Use the exact source file, from ROOT:

```ts
live({ sources: { '@acme/notices': 'packages/notices/src/index.ts' } })
```

Packages whose entry is already a source file need nothing. Leave out packages with no text in them.

**Check:** the normal build is the same as before.

```sh
npx vite build                       # in APP
diff -rq dist /tmp/proteus-trial/before && echo same
PROTEUS/target/debug/proteus-gate trace dist && echo clean
```

If `diff` shows something, build twice without the plugin first. Some apps put a date or a commit in their build. Anything else is a bug in Proteus: stop and tell the person.

### Analytics

If the app starts analytics or error reporting, it would start here too and may send to production. Show the person where. Before step 4, either it's skipped when `import.meta.env.MODE === 'live-edit'`, or they've said that it's fine. That line changes the normal build too, so add it only after the check above.

## 3. Make the editor build

In APP:

```sh
PROTEUS_EDITOR_BUILD=yes npx vite build --mode live-edit
```

**Read what it prints.** `the code reads VITE_… and this build has no value for it` means the app may open as a blank page, because files such as `.env.production` aren't read in this mode. Ask the person for test values and put them in `APP/.env.live-edit`. Never copy them from `.env.production`.

If it stops, the message says why. See [Troubleshooting](../troubleshooting.md#making-the-editor-build).

**Check:** `dist-live-edit/index.html.editor` and `dist-live-edit.manifest.json` exist next to `dist`, `git status` shows neither, and no missing variable was named. Then look at the list of files:

```sh
node -p "JSON.parse(require('fs').readFileSync('dist-live-edit.manifest.json','utf8')).files.join('\n')"
```

Each workspace package with text in it must be there under its **source** folder, such as `packages/notices/src/…`. One with text in it that's there under `dist/` needs a line in `sources`.

## 4. Start local mode

Start the app's test API first, the one the dev server passes requests on to, and remember its process id. Then, in ROOT, with the dev server's usual port and that server stopped:

```sh
PROTEUS/target/debug/proteus-gate local --repo . \
  --editor APP/dist-live-edit \
  --overlay PROTEUS/packages/overlay/dist/overlay.js \
  --data /tmp/proteus-trial/data --port 5173
```

Add `--proxy /path=http://host:port` for each proxy in the dev server's config, pointing at the same **test** server. If the config points at production, stop and ask.

Run it in the background, and remember its process id so that you can stop it. It prints a sign-in link last. The link works once, so give it to the person and don't open it yourself.

**Check:** the output has the link and no warning that the code has changed. Without the link, nobody gets anything, and each proxied path answers as the API itself does:

```sh
curl -s -o /dev/null -w '%{http_code}\n' http://localhost:5173/        # 404. 000 means that the gate isn't running
curl -s -o /dev/null -w '%{http_code}\n' http://localhost:5173/graphql  # your own proxied path: the same as asking the API. 502 means that the API isn't running
```

## 5. Hand over

Tell the person, in plain words:

- the link, which works once and for 15 minutes, and to press **Sign in**, **Edit the site** and **Edit page**,
- that nothing can be sent and only this machine can open it,
- what to try: a heading, a button, a menu item, a table header, something from a record, and something in each workspace package,
- that **Changes** counts the labels found, and **Copy results** copies numbers only,
- that a tap on a link selects it, and **Go to this page** follows it,
- how to start it again, for a new link or after the code changes: the exact commands from steps 3 and 4, with the one for the test API, and the process ids to stop,
- what you changed: the dev dependency and the lockfile, the line in the Vite config, the line in `.gitignore`, and any `sources`, `.env.live-edit` or analytics line,
- what you couldn't check, such as how it looks in a browser.

If styles matter to them, offer to list the app's own classes in [`proteus.json`](../reference.md#proteusjson), then repeat steps 3 and 4.

## 6. Undo

To take it out: stop the gate and the test API by their process ids, remove the package, and take out the lines in the Vite config, `.gitignore` and the analytics code. If `package.json` and the lockfile had no changes of the person's own in step 0, `git checkout --` them, since removing a package can leave them formatted differently. Delete `dist-live-edit`, `dist-live-edit.manifest.json`, and the `.env.live-edit` you made.

**Check:** `git status` shows what it did before you started, and a normal build gives the same files as in `/tmp/proteus-trial/before`. Then delete `/tmp/proteus-trial`.
