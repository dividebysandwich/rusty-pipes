import { useState } from 'react'
import { Button } from '../atoms/button'
import { attempt } from '../lib/actions'
import { api, type Config } from '../lib/api'
import { t } from '../lib/i18n'
import { patchConfig, refresh } from '../lib/queries'
import { Card } from '../molecules/Card'
import { AddOrganButton } from './AddOrganButton'
import { ConfirmDialog } from './ConfirmDialog'
import { EntryList } from './EntryList'

const selectOrgan = async (path: string, name: string) => {
  patchConfig({ organ_file: path })
  const worked = await attempt(() => api.setOrgan(path), 'err_selection_fmt', t('config_selected_fmt', { name }))
  if (!worked) await refresh('config')
}

export const SelectOrganSection = ({ config }: { config: Config }) => {
  const [removing, setRemoving] = useState<Config['organ_library'][number]>()
  const [isQuitting, setIsQuitting] = useState(false)
  const selected = config.settings.organ_file

  return (
    <>
      <EntryList
        empty={t('config_organs_empty')}
        entries={config.organ_library.map(organ => ({
          id: organ.path,
          name: organ.name,
          detail: organ.path,
          badge: organ.path === selected ? t('config_organ_badge_selected') : undefined,
          onSelect: () => selectOrgan(organ.path, organ.name),
          removal: {
            label: t('config_btn_remove_organ'),
            onRemove: () => setRemoving(organ)
          }
        }))}
      />
      <div className="my-4">
        <AddOrganButton />
      </div>
      <Card>
        <div className="flex flex-wrap items-center gap-3">
          <Button size="lg" className="text-base" disabled={!selected} onClick={() => void attempt(api.start, 'err_start_fmt')}>
            {t('config_btn_start')}
          </Button>
          <Button size="lg" variant="outline" onClick={() => setIsQuitting(true)}>
            {t('config_btn_quit')}
          </Button>
          {!selected && <p className="text-sm text-muted-foreground">{t('config_warn_no_organ')}</p>}
        </div>
      </Card>
      {removing && (
        <ConfirmDialog
          question={t('config_remove_organ_confirm_fmt', { name: removing.name })}
          confirmLabel={t('config_btn_remove_organ')}
          onConfirm={() =>
            void attempt(() => api.removeOrgan(removing.path), 'err_update_fmt', t('config_removed_organ_fmt', { name: removing.name }))
          }
          onClose={() => setRemoving(undefined)}
        />
      )}
      {isQuitting && (
        <ConfirmDialog
          question={t('config_quit_confirm')}
          confirmLabel={t('config_btn_quit')}
          onConfirm={() => void attempt(api.quit, 'err_quit_fmt')}
          onClose={() => setIsQuitting(false)}
        />
      )}
    </>
  )
}
