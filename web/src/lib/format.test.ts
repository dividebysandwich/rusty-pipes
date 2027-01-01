import { beforeAll, describe, expect, it } from 'bun:test'
import type { MidiDevice } from './api'
import { describeMapping, formatFileSize, groupStops, stopName } from './format'
import { findLanguage, setTranslations, t } from './i18n'

const languages = ['en', 'de', 'pt-BR'].map(code => ({ code, native_name: code, flag: '' }))

beforeAll(() =>
  setTranslations({
    locale: 'en',
    languages,
    strings: {
      default_division_heading: 'Stops',
      config_midi_summary_simple_fmt: 'All to %{num}',
      config_midi_summary_complex_fmt: 'Mapped: %{notes}',
      config_midi_summary_complex_default: 'Unchanged'
    }
  })
)

const stop = (name: string, division = '') => ({
  index: 0,
  name,
  division,
  active_channels: [] as number[]
})

describe('stops', () => {
  it('the division is removed from the name', () => {
    expect(stopName(stop("HW Principal 8'", 'HW'))).toBe("Principal 8'")
    expect(stopName(stop("P. Subbass 16'", 'P'))).toBe("Subbass 16'")
    expect(stopName(stop("Principal 8'", 'P'))).toBe("Principal 8'")
    expect(stopName(stop("Gedackt 8'"))).toBe("Gedackt 8'")
  })

  it('stops are grouped by division, in the order of the organ', () => {
    const groups = groupStops([stop('Principal', 'HW'), stop('Gedackt'), stop('Octave', 'HW')])
    expect(groups.map(({ name, stops }) => [name, stops.length])).toEqual([
      ['Hauptwerk (HW)', 2],
      ['Stops', 1]
    ])
  })
})

it('the mapping of a device is described with channels from 1', () => {
  const device: MidiDevice = {
    name: 'Piano',
    enabled: true,
    mapping_mode: 'Simple',
    simple_target_channel: 1,
    complex_mapping: [0, 1, 2]
  }
  expect(describeMapping(device)).toBe('All to 2')
  expect(describeMapping({ ...device, mapping_mode: 'Complex' })).toBe('Unchanged')
  expect(describeMapping({ ...device, mapping_mode: 'Complex', complex_mapping: [3, 1, 0] })).toBe('Mapped: 1→4, 3→1')
})

it('file sizes are readable', () => {
  expect(formatFileSize(512)).toBe('512 B')
  expect(formatFileSize(1536)).toBe('1.5 KB')
  expect(formatFileSize(3 * 1024 ** 3)).toBe('3.00 GB')
})

describe('translations', () => {
  it('unknown keys and placeholders stay visible', () => {
    expect(t('missing_key')).toBe('missing_key')
    expect(t('config_midi_summary_simple_fmt')).toBe('All to %{num}')
  })

  it('a system locale finds its language', () => {
    const find = (locale: string) => findLanguage({ locale, languages, strings: {} })
    expect(find('de-DE')).toBe('de')
    expect(find('pt-br')).toBe('pt-BR')
    expect(find('xx')).toBeUndefined()
  })
})
