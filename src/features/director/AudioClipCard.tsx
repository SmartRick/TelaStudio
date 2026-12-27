import React, { useMemo, useState } from 'react'
import {
  IconAdjustmentsHorizontal,
  IconCopy,
  IconFolderOpen,
  IconMusic,
  IconScissors,
  IconTrash,
  IconVolume,
  IconVolumeOff
} from '@tabler/icons-react'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Slider } from '@/components/ui/controls'
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover'
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuLabel,
  ContextMenuSeparator,
  ContextMenuTrigger
} from '@/components/ui/menus'
import { telaApi } from '@/shared/lib/telaBridge'
import type { DirectorAudioClip, DirectorAudioTrackRole } from '@/shared/types/director'
import { cn } from '@/lib/utils'

interface Props {
  clip: DirectorAudioClip
  role: DirectorAudioTrackRole
  leftPx: number
  widthPx: number
  selected: boolean
  dimmed: boolean
  locked: boolean
  canSplitAtPlayhead: boolean
  onSelect: () => void
  onStartMove: (e: React.PointerEvent) => void
  onStartTrim: (e: React.PointerEvent, edge: 'left' | 'right') => void
  onPatch: (patch: Partial<DirectorAudioClip>) => void
  onSplitAtPlayhead: () => void
  onDuplicate: () => void
  onDelete: () => void
}

const ROLE_STYLES: Record<
  DirectorAudioTrackRole,
  {
    bg: string
    border: string
    selectedRing: string
    bar: string
    text: string
  }
> = {
  sfx: {
    bg: 'bg-amber-500/16 dark:bg-amber-500/20',
    border: 'border-amber-500/45',
    selectedRing: 'ring-2 ring-amber-500/55 border-amber-500',
    bar: 'fill-amber-600/65 dark:fill-amber-300/70',
    text: 'text-amber-950 dark:text-amber-100'
  },
  voice: {
    bg: 'bg-sky-500/16 dark:bg-sky-500/20',
    border: 'border-sky-500/45',
    selectedRing: 'ring-2 ring-sky-500/55 border-sky-500',
    bar: 'fill-sky-600/65 dark:fill-sky-300/70',
    text: 'text-sky-950 dark:text-sky-100'
  },
  bgm: {
    bg: 'bg-emerald-500/16 dark:bg-emerald-500/20',
    border: 'border-emerald-500/45',
    selectedRing: 'ring-2 ring-emerald-500/55 border-emerald-500',
    bar: 'fill-emerald-600/65 dark:fill-emerald-300/70',
    text: 'text-emerald-950 dark:text-emerald-100'
  }
}

export const AudioClipCard: React.FC<Props> = ({
  clip,
  role,
  leftPx,
  widthPx,
  selected,
  dimmed,
  locked,
  canSplitAtPlayhead,
  onSelect,
  onStartMove,
  onStartTrim,
  onPatch,
  onSplitAtPlayhead,
  onDuplicate,
  onDelete
}) => {
  const [inspectorOpen, setInspectorOpen] = useState(false)
  const theme = ROLE_STYLES[role] || ROLE_STYLES.sfx

  // 根据裁切区间 [trimStartSec, trimStartSec + durationSec] 从完整波形峰值中提取当前可视波形
  const visiblePeaks = useMemo(() => {
    const srcDur = Math.max(0.1, clip.sourceDurationSec || clip.durationSec || 1)
    const raw = clip.peaks && clip.peaks.length > 0 ? clip.peaks : [0.3, 0.55, 0.42, 0.72, 0.5, 0.65, 0.38, 0.6, 0.45, 0.7, 0.5, 0.35]
    const startRatio = Math.max(0, Math.min(0.99, (clip.trimStartSec || 0) / srcDur))
    const endRatio = Math.max(startRatio + 0.01, Math.min(1, ((clip.trimStartSec || 0) + clip.durationSec) / srcDur))
    const i0 = Math.floor(startRatio * raw.length)
    const i1 = Math.max(i0 + 1, Math.ceil(endRatio * raw.length))
    const slice = raw.slice(i0, i1)
    const targetBars = Math.max(8, Math.min(72, Math.floor(widthPx / 4)))
    const out: number[] = []
    for (let i = 0; i < targetBars; i++) {
      const idx = Math.min(slice.length - 1, Math.floor((i / targetBars) * slice.length))
      out.push(slice[idx] ?? 0.3)
    }
    return out
  }, [clip.peaks, clip.trimStartSec, clip.durationSec, clip.sourceDurationSec, widthPx])

  const volScale = Math.max(0.12, Math.min(1.35, clip.volume ?? 1))
  const fadeInPct = Math.min(50, ((clip.fadeInSec || 0) / Math.max(0.1, clip.durationSec)) * 100)
  const fadeOutPct = Math.min(50, ((clip.fadeOutSec || 0) / Math.max(0.1, clip.durationSec)) * 100)
  const isMuted = clip.muted || dimmed

  return (
    <ContextMenu>
      <ContextMenuTrigger asChild>
        <div
          style={{ left: leftPx, width: Math.max(18, widthPx) }}
          onPointerDown={(e) => {
            onSelect()
            if (e.button === 0 && !locked) {
              onStartMove(e)
            }
          }}
          onDoubleClick={(e) => {
            e.stopPropagation()
            onSelect()
            setInspectorOpen(true)
          }}
          title={`${clip.name} (${clip.durationSec.toFixed(1)}s · 音量 ${Math.round((clip.volume ?? 1) * 100)}%) — 拖动移动，左右边缘裁切，双击调音量与淡入淡出`}
          className={cn(
            'group absolute top-1.5 bottom-1.5 z-10 flex flex-col overflow-hidden rounded-lg border transition-shadow select-none',
            theme.bg,
            selected ? theme.selectedRing : theme.border,
            locked ? 'cursor-not-allowed' : 'cursor-grab active:cursor-grabbing',
            isMuted && 'opacity-45 grayscale-[0.4]'
          )}
        >
          {/* 真实波形包络 SVG */}
          <svg
            viewBox={`0 0 ${visiblePeaks.length * 4} 36`}
            preserveAspectRatio="none"
            className="pointer-events-none absolute inset-0 size-full"
          >
            {visiblePeaks.map((p, idx) => {
              const barH = Math.max(3, Math.min(30, p * 26 * volScale))
              const y = 35 - barH
              return (
                <rect
                  key={idx}
                  x={idx * 4 + 0.8}
                  y={y}
                  width={2.2}
                  height={barH}
                  rx={1}
                  className={theme.bar}
                />
              )
            })}
          </svg>

          {/* 淡入 / 淡出斜坡可视化提示 */}
          {fadeInPct > 0.5 && (
            <div
              style={{ width: `${fadeInPct}%`, clipPath: 'polygon(0 0, 100% 0, 0 100%)' }}
              className="pointer-events-none absolute inset-y-0 left-0 bg-black/25 dark:bg-black/40"
            />
          )}
          {fadeOutPct > 0.5 && (
            <div
              style={{ width: `${fadeOutPct}%`, clipPath: 'polygon(0 0, 100% 0, 100% 100%)' }}
              className="pointer-events-none absolute inset-y-0 right-0 bg-black/25 dark:bg-black/40"
            />
          )}

          {/* 顶部信息条 */}
          <div className={cn('relative z-10 flex items-center justify-between gap-1 px-2 pt-0.5 text-[11px] font-semibold', theme.text)}>
            <div className="flex min-w-0 items-center gap-1">
              {clip.muted ? (
                <IconVolumeOff className="size-3 shrink-0 opacity-80" />
              ) : (
                <IconMusic className="size-3 shrink-0 opacity-80" />
              )}
              {widthPx >= 48 && <span className="truncate">{clip.name}</span>}
            </div>

            {widthPx >= 90 && (
              <div className="flex shrink-0 items-center gap-1 font-mono text-[10px] opacity-80">
                {Math.abs((clip.volume ?? 1) - 1) > 0.02 && (
                  <span>{Math.round((clip.volume ?? 1) * 100)}%</span>
                )}
                <span>{clip.durationSec.toFixed(1)}s</span>
              </div>
            )}
          </div>

          {/* 音频属性微调按钮（悬停或选中可见，弹出音量/淡入淡出面板） */}
          {widthPx >= 54 && (
            <Popover open={inspectorOpen} onOpenChange={setInspectorOpen}>
              <PopoverTrigger asChild>
                <button
                  type="button"
                  onPointerDown={(e) => e.stopPropagation()}
                  onClick={(e) => {
                    e.stopPropagation()
                    onSelect()
                  }}
                  title="调节音量、淡入淡出与位置"
                  className={cn(
                    'absolute right-2 bottom-1 z-20 flex size-5 items-center justify-center rounded-md bg-[var(--studio-surface)]/85 text-foreground shadow-xs transition hover:bg-[var(--studio-surface)] cursor-pointer',
                    selected || inspectorOpen ? 'opacity-100' : 'opacity-0 group-hover:opacity-100'
                  )}
                >
                  <IconAdjustmentsHorizontal className="size-3.5" />
                </button>
              </PopoverTrigger>
              <PopoverContent
                align="center"
                side="top"
                onPointerDown={(e) => e.stopPropagation()}
                className="w-72 p-3.5 flex flex-col gap-3 text-xs"
              >
                <div className="flex items-center justify-between gap-2">
                  <Input
                    value={clip.name}
                    onChange={(e) => onPatch({ name: e.target.value })}
                    aria-label="音频片段名称"
                    className="h-7.5 flex-1 text-xs font-semibold"
                  />
                  <Button
                    variant={clip.muted ? 'destructive' : 'secondary'}
                    size="icon-xs"
                    title={clip.muted ? '取消静音' : '静音此片段'}
                    onClick={() => onPatch({ muted: !clip.muted })}
                  >
                    {clip.muted ? <IconVolumeOff /> : <IconVolume />}
                  </Button>
                </div>

                {/* 音量 0% - 200% */}
                <div className="flex flex-col gap-1.5">
                  <div className="flex items-center justify-between">
                    <span className="font-medium text-muted-foreground">片段音量</span>
                    <span className="font-mono font-semibold tabular-nums text-foreground">
                      {Math.round((clip.volume ?? 1) * 100)}%
                    </span>
                  </div>
                  <Slider
                    min={0}
                    max={2}
                    step={0.05}
                    value={[clip.volume ?? 1]}
                    onValueChange={([v]) => onPatch({ volume: Number(v.toFixed(2)) })}
                  />
                </div>

                {/* 淡入 / 淡出 */}
                <div className="grid grid-cols-2 gap-3">
                  <div className="flex flex-col gap-1">
                    <div className="flex justify-between">
                      <span className="text-muted-foreground">淡入</span>
                      <span className="font-mono tabular-nums text-foreground">
                        {(clip.fadeInSec || 0).toFixed(1)}s
                      </span>
                    </div>
                    <Slider
                      min={0}
                      max={Math.min(3, Number((clip.durationSec / 2).toFixed(1)))}
                      step={0.1}
                      value={[clip.fadeInSec || 0]}
                      onValueChange={([v]) => onPatch({ fadeInSec: Number(v.toFixed(1)) })}
                    />
                  </div>
                  <div className="flex flex-col gap-1">
                    <div className="flex justify-between">
                      <span className="text-muted-foreground">淡出</span>
                      <span className="font-mono tabular-nums text-foreground">
                        {(clip.fadeOutSec || 0).toFixed(1)}s
                      </span>
                    </div>
                    <Slider
                      min={0}
                      max={Math.min(3, Number((clip.durationSec / 2).toFixed(1)))}
                      step={0.1}
                      value={[clip.fadeOutSec || 0]}
                      onValueChange={([v]) => onPatch({ fadeOutSec: Number(v.toFixed(1)) })}
                    />
                  </div>
                </div>

                {/* 起点与时长微调 */}
                <div className="grid grid-cols-2 gap-2.5 pt-1 border-t border-[var(--studio-border)]">
                  <label className="flex flex-col gap-1">
                    <span className="text-muted-foreground">起始位置 (秒)</span>
                    <Input
                      type="number"
                      step={0.1}
                      min={0}
                      value={Number(clip.startSec.toFixed(2))}
                      onChange={(e) =>
                        onPatch({ startSec: Math.max(0, Number(e.target.value) || 0) })
                      }
                      className="h-7.5 tabular-nums text-xs"
                    />
                  </label>
                  <label className="flex flex-col gap-1">
                    <span className="text-muted-foreground">片段时长 (秒)</span>
                    <Input
                      type="number"
                      step={0.1}
                      min={0.2}
                      max={Math.max(0.2, (clip.sourceDurationSec || clip.durationSec) - (clip.trimStartSec || 0))}
                      value={Number(clip.durationSec.toFixed(2))}
                      onChange={(e) => {
                        const maxDur = Math.max(0.2, (clip.sourceDurationSec || clip.durationSec) - (clip.trimStartSec || 0))
                        const v = Math.max(0.2, Math.min(maxDur, Number(e.target.value) || clip.durationSec))
                        onPatch({ durationSec: Number(v.toFixed(2)) })
                      }}
                      className="h-7.5 tabular-nums text-xs"
                    />
                  </label>
                </div>

                <div className="flex items-center justify-between gap-2 pt-1 border-t border-[var(--studio-border)]">
                  <Button
                    variant="secondary"
                    size="xs"
                    disabled={!canSplitAtPlayhead}
                    onClick={() => {
                      onSplitAtPlayhead()
                      setInspectorOpen(false)
                    }}
                  >
                    <IconScissors className="size-3.5" />
                    在播放头切分
                  </Button>
                  <Button
                    variant="destructive"
                    size="xs"
                    onClick={() => {
                      setInspectorOpen(false)
                      onDelete()
                    }}
                  >
                    <IconTrash className="size-3.5" />
                    删除
                  </Button>
                </div>
              </PopoverContent>
            </Popover>
          )}

          {/* 左右边缘裁切手柄 */}
          {!locked && (
            <>
              <div
                onPointerDown={(e) => {
                  e.stopPropagation()
                  onSelect()
                  onStartTrim(e, 'left')
                }}
                title="拖动裁切音频起点"
                className="absolute inset-y-0 left-0 z-20 flex w-2 cursor-ew-resize items-center justify-center hover:bg-black/20 dark:hover:bg-white/25"
              >
                <span className="h-4 w-[2px] rounded-full bg-current opacity-0 transition group-hover:opacity-70" />
              </div>
              <div
                onPointerDown={(e) => {
                  e.stopPropagation()
                  onSelect()
                  onStartTrim(e, 'right')
                }}
                title="拖动裁切音频终点"
                className="absolute inset-y-0 right-0 z-20 flex w-2 cursor-ew-resize items-center justify-center hover:bg-black/20 dark:hover:bg-white/25"
              >
                <span className="h-4 w-[2px] rounded-full bg-current opacity-0 transition group-hover:opacity-70" />
              </div>
            </>
          )}
        </div>
      </ContextMenuTrigger>

      <ContextMenuContent>
        <ContextMenuLabel>
          {clip.name} · {clip.durationSec.toFixed(1)}s
        </ContextMenuLabel>
        <ContextMenuItem onClick={() => setInspectorOpen(true)}>
          <IconAdjustmentsHorizontal className="text-[var(--studio-accent)]" />
          音量与淡入淡出设置
        </ContextMenuItem>
        <ContextMenuItem disabled={!canSplitAtPlayhead} onClick={onSplitAtPlayhead}>
          <IconScissors className="text-[var(--studio-accent)]" />
          在当前播放头切分
        </ContextMenuItem>
        <ContextMenuItem onClick={() => onPatch({ muted: !clip.muted })}>
          {clip.muted ? <IconVolume className="text-emerald-500" /> : <IconVolumeOff className="text-muted-foreground" />}
          {clip.muted ? '取消静音' : '静音此片段'}
        </ContextMenuItem>
        <ContextMenuItem onClick={onDuplicate}>
          <IconCopy className="text-muted-foreground" />
          复制一份到后面
        </ContextMenuItem>
        <ContextMenuSeparator />
        <ContextMenuItem onClick={() => void telaApi.revealProjectFile(clip.relPath).catch(() => {})}>
          <IconFolderOpen className="text-muted-foreground" />
          在文件夹中定位音频
        </ContextMenuItem>
        <ContextMenuItem variant="destructive" onClick={onDelete}>
          <IconTrash />
          删除此音频片段
        </ContextMenuItem>
      </ContextMenuContent>
    </ContextMenu>
  )
}
