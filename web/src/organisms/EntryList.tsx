import { cn } from 'cn'
import { XIcon } from 'lucide-react'
import type { ReactNode } from 'react'
import { Button } from '../atoms/button'
import { Empty } from '../atoms/Empty'

export interface Entry {
  id: string | number
  name: string
  detail: string
  badge?: string | undefined
  onSelect: () => void
  removal?: { label: string; onRemove: () => void } | undefined
}

export const EntryList = ({ entries, empty }: { entries?: Entry[] | undefined; empty: ReactNode }) => {
  if (entries?.length === 0) return <Empty>{empty}</Empty>
  return (
    <ul className="flex flex-col gap-2">
      {entries?.map(({ id, name, detail, badge, onSelect, removal }) => (
        <li
          key={id}
          className={cn(
            'flex items-center rounded-lg border bg-card focus-within:border-primary hover:border-primary',
            badge && 'border-primary bg-secondary'
          )}>
          <button type="button" onClick={onSelect} className="flex min-w-0 flex-1 items-center gap-3 px-4 py-3 text-left outline-none">
            <span className="min-w-0 flex-1">
              <span className="block truncate font-semibold">{name}</span>
              <span className="block truncate text-sm text-muted-foreground">{detail}</span>
            </span>
            {badge && <span className="text-xs font-bold tracking-wider text-primary uppercase">{badge}</span>}
          </button>
          {removal && (
            <Button
              variant="ghost"
              size="icon"
              className="mr-2 text-muted-foreground hover:bg-destructive! hover:text-white"
              title={removal.label}
              aria-label={removal.label}
              onClick={removal.onRemove}>
              <XIcon />
            </Button>
          )}
        </li>
      ))}
    </ul>
  )
}
