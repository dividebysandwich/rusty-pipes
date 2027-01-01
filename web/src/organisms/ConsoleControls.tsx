import { cn } from 'cn'
import { Tile } from '../atoms/Tile'
import type { Console } from '../lib/api'
import { type Learnable, operate } from '../lib/console'
import { t } from '../lib/i18n'
import { Card } from '../molecules/Card'
import { SliderSetting } from '../molecules/SliderSetting'
import { TileGroup } from '../molecules/TileGroup'
import { ConsoleManual } from './ConsoleManual'
import { LearnableTile } from './LearnableTile'
import { PerspectivesCard } from './PerspectivesCard'

interface ConsoleControlsProps {
  console: Console
  onLearn: (learnable: Learnable) => void
}

export const ConsoleControls = ({ console, onLearn }: ConsoleControlsProps) => {
  const { organ_mode, manuals, generals, enclosures, perspectives, capture_armed, needs_reload } = console
  const hasCombinations = generals.length > 0 || manuals.some(manual => manual.divisionals.length > 0)
  return (
    <div className="flex flex-col gap-4">
      <div className={cn('flex flex-col gap-4', !organ_mode && 'opacity-55')}>
        <div>
          <TileGroup title={t('console_generals')}>
            {generals.map(general => (
              <LearnableTile
                key={general.index}
                kind="combination"
                item={general}
                onTap={() => void operate({ action: 'combination', index: general.index })}
                onLearn={onLearn}
              />
            ))}
            {hasCombinations && (
              <Tile
                active={capture_armed}
                className="rounded-md px-3 py-2 text-sm"
                onTap={() => void operate({ action: 'set_capture', on: !capture_armed })}>
                {t('console_set')}
              </Tile>
            )}
            <Tile active={false} className="rounded-md px-3 py-2 text-sm" onTap={() => void operate({ action: 'cancel' })}>
              {t('console_cancel')}
            </Tile>
          </TileGroup>
          {capture_armed && <p className="mt-2 text-sm text-muted-foreground">{t('console_set_hint')}</p>}
        </div>
        <div className="grid items-start gap-4 sm:grid-cols-[repeat(auto-fit,minmax(280px,1fr))]">
          {manuals.map(manual => (
            <ConsoleManual key={manual.index} manual={manual} onLearn={onLearn} />
          ))}
        </div>
      </div>
      <div className="grid items-start gap-x-4 lg:grid-cols-2">
        {enclosures.length > 0 && (
          <Card title={t('console_enclosures')}>
            {enclosures.map(({ index, name, position }) => (
              <div key={index} className="mb-2">
                <span className="text-sm">{name}</span>
                <SliderSetting
                  label={name}
                  value={Math.round(position * 100)}
                  min={0}
                  max={100}
                  step={1}
                  unit="%"
                  onCommit={percent => void operate({ action: 'set_enclosure', index, position: percent / 100 })}
                />
              </div>
            ))}
          </Card>
        )}
        {perspectives.length > 0 && <PerspectivesCard perspectives={perspectives} needs_reload={needs_reload} />}
      </div>
      <p className="text-sm text-muted-foreground">{t('console_learn_hint')}</p>
    </div>
  )
}
