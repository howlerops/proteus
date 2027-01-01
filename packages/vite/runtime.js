// Runs inside the editor build. It keeps a way into every module, and swaps in the person's changes.
import * as React from 'react'
import { createElement } from 'react'
import * as jsx from 'react/jsx-runtime'
import RR from 'react-refresh/runtime'
import { record, shape, shapes } from './recorder.js'

// The gate puts this on the page first. Without it these files were put somewhere they shouldn't be.
if (!globalThis.__LEQ__) throw new Error('This build only runs behind its gate.')

if (!globalThis.__LE__) {
  RR.injectIntoGlobalHook(globalThis)
  const hook = globalThis.__REACT_DEVTOOLS_GLOBAL_HOOK__
  const renderers = new Map()
  const inject = hook.inject
  hook.inject = function (renderer) {
    const id = inject.apply(this, arguments)
    renderer.setRefreshHandler?.(RR.getFamilyByType)
    renderers.set(id, renderer)
    return id
  }

  const scopes = new Map() // file -> every copy of its scope. A route file can be split into several.
  const patches = new Map() // file -> [names, data, factory]
  const swapped = new Map() // file -> names that differ from the build
  const owners = new WeakMap() // props -> mark
  const makers = new Map() // file -> what its JSX is made with, where that isn't React
  const types = new Map() // name -> the component as written
  const signatures = new WeakMap() // component -> what its hooks look like
  const ids = new WeakMap() // component -> its name
  const made = new Map() // name -> what it was last made with, a few times over
  let recorder
  let version = 0
  let build
  let queued = false

  const view = (file) =>
    new Proxy(Object.create(null), {
      get: (_, name) => {
        for (const s of scopes.get(file) ?? []) if (name in s) return s[name]
      },
    })
  /** What a module hangs on a component after making it, such as `Card.Title`. */
  const dress = (next, last) => {
    const has = (x) => typeof x === 'function' || (typeof x === 'object' && !!x?.$$typeof)
    if (has(next) && has(last)) for (const k of Object.keys(last)) if (!(k in next)) next[k] = last[k]
    return next
  }
  /** One that fails leaves its part of the page as it was built. */
  const run = (file, [names, , make]) => {
    const all = scopes.get(file)
    if (!all) return false
    try {
      const out = make(view(file))
      for (const name of names) for (const s of all) if (Object.getOwnPropertyDescriptor(s, name)?.set) s[name] = dress(out[name], s[name])
    } catch (e) {
      console.warn('A change could not be shown here.', e)
      return false
    }
    swapped.set(file, new Set([...(swapped.get(file) ?? []), ...names]))
    return true
  }
  /** The same component as a new function. React drops what an unchanged one draws, even when a value it uses has changed. */
  const fresh = (type) => {
    if (typeof type === 'function') {
      if (type.prototype?.isReactComponent) return type
      const copy = function () {
        return type.apply(this, arguments)
      }
      const signature = signatures.get(type)
      if (signature) RR.setSignature(copy, ...signature)
      return dress(copy, type)
    }
    if (type?.render) return { ...type, render: fresh(type.render) }
    if (type?.type) return { ...type, type: fresh(type.type) }
    return type
  }
  const redraw = (all) => {
    try {
      if (all) for (const [id, type] of types) RR.register(fresh(type), id)
      RR.performReactRefresh()
    } catch (e) {
      console.warn('A change could not be shown here.', e)
    }
    for (const r of renderers.values()) r.setRefreshHandler?.(RR.getFamilyByType)
  }

  const fiberOf = (el) => el[Object.keys(el).find((k) => k.startsWith('__reactFiber$'))]
  /** Yes and no aren't anyone's data, and say which way a part of the page was. */
  const state = (v) => (typeof v === 'boolean' ? String(v) : shape(v))
  /** For components with these names: where they're from, what they were made with, and what they hold now. */
  const about = (names) => {
    const all = [...types.keys()].filter((id) => names.includes(id.slice(id.indexOf(' ') + 1))).slice(0, 8)
    const held = new Map()
    let f = fiberOf(document.querySelector('[data-le]') ?? {})
    while (f?.return) f = f.return
    // From part to part, as React keeps them: down, then along, then back up.
    for (let n = 0; f && n < 20_000; n++) {
      const id = f.type && ids.get(f.type)
      if (id && all.includes(id) && !held.has(id)) {
        const hooks = []
        for (let h = typeof f.type === 'function' ? f.memoizedState : undefined; h && typeof h === 'object' && 'next' in h; h = h.next) if (h.queue?.dispatch) hooks.push(state(h.memoizedState))
        held.set(id, hooks)
      }
      if (f.child) f = f.child
      else {
        while (f && !f.sibling) f = f.return
        f = f?.sibling
      }
    }
    return all.map((id) => {
      const props = (made.get(id) ?? []).map((r) => r.deref()).filter(Boolean)
      return { id, times: props.length, props: props.length ? shapes(props) : undefined, state: held.get(id) }
    })
  }

  globalThis.__LE__ = {
    /** What a file's JSX is made with. */
    jsx: (file) => ({ createElement, ...jsx, ...makers.get(file) }),
    /** Notes which source element made a component. */
    c(mark, el) {
      if (el?.props) owners.set(el.props, mark)
      const id = recorder && el?.type && ids.get(el.type)
      if (id) {
        if (!made.has(id)) made.set(id, [])
        // Held loosely, so that nothing stays around because of this.
        const last = made.get(id)
        if (last.push(new WeakRef(el.props)) > 50) last.shift()
      }
      return el
    },
    r(type, id) {
      RR.register(type, id)
      if (type && (typeof type === 'function' || typeof type === 'object')) types.set(id, type), ids.set(type, id)
    },
    s() {
      const sign = RR.createSignatureFunctionForTransform()
      return function (type, ...signature) {
        if (typeof type === 'function' && signature.length) signatures.set(type, signature)
        return sign.apply(this, arguments)
      }
    },
    /** A module finished loading. */
    m(file, scope, maker) {
      if (!scopes.has(file)) scopes.set(file, new Set())
      scopes.get(file).add(scope)
      if (maker) makers.set(file, maker)
      const patch = patches.get(file)
      if (patch && run(file, patch) && !queued) {
        queued = true
        queueMicrotask(() => {
          queued = false
          redraw(false)
        })
      }
    },
    /** Applies whatever the gate has sent. */
    drain() {
      const queue = globalThis.__LEQ__ ?? []
      let data = false
      let any = false
      for (const [v, list, from] of queue.splice(0)) {
        build ??= from
        // From a newer release than this page. Its numbers would point at the wrong files.
        if (from !== build) continue
        version = v
        patches.clear()
        for (const [file, ...patch] of list) {
          patches.set(file, patch)
          if (!run(file, patch)) continue
          data ||= patch[1]
          any = true
        }
      }
      if (any) redraw(data)
    },
    /** What the page now shows that differs from the build, for putting edits back. */
    have: () => Object.fromEntries([...swapped].map(([f, n]) => [f, [...n]])),
    version: () => version,
    build: () => build,
    /** Marks from a DOM element outwards. */
    trace(el) {
      const out = []
      for (let f = fiberOf(el); f; f = f.return) {
        const p = f.memoizedProps
        if (!p || typeof p !== 'object') continue
        const mark = typeof f.type === 'string' ? p['data-le'] : owners.get(p)
        if (mark) out.push(mark)
      }
      return out
    },
  }
  if (globalThis.__LER__) {
    recorder = record({ place: globalThis.__LE__.trace, about, owners: () => React.captureOwnerStack?.() })
    globalThis.__LE__.recorder = recorder
  }
  globalThis.__LE__.drain()
}
