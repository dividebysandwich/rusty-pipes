import { type PointerEvent as ReactPointerEvent, useCallback, useEffect, useRef, useState } from 'react'
import { api } from './api'

interface Key {
  manual: number
  note: number
}

export const keyId = ({ manual, note }: Key) => `${manual}:${note}`

const findKeyAt = (x: number, y: number): Key | undefined => {
  const element = document.elementFromPoint(x, y)?.closest<HTMLElement>('[data-note]')
  return element ? { manual: Number(element.dataset.manual), note: Number(element.dataset.note) } : undefined
}

/** Plays the keys under the pointers. Each finger holds one key and can slide to the next. */
export const useHeldKeys = () => {
  const fingers = useRef(new Map<number, Key>())
  const [held, setHeld] = useState<ReadonlySet<string>>(new Set())

  const move = useCallback((finger: number, key: Key | undefined) => {
    const isHeld = (key: Key) => [...fingers.current.values()].some(other => keyId(other) === keyId(key))
    const previous = fingers.current.get(finger)
    if (key && previous && keyId(key) === keyId(previous)) return
    const isNew = key !== undefined && !isHeld(key)
    fingers.current.delete(finger)
    if (key) fingers.current.set(finger, key)
    if (previous && !isHeld(previous)) api.playKey(previous.manual, previous.note, false).catch(console.warn)
    if (key && isNew) api.playKey(key.manual, key.note, true).catch(console.warn)
    setHeld(new Set([...fingers.current.values()].map(keyId)))
  }, [])

  useEffect(() => {
    const slide = (event: PointerEvent) => {
      const key = fingers.current.has(event.pointerId) && findKeyAt(event.clientX, event.clientY)
      if (key) move(event.pointerId, key)
    }
    const release = (event: PointerEvent) => {
      if (fingers.current.has(event.pointerId)) move(event.pointerId, undefined)
    }
    const releaseAll = () => {
      for (const finger of fingers.current.keys()) move(finger, undefined)
    }
    window.addEventListener('pointermove', slide)
    window.addEventListener('pointerup', release)
    window.addEventListener('pointercancel', release)
    window.addEventListener('blur', releaseAll)
    return () => {
      window.removeEventListener('pointermove', slide)
      window.removeEventListener('pointerup', release)
      window.removeEventListener('pointercancel', release)
      window.removeEventListener('blur', releaseAll)
      releaseAll()
    }
  }, [move])

  const press = (event: ReactPointerEvent) => {
    if (event.pointerType === 'mouse' && event.button !== 0) return
    const key = findKeyAt(event.clientX, event.clientY)
    if (!key) return
    event.preventDefault()
    move(event.pointerId, key)
  }
  return { held, press }
}
