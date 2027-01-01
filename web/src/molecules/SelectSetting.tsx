import { cn } from 'cn'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '../atoms/select'

export interface Choice<T> {
  value: T
  label: string
}

interface SelectSettingProps<T> {
  label: string
  value: T | undefined
  choices: Choice<T>[]
  onSelect: (value: T) => void
  className?: string
}

export const SelectSetting = <T,>(props: SelectSettingProps<T>) => {
  const { label, value, choices, onSelect, className } = props
  const selected = choices.findIndex(choice => choice.value === value)
  return (
    <Select
      value={selected < 0 ? '' : String(selected)}
      onValueChange={index => {
        const choice = choices[Number(index)]
        if (index !== '' && choice) onSelect(choice.value)
      }}>
      <SelectTrigger aria-label={label} className={cn('min-w-0', className)}>
        <SelectValue />
      </SelectTrigger>
      <SelectContent>
        {choices.map((choice, index) => (
          <SelectItem key={index} value={String(index)}>
            {choice.label}
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  )
}
