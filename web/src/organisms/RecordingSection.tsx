import { Button } from '../atoms/button'
import { attempt } from '../lib/actions'
import { api } from '../lib/api'
import { t } from '../lib/i18n'
import { refresh, useAudio } from '../lib/queries'
import { Card } from '../molecules/Card'

export const RecordingSection = () => {
  const { data: audio } = useAudio()
  if (!audio) return null
  return (
    <>
      <RecordButton kind="midi" isRecording={audio.is_recording_midi} setRecording={api.recordMidi} />
      <RecordButton kind="audio" isRecording={audio.is_recording_audio} setRecording={api.recordAudio} />
    </>
  )
}

interface RecordButtonProps {
  kind: 'midi' | 'audio'
  isRecording: boolean
  setRecording: (active: boolean) => Promise<unknown>
}

const RecordButton = ({ kind, isRecording, setRecording }: RecordButtonProps) => {
  const toggle = async () => {
    await attempt(
      () => setRecording(!isRecording),
      'err_recording_fmt',
      t(isRecording ? `toast_rec_${kind}_saved` : `toast_rec_${kind}_started`)
    )
    await refresh('audio')
  }
  return (
    <Card>
      <Button
        variant={isRecording ? 'destructive' : 'secondary'}
        aria-pressed={isRecording}
        className="h-16 w-full text-base"
        onClick={() => void toggle()}>
        {t(isRecording ? `rec_${kind}_stop` : `rec_${kind}_start`)}
      </Button>
      <p className="mt-2 text-sm text-muted-foreground">{t(`rec_${kind}_hint`)}</p>
    </Card>
  )
}
