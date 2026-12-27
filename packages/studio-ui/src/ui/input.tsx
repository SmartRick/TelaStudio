import * as React from 'react'
import { cn } from '../lib/utils'

const Input = React.forwardRef<HTMLInputElement, React.InputHTMLAttributes<HTMLInputElement>>(
  ({ className, type, ...props }, ref) => {
    return (
      <input
        type={type}
        ref={ref}
        data-slot="input"
        className={cn(
          'flex h-9.5 w-full rounded-xl border border-[var(--studio-border-strong)] bg-[var(--studio-surface-2)]/70 px-3 py-1.5 text-sm text-foreground placeholder:text-[var(--studio-ink-subtle)] outline-none transition-colors focus:border-[var(--studio-accent)] focus:bg-[var(--studio-surface)] disabled:cursor-not-allowed disabled:opacity-50',
          className
        )}
        {...props}
      />
    )
  }
)
Input.displayName = 'Input'

const Textarea = React.forwardRef<HTMLTextAreaElement, React.TextareaHTMLAttributes<HTMLTextAreaElement>>(
  ({ className, ...props }, ref) => {
    return (
      <textarea
        ref={ref}
        data-slot="textarea"
        className={cn(
          'flex min-h-[84px] w-full rounded-xl border border-[var(--studio-border-strong)] bg-[var(--studio-surface-2)]/70 px-3.5 py-2.5 text-sm leading-relaxed text-foreground placeholder:text-[var(--studio-ink-subtle)] outline-none transition-colors focus:border-[var(--studio-accent)] focus:bg-[var(--studio-surface)] disabled:cursor-not-allowed disabled:opacity-50 resize-none',
          className
        )}
        {...props}
      />
    )
  }
)
Textarea.displayName = 'Textarea'

export { Input, Textarea }
