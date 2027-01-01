import { cn } from 'cn'
import { Checkbox } from '../atoms/checkbox'
import { changeSetting } from '../lib/actions'
import type { AudioConfig, Config } from '../lib/api'
import { t } from '../lib/i18n'
import { Card } from '../molecules/Card'
import { NumberSetting } from '../molecules/NumberSetting'
import { SliderSetting } from '../molecules/SliderSetting'

export const AdvancedSection = ({ config: { settings } }: { config: Config }) => {
  return (
    <>
      <Card title={t('config_buffer_heading')}>
        <div className="flex flex-wrap items-center gap-3">
          <NumberSetting
            label={t('config_buffer_heading')}
            value={settings.audio_buffer_frames}
            min={32}
            max={4096}
            step={32}
            onCommit={audio_buffer_frames => void changeSetting({ audio_buffer_frames }, 'err_buffer_fmt')}
          />
          <span className="text-sm text-muted-foreground">{t('config_buffer_hint')}</span>
        </div>
      </Card>
      <Card title={t('config_max_ram_heading')}>
        <SliderSetting
          label={t('config_max_ram_heading')}
          value={settings.max_ram_gb}
          min={0.1}
          max={64}
          step={0.1}
          decimals={1}
          disabled={settings.precache}
          onCommit={max_ram_gb => void changeSetting({ max_ram_gb }, 'err_ram_fmt')}
        />
        <p className="mt-2 text-sm text-muted-foreground">{t('config_max_ram_hint')}</p>
      </Card>
      <Card title={t('config_options_heading')}>
        <div className="flex flex-col gap-3">
          <Option settings={settings} name="precache" label={t('config_chk_precache')} />
          <Option
            settings={settings}
            name="compress_precache"
            label={t('config_chk_compress')}
            title={t('config_tooltip_compress')}
            className="ml-7"
            disabled={!settings.precache}
          />
          <Option settings={settings} name="convert_to_16bit" label={t('config_chk_convert')} />
          <Option settings={settings} name="original_tuning" label={t('config_chk_tuning')} />
        </div>
      </Card>
    </>
  )
}

interface OptionProps {
  settings: AudioConfig
  name: 'precache' | 'compress_precache' | 'convert_to_16bit' | 'original_tuning'
  label: string
  title?: string
  className?: string
  disabled?: boolean
}

const Option = ({ settings, name, label, title, className, disabled }: OptionProps) => {
  return (
    <label title={title} className={cn('flex w-fit items-center gap-3', disabled && 'opacity-50', className)}>
      <Checkbox
        checked={settings[name]}
        disabled={disabled}
        onCheckedChange={checked => void changeSetting({ [name]: checked === true }, 'err_update_fmt')}
      />
      {label}
    </label>
  )
}
