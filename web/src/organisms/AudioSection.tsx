import { attempt } from '../lib/actions'
import { api, type AudioSettings } from '../lib/api'
import { t } from '../lib/i18n'
import { patchAudio, refresh, useAudio, useReverbs } from '../lib/queries'
import { Card } from '../molecules/Card'
import { type Choice, SelectSetting } from '../molecules/SelectSetting'
import { SliderSetting } from '../molecules/SliderSetting'

const change = async (settings: Partial<AudioSettings>, save: () => Promise<unknown>, errorKey: string) => {
  patchAudio(settings)
  if (!(await attempt(save, errorKey))) await refresh('audio')
}

export const AudioSection = () => {
  const { data: audio } = useAudio()
  const { data: reverbs = [] } = useReverbs()
  if (!audio) return null

  const reverbChoices: Choice<number | null>[] = [
    { value: null, label: t('reverb_disabled') },
    ...reverbs.map(({ index, name }) => ({ value: index, label: name }))
  ]
  return (
    <>
      <Card title={t('audio_master_gain')}>
        <SliderSetting
          label={t('audio_master_gain')}
          value={audio.gain}
          min={0}
          max={2}
          step={0.01}
          decimals={2}
          onCommit={gain => void change({ gain }, () => api.setGain(gain), 'err_gain_fmt')}
        />
      </Card>
      <Card title={t('audio_polyphony')}>
        <SliderSetting
          label={t('audio_polyphony')}
          value={audio.polyphony}
          min={16}
          max={512}
          step={16}
          onCommit={polyphony => void change({ polyphony }, () => api.setPolyphony(polyphony), 'err_polyphony_fmt')}
        />
      </Card>
      <Card title={t('audio_reverb_heading')}>
        <div className="mb-3 flex flex-wrap items-center gap-3">
          <span>{t('audio_ir_label')}</span>
          <SelectSetting
            label={t('audio_ir_label')}
            className="flex-1"
            value={audio.active_reverb_index}
            choices={reverbChoices}
            onSelect={index => void change({ active_reverb_index: index }, () => api.selectReverb(index ?? -1), 'err_reverb_fmt')}
          />
        </div>
        <div className="flex items-center gap-3">
          <span>{t('audio_mix_label')}</span>
          <div className="flex-1">
            <SliderSetting
              label={t('audio_mix_label')}
              value={audio.reverb_mix}
              min={0}
              max={1}
              step={0.01}
              decimals={2}
              onCommit={mix => void change({ reverb_mix: mix }, () => api.setReverbMix(mix), 'err_mix_fmt')}
            />
          </div>
        </div>
      </Card>
    </>
  )
}
