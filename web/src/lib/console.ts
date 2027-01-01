import { attempt } from './actions'
import { api, type Console, type ConsoleAction, type ConsoleItem, type LearnableKind, type PanelSwitch, type PanelTarget } from './api'
import { queryClient } from './queries'

const showConsole = (console: Console) => queryClient.setQueryData(['console'], console)

export const operate = (...actions: ConsoleAction[]) =>
  attempt(async () => {
    for (const action of actions) showConsole(await api.operateConsole(action))
  }, 'console_err_fmt')

export const setOrganMode = (organMode: boolean) => attempt(async () => showConsole(await api.setOrganMode(organMode)), 'console_err_fmt')

export interface Learnable {
  kind: LearnableKind
  item: ConsoleItem
}

const isSwitchOn = (console: Console, tremulants: ReadonlySet<string>, element: PanelSwitch) => {
  if ('tremulant' in element) return tremulants.has(element.tremulant)
  const isActive = (items: ConsoleItem[], index: number) => items.some(item => item.index === index && item.active)
  if ('stop' in element) return console.manuals.some(manual => isActive(manual.stops, element.stop))
  return console.manuals.some(manual => isActive(manual.couplers, element.coupler))
}

/** `tremulants` has the IDs of those that are on, as the keyboards don't list all of them. */
export const isTargetOn = (console: Console, tremulants: ReadonlySet<string>, target: PanelTarget) => {
  switch (target.kind) {
    case 'elements':
      return target.elements.length > 0 && target.elements.every(element => isSwitchOn(console, tremulants, element))
    case 'set':
      return console.capture_armed
    case 'fixed':
      return target.on
    default:
      return false
  }
}

export const listActions = (console: Console, tremulants: ReadonlySet<string>, target: PanelTarget): ConsoleAction[] => {
  switch (target.kind) {
    case 'elements': {
      const on = !isTargetOn(console, tremulants, target)
      return target.elements.flatMap((element): ConsoleAction[] => {
        if ('stop' in element) return [{ action: 'set_stop', index: element.stop, on }]
        if ('coupler' in element) return [{ action: 'set_coupler', index: element.coupler, on }]
        return tremulants.has(element.tremulant) === on ? [] : [{ action: 'toggle_tremulant', id: element.tremulant }]
      })
    }
    case 'combination':
      return [{ action: 'combination', index: target.index }]
    case 'set':
      return [{ action: 'set_capture', on: !console.capture_armed }]
    case 'cancel':
      return [{ action: 'cancel' }]
    case 'fixed':
      return []
  }
}

/** What a MIDI event can be learned for, if the button stands for a single thing. */
export const findLearnable = (console: Console, target: PanelTarget): Learnable | undefined => {
  const find = (kind: LearnableKind, items: ConsoleItem[], index: number) => {
    const item = items.find(item => item.index === index)
    return item && { kind, item }
  }
  if (target.kind === 'combination') {
    const combinations = [...console.generals, ...console.manuals.flatMap(manual => manual.divisionals)]
    return find('combination', combinations, target.index)
  }
  if (target.kind !== 'elements' || target.elements.length !== 1) return undefined
  const [element] = target.elements
  if (element && 'stop' in element) {
    const stops = console.manuals.flatMap(manual => manual.stops)
    return find('stop', stops, element.stop)
  }
  if (element && 'coupler' in element) {
    const couplers = console.manuals.flatMap(manual => manual.couplers)
    return find('coupler', couplers, element.coupler)
  }
  return undefined
}
