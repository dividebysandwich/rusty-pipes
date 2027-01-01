import { useState } from 'react'
import { Tile } from '../atoms/Tile'
import { attempt } from '../lib/actions'
import { api, type Stop } from '../lib/api'
import { startLearning } from '../lib/connection'
import { groupStops, stopName } from '../lib/format'
import { t } from '../lib/i18n'
import { patch, refresh, useStops } from '../lib/queries'
import { ActionDialog } from './ActionDialog'

const setStop = async ({ index }: Stop, channel: number, active: boolean) => {
  patch<Stop[]>('stops', stops =>
    stops.map(stop => {
      if (stop.index !== index) return stop
      const others = stop.active_channels.filter(other => other !== channel)
      return { ...stop, active_channels: active ? [...others, channel] : others }
    })
  )
  const worked = await attempt(() => api.setStop(index, channel, active), 'err_stop_toggle_fmt')
  if (!worked) await refresh('stops')
}

export const StopsSection = ({ channel }: { channel: number }) => {
  const { data: stops = [] } = useStops()
  const [selected, setSelected] = useState<Stop>()
  const learn = (stop: Stop, is_enable: boolean) => startLearning({ target: 'stop', stop_index: stop.index, channel, is_enable })

  return (
    <div className="flex flex-col gap-4">
      {groupStops(stops).map(({ name: division, stops: group }) => (
        <section key={division} className="rounded-lg border border-l-4 border-l-primary bg-card p-3.5">
          <h3 className="mb-3 border-b pb-2 font-bold tracking-wide text-primary">{division}</h3>
          <div className="grid grid-cols-2 gap-1.5 sm:grid-cols-[repeat(auto-fill,minmax(170px,1fr))]">
            {group.map(stop => {
              const active = stop.active_channels.includes(channel)
              return (
                <Tile
                  key={stop.index}
                  active={active}
                  title={stop.name}
                  className="truncate rounded-md aria-[pressed=false]:bg-secondary px-3 py-2.5 text-sm"
                  onTap={() => void setStop(stop, channel, !active)}
                  onLongPress={() => setSelected(stop)}>
                  {stopName(stop)}
                </Tile>
              )
            })}
          </div>
        </section>
      ))}
      {selected && (
        <ActionDialog
          title={selected.name}
          description={t('stop_actions_channel_fmt', { num: channel + 1 })}
          onClose={() => setSelected(undefined)}
          actions={[
            { label: t('stop_action_learn_enable'), onSelect: () => void learn(selected, true) },
            { label: t('stop_action_learn_disable'), onSelect: () => void learn(selected, false) },
            {
              label: t('stop_action_clear'),
              variant: 'destructive',
              onSelect: () =>
                void attempt(
                  () => api.clearStopBinding(selected.index, channel),
                  'err_clear_fmt',
                  t('toast_cleared_stop_fmt', { name: selected.name, num: channel + 1 })
                )
            }
          ]}
        />
      )}
    </div>
  )
}
