import { useState } from 'react'
import { Input } from '../atoms/input'

interface NumberSettingProps {
  label: string
  value: number
  min: number
  max: number
  step: number
  onCommit: (value: number) => void
}

export const NumberSetting = ({ label, value, min, max, step, onCommit }: NumberSettingProps) => {
  const [typed, setTyped] = useState<string>()
  const commit = () => {
    const next = Number(typed)
    if (typed && next !== value && next >= min && next <= max) onCommit(next)
    setTyped(undefined)
  }
  return (
    <Input
      type="number"
      aria-label={label}
      className="w-32"
      min={min}
      max={max}
      step={step}
      value={typed ?? value}
      onChange={event => setTyped(event.target.value)}
      onBlur={commit}
      onKeyDown={event => {
        if (event.key === 'Enter') commit()
      }}
    />
  )
}
