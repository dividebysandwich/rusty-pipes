import type { Learnable } from '../lib/console'
import { operate } from '../lib/console'
import { t } from '../lib/i18n'
import { ActionDialog } from './ActionDialog'

export const ConsoleLearnDialog = ({ learnable, onClose }: { learnable: Learnable; onClose: () => void }) => {
  const { kind, item } = learnable
  const learn = (enable: boolean) => void operate({ action: 'learn', target: kind, index: item.index, enable })
  const choices =
    kind === 'combination'
      ? [{ label: t('console_learn_trigger'), onSelect: () => learn(true) }]
      : [
          { label: t('console_learn_on'), onSelect: () => learn(true) },
          { label: t('console_learn_off'), onSelect: () => learn(false) }
        ]
  const removal = {
    label: t('console_learn_clear'),
    variant: 'destructive' as const,
    onSelect: () => void operate({ action: 'clear_binding', target: kind, index: item.index })
  }
  return (
    <ActionDialog
      title={item.name}
      description={item.binding && `MIDI: ${item.binding}`}
      actions={item.binding ? [...choices, removal] : choices}
      onClose={onClose}
    />
  )
}
