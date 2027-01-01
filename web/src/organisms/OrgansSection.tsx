import { useState } from 'react'
import { attempt, notify } from '../lib/actions'
import { api, type OrganEntry } from '../lib/api'
import { t } from '../lib/i18n'
import { useOrgans } from '../lib/queries'
import { ConfirmDialog } from './ConfirmDialog'
import { EntryList } from './EntryList'

export const OrgansSection = () => {
  const { data: organs } = useOrgans()
  const [chosen, setChosen] = useState<OrganEntry>()
  return (
    <>
      <EntryList
        empty={t('organs_none')}
        entries={organs?.map(organ => ({
          id: organ.path,
          name: organ.name,
          detail: organ.path,
          badge: organ.is_current ? t('organ_badge_current') : undefined,
          onSelect: () => (organ.is_current ? notify(t('organ_already_loaded_fmt', { name: organ.name })) : setChosen(organ))
        }))}
      />
      {chosen && (
        <ConfirmDialog
          question={t('organ_load_confirm_fmt', { name: chosen.name })}
          confirmLabel={t('preset_action_load')}
          onConfirm={() => void attempt(() => api.loadOrgan(chosen.path), 'err_load_fmt', t('organ_loading_fmt', { name: chosen.name }))}
          onClose={() => setChosen(undefined)}
        />
      )}
    </>
  )
}
