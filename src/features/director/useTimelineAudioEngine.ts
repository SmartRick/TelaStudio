import {
  useTimelineAudioEngine as useSharedTimelineAudioEngine,
  type TimelineAudioEngineParams
} from '@pixlab-studio/studio'
import { buildMediaUrl } from '@/shared/lib/telaBridge'

type AudioEngineParams = Omit<TimelineAudioEngineParams, 'resolveMediaUrl'>

export function useTimelineAudioEngine(params: AudioEngineParams) {
  useSharedTimelineAudioEngine({
    ...params,
    resolveMediaUrl: buildMediaUrl
  })
}
