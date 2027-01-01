import type { ReactNode } from 'react'

export const TileGroup = ({ title, children }: { title: string; children: ReactNode }) => {
  return (
    <div className="mt-3">
      <h4 className="mb-1.5 text-xs font-semibold tracking-wide text-muted-foreground uppercase">{title}</h4>
      <div className="flex flex-wrap gap-1.5">{children}</div>
    </div>
  )
}
