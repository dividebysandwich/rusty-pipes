import { cn } from 'cn'
import type { ReactNode } from 'react'
import { usePress } from '../lib/press'

interface TileProps {
  active: boolean
  onTap: () => void
  /** Long press or right click */
  onLongPress?: (() => void) | undefined
  title?: string | undefined
  className?: string
  children: ReactNode
}

export const Tile = ({ active, onTap, onLongPress, title, className, children }: TileProps) => {
  return (
    <button
      type="button"
      aria-pressed={active}
      title={title}
      className={cn(
        'rounded-lg border bg-card p-3 text-left transition-colors select-none [-webkit-touch-callout:none]',
        'outline-none hover:border-primary focus-visible:ring-[3px] focus-visible:ring-ring/50 active:scale-[0.98]',
        active && 'border-primary bg-primary font-semibold text-primary-foreground',
        className
      )}
      {...usePress(onTap, onLongPress)}>
      {children}
    </button>
  )
}
