import { memo } from 'react'
import { cn } from './cn.ts'

export const Badge = memo(function Badge({ late, children }: { late?: boolean; children: React.ReactNode }) {
  return (
    <span className={cn('rounded-md px-2 py-0.5 text-sm font-medium', late ? 'bg-destructive/10 text-destructive' : 'bg-muted text-muted-foreground')}>
      {children}
    </span>
  )
})
