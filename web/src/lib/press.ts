import { type MouseEvent, type PointerEvent, type TouchEvent, useRef } from 'react'

const LONG_PRESS_MS = 500
const MAX_MOVE_PX = 8

/** Handlers of an element that can be tapped, and pressed for long or clicked with the right button. */
export const usePress = (onTap: () => void, onLongPress?: () => void) => {
  const press = useRef({ timer: undefined as Timer | undefined, wasLong: false, wasTouch: false, x: 0, y: 0 })

  const cancel = () => clearTimeout(press.current.timer)
  const longPress = () => {
    cancel()
    // Touch screens report a long press as a right click, too
    if (press.current.wasLong || !onLongPress) return
    press.current.wasLong = true
    onLongPress()
  }

  return {
    onPointerDown: (event: PointerEvent) => {
      cancel()
      press.current = {
        timer: event.button === 0 ? setTimeout(longPress, LONG_PRESS_MS) : undefined,
        wasLong: false,
        wasTouch: false,
        x: event.clientX,
        y: event.clientY
      }
    },
    onPointerMove: (event: PointerEvent) => {
      const { x, y } = press.current
      if (Math.hypot(event.clientX - x, event.clientY - y) > MAX_MOVE_PX) cancel()
    },
    onPointerUp: (event: PointerEvent) => {
      cancel()
      // Browsers only make a click of the first finger, and others may hold keys meanwhile
      if (event.pointerType !== 'touch' || press.current.wasLong) return
      if (!event.currentTarget.contains(document.elementFromPoint(event.clientX, event.clientY))) return
      press.current.wasTouch = true
      onTap()
    },
    onTouchEnd: (event: TouchEvent) => {
      // Otherwise the click of the same touch hits what the tap has opened
      if (press.current.wasTouch && event.cancelable) event.preventDefault()
    },
    onPointerCancel: cancel,
    onPointerLeave: cancel,
    onContextMenu: (event: MouseEvent) => {
      event.preventDefault()
      longPress()
    },
    onClick: (event: MouseEvent) => {
      // The click that ends a long press or a touch doesn't count. Clicks of the keyboard have no detail.
      const { wasLong, wasTouch } = press.current
      if (event.detail === 0 || !(wasLong || wasTouch)) onTap()
    }
  }
}
