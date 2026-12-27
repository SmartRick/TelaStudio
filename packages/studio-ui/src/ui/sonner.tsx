import React from 'react'
import { Toaster as Sonner } from 'sonner'

export const StudioToaster: React.FC<{ theme: 'light' | 'dark' | 'system' }> = ({ theme }) => {
  return (
    <Sonner
      theme={theme}
      position="bottom-right"
      offset={16}
      toastOptions={{
        classNames: {
          toast:
            'rounded-xl border border-[var(--studio-border-strong)] bg-[var(--studio-surface)] text-foreground shadow-xl text-xs',
          description: 'text-muted-foreground text-[11px]',
          actionButton: 'bg-primary text-primary-foreground',
          cancelButton: 'bg-secondary text-secondary-foreground'
        }
      }}
    />
  )
}
