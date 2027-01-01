import { QueryClientProvider } from '@tanstack/react-query'
import { createRoot } from 'react-dom/client'
import { App } from './App'
import { connect, reconnectNow, refetchAll } from './lib/connection'
import { queryClient } from './lib/queries'

const root = document.getElementById('root')
if (!root) throw new Error('missing #root in index.html')

createRoot(root).render(
  <QueryClientProvider client={queryClient}>
    <App />
  </QueryClientProvider>
)

void refetchAll()
connect()
window.addEventListener('online', reconnectNow)
document.addEventListener('visibilitychange', () => {
  if (document.visibilityState === 'visible') reconnectNow()
})
