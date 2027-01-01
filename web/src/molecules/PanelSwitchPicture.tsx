import { cn } from 'cn'
import { memo } from 'react'
import type { PanelText, Rect } from '../lib/api'
import { PanelBox } from './PanelBox'
import { PanelLabel } from './PanelLabel'
import { PanelPicture } from './PanelPicture'

interface PanelSwitchPictureProps {
  rect: Rect
  on: boolean
  onUrl: string | undefined
  offUrl: string | undefined
  text?: PanelText | null
  /** Of the shape that is drawn if there is no picture */
  className: string
}

/** A button or a key. Memoized because a console has hundreds of them. */
export const PanelSwitchPicture = memo(({ rect, on, onUrl, offUrl, text, className }: PanelSwitchPictureProps) => {
  const urls = { on: onUrl ?? offUrl, off: offUrl ?? onUrl }
  return (
    <PanelBox rect={rect} className={cn(!urls.on && className)} data-on={on || undefined}>
      {urls.off && <PanelPicture url={urls.off} shown={!on} />}
      {urls.on && <PanelPicture url={urls.on} shown={on} />}
      {text && <PanelLabel text={text} origin={rect} />}
    </PanelBox>
  )
})
