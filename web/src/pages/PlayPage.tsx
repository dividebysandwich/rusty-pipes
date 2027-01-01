import { useState } from 'react'
import { Button } from '../atoms/button'
import { attempt } from '../lib/actions'
import { api } from '../lib/api'
import { channelChoices } from '../lib/format'
import { t } from '../lib/i18n'
import { useOrgan } from '../lib/queries'
import { SelectSetting } from '../molecules/SelectSetting'
import { AddOrganButton } from '../organisms/AddOrganButton'
import { AudioSection } from '../organisms/AudioSection'
import { ConsoleSection } from '../organisms/ConsoleSection'
import { OrgansSection } from '../organisms/OrgansSection'
import { PresetsSection } from '../organisms/PresetsSection'
import { RecordingSection } from '../organisms/RecordingSection'
import { StopsSection } from '../organisms/StopsSection'
import { TremulantsSection } from '../organisms/TremulantsSection'
import { type Section, Shell } from '../templates/Shell'

interface PlayPageProps {
  tab: string
  onTabChange: (tab: string) => void
}

export const PlayPage = ({ tab, onTabChange }: PlayPageProps) => {
  const { data: organ } = useOrgan()
  const [channel, setChannel] = useState(0)

  const sections: Section[] = [
    {
      id: 'console',
      label: t('console_tab'),
      hint: t('console_mode_hint'),
      content: <ConsoleSection />
    },
    {
      id: 'presets',
      label: t('tab_presets'),
      hint: t('presets_hint'),
      content: <PresetsSection />
    },
    {
      id: 'stops',
      label: t('tab_stops'),
      hint: t('stops_channel_hint'),
      extra: <SelectSetting label={t('stops_channel_label')} value={channel} choices={channelChoices()} onSelect={setChannel} />,
      content: <StopsSection channel={channel} />
    },
    {
      id: 'tremulants',
      label: t('tab_tremulants'),
      hint: t('tremulants_hint'),
      content: <TremulantsSection />
    },
    { id: 'audio', label: t('tab_audio'), content: <AudioSection /> },
    { id: 'recording', label: t('tab_recording'), content: <RecordingSection /> },
    {
      id: 'organs',
      label: t('tab_organs'),
      hint: t('organs_hint'),
      extra: <AddOrganButton />,
      content: <OrgansSection />
    }
  ]

  return (
    <Shell
      title={organ?.name || 'Rusty Pipes'}
      tab={tab}
      onTabChange={onTabChange}
      sections={sections}
      actions={
        <Button
          variant="destructive"
          className="bg-destructive! font-bold tracking-wider"
          onClick={() => void attempt(api.panic, 'err_panic_fmt', t('toast_panic'))}>
          {t('topbar_panic')}
        </Button>
      }
    />
  )
}
