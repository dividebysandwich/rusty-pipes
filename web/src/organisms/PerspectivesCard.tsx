import { Button } from '../atoms/button'
import { Checkbox } from '../atoms/checkbox'
import { attempt } from '../lib/actions'
import { api, type Console } from '../lib/api'
import { operate } from '../lib/console'
import { t } from '../lib/i18n'
import { Card } from '../molecules/Card'
import { SliderSetting } from '../molecules/SliderSetting'

const MAX_LEVEL_PERCENT = 200

export const PerspectivesCard = ({ perspectives, needs_reload }: Pick<Console, 'perspectives' | 'needs_reload'>) => {
  return (
    <Card title={t('console_perspectives')}>
      <p className="mb-3 text-sm text-muted-foreground">{t('console_perspective_hint')}</p>
      <div className="flex flex-col gap-2">
        {perspectives.map(({ index, name, level, loaded, enabled }) => (
          <div key={index}>
            <label className="flex items-center gap-2 text-sm">
              <Checkbox
                checked={enabled}
                onCheckedChange={checked => void operate({ action: 'set_perspective_enabled', index, on: checked === true })}
              />
              {loaded ? name : `${name} (${t('console_not_loaded')})`}
            </label>
            <SliderSetting
              label={name}
              value={Math.round(level * 100)}
              min={0}
              max={MAX_LEVEL_PERCENT}
              step={1}
              unit="%"
              onCommit={percent => void operate({ action: 'set_perspective_level', index, level: percent / 100 })}
            />
          </div>
        ))}
      </div>
      {needs_reload && (
        <div className="mt-3 flex flex-wrap items-center gap-3">
          <Button onClick={() => void attempt(api.reloadOrgan, 'console_err_fmt')}>{t('console_reload')}</Button>
          <p className="text-sm text-muted-foreground">{t('console_reload_hint')}</p>
        </div>
      )}
    </Card>
  )
}
