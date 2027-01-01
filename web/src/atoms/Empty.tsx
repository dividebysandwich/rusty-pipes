import type { ReactNode } from 'react'

export const Empty = ({ children }: { children: ReactNode }) => {
  return <p className="text-muted-foreground">{children}</p>
}
