import { cn } from 'cn'
import { Button } from '../atoms/button'
import type { Choice } from './SelectSetting'

interface SegmentsProps<T> {
  label: string
  value: T
  choices: (Choice<T> & { disabled?: boolean })[]
  onSelect: (value: T) => void
}

export const Segments = <T,>({ label, value, choices, onSelect }: SegmentsProps<T>) => {
  return (
    <fieldset aria-label={label} className="flex flex-wrap items-center gap-1">
      <span className="mr-1 text-sm text-muted-foreground">{label}</span>
      {choices.map(choice => (
        <Button
          key={choice.label}
          size="sm"
          variant={choice.value === value ? 'default' : 'secondary'}
          className={cn(choice.value === value && 'font-semibold')}
          aria-pressed={choice.value === value}
          disabled={choice.disabled}
          onClick={() => onSelect(choice.value)}>
          {choice.label}
        </Button>
      ))}
    </fieldset>
  )
}
