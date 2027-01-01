import { cn } from 'cn'
import { useState } from 'react'
import { Button } from '../atoms/button'
import { Checkbox } from '../atoms/checkbox'
import { Empty } from '../atoms/Empty'
import { updateMidiDevice } from '../lib/actions'
import type { Config } from '../lib/api'
import { describeMapping } from '../lib/format'
import { t } from '../lib/i18n'
import { MappingDialog } from './MappingDialog'

export const MidiSection = ({ config }: { config: Config }) => {
  const [mappedName, setMappedName] = useState<string>()
  const findDevice = (name?: string) => config.settings.midi_devices.find(device => device.name === name)
  const mapped = findDevice(mappedName)

  if (config.system_midi_ports.length === 0) return <Empty>{t('config_midi_none')}</Empty>
  return (
    <>
      <ul className="flex flex-col gap-2.5">
        {/* Equal devices have the same name */}
        {config.system_midi_ports.map(({ name }, index) => {
          const device = findDevice(name)
          return (
            <li key={index} className="flex items-center gap-4 rounded-lg border bg-card px-4 py-3">
              <label className="flex min-w-0 flex-1 cursor-pointer items-center gap-3">
                <Checkbox
                  checked={device?.enabled ?? false}
                  onCheckedChange={checked => void updateMidiDevice({ name, enabled: checked === true })}
                />
                <span className={cn('min-w-0', !device?.enabled && 'opacity-60')}>
                  <span className="block truncate font-semibold">{name}</span>
                  {device && <span className="block text-sm text-muted-foreground">{describeMapping(device)}</span>}
                </span>
              </label>
              <Button variant="outline" size="sm" disabled={!device} onClick={() => setMappedName(name)}>
                {t('config_midi_map_button')}
              </Button>
            </li>
          )
        })}
      </ul>
      {mapped && <MappingDialog device={mapped} onClose={() => setMappedName(undefined)} />}
    </>
  )
}
