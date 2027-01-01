import { Tile } from '../atoms/Tile'
import type { ConsoleItem, LearnableKind } from '../lib/api'
import type { Learnable } from '../lib/console'

interface LearnableTileProps {
  kind: LearnableKind
  item: ConsoleItem
  onTap: () => void
  onLearn: (learnable: Learnable) => void
}

export const LearnableTile = ({ kind, item, onTap, onLearn }: LearnableTileProps) => {
  return (
    <Tile
      active={item.active}
      title={item.binding ? `MIDI: ${item.binding}` : undefined}
      className="rounded-md px-3 py-2 text-sm aria-[pressed=false]:bg-secondary"
      onTap={onTap}
      onLongPress={() => onLearn({ kind, item })}>
      {item.name}
      {item.binding && ' ♪'}
    </Tile>
  )
}
