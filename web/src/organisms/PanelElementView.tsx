import type { PanelElement } from '../lib/api'
import { keyId } from '../lib/heldKeys'
import { PanelBox } from '../molecules/PanelBox'
import { PanelLabel } from '../molecules/PanelLabel'
import { PanelPicture } from '../molecules/PanelPicture'
import { PanelSwitchPicture } from '../molecules/PanelSwitchPicture'

interface PanelElementViewProps {
  element: PanelElement
  imageUrl: (image: number | null) => string | undefined
  isOn: boolean
  /** Of swell pedals, from 0 to 1 */
  position: number
  heldKeys: ReadonlySet<string>
}

const KNOB =
  'rounded-full shadow-[inset_0_0_0_3px_#3c2818,0_2px_3px_#0007] data-on:bg-[#ffecaa] data-on:shadow-[inset_0_0_0_3px_#e69628,0_2px_3px_#0007]'
const KEY = 'rounded-[1px] shadow-[inset_0_0_0_1px_#32281e] data-on:bg-[#e69628]'

/** What an element looks like. What reacts to the pointer lies above all of them. */
export const PanelElementView = ({ element, imageUrl, isOn, position, heldKeys }: PanelElementViewProps) => {
  switch (element.type) {
    case 'fill':
      return <PanelBox rect={element.rect} style={{ background: `rgb(${element.color.join(' ')})` }} />
    case 'image': {
      const [x, y] = element.offset
      // As a background it repeats when the area is larger
      const style = { backgroundImage: `url("${imageUrl(element.image)}")`, backgroundPosition: `${-x}px ${-y}px` }
      return <PanelBox rect={element.rect} style={style} />
    }
    case 'button':
      return (
        <PanelSwitchPicture
          rect={element.rect}
          on={isOn}
          onUrl={imageUrl(element.on)}
          offUrl={imageUrl(element.off)}
          text={element.text}
          className={`${KNOB} ${element.piston ? 'bg-[#d6d0c4]' : 'bg-[#eee8d6]'}`}
        />
      )
    case 'enclosure': {
      const shown = Math.round(position * (element.frames.length - 1))
      return (
        <PanelBox
          rect={element.rect}
          className={element.frames.length === 0 ? 'rounded-[3px] bg-[#282422] shadow-[inset_0_0_0_1px_#786e64]' : undefined}>
          {element.frames.map((frame, index) => (
            <PanelPicture key={index} url={imageUrl(frame) ?? ''} shown={index === shown} />
          ))}
          {element.frames.length === 0 && (
            <div
              className="absolute inset-x-[18%] bottom-[12%] max-h-[76%] rounded-[2px] bg-[#c89646]"
              style={{ height: `${position * 100}%` }}
            />
          )}
          {element.text && <PanelLabel text={element.text} origin={element.rect} />}
        </PanelBox>
      )
    }
    case 'keyboard': {
      // Keys with pictures fit each other in their order, others need the sharps on top
      const isPlain = element.keys.every(key => key.on === null && key.off === null)
      const keys = isPlain ? element.keys.toSorted((a, b) => Number(a.sharp) - Number(b.sharp)) : element.keys
      return keys.map((key, index) => (
        <PanelSwitchPicture
          key={index}
          rect={key.rect}
          on={heldKeys.has(keyId({ manual: element.manual, note: key.note }))}
          onUrl={imageUrl(key.on)}
          offUrl={imageUrl(key.off)}
          className={`${KEY} ${key.sharp ? 'bg-[#1c1816]' : 'bg-[#f0ece0]'}`}
        />
      ))
    }
    case 'label': {
      const url = imageUrl(element.image)
      return (
        <PanelBox
          rect={element.rect}
          className={!url && element.plate ? 'rounded-[2px] bg-[#e8dec4] shadow-[inset_0_0_0_1px_#5a4628]' : undefined}>
          {url && <PanelPicture url={url} />}
          {element.text && <PanelLabel text={element.text} origin={element.rect} />}
        </PanelBox>
      )
    }
  }
}
