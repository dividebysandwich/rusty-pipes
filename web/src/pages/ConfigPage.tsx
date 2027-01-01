import { useState } from 'react'
import { Button } from '../atoms/button'
import { attempt } from '../lib/actions'
import { api, type Translations } from '../lib/api'
import { changeLanguage } from '../lib/connection'
import { findLanguage, t } from '../lib/i18n'
import { useConfig } from '../lib/queries'
import { SelectSetting } from '../molecules/SelectSetting'
import { AdvancedSection } from '../organisms/AdvancedSection'
import { AudioConfigSection } from '../organisms/AudioConfigSection'
import { MidiSection } from '../organisms/MidiSection'
import { SelectOrganSection } from '../organisms/SelectOrganSection'
import { type Section, Shell } from '../templates/Shell'

export const ConfigPage = ({ translations }: { translations: Translations }) => {
  const { data: config } = useConfig()
  const [tab, setTab] = useState('organ')

  const sections: Section[] = [
    {
      id: 'organ',
      label: t('config_tab_organ'),
      hint: t('config_select_organ_hint'),
      content: config && <SelectOrganSection config={config} />
    },
    {
      id: 'audio',
      label: t('config_tab_audio'),
      content: config && <AudioConfigSection config={config} />
    },
    {
      id: 'midi',
      label: t('config_tab_midi'),
      hint: t('config_midi_hint'),
      extra: (
        <Button variant="outline" size="sm" onClick={() => void attempt(api.rescanMidi, 'err_rescan_fmt', t('config_midi_rescan_done'))}>
          {t('config_btn_rescan')}
        </Button>
      ),
      content: config && <MidiSection config={config} />
    },
    {
      id: 'advanced',
      label: t('config_tab_advanced'),
      content: config && <AdvancedSection config={config} />
    }
  ]

  return (
    <Shell
      title={t('topbar_config')}
      tab={tab}
      onTabChange={setTab}
      sections={sections}
      actions={
        <SelectSetting
          label="Language"
          value={findLanguage(translations)}
          choices={translations.languages.map(({ code, native_name, flag }) => ({
            value: code,
            label: `${flag} ${native_name}`
          }))}
          onSelect={code => void changeLanguage(code)}
        />
      }
    />
  )
}
