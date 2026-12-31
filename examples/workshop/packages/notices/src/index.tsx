import { useState } from 'react'

export function ClosingNotice() {
  const [hidden, setHidden] = useState(false)
  if (hidden) return null
  return (
    <aside className="mb-4 flex items-center justify-between gap-4 rounded-md border border-border bg-muted p-2 text-sm">
      <p>The workshop closes early on Fryday.</p>
      <button type="button" className="h-10 px-2 underline" onClick={() => setHidden(true)}>
        Hide
      </button>
    </aside>
  )
}
