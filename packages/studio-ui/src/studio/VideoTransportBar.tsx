import React, { useRef, useState } from 'react'
import { Pause, Play, SkipBack, SkipForward, Volume2, VolumeX } from 'lucide-react'

function formatVideoTimecode(sec: number): string {
  if (!Number.isFinite(sec) || sec < 0) return '00:00.0'
  const m = Math.floor(sec / 60)
  const s = sec - m * 60
  return `${String(m).padStart(2, '0')}:${s < 10 ? '0' : ''}${s.toFixed(1)}`
}

export interface VideoTransportBarProps {
  isPlaying: boolean
  currentTime: number
  duration: number
  playbackRate: 0.5 | 1
  isMuted: boolean
  onTogglePlay: () => void
  onStepFrame: (deltaFrames: number) => void
  onSeek: (timeSec: number) => void
  onScrubStart?: () => void
  onScrubEnd?: () => void
  onToggleRate: () => void
  onToggleMute: () => void
}

/**
 * 亮/暗双主题自适应专业视频播控条：
 * 含主播放按钮、逐帧步进、不换行等宽时间码、自定义高精度可悬浮预览进度轨道、倍速与静音控制。
 */
export const VideoTransportBar: React.FC<VideoTransportBarProps> = ({
  isPlaying,
  currentTime,
  duration,
  playbackRate,
  isMuted,
  onTogglePlay,
  onStepFrame,
  onSeek,
  onScrubStart,
  onScrubEnd,
  onToggleRate,
  onToggleMute
}) => {
  const trackRef = useRef<HTMLDivElement | null>(null)
  const [dragging, setDragging] = useState(false)
  const [hoverInfo, setHoverInfo] = useState<{ pct: number; time: number } | null>(null)

  const safeDur = duration > 0 && Number.isFinite(duration) ? duration : 0
  const pct = safeDur > 0 ? Math.max(0, Math.min(100, (currentTime / safeDur) * 100)) : 0

  const timeFromClientX = (clientX: number) => {
    const el = trackRef.current
    if (!el || safeDur <= 0) return { pct: 0, time: 0 }
    const rect = el.getBoundingClientRect()
    const ratio = Math.max(0, Math.min(1, (clientX - rect.left) / Math.max(1, rect.width)))
    return { pct: ratio * 100, time: ratio * safeDur }
  }

  const handleTrackPointerDown = (e: React.PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0 || safeDur <= 0) return
    e.preventDefault()
    e.stopPropagation()
    e.currentTarget.setPointerCapture(e.pointerId)
    setDragging(true)
    onScrubStart?.()
    const info = timeFromClientX(e.clientX)
    setHoverInfo(info)
    onSeek(info.time)
  }

  const handleTrackPointerMove = (e: React.PointerEvent<HTMLDivElement>) => {
    if (safeDur <= 0) return
    const info = timeFromClientX(e.clientX)
    setHoverInfo(info)
    if (dragging) {
      e.preventDefault()
      onSeek(info.time)
    }
  }

  const handleTrackPointerUp = (e: React.PointerEvent<HTMLDivElement>) => {
    if (!dragging) return
    setDragging(false)
    onScrubEnd?.()
    if (e.currentTarget.hasPointerCapture(e.pointerId)) {
      e.currentTarget.releasePointerCapture(e.pointerId)
    }
  }

  return (
    <div
      onPointerDown={(e) => e.stopPropagation()}
      onDoubleClick={(e) => e.stopPropagation()}
      className="z-30 flex h-12 shrink-0 items-center gap-3 border-t border-[var(--studio-border)] bg-[var(--studio-surface)]/95 px-4 text-xs text-foreground backdrop-blur-md"
    >
      {/* 主播放/暂停按钮 */}
      <button
        type="button"
        onClick={(e) => {
          e.currentTarget.blur()
          onTogglePlay()
        }}
        title={isPlaying ? '暂停（空格）' : '播放（空格）'}
        className="flex size-8 shrink-0 items-center justify-center rounded-full bg-[var(--studio-primary)] text-[var(--studio-primary-ink)] shadow-xs transition hover:bg-[var(--studio-primary-hover)] active:scale-95 cursor-pointer"
      >
        {isPlaying ? <Pause className="size-3.5" /> : <Play className="size-3.5 translate-x-[0.5px]" />}
      </button>

      {/* 上一帧 / 下一帧紧凑按钮组 */}
      <div className="inline-flex shrink-0 items-center rounded-lg border border-[var(--studio-border)] bg-[var(--studio-surface-2)]/80 p-0.5">
        <button
          type="button"
          onClick={(e) => {
            e.currentTarget.blur()
            onStepFrame(-1)
          }}
          title="上一帧（←）"
          className="flex size-6.5 items-center justify-center rounded-md text-muted-foreground transition hover:bg-[var(--studio-surface)] hover:text-foreground cursor-pointer"
        >
          <SkipBack className="size-3.5" />
        </button>
        <button
          type="button"
          onClick={(e) => {
            e.currentTarget.blur()
            onStepFrame(1)
          }}
          title="下一帧（→）"
          className="flex size-6.5 items-center justify-center rounded-md text-muted-foreground transition hover:bg-[var(--studio-surface)] hover:text-foreground cursor-pointer"
        >
          <SkipForward className="size-3.5" />
        </button>
      </div>

      {/* 单行等宽时间码（严禁换行） */}
      <div className="inline-flex shrink-0 items-baseline gap-1 whitespace-nowrap font-mono text-[11.5px] tabular-nums">
        <span className="font-semibold text-foreground">{formatVideoTimecode(currentTime)}</span>
        <span className="text-muted-foreground/50">/</span>
        <span className="text-muted-foreground">{formatVideoTimecode(duration)}</span>
      </div>

      {/* 自定义高精度进度轨道 */}
      <div
        ref={trackRef}
        role="slider"
        aria-label="播放进度"
        aria-valuemin={0}
        aria-valuemax={safeDur}
        aria-valuenow={currentTime}
        onPointerDown={handleTrackPointerDown}
        onPointerMove={handleTrackPointerMove}
        onPointerUp={handleTrackPointerUp}
        onPointerCancel={handleTrackPointerUp}
        onPointerLeave={() => {
          if (!dragging) setHoverInfo(null)
        }}
        className="group relative flex h-7 min-w-[80px] flex-1 cursor-pointer items-center touch-none select-none"
      >
        {/* 悬浮定位时间气泡 */}
        {hoverInfo && safeDur > 0 && (
          <div
            style={{ left: `${Math.max(4, Math.min(96, hoverInfo.pct))}%` }}
            className="pointer-events-none absolute -top-7 -translate-x-1/2 whitespace-nowrap rounded-md bg-[var(--studio-primary)] px-1.5 py-0.5 font-mono text-[10.5px] font-medium tabular-nums text-[var(--studio-primary-ink)] shadow-md"
          >
            {formatVideoTimecode(hoverInfo.time)}
          </div>
        )}

        {/* 背景轨道 */}
        <div className="relative h-1.5 w-full overflow-hidden rounded-full bg-[var(--studio-surface-3)] transition-[height] duration-150 group-hover:h-2">
          {/* 悬停预览微高亮 */}
          {hoverInfo && (
            <div
              style={{ width: `${hoverInfo.pct}%` }}
              className="absolute inset-y-0 left-0 rounded-full bg-[var(--studio-accent)]/25"
            />
          )}
          {/* 已播放进度 */}
          <div
            style={{ width: `${pct}%` }}
            className="relative h-full rounded-full bg-[var(--studio-accent)]"
          />
        </div>

        {/* 拖动手柄圆点 */}
        <div
          style={{ left: `${pct}%` }}
          className={`pointer-events-none absolute top-1/2 size-3.5 -translate-x-1/2 -translate-y-1/2 rounded-full bg-white shadow-[0_1px_4px_rgba(0,0,0,0.35)] ring-2 ring-[var(--studio-accent)] transition-transform ${
            dragging ? 'scale-120' : 'scale-95 group-hover:scale-115'
          }`}
        />
      </div>

      {/* 倍速切换 */}
      <button
        type="button"
        onClick={(e) => {
          e.currentTarget.blur()
          onToggleRate()
        }}
        title="切换播放倍速"
        className="h-7 shrink-0 rounded-lg border border-[var(--studio-border)] bg-[var(--studio-surface-2)]/80 px-2.5 font-mono text-[11px] font-semibold tabular-nums text-foreground transition hover:bg-[var(--studio-surface-3)] cursor-pointer"
      >
        {playbackRate}x
      </button>

      {/* 静音切换 */}
      <button
        type="button"
        onClick={(e) => {
          e.currentTarget.blur()
          onToggleMute()
        }}
        title={isMuted ? '取消静音' : '静音'}
        className="flex size-7.5 shrink-0 items-center justify-center rounded-lg text-muted-foreground transition hover:bg-[var(--studio-surface-2)] hover:text-foreground cursor-pointer"
      >
        {isMuted ? <VolumeX className="size-4" /> : <Volume2 className="size-4" />}
      </button>
    </div>
  )
}
