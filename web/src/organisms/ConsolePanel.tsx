import { useCallback, useLayoutEffect, useRef, useState } from 'react'
import type { Console, Panel, PanelElement, PanelKeyboard } from '../lib/api'
import { findLearnable, isTargetOn, type Learnable, listActions, operate } from '../lib/console'
import { keyId, useHeldKeys } from '../lib/heldKeys'
import { useTremulants } from '../lib/queries'
import { PanelBox } from '../molecules/PanelBox'
import { PanelButtonArea } from '../molecules/PanelButtonArea'
import { PanelElementView } from './PanelElementView'
import { PanelSwell } from './PanelSwell'

const MIN_HEIGHT_PX = 240
/** More than the padding of the page, otherwise the panel makes a scrollbar that makes it smaller again. */
const MARGIN_PX = 28

interface ConsolePanelProps {
  console: Console
  panel: Panel
  organId: string | null
  onLearn: (learnable: Learnable) => void
}

/** Scales the panel to the width of the page and the height of the window. */
const useScale = ({ width, height }: Panel) => {
  const stage = useRef<HTMLDivElement>(null)
  const [room, setRoom] = useState({ width: 0, height: 0 })
  useLayoutEffect(() => {
    const measure = () => {
      if (!stage.current) return
      const top = stage.current.getBoundingClientRect().top + window.scrollY
      setRoom({ width: stage.current.clientWidth, height: window.innerHeight - top - MARGIN_PX })
    }
    measure()
    const observer = new ResizeObserver(measure)
    if (stage.current) observer.observe(stage.current)
    window.addEventListener('resize', measure)
    return () => {
      observer.disconnect()
      window.removeEventListener('resize', measure)
    }
  }, [])
  const isLow = room.height < MIN_HEIGHT_PX
  const scale = Math.min(room.width / width, (isLow ? MIN_HEIGHT_PX : room.height) / height)
  // In a low window the page always scrolls, for the same reason as above
  const stageHeight = Math.max(height * scale, isLow ? MIN_HEIGHT_PX : 0)
  return { stage, scale, left: (room.width - width * scale) / 2, stageHeight }
}

const KeyAreas = ({ keyboard, sharp }: { keyboard: PanelKeyboard; sharp: boolean }) => {
  const keys = keyboard.keys.filter(key => key.sharp === sharp)
  return keys.map(({ note, rect, hit }, index) => (
    // Some organs leave gaps between the sensitive areas of their keys
    <PanelBox
      key={index}
      rect={[rect[0], hit[1], rect[2], hit[3]]}
      data-manual={keyboard.manual}
      data-note={note}
      className="cursor-pointer touch-none"
    />
  ))
}

export const ConsolePanel = ({ console, panel, organId, onLearn }: ConsolePanelProps) => {
  const { data: tremulants = [] } = useTremulants()
  const { stage, scale, left, stageHeight } = useScale(panel)
  const { held, press } = useHeldKeys()
  const imageUrl = useCallback(
    (image: number | null) => (image === null ? undefined : `/console/panels/image/${image}?o=${encodeURIComponent(organId ?? '')}`),
    [organId]
  )

  const allTremulants = [...tremulants, ...console.manuals.flatMap(manual => manual.tremulants)]
  const activeTremulants = new Set(allTremulants.filter(tremulant => tremulant.active).map(tremulant => tremulant.id))
  const keysOfOthers = console.manuals.flatMap(manual => manual.held_keys.map(note => keyId({ manual: manual.index, note })))
  const heldKeys = new Set([...held, ...keysOfOthers])
  const isOn = (element: PanelElement) => element.type === 'button' && isTargetOn(console, activeTremulants, element.target)
  const findPosition = (element: PanelElement) => {
    if (element.type !== 'enclosure') return 0
    return console.enclosures.find(enclosure => enclosure.index === element.enclosure)?.position ?? 0
  }

  return (
    <div ref={stage} className="relative w-full overflow-hidden rounded-lg bg-[#181412]" style={{ height: stageHeight }}>
      <div
        className="absolute top-0 left-0 origin-top-left overflow-hidden select-none"
        style={{ width: panel.width, height: panel.height, transform: `translate(${left}px, 0) scale(${scale})` }}
        onPointerDown={press}>
        {panel.elements.map((element, index) => (
          <PanelElementView
            key={index}
            element={element}
            imageUrl={imageUrl}
            isOn={isOn(element)}
            position={findPosition(element)}
            heldKeys={heldKeys}
          />
        ))}
        {panel.elements.map((element, index) => {
          if (element.type === 'button' && element.target.kind !== 'fixed') {
            return (
              <PanelButtonArea
                key={index}
                button={element}
                on={isOn(element)}
                onTap={() => void operate(...listActions(console, activeTremulants, element.target))}
                onLongPress={() => {
                  const learnable = findLearnable(console, element.target)
                  if (learnable) onLearn(learnable)
                }}
              />
            )
          }
          if (element.type === 'enclosure' && element.enclosure !== null) {
            return <PanelSwell key={index} hit={element.hit} name={element.name} index={element.enclosure} />
          }
          if (element.type === 'keyboard') return <KeyAreas key={index} keyboard={element} sharp={false} />
          return null
        })}
        {panel.elements.map((element, index) => element.type === 'keyboard' && <KeyAreas key={index} keyboard={element} sharp />)}
      </div>
    </div>
  )
}
