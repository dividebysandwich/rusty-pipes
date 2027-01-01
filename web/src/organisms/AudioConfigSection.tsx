import { useState } from 'react'
import { Button } from '../atoms/button'
import { attempt, changeSetting } from '../lib/actions'
import { api, type Config } from '../lib/api'
import { t } from '../lib/i18n'
import { Card } from '../molecules/Card'
import { type Choice, SelectSetting } from '../molecules/SelectSetting'
import { SliderSetting } from '../molecules/SliderSetting'
import { FileBrowser } from './FileBrowser'

export const AudioConfigSection = ({ config }: { config: Config }) => {
  const [isBrowsing, setIsBrowsing] = useState(false)
  const { settings } = config

  const devices: Choice<string | null>[] = [
    { value: null, label: t('config_audio_device_default') },
    ...config.available_audio_devices.map(name => ({ value: name, label: name }))
  ]
  const reverbs: Choice<string | null>[] = [
    { value: null, label: t('config_reverb_none') },
    ...config.available_ir_files.map(({ name, path }) => ({ value: path, label: name }))
  ]
  // A file from another folder isn't in the list
  const irFile = settings.ir_file
  if (irFile && !reverbs.some(({ value }) => value === irFile)) {
    reverbs.push({ value: irFile, label: irFile.split(/[\\/]/).at(-1) ?? irFile })
  }

  return (
    <>
      <Card title={t('config_audio_device_heading')}>
        <SelectSetting
          label={t('config_audio_device_heading')}
          className="w-full"
          value={config.selected_audio_device_name}
          choices={devices}
          onSelect={name => void attempt(() => api.setAudioDevice(name), 'err_audio_device_fmt')}
        />
      </Card>
      <Card title={t('config_sample_rate_heading')}>
        <div className="flex flex-wrap items-center gap-3">
          <SelectSetting
            label={t('config_sample_rate_heading')}
            value={settings.sample_rate}
            choices={config.available_sample_rates.map(rate => ({
              value: rate,
              label: `${rate} Hz`
            }))}
            onSelect={rate => void attempt(() => api.setSampleRate(rate), 'err_sample_rate_fmt')}
          />
          <span className="text-sm text-muted-foreground">{t('config_sample_rate_hint')}</span>
        </div>
      </Card>
      <Card title={t('config_reverb_heading')}>
        <div className="mb-3 flex items-center gap-3">
          <SelectSetting
            label={t('config_reverb_heading')}
            className="flex-1"
            value={irFile}
            choices={reverbs}
            onSelect={path => void attempt(() => api.setIrFile(path), 'err_ir_file_fmt')}
          />
          <Button variant="outline" onClick={() => setIsBrowsing(true)}>
            {t('config_btn_browse')}
          </Button>
        </div>
        <div className="flex items-center gap-3">
          <span>{t('audio_mix_label')}</span>
          <div className="flex-1">
            <SliderSetting
              label={t('audio_mix_label')}
              value={settings.reverb_mix}
              min={0}
              max={1}
              step={0.01}
              decimals={2}
              onCommit={reverb_mix => void changeSetting({ reverb_mix }, 'err_mix_fmt')}
            />
          </div>
        </div>
      </Card>
      <Card title={t('audio_master_gain')}>
        <SliderSetting
          label={t('audio_master_gain')}
          value={settings.gain}
          min={0}
          max={1}
          step={0.01}
          decimals={2}
          onCommit={gain => void changeSetting({ gain }, 'err_gain_fmt')}
        />
      </Card>
      <Card title={t('audio_polyphony')}>
        <SliderSetting
          label={t('audio_polyphony')}
          value={settings.polyphony}
          min={1}
          max={2048}
          step={1}
          onCommit={polyphony => void changeSetting({ polyphony }, 'err_polyphony_fmt')}
        />
      </Card>
      {isBrowsing && (
        <FileBrowser
          title={t('file_browser_title_ir')}
          extensions="wav,flac,mp3"
          onPick={path => void attempt(() => api.setIrFile(path), 'err_ir_file_fmt', t('config_ir_selected_fmt', { path }))}
          onClose={() => setIsBrowsing(false)}
        />
      )}
    </>
  )
}
