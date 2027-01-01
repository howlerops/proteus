# How it works

## The parts

| Part | Language | Job |
| --- | --- | --- |
| `crates/core` | Rust | Finds, checks, applies and compiles small edits. Pure functions of source text. It knows no router, data library or bundler |
| `crates/gate` | Rust | Signs people in, keeps their lists, decides who gets the editor build, runs agents, locks previews and opens pull requests |
| `packages/vite` | TypeScript | Makes the editor build. Uses the same core, compiled to WebAssembly, so the two can't disagree about what a mark means |
| `packages/vite/runtime.js` | JavaScript | Runs in the editor build and swaps in the person's changes |
| `packages/vite/recorder.js` | JavaScript | Keeps the last things that happened on the page, if the gate says so |
| `packages/overlay` | TypeScript | The toolbar, drawn in a shadow root on top of the app |

## From a tap to a pull request

```mermaid
sequenceDiagram
  participant P as Person
  participant T as Toolbar, in the app's page
  participant G as Gate
  participant R as Repo
  P->>T: taps a heading
  T->>G: the element's mark and its text
  G->>R: reads that file at the deployed commit
  G-->>T: these words can be changed
  P->>T: types new words, presses Change
  T->>G: where, from, to
  G->>G: changes one string, compares before and after
  G-->>T: the one compiled part that changed
  T-->>P: the new words, in place
  P->>G: presses Send, on the gate's own address
  G->>G: checks the finished branch again
  G->>R: pushes a branch, opens a pull request
```

**Marks.** The editor build gives each element a short mark: a file number and a count. The manifest, which only the gate has, says which file a number stands for.

**Finding the words.** From the mark, the gate goes to the element in the source and follows where its text comes from: written there, passed in as a prop, or in a list in another file. If exactly one string fits, it can be changed. If several do, or none, the toolbar says so and nothing is guessed.

**Changing them.** One string is rewritten and every other byte stays. Then the two versions are compared with the words people see and the class names blanked out. If anything else differs, the edit is refused. This check doesn't trust the edit, so it also runs on the finished branch, and in your pipeline as `proteus-gate check`.

**Showing them.** The gate compiles only the function or list that changed, and the page swaps it in with React's own refresh tool. When a part can't be swapped safely, the change is saved and the toolbar says it will show later.

**A new release.** A person's list is moved to the new code. A change follows its text only when exactly one place in the new version fits. Otherwise it's flagged for them, never guessed.

## Why two builds

Marks and the means to swap parts cost speed and show your file structure, so visitors should never get them. With a separate build, the normal one needs no switch that could be flipped by mistake: there's nothing in it to switch on.

## Why two addresses

Any script on your app's page, yours or not, can do what the person there can do. So that page can only change that person's private list and, if you turned it on, ask the AI agent for something. Signing in and sending happen on another site, which runs no scripts, can't be framed, and checks that what's sent is what was on screen.

## Requests to an AI agent

The gate copies the release, starts the agent in that copy, out of reach of the gate's data and of your repo, and keeps only changes to source files. It builds them in another clean copy with no network. The result opens on a third address that can't reach anything but the gate, which reads your API for it with a read-only token. Only once the person has opened it there can they add it to their list. They can also reply that it's nearly right: the agent then goes on from that result, the whole of it is checked and built again, and the new result has to be looked at too. [Safety](safety.md#requests-to-an-ai-agent) has the details.

**Which agent.** Each one speaks the Agent Client Protocol, so to the gate a harness is a command and a name. The ones it knows are rows in one table, in `harness.rs`.

**Its tools.** MCP servers stay behind the gate. The agent is given an address on the gate for each, which works for that one request, and the gate passes on calls to the tools that were allowed.

**When something goes wrong on the page.** The page already has a mark for each element and a name for each component. So a recording can say "`customer` was null in the props of `JobRow`" without saying whose job it was, and the gate turns the marks into files and lines. From there it's a request like any other.
