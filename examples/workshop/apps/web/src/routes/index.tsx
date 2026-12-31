import { useQuery } from '@tanstack/react-query'
import { createFileRoute } from '@tanstack/react-router'
import { JobsQuery, request } from '@workshop/api'
import { Button, Card, CardHeader } from '@workshop/ui'
import { useState } from 'react'
import { JobRow } from '../features/job-row.tsx'

export const Route = createFileRoute('/')({ component: JobsPage })

function JobsPage() {
  const jobs = useQuery({ queryKey: ['jobs'], queryFn: () => request(JobsQuery) })
  const [open, setOpen] = useState(false)
  const [note, setNote] = useState('')
  const list = jobs.data?.jobs ?? []
  return (
    <>
      <h1 className="text-3xl font-bold">Today's jobs</h1>
      <p className="mb-4 text-muted-foreground">Bikes in the workshop, and who is waiting for them.</p>
      <Card>
        <CardHeader
          title="Ready for collection"
          description="Tell people when their bike is done."
          action={<Button onClick={() => setOpen(!open)}>{open ? 'Close' : 'Submit'}</Button>}
        />
        {open && (
          <label className="mb-3 grid gap-1 text-sm">
            Note for the customer
            <input value={note} onChange={(e) => setNote(e.target.value)} placeholder="Anything they should know" className="h-10 rounded-md border border-border bg-background px-3 text-base" />
          </label>
        )}
        {jobs.isError ? <p>Something went wrong. Try again.</p> : list.map((j) => <JobRow key={j.id} job={j} />)}
        <p className="mt-3 text-sm text-muted-foreground">{list.length} bikes in the workshop</p>
      </Card>
    </>
  )
}
