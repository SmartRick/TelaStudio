import React from 'react'
import {
  IconLoader2,
  IconMinimize,
  IconPlayerPause,
  IconPlayerPlay,
  IconVolume,
  IconVolumeOff
} from '@tabler/icons-react'
import { Slider } from '../ui/controls'
import { formatTimecode } from '../lib/directorShared'
import { cn } from '../lib/utils'

export type MonitorGuideMode = 'none' | 'thirds' | 'safe'

/**
 * 广播级等比内接尺寸计算（精确贴合任意纵横比，无裁切、无溢出）
 */
export function fitMonitorAspectBox(
  stageW: number,
  stageH: number,
  aspectW: number,
  aspectH: number,
  isFullscreen: boolean,
  reserveHeight = 0,
  cols = 1
): { width: number; height: number } {
  const padX = isFullscreen ? 0 : 12
  const padY = isFullscreen ? 0 : 10
  const gap = cols > 1 ? 8 : 0
  const availW = Math.max(120, Math.floor((stageW - padX * 2 - gap * (cols - 1)) / cols))
  const availH = Math.max(96, Math.floor(stageH - padY * 2 - reserveHeight))
  const safeW = Math.max(1, aspectW)
  const safeH = Math.max(1, aspectH)
  const scale = Math.min(availW / safeW, availH / safeH)
  return {
    width: Math.max(80, Math.floor(safeW * scale)),
    height: Math.max(60, Math.floor(safeH * scale))
  }
}

/** 广播级构图辅助线覆盖层（九宫格 / 安全框） */
export const MonitorGuideOverlay: React.FC<{ mode: MonitorGuideMode }> = ({ mode }) => {
  if (mode === 'none') return null
  if (mode === 'thirds') {
    return (
      <div className="pointer-events-none absolute inset-0 z-20">
        <div className="absolute inset-y-0 left-1/3 w-px bg-white/35" />
        <div className="absolute inset-y-0 left-2/3 w-px bg-white/35" />
        <div className="absolute inset-x-0 top-1/3 h-px bg-white/35" />
        <div className="absolute inset-x-0 top-2/3 h-px bg-white/35" />
      </div>
    )
  }
  return (
    <div className="pointer-events-none absolute inset-0 z-20">
      <div className="absolute inset-[5%] border border-dashed border-white/40" />
      <div className="absolute inset-[10%] border border-dashed border-white/30" />
      <div className="absolute left-1/2 top-1/2 h-4 w-px -translate-x-1/2 -translate-y-1/2 bg-white/50" />
      <div className="absolute left-1/2 top-1/2 h-px w-4 -translate-x-1/2 -translate-y-1/2 bg-white/50" />
    </div>
  )
}

export interface MonitorDoubleBufferPlayerProps {
  boxStyle: React.CSSProperties
  videoRefA: React.RefObject<HTMLVideoElement | null>
  videoRefB: React.RefObject<HTMLVideoElement | null>
  slotUrls: [string, string]
  activeSlot: 0 | 1
  muted: boolean
  isPlaying: boolean
  isLoading?: boolean
  isFullscreen: boolean
  guideMode: MonitorGuideMode
  onSlotLoadedMetadata: (slot: 0 | 1) => void
  onSlotLoadedData: (slot: 0 | 1) => void
  onSlotTimeUpdate: (slot: 0 | 1) => void
  onSlotEnded: (slot: 0 | 1) => void
  onSlotPlay?: (slot: 0 | 1) => void
  onSlotPause?: (slot: 0 | 1) => void
  onSlotSeeked?: (slot: 0 | 1) => void
  onSlotWaiting?: (slot: 0 | 1) => void
  onSlotPlaying?: (slot: 0 | 1) => void
  onSlotError?: (slot: 0 | 1) => void
  onVideoClick: () => void
  onVideoDoubleClick: () => void
  onHoverPlayToggle: () => void
}

/**
 * 共享双缓冲 A/B 乒乓广播视频画框（无圆角直角设计、零黑闪切镜、左下角悬停播控、零中心遮挡）
 * 供 pixlab-web-ui 与 tela-studio 导演台监视器共同复用。
 */
export const MonitorDoubleBufferPlayer: React.FC<MonitorDoubleBufferPlayerProps> = ({
  boxStyle,
  videoRefA,
  videoRefB,
  slotUrls,
  activeSlot,
  muted,
  isPlaying,
  isLoading = false,
  isFullscreen,
  guideMode,
  onSlotLoadedMetadata,
  onSlotLoadedData,
  onSlotTimeUpdate,
  onSlotEnded,
  onSlotPlay,
  onSlotPause,
  onSlotSeeked,
  onSlotWaiting,
  onSlotPlaying,
  onSlotError,
  onVideoClick,
  onVideoDoubleClick,
  onHoverPlayToggle
}) => {
  return (
    <div
      className="group/canvas relative shrink-0 overflow-hidden bg-black shadow-2xl"
      style={boxStyle}
    >
      {/* Slot A */}
      <video
        ref={videoRefA}
        src={slotUrls[0] || undefined}
        muted={activeSlot !== 0 || muted}
        preload="auto"
        playsInline
        className={cn(
          'absolute inset-0 block size-full cursor-pointer object-contain',
          activeSlot === 0 ? 'z-10 opacity-100' : 'pointer-events-none z-0 opacity-0'
        )}
        onLoadedMetadata={() => onSlotLoadedMetadata(0)}
        onLoadedData={() => onSlotLoadedData(0)}
        onCanPlay={() => onSlotLoadedData(0)}
        onTimeUpdate={() => onSlotTimeUpdate(0)}
        onEnded={() => onSlotEnded(0)}
        onPlay={() => onSlotPlay?.(0)}
        onPause={() => onSlotPause?.(0)}
        onSeeked={() => onSlotSeeked?.(0)}
        onWaiting={() => onSlotWaiting?.(0)}
        onStalled={(e) => {
          if (e.currentTarget.readyState < 3) onSlotWaiting?.(0)
        }}
        onPlaying={() => onSlotPlaying?.(0)}
        onError={() => onSlotError?.(0)}
        onClick={onVideoClick}
        onDoubleClick={onVideoDoubleClick}
      />
      {/* Slot B */}
      <video
        ref={videoRefB}
        src={slotUrls[1] || undefined}
        muted={activeSlot !== 1 || muted}
        preload="auto"
        playsInline
        className={cn(
          'absolute inset-0 block size-full cursor-pointer object-contain',
          activeSlot === 1 ? 'z-10 opacity-100' : 'pointer-events-none z-0 opacity-0'
        )}
        onLoadedMetadata={() => onSlotLoadedMetadata(1)}
        onLoadedData={() => onSlotLoadedData(1)}
        onCanPlay={() => onSlotLoadedData(1)}
        onTimeUpdate={() => onSlotTimeUpdate(1)}
        onEnded={() => onSlotEnded(1)}
        onPlay={() => onSlotPlay?.(1)}
        onPause={() => onSlotPause?.(1)}
        onSeeked={() => onSlotSeeked?.(1)}
        onWaiting={() => onSlotWaiting?.(1)}
        onStalled={(e) => {
          if (e.currentTarget.readyState < 3) onSlotWaiting?.(1)
        }}
        onPlaying={() => onSlotPlaying?.(1)}
        onError={() => onSlotError?.(1)}
        onClick={onVideoClick}
        onDoubleClick={onVideoDoubleClick}
      />

      <MonitorGuideOverlay mode={guideMode} />

      {/* 视频初始加载 / 切镜解码 / 缓冲转圈指示器 */}
      {isLoading && (
        <div
          data-monitor-loading="true"
          className="pointer-events-none absolute inset-0 z-25 flex items-center justify-center bg-black/28 backdrop-blur-[1px]"
        >
          <div className="flex size-11 items-center justify-center rounded-full border border-white/15 bg-black/68 text-white shadow-xl backdrop-blur-md">
            <IconLoader2 className="size-5.5 animate-spin" />
          </div>
        </div>
      )}

      {/* 左下角常驻悬停播控按钮（零中心遮挡） */}
      {!isFullscreen && (
        <button
          type="button"
          className="pointer-events-none absolute bottom-3 left-3 z-20 flex size-9 items-center justify-center rounded-full border border-white/15 bg-black/65 text-white opacity-0 shadow-lg backdrop-blur-md transition-opacity duration-150 hover:bg-black/85 group-hover/canvas:pointer-events-auto group-hover/canvas:opacity-100 cursor-pointer"
          title={isPlaying ? '暂停 (空格)' : '播放 (空格)'}
          onClick={(e) => {
            e.stopPropagation()
            onHoverPlayToggle()
          }}
        >
          {isPlaying ? (
            <IconPlayerPause className="size-4.5" />
          ) : (
            <IconPlayerPlay className="size-4.5 translate-x-[1px]" />
          )}
        </button>
      )}
    </div>
  )
}

export interface MonitorFullscreenBarProps {
  isPlaying: boolean
  currentSec: number
  totalSec: number
  fps: number
  muted: boolean
  timecodeRef?: React.RefObject<HTMLSpanElement | null>
  onTogglePlay: () => void
  onSeek: (sec: number) => void
  onSeekCommit?: () => void
  onToggleMute: () => void
  onExitFullscreen: () => void
}

/** 共享全屏底部自动隐藏走带条 */
export const MonitorFullscreenBar: React.FC<MonitorFullscreenBarProps> = ({
  isPlaying,
  currentSec,
  totalSec,
  fps,
  muted,
  timecodeRef,
  onTogglePlay,
  onSeek,
  onSeekCommit,
  onToggleMute,
  onExitFullscreen
}) => (
  <div className="absolute inset-x-0 bottom-0 z-30 flex items-center gap-3 bg-gradient-to-t from-black/85 via-black/45 to-transparent px-5 pb-4 pt-8 text-white opacity-20 transition-opacity hover:opacity-100">
    <button
      type="button"
      className="flex size-8 items-center justify-center rounded-full bg-white text-slate-900 hover:bg-white/90 cursor-pointer"
      onClick={onTogglePlay}
    >
      {isPlaying ? <IconPlayerPause className="size-4" /> : <IconPlayerPlay className="size-4" />}
    </button>
    <span ref={timecodeRef} className="font-mono text-xs tabular-nums">
      {formatTimecode(currentSec, fps)} / {formatTimecode(totalSec, fps)}
    </span>
    <Slider
      min={0}
      max={totalSec}
      step={0.04}
      value={[Math.min(totalSec, currentSec)]}
      onValueChange={([v]) => onSeek(v)}
      onValueCommit={onSeekCommit ? () => onSeekCommit() : undefined}
      className="flex-1"
    />
    <button
      type="button"
      className="flex size-8 items-center justify-center rounded-full bg-white/15 hover:bg-white/25 cursor-pointer"
      onClick={onToggleMute}
    >
      {muted ? <IconVolumeOff className="size-4" /> : <IconVolume className="size-4" />}
    </button>
    <button
      type="button"
      className="flex h-8 items-center gap-1.5 rounded-full bg-white/15 px-3 text-xs font-medium hover:bg-white/25 cursor-pointer"
      onClick={onExitFullscreen}
    >
      <IconMinimize className="size-3.5" />
      <span>退出全屏</span>
    </button>
  </div>
)
