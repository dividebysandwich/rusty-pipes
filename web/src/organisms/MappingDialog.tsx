import { Button } from '../atoms/button'
import { Dialog, DialogClose, DialogContent, DialogFooter, DialogHeader, DialogTitle } from '../atoms/dialog'
import { RadioGroup, RadioGroupItem } from '../atoms/radio-group'
import { updateMidiDevice } from '../lib/actions'
import type { MidiDevice } from '../lib/api'
import { channelChoices } from '../lib/format'
import { t } from '../lib/i18n'
import { SelectSetting } from '../molecules/SelectSetting'

export const MappingDialog = ({ device, onClose }: { device: MidiDevice; onClose: () => void }) => {
  const { name, mapping_mode, simple_target_channel, complex_mapping } = device
  return (
    <Dialog open onOpenChange={onClose}>
      <DialogContent showCloseButton={false} aria-describedby={undefined}>
        <DialogHeader>
          <DialogTitle>{t('midi_modal_title_fmt', { name })}</DialogTitle>
        </DialogHeader>
        <RadioGroup
          value={mapping_mode}
          onValueChange={mode => void updateMidiDevice({ name, mapping_mode: mode === 'Simple' ? 'Simple' : 'Complex' })}>
          <label className="flex items-center gap-2">
            <RadioGroupItem value="Simple" /> {t('midi_modal_mode_simple')}
          </label>
          <label className="flex items-center gap-2">
            <RadioGroupItem value="Complex" /> {t('midi_modal_mode_complex')}
          </label>
        </RadioGroup>
        {mapping_mode === 'Simple' ? (
          <div className="flex flex-wrap items-center gap-3">
            <span>{t('midi_modal_target_label')}</span>
            <SelectSetting
              label={t('midi_modal_target_label')}
              value={simple_target_channel}
              choices={channelChoices()}
              onSelect={channel => void updateMidiDevice({ name, simple_target_channel: channel })}
            />
          </div>
        ) : (
          <>
            <p className="text-sm text-muted-foreground">{t('midi_modal_complex_hint')}</p>
            <div className="grid max-h-[50vh] grid-cols-1 gap-2 overflow-y-auto sm:grid-cols-2">
              {complex_mapping.map((target, input) => {
                const label = t('midi_modal_input_fmt', { num: input + 1 })
                return (
                  <div key={input} className="flex items-center justify-between gap-2 pr-2">
                    <span className="text-sm text-muted-foreground">{label}</span>
                    <SelectSetting
                      label={label}
                      value={target}
                      choices={Array.from({ length: 16 }, (_, channel) => ({
                        value: channel,
                        label: String(channel + 1)
                      }))}
                      onSelect={channel =>
                        void updateMidiDevice({
                          name,
                          complex_mapping: complex_mapping.with(input, channel)
                        })
                      }
                    />
                  </div>
                )
              })}
            </div>
          </>
        )}
        <DialogFooter>
          <DialogClose asChild>
            <Button>{t('midi_modal_done')}</Button>
          </DialogClose>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
