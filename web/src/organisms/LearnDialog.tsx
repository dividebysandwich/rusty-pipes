import { cn } from 'cn'
import { Button } from '../atoms/button'
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from '../atoms/dialog'
import { cancelLearning, useConnection } from '../lib/connection'
import { t } from '../lib/i18n'

export const LearnDialog = () => {
  const { learning } = useConnection()
  if (!learning) return null
  const { target, state, event } = learning
  const status = {
    waiting: t('learn_waiting'),
    captured: t('learn_done'),
    timed_out: t('learn_timed_out')
  }[state]

  return (
    <Dialog open onOpenChange={cancelLearning}>
      <DialogContent showCloseButton={false} className="sm:max-w-sm">
        <DialogHeader>
          <DialogTitle>{t('modal_learn_title')}</DialogTitle>
          <DialogDescription>{target}</DialogDescription>
        </DialogHeader>
        <output className="flex items-center gap-3">
          <span
            className={cn(
              'size-3 rounded-full',
              state === 'waiting' && 'animate-pulse bg-primary',
              state === 'captured' && 'bg-success',
              state === 'timed_out' && 'bg-destructive'
            )}
          />
          {status}
        </output>
        {event && <p className="text-sm break-all text-muted-foreground">{event}</p>}
        <DialogFooter>
          <Button variant="ghost" onClick={cancelLearning}>
            {t('modal_btn_cancel')}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
