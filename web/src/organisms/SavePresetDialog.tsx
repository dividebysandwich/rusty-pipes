import { useState } from 'react'
import { Button } from '../atoms/button'
import { Dialog, DialogClose, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from '../atoms/dialog'
import { Input } from '../atoms/input'
import { attempt } from '../lib/actions'
import { api, type Preset } from '../lib/api'
import { t } from '../lib/i18n'

export const SavePresetDialog = ({ preset, onClose }: { preset: Preset; onClose: () => void }) => {
  const [name, setName] = useState(preset.name ?? '')
  const save = async () => {
    const trimmed = name.trim()
    const saved = await attempt(() => api.savePreset(preset.slot, trimmed), 'err_save_fmt', t('toast_saved_fmt', { name: trimmed }))
    if (saved) onClose()
  }
  return (
    <Dialog open onOpenChange={onClose}>
      <DialogContent showCloseButton={false} className="sm:max-w-sm">
        <DialogHeader>
          <DialogTitle>{t('modal_save_preset_title')}</DialogTitle>
          <DialogDescription>
            {t('modal_save_preset_slot_label')} F{preset.slot}
          </DialogDescription>
        </DialogHeader>
        <form
          className="contents"
          onSubmit={event => {
            event.preventDefault()
            void save()
          }}>
          <Input
            maxLength={60}
            value={name}
            placeholder={t('modal_save_preset_placeholder')}
            aria-label={t('modal_save_preset_placeholder')}
            onChange={event => setName(event.target.value)}
          />
          <DialogFooter>
            <DialogClose asChild>
              <Button variant="ghost">{t('modal_btn_cancel')}</Button>
            </DialogClose>
            <Button type="submit" disabled={!name.trim()}>
              {t('modal_btn_save')}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}
