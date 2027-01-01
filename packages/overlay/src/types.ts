export interface Loc {
  path: string
  ord: number | null
  tag: string | null
  place: unknown
  slot: number
}
export type TextState = { state: 'words'; text: string; at: Loc; shared: boolean } | { state: 'data' | 'unsure' | 'code'; text: string }
export interface Inspect {
  texts: TextState[]
  looks: { name: string; now: string | null }[]
  lookAt: Loc | null
  shared: boolean
  state?: State
}
export type Edit =
  | { kind: 'words'; at: Loc; from: string; to: string }
  | { kind: 'look'; at: Loc; look: string; from: null; to: string | null }

export interface Change {
  id: number
  kind: 'words' | 'looks'
  from: string
  to: string
  look: string | null
  /** For a style, the words of the thing it is on. */
  label?: string
  route: string
  shared: boolean
  /** What it says now, when someone else changed it. */
  clash: string | null
  sent: string | null
  cold: boolean
}
/** Something asked for in plain words, and how far along it is. */
export interface Ask {
  id: number
  text: string
  /** What they said after looking at earlier results. */
  replies?: string[]
  /** The result the last reply is about. It stays until this one is ready. */
  after?: number | null
  route: string
  step: 'working' | 'ready' | 'kept' | 'failed'
  note: string
  files: number
  /** Whether the person opened its preview. */
  seen?: boolean
  sent: string | null
}
export interface State {
  version: number
  name: string
  changes: Change[]
  sends: { id: string; at: number; url: string | null; count: number; live: boolean; items?: string[] }[]
  looks: { name: string; options: { name: string; class: string }[] }[]
  /** Where Send happens. It is on the gate's own address, out of this page's reach. */
  send: string | null
  local: boolean
  /** Seconds until this page has to be opened again from the gate's own, and where that is. */
  left?: number
  /** Seconds a sign-in lasts with nothing done. */
  idle?: number
  home?: string
  /** Whether an AI agent is set up here. */
  ask?: boolean
  asks?: Ask[]
}

/** How the toolbar reaches the gate. The phone demo has one that runs in the page. */
export interface Transport {
  /** `watch` is for a timer: it doesn't count as someone at work, so it doesn't keep them signed in. */
  state(watch?: boolean): Promise<State>
  inspect(marks: string[], texts: string[]): Promise<Inspect>
  change(edit: Edit, route: string, version: number, label?: string): Promise<{ id: number | null; state: State }>
  undo(id: number): Promise<State>
  keep(id: number): Promise<State>
  /** Takes something that was sent off this person's list. The developer still has it. */
  back?(id: number): Promise<State>
  /** Sends the words, and marks for what was tapped and what is on screen. Never what the page says. */
  ask?(text: string, route: string, marks: string[], seen: string[], after?: number): Promise<State>
  /** Puts a finished request in the list, once its preview was opened. Or drops it, at any point. */
  accept?(id: number): Promise<State>
  drop?(id: number): Promise<State>
  /** Where a finished request can be tried. */
  look?(id: number): string
  /** Brings the page in line with the list, or shows it without one change. */
  patch(without?: number): Promise<void>
  /** Settles once this person may no longer edit. */
  gone?(): Promise<void>
  /** Called in place of opening `state.send`, when there is no gate to open. */
  send?(ids: number[]): void
}

export interface Runtime {
  trace(el: Element): string[]
  have(): Record<string, string[]>
  version(): number
  /** Which build the marks on this page belong to. */
  build(): string
}
