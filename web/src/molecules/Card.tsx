import type { ReactNode } from 'react'

export const Card = ({ title, children }: { title?: string; children: ReactNode }) => {
  return (
    <section className="mb-4 rounded-lg border bg-card p-4">
      {title && <h3 className="mb-3 font-semibold">{title}</h3>}
      {children}
    </section>
  )
}
