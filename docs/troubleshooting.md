# Troubleshooting

## Making the editor build

| You see | Do this |
| --- | --- |
| `mode "live-edit" makes the editor build … set PROTEUS_EDITOR_BUILD=yes as well` | Put `PROTEUS_EDITOR_BUILD=yes` in front of the command |
| There's no `dist-live-edit` folder | The mode is missing or misspelled. It's `--mode live-edit` |
| `"base" is …` | The app must sit at the top of its address. If only its files come from elsewhere, set `base` to `/` when the mode is `live-edit` |
| `the code reads VITE_… and this build has no value for it` | The app may open as a blank page. Put test values in `.env.live-edit`, next to the other `.env` files |
| `"sources" names …, and nothing in this app imports it` | The package's name is misspelled, or this app doesn't use it |
| `something wrote … into it` | Another plugin adds a page or a source map. Leave that plugin out when the mode is `live-edit` |
| `this app's CSS has no rule for …` | Those styles won't be offered. [List your own](install.md#5-choose-the-approved-styles) |
| Your normal build changed, or Git wants to commit the editor build | Add `*-live-edit*` to the root `.gitignore`. If it was committed before, also run `git rm -r --cached` on it |

## Starting the gate

| You see | Do this |
| --- | --- |
| `it isn't there. Make the editor build first` | Point `--editor` at the folder, from where you run the command |
| `the source of this editor build isn't in --repo …` | `--repo` is the folder that holds `.git`, not the app's own |
| `The code has changed since this editor build was made` | Make the editor build again |
| `this editor build needs a different version of the gate`, or one about counting | Build the plugin, the gate and the toolbar from the same version of Proteus, then make the editor build again |
| `the editor build was made from uncommitted code` | `serve` needs a build from a clean commit. Local mode doesn't |
| `the editor build's commit isn't in this clone, or on …` | Push the release's commit to that branch, or check `--remote` and `--branch`. The gate fetches it by itself |
| `The editor build was replaced while the gate was running` | Restart the gate |
| An address is refused | The app, the gate and previews need unrelated domains, with `https://` |
| `programs can't be confined` or `It needs Linux 6.12` | AI requests need a newer kernel with Landlock on. The rest works without it |
| `… isn't on this machine: there's no … on the PATH` | Install that agent with the command it names, or give the harness a `command`. Look at the `PATH` the gate itself runs with |
| `it uses the variable …, which isn't set where the gate runs` | An MCP server in the file behind `tools` needs it. Set it for the gate |

## On the page

| You see | What it means |
| --- | --- |
| The page is the normal site, with no toolbar | You aren't signed in, or the sign-in ran out |
| An empty page (404) in local mode | The same. Start the gate again for a new link. Local mode has no normal site |
| A blank page, signed in | The app didn't start. The browser's console says why. Often a variable is missing: see [Making the editor build](#making-the-editor-build) |
| "The site was just updated" | The editor build was replaced. Restart the gate |
| "That didn't go through" after Send | Nothing is lost. The gate's log has the reason, after `send failed:` |
| "Nothing here", after signing in with a company account | The account isn't on the list, or the gate can't be sure whose it is. The log says which, after `was refused:` |
| "That didn't work. Try again", on the sign-in page | The provider couldn't be reached, its answer wasn't right, or it took more than 10 minutes. The log says which |
| "Nothing here" | The link was used, is older than 15 minutes, or you were signed out. Ask for a new one |
| "This comes from your records" | The text isn't in the code. It's data from your API |
| "This is in the code, but not where I can change it" | Code puts it together, or it's under a key that isn't on the list of [`words`](reference.md#proteusjson) |
| "More than one place could set these words" | Two strings fit, so nothing is guessed. A developer can change it |
| A change is in the list but not on the page | It shows after the next build. See the limits in the [README](../README.md#limits) |
| "This now says … on the site" | Someone changed the same words in a newer release. Pick one |
| The app's own calls fail in local mode | Add a `--proxy` for that path, with `http://` in front of the address |
| Signing in to your own app fails in local mode | Use the port your sign-in provider knows, with `--port` |

## AI requests

People see one plain sentence. The gate's log has the reason, with the build's last lines. "Your AI account needs signing in again" means running [`proteus-gate as`](reference.md#gate-commands) for that person. So does "Your AI agent didn't start", most of the time, because some agents stop when nobody is signed in. `proteus-gate harnesses --ask ask.json` shows whether it starts at all.

If an agent does without your MCP servers, run `proteus-gate tools --ask ask.json`. It asks each of them what it has, and says why a tool is left out. `it turned down the sign-in` means that the server wants a key or token in `headers`. `held something that looks like a sign-in from its settings` means that an answer was kept back because one of the server's settings was in it. If that setting is no secret, write it into the file rather than taking it from a variable.

"Something went wrong on this page" is about your app, not about Proteus. It shows only to editors, for an error, a request without an answer, a status of 500 or more, or an error in a GraphQL answer.

"Look at it first" means the result hasn't been opened with **Try it**. If the browser can't show it, as on an iPhone, open the editor in Chrome or Edge on a computer or an Android phone. The request is in the list there too.

## Still stuck

Open an issue with the command, the message, and your versions of Vite, React and Node. Leave out anything private. For a security problem, see [Reporting a problem](safety.md#reporting-a-problem).
