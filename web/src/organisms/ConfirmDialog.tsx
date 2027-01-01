import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle
} from '../atoms/alert-dialog'
import { t } from '../lib/i18n'

interface ConfirmDialogProps {
  question: string
  confirmLabel: string
  onConfirm: () => void
  onClose: () => void
}

export const ConfirmDialog = ({ question, confirmLabel, onConfirm, onClose }: ConfirmDialogProps) => {
  return (
    <AlertDialog open onOpenChange={onClose}>
      <AlertDialogContent aria-describedby={undefined}>
        <AlertDialogHeader>
          <AlertDialogTitle>{question}</AlertDialogTitle>
        </AlertDialogHeader>
        <AlertDialogFooter>
          <AlertDialogCancel>{t('modal_btn_cancel')}</AlertDialogCancel>
          <AlertDialogAction onClick={onConfirm}>{confirmLabel}</AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  )
}
