import { cn } from 'cn'
import { Tile } from '../atoms/Tile'
import type { Manual } from '../lib/api'
import { type Learnable, operate } from '../lib/console'
import { channelChoices } from '../lib/format'
import { t } from '../lib/i18n'
import { SelectSetting } from '../molecules/SelectSetting'
import { TileGroup } from '../molecules/TileGroup'
import { LearnableTile } from './LearnableTile'

interface ConsoleManualProps {
  manual: Manual
  onLearn: (learnable: Learnable) => void
}

export const ConsoleManual = ({ manual, onLearn }: ConsoleManualProps) => {
  const { index, name, channel, stops, couplers, tremulants, divisionals, held_keys } = manual
  return (
    <section className="rounded-lg border bg-card p-3.5">
      <div className="flex flex-wrap items-center justify-between gap-2 border-b pb-2">
        <h3 className={cn('font-bold', held_keys.length > 0 && 'text-primary')}>{name}</h3>
        <SelectSetting
          label={t('console_channel')}
          value={channel}
          choices={[{ value: null, label: t('console_channel_none') }, ...channelChoices()]}
          onSelect={channel => void operate({ action: 'set_manual_channel', index, channel })}
        />
      </div>
      {stops.length > 0 && (
        <TileGroup title={t('console_stops')}>
          {stops.map(stop => (
            <LearnableTile
              key={stop.index}
              kind="stop"
              item={stop}
              onTap={() => void operate({ action: 'toggle_stop', index: stop.index })}
              onLearn={onLearn}
            />
          ))}
        </TileGroup>
      )}
      {couplers.length > 0 && (
        <TileGroup title={t('console_couplers')}>
          {couplers.map(coupler => (
            <LearnableTile
              key={coupler.index}
              kind="coupler"
              item={coupler}
              onTap={() => void operate({ action: 'toggle_coupler', index: coupler.index })}
              onLearn={onLearn}
            />
          ))}
        </TileGroup>
      )}
      {tremulants.length > 0 && (
        <TileGroup title={t('console_tremulants')}>
          {tremulants.map(({ id, name, active }) => (
            <Tile
              key={id}
              active={active}
              className="rounded-md px-3 py-2 text-sm aria-[pressed=false]:bg-secondary"
              onTap={() => void operate({ action: 'toggle_tremulant', id })}>
              {name}
            </Tile>
          ))}
        </TileGroup>
      )}
      {divisionals.length > 0 && (
        <TileGroup title={t('console_combinations')}>
          {divisionals.map(divisional => (
            <LearnableTile
              key={divisional.index}
              kind="combination"
              item={divisional}
              onTap={() => void operate({ action: 'combination', index: divisional.index })}
              onLearn={onLearn}
            />
          ))}
        </TileGroup>
      )}
    </section>
  )
}
