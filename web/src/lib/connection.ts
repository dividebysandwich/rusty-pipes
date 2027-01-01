import { useSyncExternalStore } from 'react'
import { attempt, notify } from './actions'
import { api, type LearnTarget, type Mode } from './api'
import { setTranslations, t } from './i18n'
import { queryClient, refresh } from './queries'

type ServerMessage =
  | { type: 'Refetch' }
  | { type: 'StopsChanged' }
  | { type: 'PresetsChanged' }
  | { type: 'TremulantsChanged' }
  | { type: 'ConsoleChanged' }
  | { type: 'AudioChanged' }
  | { type: 'LoadingProgress'; percent: number; message: string }
  | { type: 'LoadingComplete' }
  | { type: 'MidiLearn'; state: string; event_description: string | null }

interface State {
  status: 'connecting' | 'connected' | 'reconnecting'
  mode: Mode | 'unknown'
  loading: { percent: number; message: string } | null
  learning: { target: string; state: 'waiting' | 'captured' | 'timed_out'; event: string } | null
}

const MIN_DELAY_MS = 500
const MAX_DELAY_MS = 3000
const CONNECT_TIMEOUT_MS = 5000
/** Keeps the loading dialog open until the organ is shown, or the next one starts loading. */
const LOADING_GRACE_MS = 800

let state: State = { status: 'connecting', mode: 'unknown', loading: null, learning: null }
const listeners = new Set<() => void>()

const update = (change: Partial<State>) => {
  state = { ...state, ...change }
  listeners.forEach(listener => listener())
}

export const useConnection = () => {
  return useSyncExternalStore(
    listener => {
      listeners.add(listener)
      return () => listeners.delete(listener)
    },
    () => state
  )
}

let loadingTimer: Timer | undefined

const setLoading = (loading: State['loading']) => {
  clearTimeout(loadingTimer)
  update({ loading })
}

const setMode = (mode: Mode) => {
  if (mode === state.mode) return
  // Nothing of the previous organ may stay visible
  queryClient.removeQueries({ predicate: query => query.queryKey[0] !== 'translations' })
  update({ mode })
  if (mode === 'play') setLoading(null)
  else if (mode === 'idle' && !state.loading) setLoading({ percent: 0, message: '' })
}

export const refetchAll = async () => {
  try {
    const [translations, { mode }] = await Promise.all([api.translations(), api.mode()])
    setTranslations(translations)
    queryClient.setQueryData(['translations'], translations)
    setMode(mode)
    await queryClient.invalidateQueries({
      predicate: query => query.queryKey[0] !== 'translations'
    })
  } catch (error) {
    console.warn(error)
  }
}

export const changeLanguage = async (locale: string) => {
  await attempt(() => api.setLocale(locale), 'err_update_fmt')
  await refetchAll()
}

let learnTimer: Timer | undefined

export const startLearning = async (target: LearnTarget) => {
  await attempt(async () => {
    const { target_name } = await api.startLearning(target)
    clearTimeout(learnTimer)
    update({ learning: { target: target_name ?? '', state: 'waiting', event: '' } })
  }, 'err_learn_fmt')
}

export const cancelLearning = () => {
  const wasWaiting = state.learning?.state === 'waiting'
  clearTimeout(learnTimer)
  update({ learning: null })
  if (wasWaiting) api.cancelLearning().catch(console.warn)
}

const handleLearning = (learnState: string, event: string) => {
  if (state.learning?.state !== 'waiting') return
  if (learnState === 'captured' || learnState === 'timed_out') {
    update({ learning: { ...state.learning, state: learnState, event } })
    if (learnState === 'captured') notify(t('toast_learned_fmt', { event }))
    learnTimer = setTimeout(() => update({ learning: null }), 1300)
  } else if (learnState === 'idle') {
    update({ learning: null })
  }
}

const handleMessage = (message: ServerMessage) => {
  switch (message.type) {
    case 'Refetch':
      void refetchAll()
      break
    case 'StopsChanged':
      void refresh('stops')
      break
    case 'PresetsChanged':
      void refresh('presets')
      break
    case 'TremulantsChanged':
      void refresh('tremulants')
      void refresh('console')
      break
    case 'ConsoleChanged':
      void refresh('console')
      break
    case 'AudioChanged':
      void refresh('audio')
      break
    case 'MidiLearn':
      handleLearning(message.state, message.event_description ?? '')
      break
    case 'LoadingProgress':
      setLoading({ percent: message.percent, message: message.message })
      break
    case 'LoadingComplete':
      clearTimeout(loadingTimer)
      loadingTimer = setTimeout(() => setLoading(null), LOADING_GRACE_MS)
      break
  }
}

let socket: WebSocket | undefined
let retryTimer: Timer | undefined
let retryDelay = MIN_DELAY_MS

export const connect = () => {
  clearTimeout(retryTimer)
  const current = new WebSocket(`${location.protocol.replace('http', 'ws')}//${location.host}/ws`)
  socket = current
  // Some browsers wait very long for a server that doesn't answer
  const timeout = setTimeout(() => current.close(), CONNECT_TIMEOUT_MS)

  current.onopen = () => {
    clearTimeout(timeout)
    retryDelay = MIN_DELAY_MS
    update({ status: 'connected' })
    void refetchAll()
  }
  current.onmessage = event => handleMessage(JSON.parse(event.data))
  current.onclose = () => {
    clearTimeout(timeout)
    if (socket !== current) return
    update({ status: 'reconnecting' })
    // Some proxies let only normal requests through
    void refetchAll()
    retryTimer = setTimeout(connect, retryDelay)
    retryDelay = Math.min(retryDelay * 2, MAX_DELAY_MS)
  }
}

export const reconnectNow = () => {
  if (socket?.readyState !== WebSocket.CLOSED) return
  retryDelay = MIN_DELAY_MS
  connect()
}
