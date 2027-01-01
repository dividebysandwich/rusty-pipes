import type { PanelText, Rect } from '../lib/api'
import { PanelBox } from './PanelBox'

/** `origin` is the place of the element that the text belongs to. */
export const PanelLabel = ({ text, origin }: { text: PanelText; origin: Rect }) => {
  const [left, top, width, height] = text.rect
  return (
    <PanelBox
      rect={[left - origin[0], top - origin[1], width, height]}
      className="pointer-events-none flex items-center justify-center text-center leading-[1.1]"
      style={{ color: `rgb(${text.color.join(' ')})`, fontSize: text.size }}>
      <span style={{ maxWidth: text.wrap }}>{text.text}</span>
    </PanelBox>
  )
}
