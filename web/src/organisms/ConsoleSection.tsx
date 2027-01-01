import { useState } from 'react'
import { Button } from '../atoms/button'
import { Empty } from '../atoms/Empty'
import { type Learnable, operate, setOrganMode } from '../lib/console'
import { t } from '../lib/i18n'
import { useConsole, usePanels } from '../lib/queries'
import { Segments } from '../molecules/Segments'
import { ConsoleControls } from './ConsoleControls'
import { ConsoleLearnDialog } from './ConsoleLearnDialog'
import { ConsolePanel } from './ConsolePanel'

const VIEW_KEY = 'rp-console-view'
type View = 'controls' | 'console'

const loadView = (): View => {
  try {
    return localStorage.getItem(VIEW_KEY) === 'console' ? 'console' : 'controls'
  } catch {
    // Some browsers refuse it in private windows
    return 'controls'
  }
}

const saveView = (view: View) => {
  try {
    localStorage.setItem(VIEW_KEY, view)
  } catch {
    // Only forgotten after a reload
  }
}

export const ConsoleSection = () => {
  const { data: console } = useConsole()
  const { data: panels } = usePanels()
  const [view, setView] = useState(loadView)
  const [panelIndex, setPanelIndex] = useState<number>()
  const [learnable, setLearnable] = useState<Learnable>()
  if (!console) return null

  const hasPanels = console.available && console.organ_mode && panels?.available
  const shownIndex = Math.min(panelIndex ?? panels?.default_panel ?? 0, (panels?.panels.length ?? 1) - 1)
  const panel = hasPanels && view === 'console' ? panels.panels[shownIndex] : undefined

  return (
    <>
      <div className="mb-4 flex flex-wrap gap-x-6 gap-y-2">
        <Segments
          label={t('console_mode_label')}
          value={console.organ_mode}
          choices={[
            { value: true, label: t('console_mode_organ'), disabled: !console.available },
            { value: false, label: t('console_mode_direct') }
          ]}
          onSelect={organMode => void setOrganMode(organMode)}
        />
        {hasPanels && (
          <Segments<View>
            label={t('console_view_label')}
            value={view}
            choices={[
              { value: 'controls', label: t('console_view_controls') },
              { value: 'console', label: t('console_view_console') }
            ]}
            onSelect={view => {
              setView(view)
              saveView(view)
            }}
          />
        )}
        {panel && panels && panels.panels.length > 1 && (
          <div className="flex flex-wrap gap-1">
            {panels.panels.map(({ name }, index) => (
              <Button
                key={index}
                size="sm"
                variant={index === shownIndex ? 'default' : 'secondary'}
                aria-pressed={index === shownIndex}
                onClick={() => setPanelIndex(index)}>
                {name}
              </Button>
            ))}
          </div>
        )}
      </div>
      {console.learning && (
        <output className="mb-4 flex flex-wrap items-center gap-3 rounded-lg border border-primary bg-card p-3">
          {t('console_learn_waiting', { name: console.learning.name })}
          <Button size="sm" variant="secondary" onClick={() => void operate({ action: 'cancel_learn' })}>
            {t('console_learn_cancel')}
          </Button>
        </output>
      )}
      {!console.available && <Empty>{t('console_unavailable')}</Empty>}
      {panel && <ConsolePanel key={shownIndex} console={console} panel={panel} organId={panels?.organ_id ?? null} onLearn={setLearnable} />}
      {console.available && !panel && <ConsoleControls console={console} onLearn={setLearnable} />}
      {learnable && <ConsoleLearnDialog learnable={learnable} onClose={() => setLearnable(undefined)} />}
    </>
  )
}
