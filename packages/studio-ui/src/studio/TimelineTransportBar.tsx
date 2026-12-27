import React from 'react'
import {
  IconArrowsMaximize,
  IconChevronLeft,
  IconChevronRight,
  IconLayoutGrid,
  IconMaximize,
  IconMinimize,
  IconPlayerPause,
  IconPlayerPlay,
  IconPlayerSkipBack,
  IconPlayerSkipForward,
  IconRepeat,
  IconTimeline,
  IconVolume,
  IconVolumeOff,
  IconZoomIn,
  IconZoomOut
} from '@tabler/icons-react'
import { Button } from '../ui/button'
import { Slider } from '../ui/controls'
import { Popover, PopoverContent, PopoverTrigger, Tooltip, TooltipContent, TooltipTrigger } from '../ui/popover'
import { formatTimecode } from '../lib/directorShared'
import type { SharedPlaybackState } from '../types/shared'
import { cn } from '../lib/utils'

export interface TimelineTransportBarProps {
  playback: SharedPlaybackState
  fps: number
  viewMode: 'timeline' | 'storyboard'
  onViewModeChange: (mode: 'timeline' | 'storyboard') => void
  onTogglePlay: () => void
  onStepFrame: (delta: number) => void
  onJumpShot: (delta: -1 | 1) => void
  onCycleSpeed: () => void
  onToggleLoop: () => void
  onToggleMute: () => void
  onVolumeChange: (vol: number) => void
  onPlayScopeChange?: (scope: 'movie' | 'shot') => void
  onToggleFullscreen: () => void
  onZoomIn?: () => void
  onZoomOut?: () => void
  onFitZoom?: () => void
  zoomPct?: number
  leftSlot?: React.ReactNode
  rightSlot?: React.ReactNode
}

export const TimelineTransportBar: React.FC<TimelineTransportBarProps> = ({
  playback,
  fps,
  viewMode,
  onViewModeChange,
  onTogglePlay,
  onStepFrame,
  onJumpShot,
  onCycleSpeed,
  onToggleLoop,
  onToggleMute,
  onVolumeChange,
  onToggleFullscreen,
  onZoomIn,
  onZoomOut,
  onFitZoom,
  zoomPct,
  leftSlot,
  rightSlot
}) => {
  return (
    <div className="@container flex h-11 shrink-0 items-center justify-between gap-1.5 overflow-hidden border-b border-[var(--studio-border)] bg-[var(--studio-surface)] px-2">
      {/* Left slot: Add shot / Split / Script / Audio tracks */}
      <div className="flex shrink-0 items-center gap-1">{leftSlot}</div>

      {/* Center: Precision NLE Transport Controls (container-width responsive) */}
      <div className="flex shrink-0 items-center gap-0.5">
        <Tooltip>
          <TooltipTrigger asChild>
            <Button variant="ghost" size="icon-xs" className="hidden @[500px]:inline-flex" onClick={() => onJumpShot(-1)}>
              <IconPlayerSkipBack />
            </Button>
          </TooltipTrigger>
          <TooltipContent>上一镜 (Shift+←)</TooltipContent>
        </Tooltip>

        <Tooltip>
          <TooltipTrigger asChild>
            <Button variant="ghost" size="icon-xs" className="hidden @[820px]:inline-flex" onClick={() => onStepFrame(-1)}>
              <IconChevronLeft />
            </Button>
          </TooltipTrigger>
          <TooltipContent>上一帧 (←)</TooltipContent>
        </Tooltip>

        <Button
          variant={playback.isPlaying ? 'accent' : 'default'}
          size="icon-sm"
          className="shrink-0 rounded-full"
          title="播放 / 暂停 (Space)"
          onClick={onTogglePlay}
        >
          {playback.isPlaying ? <IconPlayerPause /> : <IconPlayerPlay className="ml-0.5" />}
        </Button>

        <Tooltip>
          <TooltipTrigger asChild>
            <Button variant="ghost" size="icon-xs" className="hidden @[820px]:inline-flex" onClick={() => onStepFrame(1)}>
              <IconChevronRight />
            </Button>
          </TooltipTrigger>
          <TooltipContent>下一帧 (→)</TooltipContent>
        </Tooltip>

        <Tooltip>
          <TooltipTrigger asChild>
            <Button variant="ghost" size="icon-xs" className="hidden @[500px]:inline-flex" onClick={() => onJumpShot(1)}>
              <IconPlayerSkipForward />
            </Button>
          </TooltipTrigger>
          <TooltipContent>下一镜 (Shift+→)</TooltipContent>
        </Tooltip>

        <div className="mx-0.5 flex shrink-0 items-center gap-1 whitespace-nowrap rounded-lg bg-[var(--studio-surface-2)] px-2 py-1 font-mono text-[11.5px] tabular-nums">
          <span className="font-semibold text-foreground">{formatTimecode(playback.currentSec, fps)}</span>
          <span className="text-muted-foreground">/</span>
          <span className="text-muted-foreground">{formatTimecode(playback.totalSec, fps)}</span>
        </div>

        <Button
          variant="ghost"
          size="xs"
          onClick={onCycleSpeed}
          title="切换播放倍速"
          className="hidden shrink-0 whitespace-nowrap font-mono tabular-nums @[780px]:inline-flex"
        >
          {playback.playbackRate}x
        </Button>

        <Button
          variant={playback.loopEnabled ? 'secondary' : 'ghost'}
          size="icon-xs"
          title={playback.loopEnabled ? '循环播放已开启' : '开启循环播放'}
          onClick={onToggleLoop}
          className={cn('hidden shrink-0 @[540px]:inline-flex', playback.loopEnabled && 'text-[var(--studio-accent)]')}
        >
          <IconRepeat />
        </Button>

        <Popover>
          <PopoverTrigger asChild>
            <Button variant="ghost" size="icon-xs" className="shrink-0" title="音量控制">
              {playback.muted || playback.volume <= 0.01 ? <IconVolumeOff /> : <IconVolume />}
            </Button>
          </PopoverTrigger>
          <PopoverContent className="w-52 p-3 flex items-center gap-2.5">
            <Button variant="ghost" size="icon-xs" onClick={onToggleMute}>
              {playback.muted || playback.volume <= 0.01 ? <IconVolumeOff /> : <IconVolume />}
            </Button>
            <Slider
              min={0}
              max={1}
              step={0.05}
              value={[playback.muted ? 0 : playback.volume]}
              onValueChange={([v]) => onVolumeChange(v)}
              className="flex-1"
            />
            <span className="w-9 text-right font-mono text-xs tabular-nums text-muted-foreground">
              {Math.round((playback.muted ? 0 : playback.volume) * 100)}%
            </span>
          </PopoverContent>
        </Popover>
      </div>

      {/* Right: View Mode Switch + Zoom Controls + Fullscreen + Custom Slot */}
      <div className="flex shrink-0 items-center gap-1">
        {rightSlot}

        {viewMode === 'timeline' && onZoomOut && onZoomIn && (
          <div className="hidden shrink-0 items-center gap-0.5 rounded-lg bg-[var(--studio-surface-2)] p-0.5 @[560px]:flex">
            <Button variant="ghost" size="icon-xs" title="缩小时间轴 (Ctrl+滚轮)" onClick={onZoomOut}>
              <IconZoomOut />
            </Button>
            {zoomPct !== undefined && (
              <span className="hidden min-w-[36px] text-center font-mono text-[11px] tabular-nums text-muted-foreground @[680px]:inline-block">
                {zoomPct}%
              </span>
            )}
            <Button variant="ghost" size="icon-xs" title="放大时间轴 (Ctrl+滚轮)" onClick={onZoomIn}>
              <IconZoomIn />
            </Button>
            {onFitZoom && (
              <Button variant="ghost" size="icon-xs" className="hidden @[660px]:inline-flex" title="适配全片宽度" onClick={onFitZoom}>
                <IconArrowsMaximize />
              </Button>
            )}
          </div>
        )}

        <div className="flex shrink-0 items-center rounded-lg bg-[var(--studio-surface-2)] p-0.5">
          <button
            type="button"
            title="时间线轨道视图"
            onClick={() => onViewModeChange('timeline')}
            className={cn(
              'flex size-7 items-center justify-center rounded-md transition-colors cursor-pointer',
              viewMode === 'timeline'
                ? 'bg-[var(--studio-surface)] text-foreground shadow-xs'
                : 'text-muted-foreground hover:text-foreground'
            )}
          >
            <IconTimeline className="size-4" />
          </button>
          <button
            type="button"
            title="故事板网格视图"
            onClick={() => onViewModeChange('storyboard')}
            className={cn(
              'flex size-7 items-center justify-center rounded-md transition-colors cursor-pointer',
              viewMode === 'storyboard'
                ? 'bg-[var(--studio-surface)] text-foreground shadow-xs'
                : 'text-muted-foreground hover:text-foreground'
            )}
          >
            <IconLayoutGrid className="size-4" />
          </button>
        </div>

        <Button
          variant="ghost"
          size="icon-xs"
          className="shrink-0"
          title={playback.isFullscreen ? '退出全屏' : '监视器全屏'}
          onClick={onToggleFullscreen}
        >
          {playback.isFullscreen ? <IconMinimize /> : <IconMaximize />}
        </Button>
      </div>
    </div>
  )
}
