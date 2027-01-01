import { QueryClient, useQuery } from '@tanstack/react-query'
import { api, type AudioConfig, type AudioSettings, type Config } from './api'

export const queryClient = new QueryClient({
  defaultOptions: {
    // The server tells us when something changed
    queries: { staleTime: Infinity, refetchOnWindowFocus: false, retry: 1 }
  }
})

export const useOrgan = () => useQuery({ queryKey: ['organ'], queryFn: api.organ })
export const useStops = () => useQuery({ queryKey: ['stops'], queryFn: api.stops })
export const usePresets = () => useQuery({ queryKey: ['presets'], queryFn: api.presets })
export const useTremulants = () => useQuery({ queryKey: ['tremulants'], queryFn: api.tremulants })
export const useConsole = () => useQuery({ queryKey: ['console'], queryFn: api.console })
export const usePanels = () => useQuery({ queryKey: ['panels'], queryFn: api.panels })
export const useAudio = () => useQuery({ queryKey: ['audio'], queryFn: api.audio })
export const useReverbs = () => useQuery({ queryKey: ['reverbs'], queryFn: api.reverbs })
export const useConfig = () => useQuery({ queryKey: ['config'], queryFn: api.config })
// The desktop window can change the list without telling us
export const useOrgans = () => useQuery({ queryKey: ['organs'], queryFn: api.organs, refetchOnMount: 'always' })

export const patch = <T>(key: string, change: (data: T) => T) => {
  void queryClient.cancelQueries({ queryKey: [key] })
  queryClient.setQueryData<T>([key], data => data && change(data))
}

/** Data that is being refreshed, and whether it changed again meanwhile. */
const refreshing = new Map<string, boolean>()

/** Lets a running request finish: a swell pedal reports changes faster than the server can answer. */
export const refresh = async (key: string) => {
  if (refreshing.has(key)) {
    refreshing.set(key, true)
    return
  }
  do {
    refreshing.set(key, false)
    await queryClient.invalidateQueries({ queryKey: [key] })
  } while (refreshing.get(key))
  refreshing.delete(key)
}

export const patchAudio = (change: Partial<AudioSettings>) => patch<AudioSettings>('audio', audio => ({ ...audio, ...change }))

export const patchConfig = (change: Partial<AudioConfig> & { organ_file?: string }) =>
  patch<Config>('config', config => ({
    ...config,
    settings: { ...config.settings, ...change }
  }))
