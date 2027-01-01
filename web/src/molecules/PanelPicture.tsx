import { cn } from 'cn'

/** All pictures of an element are loaded at once, so that it doesn't flicker when it changes. */
export const PanelPicture = ({ url, shown = true }: { url: string; shown?: boolean }) => {
  return (
    <img
      src={url}
      alt=""
      draggable={false}
      className={cn('pointer-events-none absolute inset-0 size-full max-w-none', !shown && 'invisible')}
    />
  )
}
