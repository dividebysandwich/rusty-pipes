import type { ReactNode } from 'react'
import { Button } from '../atoms/button'
import { Dialog, DialogClose, DialogContent, DialogDescription, DialogHeader, DialogTitle } from '../atoms/dialog'
import { t } from '../lib/i18n'

interface Action {
  label: string
  onSelect: () => void
  variant?: 'default' | 'secondary' | 'destructive'
  disabled?: boolean
}

interface ActionDialogProps {
  title: string
  description?: ReactNode
  actions: Action[]
  onClose: () => void
}

export const ActionDialog = ({ title, description, actions, onClose }: ActionDialogProps) => {
  return (
    <Dialog open onOpenChange={onClose}>
      <DialogContent showCloseButton={false} className="sm:max-w-sm" aria-describedby={undefined}>
        <DialogHeader>
          <DialogTitle>{title}</DialogTitle>
          {description && <DialogDescription>{description}</DialogDescription>}
        </DialogHeader>
        <div className="flex flex-col gap-2">
          {actions.map(({ label, onSelect, variant = 'secondary', disabled }) => (
            <Button
              key={label}
              variant={variant}
              disabled={disabled}
              onClick={() => {
                onClose()
                onSelect()
              }}>
              {label}
            </Button>
          ))}
          <DialogClose asChild>
            <Button variant="ghost">{t('modal_btn_cancel')}</Button>
          </DialogClose>
        </div>
      </DialogContent>
    </Dialog>
  )
}
