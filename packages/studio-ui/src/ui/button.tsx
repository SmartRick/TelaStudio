import * as React from 'react'
import { Slot } from 'radix-ui'
import { cva, type VariantProps } from 'class-variance-authority'
import { cn } from '../lib/utils'

const buttonVariants = cva(
  "inline-flex items-center justify-center gap-2 whitespace-nowrap rounded-xl text-sm font-medium transition-all duration-150 disabled:pointer-events-none disabled:opacity-45 [&_svg]:pointer-events-none [&_svg:not([class*='size-'])]:size-4 shrink-0 [&_svg]:shrink-0 outline-none focus-visible:ring-2 focus-visible:ring-ring/50 active:scale-[0.98] cursor-pointer select-none",
  {
    variants: {
      variant: {
        default: 'bg-primary text-primary-foreground shadow-xs hover:opacity-90',
        accent: 'bg-blue-600 text-white shadow-xs hover:bg-blue-500',
        destructive: 'bg-destructive text-destructive-foreground shadow-xs hover:opacity-90',
        outline:
          'border border-[var(--studio-border-strong)] bg-[var(--studio-surface)] text-foreground hover:bg-[var(--studio-surface-2)]',
        secondary:
          'border border-[var(--studio-border)] bg-[var(--studio-surface-2)] text-foreground hover:bg-[var(--studio-surface-3)]',
        ghost: 'text-muted-foreground hover:bg-[var(--studio-surface-2)] hover:text-foreground',
        glass:
          'border border-white/15 bg-black/60 text-white backdrop-blur-md hover:bg-black/80',
        link: 'text-[var(--studio-accent)] underline-offset-4 hover:underline'
      },
      size: {
        default: 'h-9.5 px-4 text-sm',
        xs: "h-7.5 gap-1.5 rounded-lg px-2.5 text-xs [&_svg:not([class*='size-'])]:size-3.5",
        sm: "h-8.5 gap-1.5 rounded-lg px-3 text-[13px] [&_svg:not([class*='size-'])]:size-4",
        lg: "h-10.5 rounded-xl px-5 text-sm font-semibold [&_svg:not([class*='size-'])]:size-[18px]",
        pill: "h-9.5 rounded-full px-4 text-sm font-semibold [&_svg:not([class*='size-'])]:size-4",
        icon: "size-9 [&_svg:not([class*='size-'])]:size-[18px]",
        'icon-sm': "size-8 rounded-lg [&_svg:not([class*='size-'])]:size-4",
        'icon-xs': "size-7 rounded-md [&_svg:not([class*='size-'])]:size-3.5"
      }
    },
    defaultVariants: {
      variant: 'default',
      size: 'default'
    }
  }
)

export interface ButtonProps
  extends React.ButtonHTMLAttributes<HTMLButtonElement>,
    VariantProps<typeof buttonVariants> {
  asChild?: boolean
}

const Button = React.forwardRef<HTMLButtonElement, ButtonProps>(
  ({ className, variant, size, asChild = false, ...props }, ref) => {
    const Comp = asChild ? Slot.Root : 'button'
    return (
      <Comp
        ref={ref}
        data-slot="button"
        className={cn(buttonVariants({ variant, size, className }))}
        {...props}
      />
    )
  }
)
Button.displayName = 'Button'

export { Button, buttonVariants }
