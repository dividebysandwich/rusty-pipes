import { cn } from 'cn'
import type { ComponentProps } from 'react'
import type { Rect } from '../lib/api'

/** Something at its place on a console panel, in pixels of the panel. */
export const PanelBox = ({ rect, className, style, ...props }: ComponentProps<'div'> & { rect: Rect }) => {
  const [left, top, width, height] = rect
  return <div className={cn('absolute', className)} style={{ left, top, width, height, ...style }} {...props} />
}
