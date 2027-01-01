import type { ReactNode } from 'react'
import { StatusDot } from '../atoms/StatusDot'
import { Tabs, TabsContent, TabsList, TabsTrigger } from '../atoms/tabs'

export interface Section {
  id: string
  label: string
  hint?: string
  extra?: ReactNode
  content: ReactNode
}

interface ShellProps {
  title: string
  tab: string
  onTabChange: (tab: string) => void
  sections: Section[]
  actions: ReactNode
}

export const Shell = ({ title, tab, onTabChange, sections, actions }: ShellProps) => {
  return (
    <Tabs value={tab} onValueChange={onTabChange} className="gap-0">
      <header className="sticky top-0 z-40 grid grid-cols-[1fr_auto] items-center gap-2 border-b bg-card px-3 pt-[max(0.5rem,env(safe-area-inset-top))] pb-2 lg:grid-cols-[1fr_auto_1fr] lg:px-4">
        <div className="flex min-w-0 items-center gap-2.5">
          <StatusDot />
          <h1 className="truncate font-semibold">{title}</h1>
        </div>
        <div className="flex justify-end lg:order-last">{actions}</div>
        <TabsList variant="line" className="col-span-2 w-full justify-start overflow-x-auto [scrollbar-width:none] lg:col-span-1 lg:w-fit">
          {sections.map(({ id, label }) => (
            <TabsTrigger
              key={id}
              value={id}
              className="flex-none px-3 after:hidden data-[state=active]:bg-secondary! data-[state=active]:text-primary!">
              {label}
            </TabsTrigger>
          ))}
        </TabsList>
      </header>
      <main className="mx-auto w-full max-w-7xl p-3 pb-[calc(1.5rem+env(safe-area-inset-bottom))] lg:p-4">
        {sections.map(({ id, label, hint, extra, content }) => (
          <TabsContent key={id} value={id}>
            <div className="mt-1 mb-4 flex flex-wrap items-center justify-between gap-x-6 gap-y-2">
              <div>
                <h2 className="text-lg font-semibold">{label}</h2>
                {hint && <p className="text-sm text-muted-foreground">{hint}</p>}
              </div>
              {extra}
            </div>
            {content}
          </TabsContent>
        ))}
      </main>
    </Tabs>
  )
}
