// Runs inside the editor build. It keeps a way into every module, and swaps in the person's changes.
import * as jsx from 'react/jsx-runtime'
import RR from 'react-refresh/runtime'

if (!globalThis.__LE__) {
  RR.injectIntoGlobalHook(globalThis)
  const hook = globalThis.__REACT_DEVTOOLS_GLOBAL_HOOK__
  const renderers = new Map()
  const roots = new Map()
  const inject = hook.inject
  hook.inject = function (renderer) {
    const id = inject.apply(this, arguments)
    renderer.setRefreshHandler?.(RR.getFamilyByType)
    renderers.set(id, renderer)
    return id
  }
  const commit = hook.onCommitFiberRoot
  hook.onCommitFiberRoot = function (id, root) {
    if (root.current.memoizedState?.element == null) roots.delete(root)
    else roots.set(root, id)
    return commit?.apply(this, arguments)
  }

  const scopes = new Map() // file -> every copy of its scope. A route file can be split into several.
  const patches = new Map() // file -> [names, data, factory]
  const swapped = new Map() // file -> names that differ from the build
  const owners = new WeakMap() // props -> mark
  const types = new Set()
  let version = 0
  let queued = false

  const view = (file) =>
    new Proxy(Object.create(null), {
      get: (_, name) => {
        for (const s of scopes.get(file) ?? []) if (name in s) return s[name]
      },
    })
  const run = (file, [names, , make]) => {
    const all = scopes.get(file)
    if (!all) return
    const out = make(view(file))
    for (const name of names) for (const s of all) if (Object.getOwnPropertyDescriptor(s, name)?.set) s[name] = out[name]
    swapped.set(file, new Set([...(swapped.get(file) ?? []), ...names]))
  }
  const redraw = (all) => {
    RR.performReactRefresh()
    // React only redraws parts whose own code changed. A changed value can show up anywhere.
    const families = new Set(all ? [...types].map(RR.getFamilyByType).filter(Boolean) : [])
    for (const [root, id] of roots) {
      const r = renderers.get(id)
      r.setRefreshHandler(RR.getFamilyByType)
      if (all) r.scheduleRefresh(root, { updatedFamilies: families, staleFamilies: new Set() })
    }
  }

  globalThis.__LE__ = {
    jsx,
    /** Notes which source element made a component. */
    c(mark, el) {
      if (el?.props) owners.set(el.props, mark)
      return el
    },
    r(type, id) {
      RR.register(type, id)
      if (typeof type === 'function' || typeof type === 'object') types.add(type)
    },
    s: RR.createSignatureFunctionForTransform,
    /** A module finished loading. */
    m(file, scope) {
      if (!scopes.has(file)) scopes.set(file, new Set())
      scopes.get(file).add(scope)
      const patch = patches.get(file)
      if (!patch) return
      run(file, patch)
      if (!queued) {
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
      for (const [v, list] of queue.splice(0)) {
        version = v
        patches.clear()
        for (const [file, ...patch] of list) {
          patches.set(file, patch)
          run(file, patch)
          data ||= patch[1]
          any = true
        }
      }
      if (any) redraw(data)
    },
    /** What the page now shows that differs from the build, for putting edits back. */
    have: () => Object.fromEntries([...swapped].map(([f, n]) => [f, [...n]])),
    version: () => version,
    /** Marks from a DOM element outwards. */
    trace(el) {
      const out = []
      const key = Object.keys(el).find((k) => k.startsWith('__reactFiber$'))
      for (let f = key && el[key]; f; f = f.return) {
        const p = f.memoizedProps
        if (!p || typeof p !== 'object') continue
        const mark = typeof f.type === 'string' ? p['data-le'] : owners.get(p)
        if (mark) out.push(mark)
      }
      return out
    },
  }
  globalThis.__LE__.drain()
}
