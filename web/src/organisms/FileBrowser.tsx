import { useQuery } from '@tanstack/react-query'
import { ArrowUpIcon, FileIcon, FolderIcon } from 'lucide-react'
import { useState } from 'react'
import { Button } from '../atoms/button'
import { Dialog, DialogClose, DialogContent, DialogFooter, DialogHeader, DialogTitle } from '../atoms/dialog'
import { attempt } from '../lib/actions'
import { api } from '../lib/api'
import { formatFileSize } from '../lib/format'
import { t } from '../lib/i18n'
import { queryClient } from '../lib/queries'

const FRESH_MS = 1000

interface FileBrowserProps {
  title: string
  /** Allowed file extensions, separated by commas */
  extensions: string
  onPick: (path: string) => void
  onClose: () => void
}

export const FileBrowser = ({ title, extensions, onPick, onClose }: FileBrowserProps) => {
  const [path, setPath] = useState<string | null>(null)
  const folderQuery = (path: string | null) => ({
    queryKey: ['browse', path, extensions],
    queryFn: () => api.browse(path, extensions),
    staleTime: FRESH_MS,
    retry: false
  })
  const { data: folder, error } = useQuery(folderQuery(path))
  // Stays in the last folder if the next one can't be read
  const open = (next: string | null) =>
    attempt(async () => {
      await queryClient.fetchQuery(folderQuery(next))
      setPath(next)
    }, 'err_browse_fmt')
  const upLabel = t('file_browser_up_title')

  return (
    <Dialog open onOpenChange={onClose}>
      <DialogContent showCloseButton={false} aria-describedby={undefined}>
        <DialogHeader>
          <DialogTitle>{title}</DialogTitle>
        </DialogHeader>
        <div className="flex min-w-0 items-center gap-2">
          <Button
            variant="outline"
            size="icon"
            title={upLabel}
            aria-label={upLabel}
            disabled={!folder?.parent_path}
            onClick={() => void open(folder?.parent_path ?? null)}>
            <ArrowUpIcon />
          </Button>
          <span className="min-w-0 truncate font-mono text-sm text-muted-foreground">
            {folder?.is_drives_view ? t('file_browser_drives_label') : folder?.current_path}
          </span>
        </div>
        {error && (
          <p role="alert" className="text-sm break-all text-destructive">
            {t('err_browse_fmt', { err: error.message })}
          </p>
        )}
        {folder?.entries.length === 0 ? (
          <p className="text-sm text-muted-foreground">{t('file_browser_empty')}</p>
        ) : (
          <ul className="max-h-[50vh] min-w-0 divide-y overflow-y-auto rounded-md border bg-background">
            {folder?.entries.map(entry => (
              <li key={entry.path}>
                <button
                  type="button"
                  className="flex w-full min-w-0 items-center gap-2.5 px-3 py-2 text-left outline-none hover:bg-accent focus-visible:bg-accent"
                  onClick={() => {
                    if (entry.is_dir) {
                      void open(entry.path)
                    } else {
                      onClose()
                      onPick(entry.path)
                    }
                  }}>
                  {entry.is_dir ? (
                    <FolderIcon className="size-4 shrink-0 text-primary" />
                  ) : (
                    <FileIcon className="size-4 shrink-0 text-muted-foreground" />
                  )}
                  <span className="min-w-0 flex-1 truncate">{entry.name}</span>
                  {!entry.is_dir && entry.size !== null && (
                    <span className="text-xs text-muted-foreground tabular-nums">{formatFileSize(entry.size)}</span>
                  )}
                </button>
              </li>
            ))}
          </ul>
        )}
        <DialogFooter>
          <DialogClose asChild>
            <Button variant="ghost">{t('modal_btn_cancel')}</Button>
          </DialogClose>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
