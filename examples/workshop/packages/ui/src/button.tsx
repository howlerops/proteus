import type { ComponentProps } from 'react'
import { cn } from './cn.ts'

interface Props extends ComponentProps<'button'> {
  variant?: 'solid' | 'outline'
}

export function Button({ className, variant = 'solid', ...props }: Props) {
  return (
    <button
      type="button"
      className={cn(
        'inline-flex h-10 items-center justify-center rounded-md px-4 text-sm font-medium',
        variant === 'solid' ? 'bg-primary text-primary-foreground' : 'border border-border bg-background',
        className,
      )}
      {...props}
    />
  )
}
