import { useQuery } from '@tanstack/react-query'
import { useState } from 'react'
import { Toaster } from './atoms/sonner'
import { api } from './lib/api'
import { useConnection } from './lib/connection'
import { LearnDialog } from './organisms/LearnDialog'
import { LoadingDialog } from './organisms/LoadingDialog'
import { ConfigPage } from './pages/ConfigPage'
import { PlayPage } from './pages/PlayPage'

export const App = () => {
  const { mode } = useConnection()
  // Kept here, because the page is gone while another organ loads
  const [tab, setTab] = useState(() => location.hash.slice(1) || 'console')
  // Rendering here again updates the texts of the whole page
  const { data: translations } = useQuery({
    queryKey: ['translations'],
    queryFn: api.translations,
    enabled: false
  })
  if (!translations) return null

  return (
    <>
      {mode === 'play' && <PlayPage tab={tab} onTabChange={setTab} />}
      {mode === 'config' && <ConfigPage translations={translations} />}
      <LearnDialog />
      <LoadingDialog />
      <Toaster position="bottom-center" />
    </>
  )
}
