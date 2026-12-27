export type SharedAssetKind = 'image' | 'video' | 'audio'
export type SharedAudioTrackRole = 'sfx' | 'voice' | 'bgm'

export interface SharedMentionItem {
  id: string
  kind: SharedAssetKind
  slotIndex: number
  slotNumber: number
  activeNumber: number | null
  tag: string
  alias: string
  pickerLabel: string
  displayLabel: string
  scope: 'shared' | 'shot'
  thumbUrl: string
  /** Full media URL for image/video hover preview & fullscreen lightbox */
  mediaUrl?: string
  /** Optional raw file identifier (comfyName or relPath) for search & download */
  fileName?: string
  comfyName?: string
  relPath?: string
}

export interface MediaLightboxItem {
  id?: string
  url: string
  kind: 'image' | 'video'
  title?: string
  subtitle?: string
  badge?: string
  downloadName?: string
}

export interface SharedPlaybackState {
  mode: 'program' | 'compare' | 'source'
  playScope: 'movie' | 'shot'
  isPlaying: boolean
  isBuffering?: boolean
  loopEnabled: boolean
  muted: boolean
  volume: number
  playbackRate: number
  isFullscreen: boolean
  currentSec: number
  totalSec: number
  globalMovieSec: number
  sourceSec: number
}

export interface SharedAudioClip {
  id: string
  relPath: string
  name: string
  startSec: number
  trimStartSec: number
  durationSec: number
  sourceDurationSec: number
  volume: number
  fadeInSec: number
  fadeOutSec: number
  muted: boolean
  peaks: number[]
}

export interface SharedAudioTrack {
  id: string
  name: string
  role: SharedAudioTrackRole
  volume: number
  muted: boolean
  solo: boolean
  locked: boolean
  clips: SharedAudioClip[]
}
