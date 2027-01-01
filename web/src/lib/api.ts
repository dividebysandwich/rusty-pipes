export type Mode = 'idle' | 'config' | 'play'

export interface Stop {
  index: number
  name: string
  active_channels: number[]
  division: string
}

export interface Preset {
  slot: number
  name: string | null
  occupied: boolean
  is_last_loaded: boolean
}

export interface Tremulant {
  id: string
  name: string
  active: boolean
}

export interface ConsoleItem {
  index: number
  name: string
  active: boolean
  /** The MIDI events that operate it, as text */
  binding: string | null
}

export interface Manual {
  index: number
  name: string
  channel: number | null
  stops: ConsoleItem[]
  couplers: ConsoleItem[]
  tremulants: Tremulant[]
  divisionals: ConsoleItem[]
  held_keys: number[]
}

export interface Enclosure {
  index: number
  name: string
  position: number
}

export interface Perspective {
  index: number
  name: string
  level: number
  loaded: boolean
  enabled: boolean
}

export interface Console {
  /** False when the organ definition doesn't describe a console */
  available: boolean
  organ_mode: boolean
  manuals: Manual[]
  generals: ConsoleItem[]
  enclosures: Enclosure[]
  perspectives: Perspective[]
  capture_armed: boolean
  needs_reload: boolean
  learning: { name: string } | null
}

export type LearnableKind = 'stop' | 'coupler' | 'combination'

export type ConsoleAction =
  | { action: 'toggle_stop' | 'toggle_coupler' | 'combination'; index: number }
  | { action: 'set_stop' | 'set_coupler' | 'set_perspective_enabled'; index: number; on: boolean }
  | { action: 'toggle_tremulant'; id: string }
  | { action: 'set_capture'; on: boolean }
  | { action: 'cancel' | 'cancel_learn' }
  | { action: 'set_enclosure'; index: number; position: number }
  | { action: 'set_perspective_level'; index: number; level: number }
  | { action: 'set_manual_channel'; index: number; channel: number | null }
  | { action: 'learn'; target: LearnableKind; index: number; enable: boolean }
  | { action: 'clear_binding'; target: LearnableKind; index: number }

/** Left, top, width and height in pixels of the panel */
export type Rect = [number, number, number, number]
type Color = [number, number, number]

export interface PanelText {
  text: string
  rect: Rect
  color: Color
  size: number
  wrap: number
}

export type PanelSwitch = { stop: number } | { coupler: number } | { tremulant: string }

export type PanelTarget =
  | { kind: 'elements'; elements: PanelSwitch[] }
  | { kind: 'combination'; index: number }
  | { kind: 'set' | 'cancel' }
  | { kind: 'fixed'; on: boolean }

/** Images are numbers for `/console/panels/image` */
export interface PanelButton {
  type: 'button'
  name: string
  rect: Rect
  on: number | null
  off: number | null
  piston: boolean
  hit: Rect
  /** Of a round button, otherwise 0 */
  radius: number
  target: PanelTarget
  text: PanelText | null
}

export interface PanelEnclosure {
  type: 'enclosure'
  name: string
  rect: Rect
  /** From closed to open */
  frames: number[]
  hit: Rect
  enclosure: number | null
  text: PanelText | null
}

export interface PanelKey {
  note: number
  sharp: boolean
  rect: Rect
  hit: Rect
  on: number | null
  off: number | null
}

export interface PanelKeyboard {
  type: 'keyboard'
  manual: number
  keys: PanelKey[]
}

export type PanelElement =
  | PanelButton
  | PanelEnclosure
  | { type: 'fill'; rect: Rect; color: Color }
  | { type: 'image'; rect: Rect; image: number; offset: [number, number] }
  | PanelKeyboard
  | { type: 'label'; rect: Rect; image: number | null; plate: boolean; text: PanelText | null }

export interface Panel {
  name: string
  width: number
  height: number
  elements: PanelElement[]
}

export interface Panels {
  available: boolean
  organ_id: string | null
  default_panel: number
  panels: Panel[]
}

export interface OrganEntry {
  name: string
  path: string
  is_current: boolean
}

export interface AudioSettings {
  gain: number
  polyphony: number
  reverb_mix: number
  active_reverb_index: number | null
  is_recording_midi: boolean
  is_recording_audio: boolean
}

export interface Reverb {
  index: number
  name: string
}

export interface MidiDevice {
  name: string
  enabled: boolean
  mapping_mode: 'Simple' | 'Complex'
  simple_target_channel: number
  complex_mapping: number[]
}

export interface AudioConfig {
  gain: number
  polyphony: number
  reverb_mix: number
  audio_buffer_frames: number
  max_ram_gb: number
  precache: boolean
  compress_precache: boolean
  convert_to_16bit: boolean
  original_tuning: boolean
}

export interface Config {
  settings: AudioConfig & {
    organ_file: string | null
    ir_file: string | null
    sample_rate: number
    midi_devices: MidiDevice[]
  }
  available_audio_devices: string[]
  selected_audio_device_name: string | null
  available_sample_rates: number[]
  available_ir_files: { name: string; path: string }[]
  system_midi_ports: { name: string }[]
  organ_library: { name: string; path: string }[]
}

export interface FileEntry {
  name: string
  path: string
  is_dir: boolean
  size: number | null
}

export interface Folder {
  current_path: string
  parent_path: string | null
  entries: FileEntry[]
  is_drives_view: boolean
}

export interface Translations {
  locale: string
  strings: Record<string, string>
  languages: { code: string; native_name: string; flag: string }[]
}

export type LearnTarget =
  | { target: 'stop'; stop_index: number; channel: number; is_enable: boolean }
  | { target: 'tremulant'; tremulant_id: string; is_enable: boolean }
  | { target: 'preset'; preset_slot: number }

const request = async <T>(method: string, path: string, body?: unknown) => {
  const response = await fetch(path, {
    method,
    // The answers change when another organ is loaded
    cache: 'no-store',
    headers: body === undefined ? {} : { 'Content-Type': 'application/json' },
    body: body === undefined ? null : JSON.stringify(body)
  })
  if (!response.ok) {
    const text = await response.text().catch(() => '')
    throw new Error(`${method} ${path} → ${response.status} ${text}`)
  }
  const isJson = response.headers.get('content-type')?.includes('json')
  return (isJson ? response.json() : response.text()) as Promise<T>
}

const get = <T>(path: string) => request<T>('GET', path)
const post = <T = unknown>(path: string, body?: unknown) => request<T>('POST', path, body)
const remove = (path: string) => request<unknown>('DELETE', path)

export const api = {
  mode: () => get<{ mode: Mode }>('/mode'),
  translations: () => get<Translations>('/i18n'),

  organ: () => get<{ name: string }>('/organ'),
  organs: () => get<OrganEntry[]>('/organs'),
  loadOrgan: (path: string) => post('/organs/load', { path }),
  panic: () => post('/panic'),
  stops: () => get<Stop[]>('/stops'),
  setStop: (index: number, channel: number, active: boolean) => post(`/stops/${index}/channels/${channel}`, { active }),
  presets: () => get<Preset[]>('/presets'),
  loadPreset: (slot: number) => post(`/presets/${slot}/load`),
  savePreset: (slot: number, name: string) => post(`/presets/${slot}/save`, { name }),
  tremulants: () => get<Tremulant[]>('/tremulants'),
  setTremulant: (id: string, active: boolean) => post(`/tremulants/${encodeURIComponent(id)}`, { active }),
  console: () => get<Console>('/console'),
  operateConsole: (action: ConsoleAction) => post<Console>('/console/action', action),
  setOrganMode: (organ_mode: boolean) => post<Console>('/console/mode', { organ_mode }),
  reloadOrgan: () => post('/console/reload'),
  panels: () => get<Panels>('/console/panels'),
  playKey: (manual: number, note: number, on: boolean) => post('/console/key', { manual, note, on }),
  audio: () => get<AudioSettings>('/audio/settings'),
  setGain: (value: number) => post('/audio/gain', { value }),
  setPolyphony: (value: number) => post('/audio/polyphony', { value }),
  reverbs: () => get<Reverb[]>('/audio/reverbs'),
  selectReverb: (index: number) => post('/audio/reverbs/select', { index }),
  setReverbMix: (mix: number) => post('/audio/reverbs/mix', { mix }),
  recordMidi: (active: boolean) => post('/record/midi', { active }),
  recordAudio: (active: boolean) => post('/record/audio', { active }),
  startLearning: (target: LearnTarget) => request<{ target_name: string | null }>('POST', '/midi-learn/start', target),
  cancelLearning: () => post('/midi-learn/cancel'),
  clearStopBinding: (index: number, channel: number) => remove(`/midi-bindings/stop/${index}/${channel}`),
  clearTremulantBinding: (id: string) => remove(`/midi-bindings/tremulant/${encodeURIComponent(id)}`),
  clearPresetBinding: (slot: number) => remove(`/midi-bindings/preset/${slot}`),

  config: () => get<Config>('/config'),
  setAudioDevice: (name: string | null) => post('/config/audio-device', { name }),
  setSampleRate: (rate: number) => post('/config/sample-rate', { rate }),
  setIrFile: (path: string | null) => post('/config/ir-file', { path }),
  setOrgan: (path: string) => post('/config/organ', { path }),
  setAudioConfig: (settings: Partial<AudioConfig>) => post('/config/audio-settings', settings),
  updateMidiDevice: (device: Partial<MidiDevice> & { name: string }) => post('/config/midi-device', device),
  rescanMidi: () => post('/config/midi/rescan'),
  start: () => post('/config/start'),
  quit: () => post('/config/quit'),
  setLocale: (locale: string) => post('/config/locale', { locale }),

  browse: (path: string | null, exts: string) => {
    const query = new URLSearchParams({ exts })
    if (path) query.set('path', path)
    return get<Folder>(`/config/browse?${query}`)
  },
  addOrgan: (path: string) => post('/config/library/add-organ', { path, name: null }),
  removeOrgan: (path: string) => post('/config/library/remove-organ', { path })
}
