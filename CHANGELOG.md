# Changelog

Nothing has been released or published. This lists what's on the main branch.

## Unreleased

### Added
- Errors on the page: the toolbar tells editors, and asks an AI agent for a fix with what led to it, without names, numbers or other values. Nothing is sent before they press the button. In local mode they copy it for an agent of their own. `--no-errors` turns it off.
- `harnesses` in `ask.json`: Teumi, Claude Code, Codex and oh-my-pi by name, or any other agent that speaks the Agent Client Protocol. With more than one, people pick. `proteus-gate harnesses` tries them.
- MCP servers for AI agents, through the gate, with only the tools that were allowed. `proteus-gate tools` shows them, and copies them from a local agent.
- "Go to this page", to follow a link while editing.
- "Nearly, but…", to ask an AI agent to go on from its last result.
- A result of an AI agent can be added to the list only after it was looked at.
- Sign-in with a company account, by OpenID Connect, for people on the list.
- Local mode is tested on macOS.
- An editor build of an app in a linked folder, such as `/tmp` on a Mac, is no longer empty.
- The MIT license, and the notices of the packages that Proteus is built from.
- Word and style edits on the running app, a private list of changes, undo, before and after, and Send as one pull request.
- The gate: named people, one-time sign-in links, short sign-ins that renew while someone works, and the editor build for them only.
- `proteus-gate local`, to try it on one machine with nothing sent.
- `trace`, `probe` and `check`, for pipelines and front servers.
- Requests to an AI agent over the Agent Client Protocol, held to a copy of the code, with the result in a locked preview.
- "Words on this page", to choose text without a mouse.
- "Take back", for a change that was sent and never went live.
- Guides for coding agents.

### Changed
- People's lists are kept by who they are on the list, not by their address alone, so a list made by an earlier version isn't picked up.
- `proteus-gate remove` also deletes that person's AI agent sign-in and results.
- Only one gate can run on a data folder.
- Someone typed into `people.json` by hand can't edit until they're invited.
- The editor on the site closes when the sign-in on the gate's page runs out, also with links.

### Fixed after eight separate reviews
- Someone with a copied cookie could stay in the editor after its owner signed out, if they pressed the button at the same moment.
- Someone invited with an address that was another person's before got that person's list and AI agent sign-in.
- A slip in `people.json` and then `invite` wiped the list, and **Sign out** did nothing. With a full disk, nobody could be removed.
- A command run with `sudo` left a list that the gate couldn't read.
- A hostile AI agent could get a source file from elsewhere on the gate's machine into its result, change who may open a folder there, hold up everyone's requests, or crash the gate.
- A restart in the middle of a Send could leave a branch that nobody knew of.
- An open preview outlived its sign-in, and a change of how people sign in.
- One visitor could stop the site by opening quiet streams, or about 1,000 connections, and keep people from signing in by using up the provider's own limit.
- Send could change a different element with the same words after a release. Such a change is now flagged.
- `check` passed some code changes as styles, and text inside `<style>` and `<script>` as words.
- One change that couldn't run left the editor with a blank page.
- `trace` missed an editor build compressed with Zstandard.
- An editor build next to the normal one changed the normal one's CSS in Tailwind 4 apps.
- Typed words were lost when a change failed or another place was tapped.
- A sign-in that ran out closed the editor without a word.
- Styles with no rule in the app's CSS were offered and reported as done.
- Words such as "fixes #12" reached commits as typed, where GitHub acts on them.
- After a second release, editors were told to reload for ever. The gate now fetches that release when it starts, and says when it has to be restarted.
- An editor build with variables missing made a blank page without a word. The build now names them.
- Edits ate the space next to a number or name.
- Send took minutes for long lists, and each tap slowed down with every change in the list.
- The normal site went out uncompressed, and browsers couldn't keep any of it.
