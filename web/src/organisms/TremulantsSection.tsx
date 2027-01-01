import { useState } from 'react'
import { Empty } from '../atoms/Empty'
import { Tile } from '../atoms/Tile'
import { attempt } from '../lib/actions'
import { api, type Tremulant } from '../lib/api'
import { startLearning } from '../lib/connection'
import { t } from '../lib/i18n'
import { patch, refresh, useTremulants } from '../lib/queries'
import { ActionDialog } from './ActionDialog'

const setTremulant = async (id: string, active: boolean) => {
  patch<Tremulant[]>('tremulants', tremulants => tremulants.map(tremulant => (tremulant.id === id ? { ...tremulant, active } : tremulant)))
  const worked = await attempt(() => api.setTremulant(id, active), 'err_tremulant_fmt')
  if (!worked) await refresh('tremulants')
}

export const TremulantsSection = () => {
  const { data: tremulants } = useTremulants()
  const [selected, setSelected] = useState<Tremulant>()
  const learn = ({ id }: Tremulant, is_enable: boolean) => startLearning({ target: 'tremulant', tremulant_id: id, is_enable })

  if (tremulants?.length === 0) return <Empty>{t('no_tremulants')}</Empty>
  return (
    <>
      <div className="grid grid-cols-2 gap-2.5 sm:grid-cols-[repeat(auto-fill,minmax(180px,1fr))]">
        {tremulants?.map(tremulant => (
          <Tile
            key={tremulant.id}
            active={tremulant.active}
            onTap={() => void setTremulant(tremulant.id, !tremulant.active)}
            onLongPress={() => setSelected(tremulant)}>
            {tremulant.name || tremulant.id}
          </Tile>
        ))}
      </div>
      {selected && (
        <ActionDialog
          title={selected.name || selected.id}
          onClose={() => setSelected(undefined)}
          actions={[
            { label: t('trem_action_learn_enable'), onSelect: () => void learn(selected, true) },
            { label: t('trem_action_learn_disable'), onSelect: () => void learn(selected, false) },
            {
              label: t('trem_action_clear'),
              variant: 'destructive',
              onSelect: () =>
                void attempt(
                  () => api.clearTremulantBinding(selected.id),
                  'err_clear_fmt',
                  t('toast_cleared_tremulant_fmt', { name: selected.name || selected.id })
                )
            }
          ]}
        />
      )}
    </>
  )
}
