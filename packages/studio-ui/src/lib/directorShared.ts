import type { SharedAssetKind, SharedMentionItem } from '../types/shared'

export const SHARED_ASPECT_RATIO_OPTIONS: Array<{
  value: string
  label: string
  ratio: [number, number] | null
}> = [
  { value: '16:9', label: '16:9 横屏电影', ratio: [16, 9] },
  { value: '9:16', label: '9:16 竖屏短剧', ratio: [9, 16] },
  { value: '1:1', label: '1:1 方形画幅', ratio: [1, 1] },
  { value: '4:3', label: '4:3 标准画幅', ratio: [4, 3] },
  { value: '3:4', label: '3:4 竖版画幅', ratio: [3, 4] },
  { value: '3:2', label: '3:2 经典胶片', ratio: [3, 2] },
  { value: '21:9', label: '21:9 超宽银幕', ratio: [21, 9] },
  { value: 'custom', label: '自定义宽高', ratio: null }
]

export const DIRECTOR_CAMERA_CHIPS: Array<{ label: string; text: string }> = [
  { label: '缓慢推镜', text: '镜头平稳缓慢推进，电影级稳定运镜' },
  { label: '环绕镜头', text: '镜头柔和环绕主体移动，光影层次流转' },
  { label: '固定特写', text: '稳定固定机位特写，微表情细腻自然' },
  { label: '手持跟拍', text: '轻度电影手持跟拍，临场呼吸感' },
  { label: '自然对白', text: '人物自然开口说话，口型精准同步，情绪饱满' },
  { label: '纯净无字', text: '全程无背景音乐、无字幕、无任何文字水印' }
]

export const DIALOGUE_LANGUAGES = [
  { value: 'Chinese', label: '中文' },
  { value: 'English', label: '英文' },
  { value: 'Japanese', label: '日语' },
  { value: 'Korean', label: '韩语' }
] as const

export function buildDialogueSnippet(speaker: string, language: string, line: string): string {
  const cleanLine = line.trim()
  if (!cleanLine) return ''
  return `(${speaker}) <d>[${language}] ${cleanLine}</d>`
}

/** MiniMax-H3 官方 17k + 5 帧对齐（单镜最长 30s / 736 帧 @ 24fps） */
export function snapMinimaxFrames(durationSec: number, fps = 24): number {
  const sec = Math.max(0.5, Math.min(30, Number(durationSec) || 5))
  const rate = Math.max(1, Number(fps) || 24)
  const n = Math.max(5, Math.round(sec * rate))
  const rem = (5 + 17 - (n % 17)) % 17
  return Math.min(736, n + rem)
}

export function framesToSeconds(frames: number, fps = 24): number {
  const rate = Math.max(1, Number(fps) || 24)
  return Number((Math.max(1, frames) / rate).toFixed(2))
}

export function computeCanvasDimensions(
  aspectRatio: string,
  megapixels: number,
  customWidth = 864,
  customHeight = 480
): { width: number; height: number } {
  const opt = SHARED_ASPECT_RATIO_OPTIONS.find((o) => o.value === aspectRatio)
  if (!opt || !opt.ratio) {
    const w = Math.max(256, Math.round((Number(customWidth) || 864) / 32) * 32)
    const h = Math.max(256, Math.round((Number(customHeight) || 480) / 32) * 32)
    return { width: w, height: h }
  }
  const [rw, rh] = opt.ratio
  const mp = Math.max(0.2, Math.min(2.5, Number(megapixels) || 0.45))
  const scale = Math.sqrt((mp * 1_000_000) / (rw * rh))
  const width = Math.max(256, Math.round((rw * scale) / 32) * 32)
  const height = Math.max(256, Math.round((rh * scale) / 32) * 32)
  return { width, height }
}

export function formatTimecode(seconds: number, fps = 24): string {
  const s = Math.max(0, Number.isFinite(seconds) ? seconds : 0)
  const mins = Math.floor(s / 60)
  const secs = Math.floor(s % 60)
  const frames = Math.floor((s - Math.floor(s)) * Math.max(1, fps))
  return `${String(mins).padStart(2, '0')}:${String(secs).padStart(2, '0')}.${String(frames).padStart(2, '0')}`
}

export function formatBytes(bytes: number): string {
  if (!bytes || bytes <= 0) return '0 B'
  const units = ['B', 'KB', 'MB', 'GB', 'TB']
  let v = bytes
  let i = 0
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024
    i++
  }
  return `${v.toFixed(i >= 3 ? 2 : i >= 2 ? 1 : 0)} ${units[i]}`
}

export function formatRelativeTime(timestampMs: number): string {
  if (!timestampMs) return ''
  const now = Date.now()
  const diffSec = Math.max(0, Math.floor((now - timestampMs) / 1000))
  if (diffSec < 60) return '刚刚'
  if (diffSec < 3600) return `${Math.floor(diffSec / 60)} 分钟前`
  if (diffSec < 86400) return `${Math.floor(diffSec / 3600)} 小时前`
  const d = new Date(timestampMs)
  const pad = (n: number) => String(n).padStart(2, '0')
  const sameYear = d.getFullYear() === new Date(now).getFullYear()
  if (sameYear) {
    return `${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`
  }
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`
}

const TAG_TOKEN_RE = /<(Picture|Video|Audio)\s+(\d+)\s*>/gi

export function parseMediaTag(
  tag: string
): { kind: SharedAssetKind; slotIndex: number; slotNumber: number } | null {
  const m = (tag || '').trim().match(/^<(Picture|Video|Audio)\s+(\d+)\s*>$/i)
  if (!m) return null
  const rawKind = m[1].toLowerCase()
  const kind: SharedAssetKind =
    rawKind === 'video' ? 'video' : rawKind === 'audio' ? 'audio' : 'image'
  const slotNumber = Number(m[2])
  if (!Number.isFinite(slotNumber) || slotNumber < 1) return null
  return { kind, slotIndex: slotNumber - 1, slotNumber }
}

export function extractMentionedSlotIndices(text: string): Record<SharedAssetKind, Set<number>> {
  const result: Record<SharedAssetKind, Set<number>> = {
    image: new Set<number>(),
    video: new Set<number>(),
    audio: new Set<number>()
  }
  const source = text || ''
  TAG_TOKEN_RE.lastIndex = 0
  let m: RegExpExecArray | null
  while ((m = TAG_TOKEN_RE.exec(source)) !== null) {
    const rawKind = m[1].toLowerCase()
    const kind: SharedAssetKind =
      rawKind === 'video' ? 'video' : rawKind === 'audio' ? 'audio' : 'image'
    const num = Number(m[2])
    if (Number.isFinite(num) && num >= 1) {
      result[kind].add(num - 1)
    }
  }
  return result
}

export interface SharedPromptTokenSegment<T extends SharedMentionItem = SharedMentionItem> {
  type: 'text' | 'mention'
  text: string
  kind?: SharedAssetKind
  slotNumber?: number
  mention?: T | null
  missing?: boolean
}

export function tokenizePromptWithMentions<T extends SharedMentionItem = SharedMentionItem>(
  prompt: string,
  catalog: T[]
): SharedPromptTokenSegment<T>[] {
  const source = prompt || ''
  const byTag = new Map<string, T>()
  for (const item of catalog) {
    byTag.set(`${item.kind}:${item.slotNumber}`, item)
  }

  const segments: SharedPromptTokenSegment<T>[] = []
  let lastIdx = 0
  TAG_TOKEN_RE.lastIndex = 0
  let m: RegExpExecArray | null
  while ((m = TAG_TOKEN_RE.exec(source)) !== null) {
    if (m.index > lastIdx) {
      segments.push({ type: 'text', text: source.slice(lastIdx, m.index) })
    }
    const rawKind = m[1].toLowerCase()
    const kind: SharedAssetKind =
      rawKind === 'video' ? 'video' : rawKind === 'audio' ? 'audio' : 'image'
    const slotNumber = Number(m[2]) || 1
    const found = byTag.get(`${kind}:${slotNumber}`) || null
    segments.push({
      type: 'mention',
      text: m[0],
      kind,
      slotNumber,
      mention: found,
      missing: !found
    })
    lastIdx = m.index + m[0].length
  }
  if (lastIdx < source.length) {
    segments.push({ type: 'text', text: source.slice(lastIdx) })
  }
  return segments
}
