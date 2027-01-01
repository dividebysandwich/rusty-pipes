import { describe, expect, it } from 'bun:test'
import type { Console, PanelTarget } from './api'
import { findLearnable, isTargetOn, listActions } from './console'

const item = (index: number, active: boolean) => ({ index, name: `item ${index}`, active, binding: null })

const organ: Console = {
  available: true,
  organ_mode: true,
  manuals: [
    {
      index: 0,
      name: 'Great',
      channel: 0,
      stops: [item(1, true), item(2, false)],
      couplers: [item(1, false)],
      tremulants: [],
      divisionals: [item(7, false)],
      held_keys: []
    }
  ],
  generals: [item(3, false)],
  enclosures: [],
  perspectives: [],
  capture_armed: false,
  needs_reload: false,
  learning: null
}
const none = new Set<string>()
const elements = (...list: Extract<PanelTarget, { kind: 'elements' }>['elements']): PanelTarget => ({ kind: 'elements', elements: list })

describe('buttons of a console panel', () => {
  it('a button is on when everything that it switches is on', () => {
    expect(isTargetOn(organ, none, elements({ stop: 1 }))).toBe(true)
    expect(isTargetOn(organ, none, elements({ stop: 1 }, { stop: 2 }))).toBe(false)
    expect(isTargetOn(organ, none, elements({ coupler: 1 }))).toBe(false)
    expect(isTargetOn(organ, none, elements())).toBe(false)
  })

  it('a button that is partly on switches everything on', () => {
    const actions = listActions(organ, new Set(['trem']), elements({ stop: 1 }, { coupler: 1 }, { tremulant: 'trem' }))
    expect(actions).toEqual([
      { action: 'set_stop', index: 1, on: true },
      { action: 'set_coupler', index: 1, on: true }
    ])
  })

  it('a button that is on switches everything off', () => {
    const actions = listActions(organ, new Set(['trem']), elements({ stop: 1 }, { tremulant: 'trem' }))
    expect(actions).toEqual([
      { action: 'set_stop', index: 1, on: false },
      { action: 'toggle_tremulant', id: 'trem' }
    ])
  })

  it('MIDI can be learned for combinations and for buttons with one stop or coupler', () => {
    expect(findLearnable(organ, { kind: 'combination', index: 7 })?.item.index).toBe(7)
    expect(findLearnable(organ, elements({ coupler: 1 }))?.kind).toBe('coupler')
    expect(findLearnable(organ, elements({ stop: 1 }, { stop: 2 }))).toBeUndefined()
    expect(findLearnable(organ, elements({ tremulant: 'trem' }))).toBeUndefined()
  })
})
