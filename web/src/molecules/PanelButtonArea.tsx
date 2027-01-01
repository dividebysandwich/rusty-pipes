import type { PanelButton } from '../lib/api'
import { usePress } from '../lib/press'

interface PanelButtonAreaProps {
  button: PanelButton
  on: boolean
  onTap: () => void
  onLongPress: () => void
}

export const PanelButtonArea = ({ button, on, onTap, onLongPress }: PanelButtonAreaProps) => {
  const { hit, radius, name } = button
  const [left, top, width, height] = hit
  const place = radius > 0 ? { left, top, width: 2 * radius, height: 2 * radius, borderRadius: '50%' } : { left, top, width, height }
  return (
    <button
      type="button"
      aria-label={name}
      aria-pressed={on}
      title={name}
      className="absolute"
      style={place}
      {...usePress(onTap, onLongPress)}
    />
  )
}
