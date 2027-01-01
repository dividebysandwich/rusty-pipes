import { cn } from 'cn'
import { useState } from 'react'
import { Tile } from '../atoms/Tile'
import { attempt } from '../lib/actions'
import { api, type Preset } from '../lib/api'
import { startLearning } from '../lib/connection'
import { t } from '../lib/i18n'
import { usePresets } from '../lib/queries'
import { ActionDialog } from './ActionDialog'
import { SavePresetDialog } from './SavePresetDialog'

export const PresetsSection = () => {
  const { data: presets } = usePresets()
  const [selected, setSelected] = useState<Preset>()
  const [saving, setSaving] = useState<Preset>()

  const load = ({ slot, name }: Preset) =>
    attempt(() => api.loadPreset(slot), 'err_load_fmt', t('toast_loaded_fmt', { name: name || `F${slot}` }))

  return (
    <>
      <div className="grid grid-cols-2 gap-2.5 sm:grid-cols-[repeat(auto-fill,minmax(150px,1fr))]">
        {presets?.map(preset => (
          <Tile
            key={preset.slot}
            active={preset.is_last_loaded}
            className="min-h-20"
            onTap={() => (preset.occupied ? void load(preset) : setSelected(preset))}
            onLongPress={() => setSelected(preset)}>
            <span className="block text-xs font-semibold tracking-wide opacity-70">F{preset.slot}</span>
            <span className={cn('block truncate', !preset.occupied && 'italic opacity-60')}>{preset.name || t('preset_empty')}</span>
          </Tile>
        ))}
      </div>
      {selected && (
        <ActionDialog
          title={
            selected.name
              ? t('modal_preset_title_named_fmt', { num: selected.slot, name: selected.name })
              : t('modal_preset_title_fmt', { num: selected.slot })
          }
          onClose={() => setSelected(undefined)}
          actions={[
            {
              label: t('preset_action_load'),
              variant: 'default',
              disabled: !selected.occupied,
              onSelect: () => void load(selected)
            },
            { label: t('preset_action_save'), onSelect: () => setSaving(selected) },
            {
              label: t('preset_action_learn'),
              onSelect: () => void startLearning({ target: 'preset', preset_slot: selected.slot })
            },
            {
              label: t('preset_action_clear'),
              variant: 'destructive',
              onSelect: () =>
                void attempt(
                  () => api.clearPresetBinding(selected.slot),
                  'err_clear_fmt',
                  t('toast_cleared_preset_fmt', { num: selected.slot })
                )
            }
          ]}
        />
      )}
      {saving && <SavePresetDialog preset={saving} onClose={() => setSaving(undefined)} />}
    </>
  )
}
