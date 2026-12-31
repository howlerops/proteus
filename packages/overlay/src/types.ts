export interface Loc {
  path: string
  ord: number | null
  tag: string | null
  place: unknown
  slot: number
}
export type TextState = { state: 'words'; text: string; at: Loc; shared: boolean } | { state: 'data' | 'unsure'; text: string }
export interface Inspect {
  texts: TextState[]
  looks: { name: string; now: string | null }[]
  lookAt: Loc | null
  shared: boolean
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
  route: string
  shared: boolean
  /** What it says now, when someone else changed it. */
  clash: string | null
  sent: string | null
  cold: boolean
}
export interface State {
  version: number
  name: string
  changes: Change[]
  sends: { id: string; at: number; url: string | null; count: number; live: boolean }[]
  looks: { name: string; options: { name: string; class: string }[] }[]
  /** Where Send happens. It is on the gate's own address, out of this page's reach. */
  send: string | null
  local: boolean
}

/** How the toolbar reaches the gate. The phone demo has one that runs in the page. */
export interface Transport {
  state(): Promise<State>
  inspect(marks: string[], texts: string[]): Promise<Inspect>
  change(edit: Edit, route: string, version: number): Promise<{ id: number | null; state: State }>
  undo(id: number): Promise<State>
  keep(id: number): Promise<State>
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
