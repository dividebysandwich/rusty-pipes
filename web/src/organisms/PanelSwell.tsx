import { type PointerEvent, useRef } from 'react'
import type { PanelEnclosure } from '../lib/api'
import { operate } from '../lib/console'
import { PanelBox } from '../molecules/PanelBox'

/** The area of a swell pedal. Dragging up opens it. */
export const PanelSwell = ({ hit, name, index }: Pick<PanelEnclosure, 'hit' | 'name'> & { index: number }) => {
  const drag = useRef({ isDragging: false, isSending: false, wanted: undefined as number | undefined })

  // One request at a time, and only the newest position
  const send = async () => {
    const { isSending, wanted } = drag.current
    if (isSending || wanted === undefined) return
    drag.current.isSending = true
    drag.current.wanted = undefined
    await operate({ action: 'set_enclosure', index, position: wanted })
    drag.current.isSending = false
    await send()
  }
  const move = (event: PointerEvent) => {
    if (!drag.current.isDragging) return
    const box = event.currentTarget.getBoundingClientRect()
    drag.current.wanted = Math.min(1, Math.max(0, 1 - (event.clientY - box.top) / Math.max(1, box.height)))
    void send()
  }
  const stop = () => {
    drag.current.isDragging = false
  }

  return (
    <PanelBox
      rect={hit}
      title={name}
      className="cursor-pointer touch-none"
      onPointerDown={event => {
        if (event.pointerType === 'mouse' && event.button !== 0) return
        event.preventDefault()
        event.currentTarget.setPointerCapture(event.pointerId)
        drag.current.isDragging = true
        move(event)
      }}
      onPointerMove={move}
      onPointerUp={stop}
      onPointerCancel={stop}
    />
  )
}
