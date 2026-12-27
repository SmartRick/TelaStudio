import * as React from 'react'
import { cva, type VariantProps } from 'class-variance-authority'
import { cn } from '../lib/utils'

const badgeVariants = cva(
  'inline-flex items-center justify-center rounded-full border px-2.5 py-0.5 text-xs font-medium w-fit whitespace-nowrap shrink-0 gap-1.5 transition-colors',
  {
    variants: {
      variant: {
        default: 'border-transparent bg-primary text-primary-foreground',
        secondary: 'border-[var(--studio-border)] bg-[var(--studio-surface-2)] text-foreground',
        outline: 'border-[var(--studio-border-strong)] text-muted-foreground',
        accent: 'border-blue-500/30 bg-blue-500/12 text-blue-600 dark:text-blue-400',
        success: 'border-emerald-500/30 bg-emerald-500/12 text-emerald-700 dark:text-emerald-400',
        warning: 'border-amber-500/30 bg-amber-500/12 text-amber-700 dark:text-amber-300',
        destructive: 'border-rose-500/30 bg-rose-500/12 text-rose-600 dark:text-rose-400',
        glass: 'border-white/15 bg-white/12 text-white backdrop-blur-xs'
      }
    },
    defaultVariants: {
      variant: 'secondary'
    }
  }
)

export interface BadgeProps
  extends React.HTMLAttributes<HTMLSpanElement>,
    VariantProps<typeof badgeVariants> {}

function Badge({ className, variant, ...props }: BadgeProps) {
  return <span data-slot="badge" className={cn(badgeVariants({ variant }), className)} {...props} />
}

export { Badge, badgeVariants }
