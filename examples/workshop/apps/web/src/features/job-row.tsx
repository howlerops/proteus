import type { JobsQuery } from '@workshop/api'
import { Badge } from '@workshop/ui'

type Job = NonNullable<ReturnType<NonNullable<(typeof JobsQuery)['__apiType']>>>['jobs'][number]

export function JobRow({ job }: { job: Job }) {
  const late = job.daysLate > 0
  return (
    <div className="flex items-center justify-between gap-4 border-t border-border py-3">
      <div>
        <p className="font-medium">{job.customer.name}</p>
        <p className="text-sm text-muted-foreground">
          {job.bike}, {job.work}
        </p>
      </div>
      <Badge late={late}>{late ? `Late by ${job.daysLate} days` : `Due ${job.due}`}</Badge>
    </div>
  )
}
