import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from '../atoms/dialog'
import { Progress } from '../atoms/progress'
import { useConnection } from '../lib/connection'
import { t } from '../lib/i18n'

export const LoadingDialog = () => {
  const { loading } = useConnection()
  if (!loading) return null
  return (
    <Dialog open>
      <DialogContent showCloseButton={false} className="sm:max-w-md">
        <DialogHeader>
          <DialogTitle>{t('toast_loading_organ')}</DialogTitle>
        </DialogHeader>
        <Progress value={loading.percent * 100} className="h-3" />
        <DialogDescription className="truncate tabular-nums">{loading.message || '…'}</DialogDescription>
      </DialogContent>
    </Dialog>
  )
}
