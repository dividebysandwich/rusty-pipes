import { useState } from 'react'
import { Button } from '../atoms/button'
import { attempt } from '../lib/actions'
import { api } from '../lib/api'
import { t } from '../lib/i18n'
import { FileBrowser } from './FileBrowser'

export const AddOrganButton = () => {
  const [isBrowsing, setIsBrowsing] = useState(false)
  return (
    <>
      <Button variant="outline" onClick={() => setIsBrowsing(true)}>
        {t('config_btn_add_organ')}
      </Button>
      {isBrowsing && (
        <FileBrowser
          title={t('file_browser_title_organ')}
          extensions="organ,orgue,Organ_Hauptwerk_xml,xml"
          onPick={path => void attempt(() => api.addOrgan(path), 'err_update_fmt', t('config_added_organ_fmt', { path }))}
          onClose={() => setIsBrowsing(false)}
        />
      )}
    </>
  )
}
