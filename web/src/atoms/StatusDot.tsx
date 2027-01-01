import { cn } from 'cn'
import { useConnection } from '../lib/connection'
import { t } from '../lib/i18n'

export const StatusDot = () => {
  const { status } = useConnection()
  const label = {
    connected: t('status_connected'),
    connecting: t('status_connecting'),
    reconnecting: t('status_connecting')
  }[status]
  return (
    <output
      aria-label={label}
      title={label}
      className={cn(
        'size-2.5 shrink-0 rounded-full',
        status === 'connected' && 'bg-success shadow-[0_0_6px] shadow-success/50',
        status === 'connecting' && 'animate-pulse bg-yellow-400',
        status === 'reconnecting' && 'animate-pulse bg-destructive'
      )}
    />
  )
}
