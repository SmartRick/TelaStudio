import React, { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import {
  IconAdjustmentsHorizontal,
  IconArrowsMaximize,
  IconChevronLeft,
  IconChevronRight,
  IconCopy,
  IconCut,
  IconDots,
  IconFileText,
  IconFolderPlus,
  IconHeadphones,
  IconLayoutGrid,
  IconLayoutSidebarLeftCollapse,
  IconLayoutSidebarLeftExpand,
  IconLink,
  IconLoader2,
  IconLock,
  IconLockOpen,
  IconMaximize,
  IconMicrophone,
  IconMinimize,
  IconMovie,
  IconMusic,
  IconPlayerPause,
  IconPlayerPlay,
  IconPlayerSkipBack,
  IconPlayerSkipForward,
  IconPlus,
  IconRefresh,
  IconRepeat,
  IconScissors,
  IconSparkles,
  IconTimeline,
  IconTrash,
  IconVolume,
  IconVolumeOff,
  IconWaveSine,
  IconZoomIn,
  IconZoomOut
} from '@tabler/icons-react'
import { Button } from '@/components/ui/button'
import { Input, Textarea } from '@/components/ui/input'
import { Checkbox } from '@/components/ui/primitives'
import { Slider } from '@/components/ui/controls'
import { Popover, PopoverContent, PopoverTrigger, Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/popover'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle
} from '@/components/ui/dialog'
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuLabel,
  ContextMenuSeparator,
  ContextMenuTrigger,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger
} from '@/components/ui/menus'
import { buildMediaUrl, telaApi } from '@/shared/lib/telaBridge'
import {
  AUDIO_TRACK_ROLE_META,
  createAudioClipId,
  createAudioTrack,
  createEmptyShot,
  createShotId,
  formatTimecode,
  getActiveShotTake,
  isProjectRelPathReferenced,
  parseScriptToShots,
  SHOT_MODE_OPTIONS,
  snapMinimaxFrames
} from '@/shared/lib/directorHelpers'
import type { DirectorMonitorHandle, DirectorPlaybackState } from '@/features/director/DirectorMonitorStage'
import { TimelineRulerCanvas, type TimelineRulerHandle } from '@/features/director/TimelineRulerCanvas'
import { AudioClipCard } from '@/features/director/AudioClipCard'
import { useStudioStore } from '@/stores/useStudioStore'
import type {
  DirectorAudioClip,
  DirectorAudioTrack,
  DirectorAudioTrackRole,
  DirectorShot
} from '@/shared/types/director'
import { cn } from '@/lib/utils'

interface Props {
  height: number
  playback: DirectorPlaybackState
  monitorRef: React.RefObject<DirectorMonitorHandle | null>
}

const MIN_PPS = 12
const MAX_PPS = 480
const DEFAULT_PPS = 56
const EXPANDED_HEADER_W = 140
const SNAP_THRESHOLD_PX = 9

function getRoleBadgeStyle(role: DirectorAudioTrackRole) {
  if (role === 'voice') {
    return {
      pill: 'bg-sky-500/15 text-sky-700 dark:text-sky-300 border-sky-500/30',
      icon: <IconMicrophone className="size-3.5 shrink-0" />
    }
  }
  if (role === 'bgm') {
    return {
      pill: 'bg-emerald-500/15 text-emerald-700 dark:text-emerald-300 border-emerald-500/30',
      icon: <IconMusic className="size-3.5 shrink-0" />
    }
  }
  return {
    pill: 'bg-amber-500/15 text-amber-700 dark:text-amber-300 border-amber-500/30',
    icon: <IconWaveSine className="size-3.5 shrink-0" />
  }
}

export const DirectorTimelineDock: React.FC<Props> = ({ height, playback, monitorRef }) => {
  const project = useStudioStore((s) => s.activeProject)
  const activeShotId = useStudioStore((s) => s.activeShotId)
  const liveJobs = useStudioStore((s) => s.liveJobs)
  const setActiveShotId = useStudioStore((s) => s.setActiveShotId)
  const updateProject = useStudioStore((s) => s.updateProject)
  const runShot = useStudioStore((s) => s.runShot)
  const pushToast = useStudioStore((s) => s.pushToast)

  const scrollRef = useRef<HTMLDivElement | null>(null)
  const rulerRef = useRef<TimelineRulerHandle | null>(null)
  const audioLaneRefs = useRef<Record<string, HTMLDivElement | null>>({})

  const [viewMode, setViewMode] = useState<'timeline' | 'storyboard'>('timeline')
  const [headerCollapsed, setHeaderCollapsed] = useState(false)
  const [pxPerSec, setPxPerSec] = useState<number>(DEFAULT_PPS)
  const [containerWidth, setContainerWidth] = useState(900)
  const [hoverRuler, setHoverRuler] = useState<{ sec: number; viewportX: number } | null>(null)
  const [snapGuideSec, setSnapGuideSec] = useState<number | null>(null)

  const [resizingDur, setResizingDur] = useState<{ shotId: string; dur: number } | null>(null)
  const [selectedAudio, setSelectedAudio] = useState<{ trackId: string; clipId: string } | null>(null)
  const [dragAudioPreview, setDragAudioPreview] = useState<{
    trackId: string
    clipId: string
    targetTrackId: string
    startSec: number
    trimStartSec: number
    durationSec: number
  } | null>(null)
  const [dropHoverTrackId, setDropHoverTrackId] = useState<string | null>(null)
  const [editingTrackId, setEditingTrackId] = useState<string | null>(null)
  const [trackNameDraft, setTrackNameDraft] = useState('')

  const [scriptModalOpen, setScriptModalOpen] = useState(false)
  const [scriptText, setScriptText] = useState('')
  const [draggingShotId, setDraggingShotId] = useState<string | null>(null)
  const [dragOverShotId, setDragOverShotId] = useState<string | null>(null)

  // 平滑物理动画引擎 Refs（零 React 额外重渲染，同步绘制前定位，60/120fps 跟手）
  const headerW = headerCollapsed ? 0 : EXPANDED_HEADER_W
  const headerWRef = useRef(headerW)
  headerWRef.current = headerW

  const ppsRef = useRef(pxPerSec)
  ppsRef.current = pxPerSec

  const scrollLeftRef = useRef(0)
  const pendingScrollLeftRef = useRef<number | null>(null)

  // 平滑水平平移状态（Shift+滚轮 / 触控板横滑）
  const panAnimRef = useRef<{
    rafId: number
    targetX: number
    lastTs: number
    active: boolean
  }>({ rafId: 0, targetX: 0, lastTs: 0, active: false })

  // 平滑光标锚定缩放状态（Ctrl+滚轮 / 缩放按钮）
  const zoomAnimRef = useRef<{
    rafId: number
    targetPps: number
    anchorSec: number
    anchorViewportX: number
    lastTs: number
    active: boolean
  }>({
    rafId: 0,
    targetPps: DEFAULT_PPS,
    anchorSec: 0,
    anchorViewportX: 0,
    lastTs: 0,
    active: false
  })

  const fps = Math.max(1, project?.canvas.fps || 24)
  const audioTracks = project?.audioTracks || []
  const anySolo = useMemo(() => audioTracks.some((t) => t.solo), [audioTracks])

  // 监听滚动容器完整可视宽度（不含滚动条），保证标尺 100% 铺满可视宽
  useEffect(() => {
    const el = scrollRef.current
    if (!el) return
    const updateSize = () => {
      setContainerWidth(Math.max(260, el.clientWidth))
    }
    updateSize()
    const obs = new ResizeObserver(updateSize)
    obs.observe(el)
    return () => obs.disconnect()
  }, [viewMode])

  // 卸载时清理动画 RAF
  useEffect(() => {
    return () => {
      if (panAnimRef.current.rafId) cancelAnimationFrame(panAnimRef.current.rafId)
      if (zoomAnimRef.current.rafId) cancelAnimationFrame(zoomAnimRef.current.rafId)
    }
  }, [])

  // 在浏览器实际绘制当前帧之前，同步写入光标锚定后的 scrollLeft 并重绘标尺，彻底消除缩放抖动与 1 帧漂移
  useLayoutEffect(() => {
    const el = scrollRef.current
    if (pendingScrollLeftRef.current !== null && el) {
      const maxSl = Math.max(0, el.scrollWidth - el.clientWidth)
      const nextSl = Math.max(0, Math.min(maxSl, pendingScrollLeftRef.current))
      pendingScrollLeftRef.current = null
      el.scrollLeft = nextSl
      scrollLeftRef.current = nextSl
      rulerRef.current?.redraw(nextSl)
    } else {
      rulerRef.current?.redraw(scrollLeftRef.current)
    }
  }, [pxPerSec, headerW, containerWidth])

  // 取消进行中的惯性平移
  const stopPanAnim = useCallback(() => {
    if (panAnimRef.current.rafId) {
      cancelAnimationFrame(panAnimRef.current.rafId)
      panAnimRef.current.rafId = 0
    }
    panAnimRef.current.active = false
  }, [])

  // 启动/续接帧率无关平滑平移（指数阻尼，首帧即动、尾段丝滑减速）
  const impulseSmoothPan = useCallback(
    (deltaPx: number) => {
      const el = scrollRef.current
      if (!el) return
      const maxSl = Math.max(0, el.scrollWidth - el.clientWidth)
      if (maxSl <= 0) return

      const st = panAnimRef.current
      const base = st.active ? st.targetX : el.scrollLeft
      st.targetX = Math.max(0, Math.min(maxSl, base + deltaPx))

      if (st.active) return
      st.active = true
      st.lastTs = performance.now()

      const step = (now: number) => {
        const node = scrollRef.current
        if (!node || !st.active) {
          st.active = false
          st.rafId = 0
          return
        }
        const dt = Math.min(0.05, Math.max(0.001, (now - st.lastTs) / 1000))
        st.lastTs = now
        const cur = node.scrollLeft
        const diff = st.targetX - cur
        if (Math.abs(diff) < 0.6) {
          node.scrollLeft = st.targetX
          scrollLeftRef.current = node.scrollLeft
          rulerRef.current?.redraw(node.scrollLeft)
          st.active = false
          st.rafId = 0
          return
        }
        // 高响应指数跟随系数 (22/s)：跟手不黏滞、无生硬跳格
        const alpha = 1 - Math.exp(-dt * 22)
        const next = cur + diff * alpha
        node.scrollLeft = next
        scrollLeftRef.current = node.scrollLeft
        rulerRef.current?.redraw(node.scrollLeft)
        st.rafId = requestAnimationFrame(step)
      }

      st.rafId = requestAnimationFrame(step)
    },
    []
  )

  // 启动/续接光标锚定平滑缩放（保证光标下的时间点纹丝不动，刻度与片段围绕光标丝滑展开/收缩）
  const impulseSmoothZoom = useCallback(
    (scaleFactor: number, anchorViewportX?: number) => {
      const el = scrollRef.current
      if (!el) return
      stopPanAnim()

      const st = zoomAnimRef.current
      const curPps = ppsRef.current
      const baseTarget = st.active ? st.targetPps : curPps
      const nextTarget = Math.max(MIN_PPS, Math.min(MAX_PPS, baseTarget * scaleFactor))
      if (Math.abs(nextTarget - curPps) < 0.02 && !st.active) return

      const hw = headerWRef.current
      const sl = el.scrollLeft
      const vx =
        anchorViewportX !== undefined
          ? Math.max(0, Math.min(el.clientWidth, anchorViewportX))
          : Math.max(hw + 16, Math.min(el.clientWidth - 16, hw + playback.globalMovieSec * curPps - sl))

      // 重新锁定当前指针所在时间点
      st.anchorViewportX = vx
      st.anchorSec = Math.max(0, (sl + vx - hw) / Math.max(1, curPps))
      st.targetPps = nextTarget

      if (st.active) return
      st.active = true
      st.lastTs = performance.now()

      const step = (now: number) => {
        if (!st.active) {
          st.rafId = 0
          return
        }
        const dt = Math.min(0.05, Math.max(0.001, (now - st.lastTs) / 1000))
        st.lastTs = now

        const cur = ppsRef.current
        const diff = st.targetPps - cur
        let nextPps: number
        if (Math.abs(diff) < 0.08 || Math.abs(diff) / Math.max(1, cur) < 0.0015) {
          nextPps = st.targetPps
          st.active = false
          st.rafId = 0
        } else {
          const alpha = 1 - Math.exp(-dt * 24)
          nextPps = cur + diff * alpha
        }

        const desiredSl = Math.max(
          0,
          headerWRef.current + st.anchorSec * nextPps - st.anchorViewportX
        )
        pendingScrollLeftRef.current = desiredSl
        ppsRef.current = nextPps
        setPxPerSec(nextPps)

        if (st.active) {
          st.rafId = requestAnimationFrame(step)
        }
      }

      st.rafId = requestAnimationFrame(step)
    },
    [playback.globalMovieSec, stopPanAnim]
  )

  // 原生 { passive: false } 滚轮监听：完整接管 Ctrl 缩放与 Shift 横滚（兼容 Windows Chromium 的 Shift→deltaX 转换）
  useEffect(() => {
    const el = scrollRef.current
    if (!el || viewMode !== 'timeline') return

    const onWheel = (e: WheelEvent) => {
      const modeScale = e.deltaMode === 1 ? 32 : e.deltaMode === 2 ? el.clientWidth * 0.8 : 1
      const dx = e.deltaX * modeScale
      const dy = e.deltaY * modeScale

      // 1. Ctrl / Meta / Alt + 滚轮：平滑光标锚定缩放（同时屏蔽浏览器页面缩放）
      if (e.ctrlKey || e.metaKey || e.altKey) {
        e.preventDefault()
        const raw = Math.abs(dy) >= Math.abs(dx) ? dy : dx
        if (Math.abs(raw) < 0.01) return
        const clampedDelta = Math.max(-240, Math.min(240, raw))
        const factor = Math.exp(-clampedDelta * 0.0024)
        const rect = el.getBoundingClientRect()
        impulseSmoothZoom(factor, e.clientX - rect.left)
        return
      }

      // 2. Shift + 滚轮（Windows 下会自动转为 deltaX）或纯横向触控板滑动：丝滑水平平移
      const hasVerticalOverflow = el.scrollHeight > el.clientHeight + 3
      const isHorizontalIntent = e.shiftKey || Math.abs(dx) > Math.abs(dy) || !hasVerticalOverflow
      if (isHorizontalIntent) {
        const raw = Math.abs(dx) > Math.abs(dy) ? dx : dy
        if (Math.abs(raw) < 0.01) return
        e.preventDefault()
        // 针对鼠标单格 100px 与高精度触控板做统一细腻倍率
        const gain = Math.abs(raw) >= 60 ? 1.35 : 1.15
        impulseSmoothPan(raw * gain)
      }
    }

    el.addEventListener('wheel', onWheel, { passive: false })
    return () => el.removeEventListener('wheel', onWheel)
  }, [viewMode, impulseSmoothPan, impulseSmoothZoom])

  // 纯线性时间坐标系：使用浮点像素消除平滑缩放时的相邻镜头 1px 抖动
  const videoLayout = useMemo(() => {
    const items: Array<{
      shot: DirectorShot
      index: number
      startSec: number
      durSec: number
      leftPx: number
      widthPx: number
    }> = []
    let accSec = 0
    ;(project?.shots || []).forEach((s, index) => {
      const durSec =
        resizingDur?.shotId === s.id
          ? resizingDur.dur
          : Math.max(0.5, Number(s.durationSec) || 5)
      items.push({
        shot: s,
        index,
        startSec: accSec,
        durSec,
        leftPx: accSec * pxPerSec,
        widthPx: Math.max(16, durSec * pxPerSec)
      })
      accSec += durSec
    })
    return { items, totalSec: Math.max(0.5, accSec) }
  }, [project?.shots, pxPerSec, resizingDur])

  const audioMaxEndSec = useMemo(() => {
    let maxEnd = 0
    for (const tr of audioTracks) {
      for (const cl of tr.clips) {
        const st =
          dragAudioPreview && dragAudioPreview.clipId === cl.id
            ? dragAudioPreview.startSec
            : cl.startSec
        const dur =
          dragAudioPreview && dragAudioPreview.clipId === cl.id
            ? dragAudioPreview.durationSec
            : cl.durationSec
        maxEnd = Math.max(maxEnd, st + dur)
      }
    }
    return maxEnd
  }, [audioTracks, dragAudioPreview])

  const contentEndSec = Math.max(videoLayout.totalSec, audioMaxEndSec, 0.5)
  // 轨道内容区至少占满整个容器宽，确保把左侧轨道头向左滚出视野后，右侧内容与标尺仍铺满 100% 宽度
  const timelineLaneWidthPx = useMemo(() => {
    const padSec = Math.max(8, 260 / pxPerSec)
    const contentPx = Math.ceil((contentEndSec + padSec) * pxPerSec)
    return Math.max(containerWidth, contentPx)
  }, [contentEndSec, pxPerSec, containerWidth])

  // 磁性吸附锚点集合
  const getSnapTargets = useCallback(
    (excludeClipId?: string): number[] => {
      const pts = new Set<number>([0, playback.globalMovieSec])
      for (const seg of videoLayout.items) {
        pts.add(seg.startSec)
        pts.add(seg.startSec + seg.durSec)
      }
      for (const tr of audioTracks) {
        for (const cl of tr.clips) {
          if (cl.id === excludeClipId) continue
          pts.add(cl.startSec)
          pts.add(cl.startSec + cl.durationSec)
        }
      }
      return Array.from(pts)
    },
    [playback.globalMovieSec, videoLayout.items, audioTracks]
  )

  const snapTimeSec = useCallback(
    (rawSec: number, excludeClipId?: string): { sec: number; snappedTo: number | null } => {
      const clamped = Math.max(0, rawSec)
      const thresholdSec = SNAP_THRESHOLD_PX / Math.max(1, pxPerSec)
      let best: number | null = null
      let bestDist = thresholdSec
      for (const t of getSnapTargets(excludeClipId)) {
        const d = Math.abs(clamped - t)
        if (d <= bestDist) {
          bestDist = d
          best = t
        }
      }
      if (best !== null) {
        return { sec: Number(best.toFixed(3)), snappedTo: best }
      }
      return { sec: Number(clamped.toFixed(2)), snappedTo: null }
    },
    [pxPerSec, getSnapTargets]
  )

  if (!project) return null

  const renderedCount = project.shots.filter((s) => s.takes.length > 0).length
  const totalAudioClips = audioTracks.reduce((acc, t) => acc + t.clips.length, 0)
  const anyRunning = Object.values(liveJobs).some(
    (j) => j.status === 'queued' || j.status === 'in_progress' || j.status === 'saving'
  )

  const playheadSec = playback.mode === 'source' ? playback.sourceSec : playback.globalMovieSec
  const playheadLeftPx = playheadSec * pxPerSec

  const handleFitZoom = () => {
    stopPanAnim()
    const el = scrollRef.current
    if (!el) return
    const avail = Math.max(240, containerWidth - headerW - 80)
    const ideal = Math.max(MIN_PPS, Math.min(MAX_PPS, avail / Math.max(1, contentEndSec)))
    const st = zoomAnimRef.current
    if (st.rafId) {
      cancelAnimationFrame(st.rafId)
      st.rafId = 0
    }
    st.anchorSec = 0
    st.anchorViewportX = headerW
    st.targetPps = ideal
    st.active = true
    st.lastTs = performance.now()

    const step = (now: number) => {
      if (!st.active) {
        st.rafId = 0
        return
      }
      const dt = Math.min(0.05, Math.max(0.001, (now - st.lastTs) / 1000))
      st.lastTs = now
      const cur = ppsRef.current
      const diff = st.targetPps - cur
      let nextPps: number
      if (Math.abs(diff) < 0.08 || Math.abs(diff) / Math.max(1, cur) < 0.0015) {
        nextPps = st.targetPps
        st.active = false
        st.rafId = 0
      } else {
        nextPps = cur + diff * (1 - Math.exp(-dt * 20))
      }
      const curSl = scrollLeftRef.current
      const nextSl = st.active ? curSl * Math.exp(-dt * 20) : 0
      pendingScrollLeftRef.current = nextSl < 0.5 ? 0 : nextSl
      ppsRef.current = nextPps
      setPxPerSec(nextPps)
      if (st.active) {
        st.rafId = requestAnimationFrame(step)
      }
    }
    st.rafId = requestAnimationFrame(step)
  }

  // 滚动时仅同步更新 ref 与重绘 Canvas 标尺，不触发 React 重渲染
  const handleTimelineScroll = (e: React.UIEvent<HTMLDivElement>) => {
    const sl = e.currentTarget.scrollLeft
    scrollLeftRef.current = sl
    rulerRef.current?.redraw(sl)
  }

  // ========== 视频分镜操作 ==========
  const handleAddShot = () => {
    const lastMode = project.shots[project.shots.length - 1]?.mode || 'r2v'
    const shot = createEmptyShot(project.shots.length + 1, lastMode, '')
    updateProject((p) => ({ ...p, shots: [...p.shots, shot] }))
    setActiveShotId(shot.id)
  }

  const handleDuplicateShot = (shot: DirectorShot, idx: number) => {
    const clone: DirectorShot = {
      ...shot,
      id: createShotId(),
      title: `${shot.title} 副本`,
      takes: [],
      activeTakeId: null
    }
    updateProject((p) => {
      const next = [...p.shots]
      next.splice(idx + 1, 0, clone)
      return { ...p, shots: next }
    })
    setActiveShotId(clone.id)
  }

  const handleSplitShot = (shotId?: string) => {
    const targetId = shotId || activeShotId || project.shots[0]?.id
    const idx = project.shots.findIndex((s) => s.id === targetId)
    if (idx < 0) return
    const shot = project.shots[idx]
    if (shot.durationSec < 2) {
      pushToast('info', '当前分镜时长过短，无法继续拆分')
      return
    }
    const localCur = monitorRef.current?.getCurrentShotTime() || 0
    const splitAt =
      shot.id === activeShotId && localCur >= 1 && localCur <= shot.durationSec - 1
        ? Math.round(localCur * 2) / 2
        : Math.round((shot.durationSec / 2) * 2) / 2
    const durA = Math.max(1, splitAt)
    const durB = Math.max(1, Number((shot.durationSec - durA).toFixed(1)))

    const second: DirectorShot = {
      ...shot,
      id: createShotId(),
      title: `${shot.title}-2`,
      durationSec: durB,
      sourceStartSec:
        shot.sourceStartSec != null ? Number((shot.sourceStartSec + durA).toFixed(2)) : null,
      continuityFromPrev: true,
      takes: [],
      activeTakeId: null
    }
    updateProject((p) => {
      const next = [...p.shots]
      next[idx] = {
        ...shot,
        durationSec: durA,
        sourceEndSec:
          shot.sourceStartSec != null ? Number((shot.sourceStartSec + durA).toFixed(2)) : shot.sourceEndSec
      }
      next.splice(idx + 1, 0, second)
      return { ...p, shots: next }
    })
    setActiveShotId(second.id)
    pushToast('success', `已将「${shot.title}」切分为 ${durA}s + ${durB}s 两镜`)
  }

  const handleDeleteShot = (shotId: string) => {
    if (project.shots.length <= 1) {
      pushToast('info', '至少保留一个分镜')
      return
    }
    updateProject((p) => ({
      ...p,
      shots: p.shots.filter((s) => s.id !== shotId)
    }))
  }

  const handleMoveShot = (idx: number, delta: -1 | 1) => {
    const target = idx + delta
    if (target < 0 || target >= project.shots.length) return
    updateProject((p) => {
      const next = [...p.shots]
      const [item] = next.splice(idx, 1)
      next.splice(target, 0, item)
      return { ...p, shots: next }
    })
  }

  const handleDropReorderShot = (fromId: string, toId: string) => {
    if (fromId === toId) return
    updateProject((p) => {
      const fromIdx = p.shots.findIndex((s) => s.id === fromId)
      const toIdx = p.shots.findIndex((s) => s.id === toId)
      if (fromIdx < 0 || toIdx < 0) return p
      const next = [...p.shots]
      const [moved] = next.splice(fromIdx, 1)
      next.splice(toIdx, 0, moved)
      return { ...p, shots: next }
    })
  }

  const handleImportScript = () => {
    const lastMode = project.shots[0]?.mode || 'r2v'
    const generated = parseScriptToShots(scriptText, lastMode, project.shots.length + 1)
    if (!generated.length) return
    updateProject((p) => ({ ...p, shots: [...p.shots, ...generated] }))
    setActiveShotId(generated[0].id)
    setScriptText('')
    setScriptModalOpen(false)
    pushToast('success', `已按剧本拆分新增 ${generated.length} 个分镜`)
  }

  const startShotEdgeResize = (e: React.PointerEvent, shot: DirectorShot) => {
    e.stopPropagation()
    e.preventDefault()
    stopPanAnim()
    const startX = e.clientX
    const startDur = Math.max(1, Number(shot.durationSec) || 5)
    let latestDur = startDur
    setResizingDur({ shotId: shot.id, dur: startDur })

    const onMove = (ev: PointerEvent) => {
      const deltaSec = (ev.clientX - startX) / Math.max(10, ppsRef.current)
      const snapped = Math.round((startDur + deltaSec) * 2) / 2
      latestDur = Math.max(1, Math.min(12, snapped))
      setResizingDur({ shotId: shot.id, dur: latestDur })
    }

    const onUp = () => {
      window.removeEventListener('pointermove', onMove)
      window.removeEventListener('pointerup', onUp)
      setResizingDur(null)
      if (Math.abs(latestDur - startDur) >= 0.25) {
        updateProject((p) => ({
          ...p,
          shots: p.shots.map((s) => (s.id === shot.id ? { ...s, durationSec: latestDur } : s))
        }))
      }
    }

    window.addEventListener('pointermove', onMove)
    window.addEventListener('pointerup', onUp)
  }

  // ========== 多轨音频轨道 & 片段管理 ==========
  const handleAddAudioTrack = (role: DirectorAudioTrackRole) => {
    const sameRoleCount = audioTracks.filter((t) => t.role === role).length + 1
    const track = createAudioTrack(role, sameRoleCount)
    updateProject((p) => ({
      ...p,
      audioTracks: [...(p.audioTracks || []), track]
    }))
    pushToast('success', `已新增「${track.name}」`)
    return track.id
  }

  const updateAudioTrack = (trackId: string, updater: (t: DirectorAudioTrack) => DirectorAudioTrack) => {
    updateProject((p) => ({
      ...p,
      audioTracks: (p.audioTracks || []).map((t) => (t.id === trackId ? updater(t) : t))
    }))
  }

  const handleDeleteAudioTrack = async (trackId: string) => {
    const target = audioTracks.find((t) => t.id === trackId)
    if (!target) return
    const rels = Array.from(new Set(target.clips.map((c) => c.relPath)))
    const nextProj: typeof project = {
      ...project,
      audioTracks: audioTracks.filter((t) => t.id !== trackId)
    }
    updateProject(() => nextProj, true)
    if (selectedAudio?.trackId === trackId) setSelectedAudio(null)
    for (const rel of rels) {
      if (!isProjectRelPathReferenced(nextProj, rel)) {
        await telaApi.removeProjectFile(project.id, rel).catch(() => {})
      }
    }
    pushToast('info', `已移除音轨「${target.name}」`)
  }

  const handleImportAudioFilesToTrack = async (trackId?: string, insertAtSec?: number) => {
    const files = await telaApi.pickMediaFiles('audio', true)
    if (!files.length) return

    let targetTrackId = trackId
    let createdTrack: DirectorAudioTrack | null = null
    if (!targetTrackId) {
      const existing = audioTracks.find((t) => !t.locked)
      if (existing) {
        targetTrackId = existing.id
      } else {
        createdTrack = createAudioTrack('sfx', audioTracks.length + 1)
        targetTrackId = createdTrack.id
      }
    }

    let cursorSec = Math.max(0, insertAtSec ?? playheadSec)
    const newClips: DirectorAudioClip[] = []

    for (const fp of files) {
      try {
        const res = await telaApi.importProjectMedia(project.id, fp, 'audio')
        const dur = Math.max(0.4, Number(res.media.durationSec) || 5)
        const rawName = (res.media.originalName || '音频').replace(/\.[^.]+$/, '')
        newClips.push({
          id: createAudioClipId(),
          relPath: res.media.relPath,
          name: rawName.slice(0, 24) || '音频',
          startSec: Number(cursorSec.toFixed(2)),
          trimStartSec: 0,
          durationSec: Number(dur.toFixed(2)),
          sourceDurationSec: Number(dur.toFixed(2)),
          volume: 1.0,
          fadeInSec: 0,
          fadeOutSec: 0,
          muted: false,
          peaks: res.audioPeaks || []
        })
        cursorSec += dur + 0.15
      } catch (err) {
        pushToast('error', `导入音频失败：${String(err)}`)
      }
    }

    if (!newClips.length) return
    const finalTrackId = targetTrackId!
    updateProject((p) => {
      const baseTracks = createdTrack
        ? [...(p.audioTracks || []), createdTrack]
        : [...(p.audioTracks || [])]
      return {
        ...p,
        audioTracks: baseTracks.map((t) =>
          t.id === finalTrackId ? { ...t, clips: [...t.clips, ...newClips] } : t
        )
      }
    }, true)
    setSelectedAudio({ trackId: finalTrackId, clipId: newClips[0].id })
    pushToast('success', `已将 ${newClips.length} 段音频添加到音轨`)
  }

  const handlePlaceExistingAudioToTrack = async (
    trackId: string,
    relPath: string,
    name: string,
    atSec: number
  ) => {
    try {
      const info = await telaApi.probeProjectAudio(relPath)
      const dur = Math.max(0.4, Number(info.durationSec) || 5)
      const clip: DirectorAudioClip = {
        id: createAudioClipId(),
        relPath,
        name: name.slice(0, 24) || '音频',
        startSec: Number(Math.max(0, atSec).toFixed(2)),
        trimStartSec: 0,
        durationSec: Number(dur.toFixed(2)),
        sourceDurationSec: Number(dur.toFixed(2)),
        volume: 1.0,
        fadeInSec: 0,
        fadeOutSec: 0,
        muted: false,
        peaks: info.peaks || []
      }
      updateAudioTrack(trackId, (t) => ({ ...t, clips: [...t.clips, clip] }))
      setSelectedAudio({ trackId, clipId: clip.id })
      pushToast('success', `已将「${clip.name}」加入音轨`)
    } catch (err) {
      pushToast('error', `加载音频失败：${String(err)}`)
    }
  }

  const handlePatchAudioClip = (
    trackId: string,
    clipId: string,
    patch: Partial<DirectorAudioClip>
  ) => {
    updateAudioTrack(trackId, (t) => ({
      ...t,
      clips: t.clips.map((c) => (c.id === clipId ? { ...c, ...patch } : c))
    }))
  }

  const handleSplitAudioClipAtPlayhead = (trackId: string, clipId: string) => {
    const tr = audioTracks.find((t) => t.id === trackId)
    const cl = tr?.clips.find((c) => c.id === clipId)
    if (!tr || !cl) return
    const relSplit = playheadSec - cl.startSec
    if (relSplit < 0.2 || relSplit > cl.durationSec - 0.2) {
      pushToast('info', '请将播放头移到该音频片段内部再切分')
      return
    }
    const durA = Number(relSplit.toFixed(2))
    const durB = Number((cl.durationSec - durA).toFixed(2))
    const second: DirectorAudioClip = {
      ...cl,
      id: createAudioClipId(),
      name: `${cl.name}-2`,
      startSec: Number((cl.startSec + durA).toFixed(2)),
      trimStartSec: Number(((cl.trimStartSec || 0) + durA).toFixed(2)),
      durationSec: durB,
      fadeInSec: 0
    }
    updateAudioTrack(trackId, (t) => ({
      ...t,
      clips: t.clips.flatMap((c) =>
        c.id === clipId ? [{ ...c, durationSec: durA, fadeOutSec: 0 }, second] : [c]
      )
    }))
    setSelectedAudio({ trackId, clipId: second.id })
    pushToast('success', `已切分音频「${cl.name}」`)
  }

  const handleDuplicateAudioClip = (trackId: string, clip: DirectorAudioClip) => {
    const clone: DirectorAudioClip = {
      ...clip,
      id: createAudioClipId(),
      name: `${clip.name} 副本`,
      startSec: Number((clip.startSec + clip.durationSec + 0.1).toFixed(2))
    }
    updateAudioTrack(trackId, (t) => ({ ...t, clips: [...t.clips, clone] }))
    setSelectedAudio({ trackId, clipId: clone.id })
  }

  const handleDeleteAudioClip = async (trackId: string, clip: DirectorAudioClip) => {
    const nextProj: typeof project = {
      ...project,
      audioTracks: audioTracks.map((t) =>
        t.id === trackId ? { ...t, clips: t.clips.filter((c) => c.id !== clip.id) } : t
      )
    }
    updateProject(() => nextProj, true)
    if (selectedAudio?.clipId === clip.id) setSelectedAudio(null)
    if (!isProjectRelPathReferenced(nextProj, clip.relPath)) {
      await telaApi.removeProjectFile(project.id, clip.relPath).catch(() => {})
    }
  }

  const handleSmartRazor = () => {
    if (selectedAudio) {
      const tr = audioTracks.find((t) => t.id === selectedAudio.trackId)
      const cl = tr?.clips.find((c) => c.id === selectedAudio.clipId)
      if (cl && playheadSec > cl.startSec + 0.2 && playheadSec < cl.startSec + cl.durationSec - 0.2) {
        handleSplitAudioClipAtPlayhead(selectedAudio.trackId, selectedAudio.clipId)
        return
      }
    }
    handleSplitShot()
  }

  // 音频片段水平拖拽 + 跨轨拖拽
  const startAudioClipMove = (
    e: React.PointerEvent,
    trackId: string,
    clip: DirectorAudioClip
  ) => {
    e.stopPropagation()
    stopPanAnim()
    const startX = e.clientX
    const origStart = clip.startSec
    let moved = false
    let latest = {
      trackId,
      clipId: clip.id,
      targetTrackId: trackId,
      startSec: origStart,
      trimStartSec: clip.trimStartSec || 0,
      durationSec: clip.durationSec
    }

    const onMove = (ev: PointerEvent) => {
      if (!moved && Math.abs(ev.clientX - startX) < 3 && Math.abs(ev.clientY - e.clientY) < 3) {
        return
      }
      moved = true
      const deltaSec = (ev.clientX - startX) / Math.max(1, ppsRef.current)
      const rawStart = Math.max(0, origStart + deltaSec)
      const { sec: snappedStart, snappedTo } = snapTimeSec(rawStart, clip.id)

      let targetTrack = latest.targetTrackId
      for (const tr of audioTracks) {
        if (tr.locked) continue
        const laneEl = audioLaneRefs.current[tr.id]
        if (!laneEl) continue
        const r = laneEl.getBoundingClientRect()
        if (ev.clientY >= r.top && ev.clientY <= r.bottom) {
          targetTrack = tr.id
          break
        }
      }

      latest = { ...latest, targetTrackId: targetTrack, startSec: snappedStart }
      setSnapGuideSec(snappedTo)
      setDragAudioPreview(latest)
    }

    const onUp = () => {
      window.removeEventListener('pointermove', onMove)
      window.removeEventListener('pointerup', onUp)
      setSnapGuideSec(null)
      setDragAudioPreview(null)
      if (!moved) return
      const movedTrack = latest.targetTrackId !== trackId
      const movedTime = Math.abs(latest.startSec - origStart) >= 0.01
      if (!movedTrack && !movedTime) return

      updateProject((p) => ({
        ...p,
        audioTracks: (p.audioTracks || []).map((t) => {
          if (t.id === trackId && movedTrack) {
            return { ...t, clips: t.clips.filter((c) => c.id !== clip.id) }
          }
          if (t.id === latest.targetTrackId && movedTrack) {
            return { ...t, clips: [...t.clips, { ...clip, startSec: latest.startSec }] }
          }
          if (t.id === trackId) {
            return {
              ...t,
              clips: t.clips.map((c) =>
                c.id === clip.id ? { ...c, startSec: latest.startSec } : c
              )
            }
          }
          return t
        })
      }))
      if (movedTrack) {
        setSelectedAudio({ trackId: latest.targetTrackId, clipId: clip.id })
      }
    }

    window.addEventListener('pointermove', onMove)
    window.addEventListener('pointerup', onUp)
  }

  // 音频片段左右边缘裁切
  const startAudioClipTrim = (
    e: React.PointerEvent,
    trackId: string,
    clip: DirectorAudioClip,
    edge: 'left' | 'right'
  ) => {
    e.stopPropagation()
    e.preventDefault()
    stopPanAnim()
    const startX = e.clientX
    const origStart = clip.startSec
    const origTrim = clip.trimStartSec || 0
    const origDur = clip.durationSec
    const srcDur = Math.max(origTrim + origDur, clip.sourceDurationSec || origDur)
    let latest = {
      trackId,
      clipId: clip.id,
      targetTrackId: trackId,
      startSec: origStart,
      trimStartSec: origTrim,
      durationSec: origDur
    }

    const onMove = (ev: PointerEvent) => {
      const deltaSec = (ev.clientX - startX) / Math.max(1, ppsRef.current)
      if (edge === 'right') {
        const maxDur = Math.max(0.2, srcDur - origTrim)
        const rawEnd = origStart + Math.max(0.2, Math.min(maxDur, origDur + deltaSec))
        const { sec: snappedEnd, snappedTo } = snapTimeSec(rawEnd, clip.id)
        const nextDur = Math.max(0.2, Math.min(maxDur, Number((snappedEnd - origStart).toFixed(2))))
        latest = { ...latest, durationSec: nextDur }
        setSnapGuideSec(snappedTo)
        setDragAudioPreview(latest)
      } else {
        const endSec = origStart + origDur
        const minDelta = -Math.min(origStart, origTrim)
        const maxDelta = origDur - 0.2
        const clampedDelta = Math.max(minDelta, Math.min(maxDelta, deltaSec))
        const rawStart = origStart + clampedDelta
        const { sec: snappedStart, snappedTo } = snapTimeSec(rawStart, clip.id)
        const effStart = Math.max(origStart + minDelta, Math.min(endSec - 0.2, snappedStart))
        const shift = effStart - origStart
        latest = {
          ...latest,
          startSec: Number(effStart.toFixed(2)),
          trimStartSec: Number(Math.max(0, origTrim + shift).toFixed(2)),
          durationSec: Number(Math.max(0.2, origDur - shift).toFixed(2))
        }
        setSnapGuideSec(snappedTo)
        setDragAudioPreview(latest)
      }
    }

    const onUp = () => {
      window.removeEventListener('pointermove', onMove)
      window.removeEventListener('pointerup', onUp)
      setSnapGuideSec(null)
      setDragAudioPreview(null)
      handlePatchAudioClip(trackId, clip.id, {
        startSec: latest.startSec,
        trimStartSec: latest.trimStartSec,
        durationSec: latest.durationSec
      })
    }

    window.addEventListener('pointermove', onMove)
    window.addEventListener('pointerup', onUp)
  }

  const handleLaneDropAsset = (e: React.DragEvent<HTMLDivElement>, track: DirectorAudioTrack) => {
    setDropHoverTrackId(null)
    if (track.locked) return
    const raw = e.dataTransfer.getData('application/x-tela-audio')
    if (!raw) return
    e.preventDefault()
    try {
      const payload = JSON.parse(raw) as { relPath?: string; name?: string }
      if (!payload.relPath) return
      const laneEl = audioLaneRefs.current[track.id]
      const rect = laneEl?.getBoundingClientRect()
      const relX = rect ? Math.max(0, e.clientX - rect.left) : 0
      const atSec = Math.max(0, relX / Math.max(1, ppsRef.current))
      void handlePlaceExistingAudioToTrack(track.id, payload.relPath, payload.name || '音频', atSec)
    } catch {
      // ignore invalid drag payload
    }
  }

  const commitTrackRename = (trackId: string) => {
    const clean = trackNameDraft.trim()
    setEditingTrackId(null)
    if (clean) {
      updateAudioTrack(trackId, (t) => ({ ...t, name: clean }))
    }
  }

  const renderShotContextMenu = (
    shot: DirectorShot,
    idx: number,
    take: ReturnType<typeof getActiveShotTake>
  ) => (
    <ContextMenuContent>
      <ContextMenuLabel>
        镜 {String(idx + 1).padStart(2, '0')} · {shot.title}
      </ContextMenuLabel>
      <ContextMenuItem disabled={anyRunning} onClick={() => void runShot(shot.id)}>
        {take ? <IconRefresh className="text-emerald-500" /> : <IconSparkles className="text-blue-500" />}
        {take ? '重新生成此镜' : '首次生成此镜'}
      </ContextMenuItem>
      <ContextMenuItem onClick={() => handleSplitShot(shot.id)}>
        <IconScissors className="text-[var(--studio-accent)]" />
        剃刀拆分为两镜
      </ContextMenuItem>
      <ContextMenuItem onClick={() => handleDuplicateShot(shot, idx)}>
        <IconCopy className="text-muted-foreground" />
        复制此镜头
      </ContextMenuItem>
      {idx > 0 && (
        <ContextMenuItem
          onClick={() =>
            updateProject((p) => ({
              ...p,
              shots: p.shots.map((s) =>
                s.id === shot.id ? { ...s, continuityFromPrev: !s.continuityFromPrev } : s
              )
            }))
          }
        >
          <IconLink className="text-blue-500" />
          {shot.continuityFromPrev ? '改为直接硬切' : '开启承接上镜续拍'}
        </ContextMenuItem>
      )}
      <ContextMenuSeparator />
      <ContextMenuItem disabled={idx === 0} onClick={() => handleMoveShot(idx, -1)}>
        <IconChevronLeft className="text-muted-foreground" />
        向左移动
      </ContextMenuItem>
      <ContextMenuItem
        disabled={idx === project.shots.length - 1}
        onClick={() => handleMoveShot(idx, 1)}
      >
        <IconChevronRight className="text-muted-foreground" />
        向右移动
      </ContextMenuItem>
      <ContextMenuSeparator />
      <ContextMenuItem
        variant="destructive"
        disabled={project.shots.length <= 1}
        onClick={() => handleDeleteShot(shot.id)}
      >
        <IconTrash />
        删除此镜头
      </ContextMenuItem>
    </ContextMenuContent>
  )

  return (
    <section
      style={{ height }}
      className="@container flex shrink-0 flex-col bg-[var(--studio-surface)] overflow-hidden"
    >
      {/* 顶栏：容器自适应 NLE 走带控制条（严格单行不折行） */}
      <div className="flex h-12 shrink-0 items-center justify-between gap-2 border-b border-[var(--studio-border)] px-3 overflow-hidden">
        {/* 左：视图切换 + 轨道栏折叠开关 + 单行时间码 */}
        <div className="flex items-center gap-1.5 shrink-0 min-w-0">
          <div className="inline-flex shrink-0 items-center rounded-xl border border-[var(--studio-border)] bg-[var(--studio-surface-2)] p-0.5">
            <Tooltip>
              <TooltipTrigger asChild>
                <button
                  type="button"
                  onClick={() => setViewMode('timeline')}
                  className={cn(
                    'inline-flex h-7.5 shrink-0 items-center gap-1.5 whitespace-nowrap rounded-lg px-2 text-xs font-semibold transition cursor-pointer',
                    viewMode === 'timeline'
                      ? 'bg-[var(--studio-surface)] text-foreground shadow-xs'
                      : 'text-muted-foreground hover:text-foreground'
                  )}
                >
                  <IconTimeline className="size-4 shrink-0" />
                  <span className="hidden @[880px]:inline">时间轴</span>
                </button>
              </TooltipTrigger>
              <TooltipContent>多轨比例时间轴</TooltipContent>
            </Tooltip>
            <Tooltip>
              <TooltipTrigger asChild>
                <button
                  type="button"
                  onClick={() => setViewMode('storyboard')}
                  className={cn(
                    'inline-flex h-7.5 shrink-0 items-center gap-1.5 whitespace-nowrap rounded-lg px-2 text-xs font-semibold transition cursor-pointer',
                    viewMode === 'storyboard'
                      ? 'bg-[var(--studio-surface)] text-foreground shadow-xs'
                      : 'text-muted-foreground hover:text-foreground'
                  )}
                >
                  <IconLayoutGrid className="size-4 shrink-0" />
                  <span className="hidden @[880px]:inline">故事板</span>
                </button>
              </TooltipTrigger>
              <TooltipContent>故事板分镜卡片</TooltipContent>
            </Tooltip>
          </div>

          {viewMode === 'timeline' && (
            <Tooltip>
              <TooltipTrigger asChild>
                <Button
                  variant={headerCollapsed ? 'ghost' : 'secondary'}
                  size="icon-sm"
                  className="shrink-0"
                  onClick={() => setHeaderCollapsed((v) => !v)}
                >
                  {headerCollapsed ? (
                    <IconLayoutSidebarLeftExpand />
                  ) : (
                    <IconLayoutSidebarLeftCollapse />
                  )}
                </Button>
              </TooltipTrigger>
              <TooltipContent>
                {headerCollapsed ? '展开左侧轨道信息栏' : '折叠左侧轨道信息栏（腾出全屏轨道视野）'}
              </TooltipContent>
            </Tooltip>
          )}

          <span className="shrink-0 whitespace-nowrap font-mono text-[13px] font-semibold tabular-nums text-foreground ml-0.5">
            {formatTimecode(playback.currentSec, fps)}
            <span className="hidden @[620px]:inline font-normal text-muted-foreground">
              {' / '}
              {formatTimecode(playback.totalSec, fps)}
            </span>
          </span>

          <span className="hidden @[1060px]:inline shrink-0 whitespace-nowrap text-xs tabular-nums text-muted-foreground">
            {project.shots.length} 镜 · 出片 {renderedCount}
            {totalAudioClips > 0 ? ` · ${totalAudioClips} 段音频` : ''}
          </span>
        </div>

        {/* 中：核心走带控制 */}
        <div className="flex items-center gap-0.5 shrink-0">
          <Tooltip>
            <TooltipTrigger asChild>
              <Button
                variant="ghost"
                size="icon-sm"
                className="hidden @[520px]:inline-flex shrink-0"
                onClick={() => monitorRef.current?.jumpShot(-1)}
              >
                <IconPlayerSkipBack />
              </Button>
            </TooltipTrigger>
            <TooltipContent>上一镜 (Shift+←)</TooltipContent>
          </Tooltip>
          <Tooltip>
            <TooltipTrigger asChild>
              <Button
                variant="ghost"
                size="icon-sm"
                className="hidden @[700px]:inline-flex shrink-0"
                onClick={() => monitorRef.current?.stepFrame(-1)}
              >
                <IconChevronLeft />
              </Button>
            </TooltipTrigger>
            <TooltipContent>上一帧 (←)</TooltipContent>
          </Tooltip>

          <Button
            variant="default"
            size="icon"
            className="mx-0.5 shrink-0 rounded-full"
            onClick={() => monitorRef.current?.togglePlay()}
            title="播放 / 暂停 (Space)"
          >
            {playback.isPlaying ? (
              <IconPlayerPause className="fill-current" />
            ) : (
              <IconPlayerPlay className="ml-0.5 fill-current" />
            )}
          </Button>

          <Tooltip>
            <TooltipTrigger asChild>
              <Button
                variant="ghost"
                size="icon-sm"
                className="hidden @[700px]:inline-flex shrink-0"
                onClick={() => monitorRef.current?.stepFrame(1)}
              >
                <IconChevronRight />
              </Button>
            </TooltipTrigger>
            <TooltipContent>下一帧 (→)</TooltipContent>
          </Tooltip>
          <Tooltip>
            <TooltipTrigger asChild>
              <Button
                variant="ghost"
                size="icon-sm"
                className="hidden @[520px]:inline-flex shrink-0"
                onClick={() => monitorRef.current?.jumpShot(1)}
              >
                <IconPlayerSkipForward />
              </Button>
            </TooltipTrigger>
            <TooltipContent>下一镜 (Shift+→)</TooltipContent>
          </Tooltip>

          <div className="mx-1 h-4.5 w-px bg-[var(--studio-border)] hidden @[560px]:block shrink-0" />

          <Popover>
            <PopoverTrigger asChild>
              <Button variant="ghost" size="icon-sm" className="shrink-0" title="审片主音量">
                {playback.muted || playback.volume === 0 ? <IconVolumeOff /> : <IconVolume />}
              </Button>
            </PopoverTrigger>
            <PopoverContent className="w-48 p-3 flex items-center gap-2.5">
              <Button
                variant="ghost"
                size="icon-xs"
                onClick={() => monitorRef.current?.toggleMute()}
              >
                {playback.muted ? <IconVolumeOff /> : <IconVolume />}
              </Button>
              <Slider
                min={0}
                max={1}
                step={0.05}
                value={[playback.muted ? 0 : playback.volume]}
                onValueChange={([v]) => monitorRef.current?.setVolume(v)}
                className="flex-1"
              />
              <span className="w-8 font-mono text-xs tabular-nums text-muted-foreground">
                {Math.round((playback.muted ? 0 : playback.volume) * 100)}%
              </span>
            </PopoverContent>
          </Popover>

          <div className="hidden @[920px]:flex items-center gap-1 shrink-0">
            <button
              type="button"
              onClick={() =>
                monitorRef.current?.setPlayScope(playback.playScope === 'movie' ? 'shot' : 'movie')
              }
              title="切换连播整片或仅播当前分镜"
              className="inline-flex h-8 shrink-0 items-center whitespace-nowrap rounded-lg border border-[var(--studio-border)] bg-[var(--studio-surface-2)] px-2.5 text-xs font-semibold text-foreground hover:bg-[var(--studio-surface-3)] cursor-pointer"
            >
              {playback.playScope === 'movie' ? '整片' : '单镜'}
            </button>
            <Tooltip>
              <TooltipTrigger asChild>
                <Button
                  variant={playback.loopEnabled ? 'secondary' : 'ghost'}
                  size="icon-sm"
                  className={cn('shrink-0', playback.loopEnabled && 'text-[var(--studio-accent)]')}
                  onClick={() => monitorRef.current?.toggleLoop()}
                >
                  <IconRepeat />
                </Button>
              </TooltipTrigger>
              <TooltipContent>{playback.loopEnabled ? '循环播放：开' : '循环播放：关'}</TooltipContent>
            </Tooltip>
            <button
              type="button"
              onClick={() => monitorRef.current?.cycleSpeed()}
              title="切换播放倍速"
              className="inline-flex h-8 shrink-0 items-center whitespace-nowrap rounded-lg px-2 font-mono text-xs font-semibold text-muted-foreground hover:bg-[var(--studio-surface-2)] hover:text-foreground cursor-pointer tabular-nums"
            >
              {playback.playbackRate}x
            </button>
            <Tooltip>
              <TooltipTrigger asChild>
                <Button
                  variant="ghost"
                  size="icon-sm"
                  className="shrink-0"
                  onClick={() => monitorRef.current?.toggleFullscreen()}
                >
                  {playback.isFullscreen ? <IconMinimize /> : <IconMaximize />}
                </Button>
              </TooltipTrigger>
              <TooltipContent>{playback.isFullscreen ? '退出全屏' : '全屏审片'}</TooltipContent>
            </Tooltip>
          </div>

          <Popover>
            <PopoverTrigger asChild>
              <Button
                variant="ghost"
                size="icon-sm"
                className="inline-flex @[920px]:hidden shrink-0"
                title="更多播放选项（范围、倍速、循环、全屏）"
              >
                <IconAdjustmentsHorizontal />
              </Button>
            </PopoverTrigger>
            <PopoverContent align="center" className="w-60 p-3 flex flex-col gap-3 text-xs">
              <div className="flex items-center justify-between">
                <span className="font-semibold text-foreground">播放范围</span>
                <div className="inline-flex rounded-lg bg-[var(--studio-surface-2)] p-0.5">
                  {(['movie', 'shot'] as const).map((sc) => (
                    <button
                      key={sc}
                      type="button"
                      onClick={() => monitorRef.current?.setPlayScope(sc)}
                      className={cn(
                        'rounded-md px-2.5 py-1 font-semibold transition cursor-pointer',
                        playback.playScope === sc
                          ? 'bg-[var(--studio-surface)] text-foreground shadow-xs'
                          : 'text-muted-foreground'
                      )}
                    >
                      {sc === 'movie' ? '整片' : '单镜'}
                    </button>
                  ))}
                </div>
              </div>
              <div className="flex items-center justify-between">
                <span className="font-semibold text-foreground">播放倍速</span>
                <button
                  type="button"
                  onClick={() => monitorRef.current?.cycleSpeed()}
                  className="rounded-lg border border-[var(--studio-border)] bg-[var(--studio-surface-2)] px-2.5 py-1 font-mono font-semibold text-foreground hover:bg-[var(--studio-surface-3)] cursor-pointer"
                >
                  {playback.playbackRate}x（点此切换）
                </button>
              </div>
              <div className="flex items-center justify-between">
                <span className="font-semibold text-foreground">循环播放</span>
                <Button
                  variant={playback.loopEnabled ? 'accent' : 'secondary'}
                  size="sm"
                  className="h-7 px-2.5 text-xs"
                  onClick={() => monitorRef.current?.toggleLoop()}
                >
                  <IconRepeat className="size-3.5" />
                  {playback.loopEnabled ? '已开启' : '已关闭'}
                </Button>
              </div>
              <div className="grid grid-cols-3 gap-1.5 pt-1 border-t border-[var(--studio-border)]">
                <Button variant="secondary" size="sm" className="h-7.5 px-2 text-xs" onClick={() => monitorRef.current?.stepFrame(-1)}>
                  <IconChevronLeft className="size-3.5" />
                  上帧
                </Button>
                <Button variant="secondary" size="sm" className="h-7.5 px-2 text-xs" onClick={() => monitorRef.current?.stepFrame(1)}>
                  下帧
                  <IconChevronRight className="size-3.5" />
                </Button>
                <Button variant="secondary" size="sm" className="h-7.5 px-2 text-xs" onClick={() => monitorRef.current?.toggleFullscreen()}>
                  {playback.isFullscreen ? <IconMinimize className="size-3.5" /> : <IconMaximize className="size-3.5" />}
                  全屏
                </Button>
              </div>
            </PopoverContent>
          </Popover>
        </div>

        {/* 右：核心编辑与缩放工具 */}
        <div className="flex items-center gap-1.5 shrink-0">
          <div className="hidden @[840px]:flex items-center gap-1.5 shrink-0">
            <Tooltip>
              <TooltipTrigger asChild>
                <Button variant="ghost" size="icon-sm" className="shrink-0" onClick={handleSmartRazor}>
                  <IconScissors />
                </Button>
              </TooltipTrigger>
              <TooltipContent>剃刀切分（选中音频则切音频，否则切分镜）</TooltipContent>
            </Tooltip>

            {viewMode === 'timeline' && (
              <div className="inline-flex shrink-0 items-center rounded-lg border border-[var(--studio-border)] bg-[var(--studio-surface-2)]/60 p-0.5">
                <Button
                  variant="ghost"
                  size="icon-xs"
                  onClick={() => impulseSmoothZoom(1 / 1.38)}
                  title="缩小时间轴（Ctrl+滚轮）"
                >
                  <IconZoomOut />
                </Button>
                <Button variant="ghost" size="icon-xs" onClick={handleFitZoom} title="适配全片宽度">
                  <IconArrowsMaximize />
                </Button>
                <Button
                  variant="ghost"
                  size="icon-xs"
                  onClick={() => impulseSmoothZoom(1.38)}
                  title="放大时间轴（刻度自动细化，Ctrl+滚轮）"
                >
                  <IconZoomIn />
                </Button>
              </div>
            )}

            <Button
              variant="ghost"
              size="sm"
              className="shrink-0 whitespace-nowrap"
              onClick={() => setScriptModalOpen(true)}
            >
              <IconFileText />
              <span className="hidden @[1080px]:inline">剧本拆镜</span>
            </Button>
          </div>

          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <Button
                variant="ghost"
                size="icon-sm"
                className="inline-flex @[840px]:hidden shrink-0"
                title="更多轨道工具"
              >
                <IconDots />
              </Button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end" className="w-52">
              <DropdownMenuItem onClick={handleSmartRazor}>
                <IconScissors className="text-[var(--studio-accent)]" />
                剃刀切分（播放头处）
              </DropdownMenuItem>
              <DropdownMenuItem onClick={() => setScriptModalOpen(true)}>
                <IconFileText className="text-muted-foreground" />
                剧本批量拆镜
              </DropdownMenuItem>
              <DropdownMenuSeparator />
              <DropdownMenuItem onClick={() => void handleImportAudioFilesToTrack()}>
                <IconMusic className="text-amber-500" />
                导入音效 / 旁白 / 音乐…
              </DropdownMenuItem>
              {viewMode === 'timeline' && (
                <>
                  <DropdownMenuSeparator />
                  <DropdownMenuItem onClick={() => impulseSmoothZoom(1.38)}>
                    <IconZoomIn className="text-muted-foreground" />
                    放大时间轴（细分刻度）
                  </DropdownMenuItem>
                  <DropdownMenuItem onClick={() => impulseSmoothZoom(1 / 1.38)}>
                    <IconZoomOut className="text-muted-foreground" />
                    缩小时间轴
                  </DropdownMenuItem>
                  <DropdownMenuItem onClick={handleFitZoom}>
                    <IconArrowsMaximize className="text-muted-foreground" />
                    适配全片宽度
                  </DropdownMenuItem>
                </>
              )}
            </DropdownMenuContent>
          </DropdownMenu>

          <Button
            variant="secondary"
            size="sm"
            className="shrink-0 whitespace-nowrap"
            onClick={handleAddShot}
            title="新增分镜"
          >
            <IconPlus />
            <span className="hidden @[580px]:inline">新增分镜</span>
          </Button>
        </div>
      </div>

      {/* 视图 A：专业多轨 NLE 时间轴（左侧轨道栏可随画布自然左右滚动，也可一键完全折叠） */}
      {viewMode === 'timeline' ? (
        <div
          ref={scrollRef}
          onScroll={handleTimelineScroll}
          onPointerDown={(e) => {
            // 用户直接点击原生滚动条时立刻停掉惯性平移避免抢手
            if (e.target === e.currentTarget) stopPanAnim()
          }}
          className="relative flex-1 overflow-auto bg-[var(--studio-surface-2)]/25 select-none"
        >
          <div
            style={{ width: headerW + timelineLaneWidthPx, minHeight: '100%' }}
            className="relative flex flex-col"
          >
            {/* 1. 顶部吸顶时间标尺行：Canvas 始终占满全屏可视宽；左侧轨道角随横向滚动自然移出 */}
            <div className="sticky top-0 z-40 h-[30px] shrink-0 border-b border-[var(--studio-border)] bg-[var(--studio-surface)]">
              <div
                style={{ width: containerWidth }}
                className="sticky left-0 h-full overflow-hidden"
              >
                <TimelineRulerCanvas
                  ref={rulerRef}
                  viewportWidth={containerWidth}
                  headerOffsetPx={headerW}
                  pxPerSec={pxPerSec}
                  fps={fps}
                  playheadSec={playheadSec}
                  contentEndSec={contentEndSec}
                  onScrubSec={(sec) => monitorRef.current?.seekGlobal(sec)}
                  onHoverChange={setHoverRuler}
                />
                {hoverRuler && (
                  <span
                    style={{
                      left: Math.max(28, Math.min(containerWidth - 28, hoverRuler.viewportX))
                    }}
                    className="pointer-events-none absolute top-0.5 -translate-x-1/2 rounded bg-[var(--studio-primary)] px-1.5 py-0.5 font-mono text-[10px] font-semibold text-[var(--studio-primary-ink)] shadow"
                  >
                    {formatTimecode(hoverRuler.sec, fps)}
                  </span>
                )}
              </div>

              {/* 左侧轨道栏顶角（非 sticky：随轨道一同向左滚出视野，也可点击收起） */}
              {!headerCollapsed && (
                <div
                  style={{ width: headerW }}
                  className="absolute left-0 top-0 bottom-0 z-20 flex items-center justify-between border-r border-[var(--studio-border)] bg-[var(--studio-surface)] px-2 text-[11px] text-muted-foreground"
                >
                  <span className="font-mono font-semibold tabular-nums">
                    {fps}fps · {pxPerSec >= 320 ? '逐帧' : `${Math.round((pxPerSec / DEFAULT_PPS) * 100)}%`}
                  </span>
                  <button
                    type="button"
                    onClick={() => setHeaderCollapsed(true)}
                    title="折叠左侧轨道信息栏"
                    className="flex size-5 items-center justify-center rounded text-muted-foreground hover:bg-[var(--studio-surface-2)] hover:text-foreground cursor-pointer"
                  >
                    <IconLayoutSidebarLeftCollapse className="size-3.5" />
                  </button>
                </div>
              )}
            </div>

            {/* 贯穿全高的实时播放头指示线 */}
            <div
              style={{ left: headerW + playheadLeftPx }}
              className="pointer-events-none absolute bottom-0 top-[30px] z-20 w-[1.5px] bg-[var(--studio-accent)] shadow-[0_0_8px_rgba(37,99,235,0.65)]"
            />

            {/* 拖拽磁性吸附对齐参考线 */}
            {snapGuideSec !== null && (
              <div
                style={{ left: headerW + snapGuideSec * pxPerSec }}
                className="pointer-events-none absolute bottom-0 top-[30px] z-20 w-px border-l border-dashed border-amber-500"
              />
            )}

            {/* 2. V1 主视频轨道（加高至 112px，视觉层次清晰） */}
            <div className="flex h-[112px] shrink-0 border-b border-[var(--studio-border)]">
              {/* V1 轨道头（自然参与横向滚动，折叠后隐藏） */}
              {!headerCollapsed && (
                <div
                  style={{ width: headerW }}
                  className="flex shrink-0 flex-col justify-between border-r border-[var(--studio-border)] bg-[var(--studio-surface)] px-2.5 py-2.5"
                >
                  <div className="flex items-center justify-between gap-1.5">
                    <div className="flex min-w-0 items-center gap-1.5">
                      <span className="inline-flex h-5 shrink-0 items-center justify-center rounded-md border border-blue-500/35 bg-blue-500/12 px-1.5 font-mono text-[10.5px] font-bold text-[var(--studio-accent)]">
                        V1
                      </span>
                      <span className="truncate text-xs font-semibold text-foreground">主画面</span>
                    </div>
                    <IconMovie className="size-3.5 shrink-0 text-muted-foreground opacity-70" />
                  </div>

                  <div className="text-[11px] text-muted-foreground tabular-nums">
                    {project.shots.length} 镜 · {videoLayout.totalSec.toFixed(1)}s
                  </div>

                  <div className="flex items-center justify-between gap-1">
                    <Tooltip>
                      <TooltipTrigger asChild>
                        <button
                          type="button"
                          onClick={() =>
                            updateProject((p) => ({ ...p, videoTrackMuted: !p.videoTrackMuted }))
                          }
                          className={cn(
                            'inline-flex h-6 items-center gap-1 rounded-md border px-1.5 text-[11px] font-medium transition cursor-pointer',
                            project.videoTrackMuted
                              ? 'border-rose-500/40 bg-rose-500/12 text-rose-600 dark:text-rose-400'
                              : 'border-[var(--studio-border)] bg-[var(--studio-surface-2)] text-muted-foreground hover:text-foreground'
                          )}
                        >
                          {project.videoTrackMuted ? (
                            <IconVolumeOff className="size-3.5" />
                          ) : (
                            <IconVolume className="size-3.5" />
                          )}
                          <span>{project.videoTrackMuted ? '静音' : '原音'}</span>
                        </button>
                      </TooltipTrigger>
                      <TooltipContent>
                        {project.videoTrackMuted
                          ? '已静音 V1 视频自带声音（点击恢复）'
                          : '点击一键静音 V1 视频自带声音，只保留下方独立音轨'}
                      </TooltipContent>
                    </Tooltip>

                    <Popover>
                      <PopoverTrigger asChild>
                        <button
                          type="button"
                          title="调整主视频自带音量"
                          className="rounded-md px-1.5 py-0.5 font-mono text-[11px] tabular-nums text-muted-foreground hover:bg-[var(--studio-surface-2)] hover:text-foreground cursor-pointer"
                        >
                          {Math.round((project.videoTrackVolume ?? 1) * 100)}%
                        </button>
                      </PopoverTrigger>
                      <PopoverContent side="right" className="w-52 p-3 flex flex-col gap-2 text-xs">
                        <div className="flex justify-between font-medium">
                          <span>V1 主画面音量</span>
                          <span className="font-mono tabular-nums">
                            {Math.round((project.videoTrackVolume ?? 1) * 100)}%
                          </span>
                        </div>
                        <Slider
                          min={0}
                          max={2}
                          step={0.05}
                          value={[project.videoTrackVolume ?? 1]}
                          onValueChange={([v]) =>
                            updateProject((p) => ({
                              ...p,
                              videoTrackVolume: Number(v.toFixed(2)),
                              videoTrackMuted: v <= 0.01 ? true : p.videoTrackMuted
                            }))
                          }
                        />
                      </PopoverContent>
                    </Popover>
                  </div>
                </div>
              )}

              {/* V1 线性视频内容轨 */}
              <div
                onClick={() => setSelectedAudio(null)}
                className="relative flex-1 bg-[var(--studio-surface-2)]/18"
              >
                {videoLayout.items.map((seg) => {
                  const { shot, index: idx, leftPx, widthPx, durSec } = seg
                  const isActive = shot.id === activeShotId
                  const take = getActiveShotTake(shot)
                  const live = liveJobs[shot.id]
                  const running =
                    live &&
                    (live.status === 'queued' ||
                      live.status === 'in_progress' ||
                      live.status === 'saving')
                  const thumbUrl = take?.thumbRelPath
                    ? buildMediaUrl(take.thumbRelPath)
                    : shot.startFrame?.relPath
                      ? buildMediaUrl(shot.startFrame.relPath)
                      : shot.refs[0]?.relPath
                        ? buildMediaUrl(shot.refs[0].relPath)
                        : ''
                  const modeLabel =
                    SHOT_MODE_OPTIONS.find((m) => m.value === shot.mode)?.short || shot.mode
                  const effAudio = shot.audioOverride ? shot.audioMode : project.canvas.audioMode
                  const playedPct =
                    playheadSec <= seg.startSec
                      ? 0
                      : playheadSec >= seg.startSec + durSec
                        ? 100
                        : Math.round(((playheadSec - seg.startSec) / durSec) * 100)

                  return (
                    <React.Fragment key={shot.id}>
                      <ContextMenu>
                        <ContextMenuTrigger asChild>
                          <div
                            style={{ left: leftPx + 1, width: Math.max(14, widthPx - 2) }}
                            draggable={!resizingDur}
                            onDragStart={() => setDraggingShotId(shot.id)}
                            onDragOver={(e) => {
                              if (!draggingShotId) return
                              e.preventDefault()
                              if (draggingShotId !== shot.id) setDragOverShotId(shot.id)
                            }}
                            onDragLeave={() => {
                              if (dragOverShotId === shot.id) setDragOverShotId(null)
                            }}
                            onDrop={(e) => {
                              if (!draggingShotId) return
                              e.preventDefault()
                              handleDropReorderShot(draggingShotId, shot.id)
                              setDraggingShotId(null)
                              setDragOverShotId(null)
                            }}
                            onDragEnd={() => {
                              setDraggingShotId(null)
                              setDragOverShotId(null)
                            }}
                            onClick={(e) => {
                              e.stopPropagation()
                              setSelectedAudio(null)
                              setActiveShotId(shot.id)
                            }}
                            className={cn(
                              'group absolute top-2 bottom-2 z-10 cursor-pointer overflow-hidden rounded-xl border bg-[#141518] transition-shadow',
                              isActive
                                ? 'border-[var(--studio-accent)] ring-2 ring-blue-500/25 shadow-md'
                                : 'border-[var(--studio-border-strong)] hover:border-[var(--studio-accent)]/60',
                              draggingShotId === shot.id && 'opacity-45',
                              dragOverShotId === shot.id && 'ring-2 ring-blue-500'
                            )}
                          >
                            {thumbUrl ? (
                              <img
                                src={thumbUrl}
                                alt={shot.title}
                                className="absolute inset-0 size-full object-cover opacity-88"
                              />
                            ) : (
                              <div className="absolute inset-0 flex items-center justify-center px-3 text-center text-xs text-white/45 line-clamp-2">
                                {widthPx >= 64 ? shot.prompt || '待生成画面' : ''}
                              </div>
                            )}

                            <div className="pointer-events-none absolute inset-0 bg-gradient-to-b from-black/65 via-transparent to-black/75" />

                            {/* 顶部信息 */}
                            <div
                              onClick={(e) => e.stopPropagation()}
                              className="absolute left-2 right-8 top-2 z-10 flex items-center gap-1.5 text-xs font-semibold text-white"
                            >
                              {widthPx >= 56 && (
                                <Checkbox
                                  checked={shot.selectedForRun}
                                  onCheckedChange={(checked) =>
                                    updateProject((p) => ({
                                      ...p,
                                      shots: p.shots.map((s) =>
                                        s.id === shot.id
                                          ? { ...s, selectedForRun: Boolean(checked) }
                                          : s
                                      )
                                    }))
                                  }
                                  className="size-3.5 shrink-0 border-white/50 bg-black/40"
                                />
                              )}
                              <span className="truncate">
                                #{String(idx + 1).padStart(2, '0')}
                                {widthPx >= 95 ? ` ${shot.title}` : ''}
                              </span>
                              {widthPx >= 175 && (
                                <span className="shrink-0 rounded bg-white/15 px-1.5 py-0.5 text-[10.5px] font-medium">
                                  {modeLabel}
                                </span>
                              )}
                            </div>

                            {/* 右上单镜快捷生成 */}
                            {!running && widthPx >= 72 && (
                              <button
                                type="button"
                                disabled={anyRunning}
                                title={take ? '重新生成此镜头' : '生成此镜头'}
                                onClick={(e) => {
                                  e.stopPropagation()
                                  void runShot(shot.id)
                                }}
                                className={cn(
                                  'absolute right-2 top-2 z-20 flex size-6.5 items-center justify-center rounded-full text-white opacity-0 shadow transition group-hover:opacity-100 disabled:pointer-events-none cursor-pointer',
                                  take ? 'bg-black/80 hover:bg-emerald-600' : 'bg-blue-600 hover:bg-blue-500'
                                )}
                              >
                                {take ? (
                                  <IconRefresh className="size-3.5" />
                                ) : (
                                  <IconSparkles className="size-3.5" />
                                )}
                              </button>
                            )}

                            {/* 渲染中蒙层 */}
                            {running && (
                              <div className="absolute inset-0 z-10 flex flex-col items-center justify-center gap-1 bg-black/65 text-white">
                                <IconLoader2 className="size-5 animate-spin text-blue-400" />
                                <span className="font-mono text-xs font-semibold text-blue-200">
                                  {live.progress}%
                                </span>
                              </div>
                            )}

                            {/* 底部状态 + 静音微标 + 时长 */}
                            {widthPx >= 52 && (
                              <div className="absolute bottom-1.5 left-2 right-2.5 z-10 flex items-center justify-between gap-1 text-xs text-white/95">
                                <span className="inline-flex min-w-0 items-center gap-1.5">
                                  <span
                                    className={cn(
                                      'size-2 shrink-0 rounded-full',
                                      running
                                        ? 'bg-blue-400 animate-pulse'
                                        : take
                                          ? 'bg-emerald-400'
                                          : 'bg-slate-400'
                                    )}
                                  />
                                  {widthPx >= 105 && (
                                    <span className="truncate">
                                      {take
                                        ? `已出片${shot.takes.length > 1 ? `(${shot.takes.length})` : ''}`
                                        : '未生成'}
                                    </span>
                                  )}
                                  {effAudio === 'mute' && (
                                    <span title="本镜静音生成" className="inline-flex shrink-0">
                                      <IconVolumeOff className="size-3.5 text-white/70" />
                                    </span>
                                  )}
                                </span>
                                <span className="shrink-0 font-mono font-semibold tabular-nums">
                                  {durSec.toFixed(1)}s
                                </span>
                              </div>
                            )}

                            {playedPct > 0 && (
                              <div
                                style={{ width: `${playedPct}%` }}
                                className="pointer-events-none absolute bottom-0 left-0 h-[3px] bg-[var(--studio-accent)]"
                              />
                            )}

                            {/* 右边缘拖拽改时长 */}
                            <div
                              onPointerDown={(e) => startShotEdgeResize(e, shot)}
                              title="左右拖动直接调整镜头时长"
                              className="absolute inset-y-0 right-0 z-20 flex w-2.5 cursor-ew-resize items-center justify-center hover:bg-blue-500/45"
                            >
                              <span className="h-7 w-[3px] rounded-full bg-white/55 opacity-0 transition group-hover:opacity-100" />
                            </div>

                            {resizingDur?.shotId === shot.id && (
                              <div className="pointer-events-none absolute inset-0 z-30 flex items-center justify-center bg-black/55">
                                <span className="rounded-full bg-blue-600 px-3 py-1 font-mono text-xs font-bold text-white shadow-lg">
                                  {durSec.toFixed(1)}s · {snapMinimaxFrames(durSec, fps)}f
                                </span>
                              </div>
                            )}
                          </div>
                        </ContextMenuTrigger>

                        {renderShotContextMenu(shot, idx, take)}
                      </ContextMenu>

                      {/* 镜头切缝衔接点 */}
                      {idx > 0 && (
                        <div
                          style={{ left: leftPx }}
                          className="absolute top-1/2 z-15 -translate-x-1/2 -translate-y-1/2"
                        >
                          <Popover>
                            <PopoverTrigger asChild>
                              <button
                                type="button"
                                onClick={(e) => e.stopPropagation()}
                                title={
                                  shot.continuityFromPrev
                                    ? '承接上镜续拍（点击调节）'
                                    : '直接硬切（点击开启续拍）'
                                }
                                className={cn(
                                  'flex size-6 items-center justify-center rounded-full border shadow-sm transition cursor-pointer',
                                  shot.continuityFromPrev
                                    ? 'border-blue-500 bg-blue-600 text-white'
                                    : 'border-[var(--studio-border-strong)] bg-[var(--studio-surface)] text-muted-foreground hover:text-foreground'
                                )}
                              >
                                {shot.continuityFromPrev ? (
                                  <IconLink className="size-3.5" />
                                ) : (
                                  <IconCut className="size-3.5" />
                                )}
                              </button>
                            </PopoverTrigger>
                            <PopoverContent className="w-64 flex flex-col gap-3">
                              <div className="flex items-center justify-between">
                                <span className="text-sm font-semibold">
                                  镜 {idx} → 镜 {idx + 1} 衔接
                                </span>
                                <Button
                                  size="xs"
                                  variant={shot.continuityFromPrev ? 'accent' : 'secondary'}
                                  onClick={() =>
                                    updateProject((p) => ({
                                      ...p,
                                      shots: p.shots.map((s) =>
                                        s.id === shot.id
                                          ? { ...s, continuityFromPrev: !s.continuityFromPrev }
                                          : s
                                      )
                                    }))
                                  }
                                >
                                  {shot.continuityFromPrev ? '已开续拍' : '开启续拍'}
                                </Button>
                              </div>
                              {shot.continuityFromPrev && (
                                <div className="flex flex-col gap-1.5">
                                  <div className="flex justify-between text-xs text-muted-foreground">
                                    <span>衔接重叠帧</span>
                                    <span className="font-mono text-foreground">
                                      {shot.continuityOverlap} 帧
                                    </span>
                                  </div>
                                  <Slider
                                    min={9}
                                    max={45}
                                    step={1}
                                    value={[shot.continuityOverlap]}
                                    onValueChange={([v]) =>
                                      updateProject((p) => ({
                                        ...p,
                                        shots: p.shots.map((s) =>
                                          s.id === shot.id ? { ...s, continuityOverlap: v } : s
                                        )
                                      }))
                                    }
                                  />
                                </div>
                              )}
                            </PopoverContent>
                          </Popover>
                        </div>
                      )}
                    </React.Fragment>
                  )
                })}

                {/* 末尾轻量新增分镜按钮 */}
                <button
                  type="button"
                  style={{ left: videoLayout.totalSec * pxPerSec + 12 }}
                  onClick={handleAddShot}
                  className="absolute top-2 bottom-2 flex w-22 flex-col items-center justify-center gap-1.5 rounded-xl border border-dashed border-[var(--studio-border-strong)] bg-[var(--studio-surface)]/60 text-xs font-medium text-muted-foreground transition hover:border-[var(--studio-accent)] hover:text-foreground cursor-pointer"
                >
                  <IconPlus className="size-5" />
                  <span>加分镜</span>
                </button>
              </div>
            </div>

            {/* 3. A1..An 多轨独立音频（紧凑 50px，对比主画面轨层次分明） */}
            {audioTracks.map((track, trackIdx) => {
              const roleStyle = getRoleBadgeStyle(track.role)
              const trackDimmed = track.muted || (anySolo && !track.solo)
              const isDropHover = dropHoverTrackId === track.id

              const visibleClips: DirectorAudioClip[] = track.clips
                .filter(
                  (c) =>
                    !(
                      dragAudioPreview &&
                      dragAudioPreview.clipId === c.id &&
                      dragAudioPreview.targetTrackId !== track.id
                    )
                )
                .map((c) =>
                  dragAudioPreview && dragAudioPreview.clipId === c.id
                    ? {
                        ...c,
                        startSec: dragAudioPreview.startSec,
                        trimStartSec: dragAudioPreview.trimStartSec,
                        durationSec: dragAudioPreview.durationSec
                      }
                    : c
                )

              if (
                dragAudioPreview &&
                dragAudioPreview.targetTrackId === track.id &&
                dragAudioPreview.trackId !== track.id
              ) {
                const origTrack = audioTracks.find((t) => t.id === dragAudioPreview.trackId)
                const origClip = origTrack?.clips.find((c) => c.id === dragAudioPreview.clipId)
                if (origClip) {
                  visibleClips.push({
                    ...origClip,
                    startSec: dragAudioPreview.startSec,
                    trimStartSec: dragAudioPreview.trimStartSec,
                    durationSec: dragAudioPreview.durationSec
                  })
                }
              }

              return (
                <div
                  key={track.id}
                  className="flex h-[50px] shrink-0 border-b border-[var(--studio-border)]"
                >
                  {/* 音频轨头（非 sticky：可随滚动自然移出，折叠后隐藏） */}
                  {!headerCollapsed && (
                    <div
                      style={{ width: headerW }}
                      className="flex shrink-0 flex-col justify-between border-r border-[var(--studio-border)] bg-[var(--studio-surface)] px-2 py-1"
                    >
                      <div className="flex items-center justify-between gap-1">
                        <div className="flex min-w-0 flex-1 items-center gap-1">
                          <span
                            className={cn(
                              'inline-flex h-4.5 shrink-0 items-center rounded border px-1 font-mono text-[10px] font-bold',
                              roleStyle.pill
                            )}
                          >
                            A{trackIdx + 1}
                          </span>
                          {editingTrackId === track.id ? (
                            <Input
                              autoFocus
                              value={trackNameDraft}
                              onChange={(e) => setTrackNameDraft(e.target.value)}
                              onBlur={() => commitTrackRename(track.id)}
                              onKeyDown={(e) => {
                                if (e.key === 'Enter') commitTrackRename(track.id)
                                if (e.key === 'Escape') setEditingTrackId(null)
                              }}
                              className="h-5 px-1 text-[11px]"
                            />
                          ) : (
                            <button
                              type="button"
                              onDoubleClick={() => {
                                setEditingTrackId(track.id)
                                setTrackNameDraft(track.name)
                              }}
                              title="双击重命名音轨"
                              className="truncate text-left text-[11.5px] font-medium text-foreground hover:text-[var(--studio-accent)] cursor-text"
                            >
                              {track.name}
                            </button>
                          )}
                        </div>

                        <DropdownMenu>
                          <DropdownMenuTrigger asChild>
                            <button
                              type="button"
                              disabled={track.locked}
                              title="向此轨道添加音频"
                              className="flex size-5 shrink-0 items-center justify-center rounded-md text-muted-foreground hover:bg-[var(--studio-surface-2)] hover:text-foreground disabled:opacity-35 cursor-pointer"
                            >
                              <IconPlus className="size-3.5" />
                            </button>
                          </DropdownMenuTrigger>
                          <DropdownMenuContent align="start" className="w-52">
                            <DropdownMenuItem
                              onClick={() => void handleImportAudioFilesToTrack(track.id, playheadSec)}
                            >
                              <IconFolderPlus className="text-[var(--studio-accent)]" />
                              导入本地音频（MP3/WAV）…
                            </DropdownMenuItem>
                            {project.shared.audios.length > 0 && (
                              <>
                                <DropdownMenuSeparator />
                                <DropdownMenuLabel>从剧组音频库插入到播放头</DropdownMenuLabel>
                                {project.shared.audios.map((aud) => (
                                  <DropdownMenuItem
                                    key={aud.id}
                                    onClick={() =>
                                      void handlePlaceExistingAudioToTrack(
                                        track.id,
                                        aud.relPath,
                                        aud.alias || aud.originalName || '音频',
                                        playheadSec
                                      )
                                    }
                                  >
                                    <IconMusic className="text-amber-500" />
                                    <span className="truncate">{aud.alias || aud.originalName}</span>
                                  </DropdownMenuItem>
                                ))}
                              </>
                            )}
                          </DropdownMenuContent>
                        </DropdownMenu>
                      </div>

                      <div className="flex items-center justify-between gap-1">
                        <div className="flex items-center gap-1">
                          <button
                            type="button"
                            title={track.muted ? '取消静音' : '静音此音轨 (M)'}
                            onClick={() => updateAudioTrack(track.id, (t) => ({ ...t, muted: !t.muted }))}
                            className={cn(
                              'flex h-4.5 w-5 items-center justify-center rounded text-[10px] font-bold transition cursor-pointer',
                              track.muted
                                ? 'bg-rose-500 text-white'
                                : 'bg-[var(--studio-surface-2)] text-muted-foreground hover:text-foreground'
                            )}
                          >
                            M
                          </button>
                          <button
                            type="button"
                            title={track.solo ? '取消独奏' : '独奏此音轨 (S)'}
                            onClick={() => updateAudioTrack(track.id, (t) => ({ ...t, solo: !t.solo }))}
                            className={cn(
                              'flex h-4.5 w-5 items-center justify-center rounded text-[10px] font-bold transition cursor-pointer',
                              track.solo
                                ? 'bg-amber-500 text-white'
                                : 'bg-[var(--studio-surface-2)] text-muted-foreground hover:text-foreground'
                            )}
                          >
                            S
                          </button>
                          <Popover>
                            <PopoverTrigger asChild>
                              <button
                                type="button"
                                title="调节本轨整体音量"
                                className="rounded px-1 py-0.5 font-mono text-[10px] tabular-nums text-muted-foreground hover:bg-[var(--studio-surface-2)] hover:text-foreground cursor-pointer"
                              >
                                {Math.round((track.volume ?? 1) * 100)}%
                              </button>
                            </PopoverTrigger>
                            <PopoverContent side="right" className="w-52 p-3 flex flex-col gap-2 text-xs">
                              <div className="flex justify-between font-medium">
                                <span>{track.name} 音量</span>
                                <span className="font-mono tabular-nums">
                                  {Math.round((track.volume ?? 1) * 100)}%
                                </span>
                              </div>
                              <Slider
                                min={0}
                                max={2}
                                step={0.05}
                                value={[track.volume ?? 1]}
                                onValueChange={([v]) =>
                                  updateAudioTrack(track.id, (t) => ({
                                    ...t,
                                    volume: Number(v.toFixed(2))
                                  }))
                                }
                              />
                            </PopoverContent>
                          </Popover>
                        </div>

                        <div className="flex items-center gap-0.5">
                          {track.locked && (
                            <button
                              type="button"
                              title="解锁轨道"
                              onClick={() => updateAudioTrack(track.id, (t) => ({ ...t, locked: false }))}
                              className="flex size-4.5 items-center justify-center rounded text-amber-500 hover:bg-[var(--studio-surface-2)] cursor-pointer"
                            >
                              <IconLock className="size-3" />
                            </button>
                          )}
                          <DropdownMenu>
                            <DropdownMenuTrigger asChild>
                              <button
                                type="button"
                                title="音轨设置"
                                className="flex size-4.5 items-center justify-center rounded text-muted-foreground hover:bg-[var(--studio-surface-2)] hover:text-foreground cursor-pointer"
                              >
                                <IconDots className="size-3.5" />
                              </button>
                            </DropdownMenuTrigger>
                            <DropdownMenuContent align="start" className="w-48">
                              <DropdownMenuItem
                                onClick={() => {
                                  setEditingTrackId(track.id)
                                  setTrackNameDraft(track.name)
                                }}
                              >
                                重命名轨道
                              </DropdownMenuItem>
                              <DropdownMenuItem
                                onClick={() =>
                                  updateAudioTrack(track.id, (t) => ({ ...t, locked: !t.locked }))
                                }
                              >
                                {track.locked ? (
                                  <IconLockOpen className="text-muted-foreground" />
                                ) : (
                                  <IconLock className="text-muted-foreground" />
                                )}
                                {track.locked ? '解锁此轨道' : '锁定此轨道'}
                              </DropdownMenuItem>
                              <DropdownMenuSeparator />
                              <DropdownMenuLabel>音轨用途标识</DropdownMenuLabel>
                              {(['sfx', 'voice', 'bgm'] as DirectorAudioTrackRole[]).map((r) => (
                                <DropdownMenuItem
                                  key={r}
                                  onClick={() => updateAudioTrack(track.id, (t) => ({ ...t, role: r }))}
                                >
                                  {getRoleBadgeStyle(r).icon}
                                  设为{AUDIO_TRACK_ROLE_META[r].label}
                                </DropdownMenuItem>
                              ))}
                              <DropdownMenuSeparator />
                              <DropdownMenuItem
                                variant="destructive"
                                onClick={() => void handleDeleteAudioTrack(track.id)}
                              >
                                <IconTrash />
                                删除此音轨
                              </DropdownMenuItem>
                            </DropdownMenuContent>
                          </DropdownMenu>
                        </div>
                      </div>
                    </div>
                  )}

                  {/* 音频轨右侧内容区 */}
                  <div
                    ref={(el) => {
                      audioLaneRefs.current[track.id] = el
                    }}
                    onDragOver={(e) => {
                      if (track.locked) return
                      if (e.dataTransfer.types.includes('application/x-tela-audio')) {
                        e.preventDefault()
                        setDropHoverTrackId(track.id)
                      }
                    }}
                    onDragLeave={() => {
                      if (dropHoverTrackId === track.id) setDropHoverTrackId(null)
                    }}
                    onDrop={(e) => handleLaneDropAsset(e, track)}
                    onClick={() => setSelectedAudio(null)}
                    className={cn(
                      'relative flex-1 transition-colors',
                      isDropHover
                        ? 'bg-blue-500/12 ring-1 ring-inset ring-[var(--studio-accent)]'
                        : 'bg-[var(--studio-surface-2)]/10'
                    )}
                  >
                    {visibleClips.length === 0 && (
                      <button
                        type="button"
                        disabled={track.locked}
                        onClick={(e) => {
                          e.stopPropagation()
                          void handleImportAudioFilesToTrack(track.id, playheadSec)
                        }}
                        className="absolute left-3 top-1/2 -translate-y-1/2 inline-flex items-center gap-1.5 rounded-lg border border-dashed border-[var(--studio-border-strong)] bg-[var(--studio-surface)]/65 px-2.5 py-1 text-xs text-muted-foreground transition hover:border-[var(--studio-accent)] hover:text-foreground disabled:opacity-40 cursor-pointer"
                      >
                        {roleStyle.icon}
                        <span>
                          {headerCollapsed
                            ? `A${trackIdx + 1} · 点击导入音频或拖入此轨`
                            : '导入音频，或从左侧音频库拖放到此轨'}
                        </span>
                      </button>
                    )}

                    {visibleClips.map((clip) => {
                      const leftPx = clip.startSec * pxPerSec
                      const widthPx = Math.max(18, clip.durationSec * pxPerSec)
                      const canSplit =
                        playheadSec > clip.startSec + 0.2 &&
                        playheadSec < clip.startSec + clip.durationSec - 0.2

                      return (
                        <AudioClipCard
                          key={clip.id}
                          clip={clip}
                          role={track.role}
                          leftPx={leftPx}
                          widthPx={widthPx}
                          selected={
                            selectedAudio?.trackId === track.id && selectedAudio?.clipId === clip.id
                          }
                          dimmed={trackDimmed}
                          locked={track.locked}
                          canSplitAtPlayhead={canSplit}
                          onSelect={() => setSelectedAudio({ trackId: track.id, clipId: clip.id })}
                          onStartMove={(e) => startAudioClipMove(e, track.id, clip)}
                          onStartTrim={(e, edge) => startAudioClipTrim(e, track.id, clip, edge)}
                          onPatch={(patch) => handlePatchAudioClip(track.id, clip.id, patch)}
                          onSplitAtPlayhead={() => handleSplitAudioClipAtPlayhead(track.id, clip.id)}
                          onDuplicate={() => handleDuplicateAudioClip(track.id, clip)}
                          onDelete={() => void handleDeleteAudioClip(track.id, clip)}
                        />
                      )
                    })}
                  </div>
                </div>
              )
            })}

            {/* 4. 底部快捷新增音轨行 */}
            <div className="flex h-9 shrink-0 items-center bg-[var(--studio-surface-2)]/12">
              {!headerCollapsed && (
                <div
                  style={{ width: headerW }}
                  className="flex h-full shrink-0 items-center gap-1.5 border-r border-[var(--studio-border)] bg-[var(--studio-surface)] px-2.5 text-xs font-medium text-muted-foreground"
                >
                  <IconHeadphones className="size-3.5 text-[var(--studio-accent)]" />
                  <span>多轨混音</span>
                </div>
              )}
              <div className="flex items-center gap-2 px-3">
                <button
                  type="button"
                  onClick={() => handleAddAudioTrack('sfx')}
                  className="inline-flex h-6 items-center gap-1 whitespace-nowrap rounded-lg border border-amber-500/30 bg-amber-500/10 px-2.5 text-xs font-medium text-amber-700 dark:text-amber-300 hover:bg-amber-500/18 transition cursor-pointer"
                >
                  <IconPlus className="size-3.5" />
                  音效轨
                </button>
                <button
                  type="button"
                  onClick={() => handleAddAudioTrack('voice')}
                  className="inline-flex h-6 items-center gap-1 whitespace-nowrap rounded-lg border border-sky-500/30 bg-sky-500/10 px-2.5 text-xs font-medium text-sky-700 dark:text-sky-300 hover:bg-sky-500/18 transition cursor-pointer"
                >
                  <IconPlus className="size-3.5" />
                  旁白配音轨
                </button>
                <button
                  type="button"
                  onClick={() => handleAddAudioTrack('bgm')}
                  className="inline-flex h-6 items-center gap-1 whitespace-nowrap rounded-lg border border-emerald-500/30 bg-emerald-500/10 px-2.5 text-xs font-medium text-emerald-700 dark:text-emerald-300 hover:bg-emerald-500/18 transition cursor-pointer"
                >
                  <IconPlus className="size-3.5" />
                  背景音乐轨
                </button>
              </div>
            </div>
          </div>
        </div>
      ) : (
        /* 视图 B：故事板卡片流 */
        <div className="flex flex-1 items-center gap-3 overflow-x-auto overflow-y-hidden px-3.5 py-3 bg-[var(--studio-surface-2)]/30">
          {project.shots.map((shot, idx) => {
            const isActive = shot.id === activeShotId
            const take = getActiveShotTake(shot)
            const live = liveJobs[shot.id]
            const running =
              live &&
              (live.status === 'queued' ||
                live.status === 'in_progress' ||
                live.status === 'saving')
            const thumbUrl = take?.thumbRelPath
              ? buildMediaUrl(take.thumbRelPath)
              : shot.startFrame?.relPath
                ? buildMediaUrl(shot.startFrame.relPath)
                : shot.refs[0]?.relPath
                  ? buildMediaUrl(shot.refs[0].relPath)
                  : ''
            const modeLabel =
              SHOT_MODE_OPTIONS.find((m) => m.value === shot.mode)?.short || shot.mode

            return (
              <ContextMenu key={shot.id}>
                <ContextMenuTrigger asChild>
                  <div
                    draggable
                    onDragStart={() => setDraggingShotId(shot.id)}
                    onDragOver={(e) => {
                      e.preventDefault()
                      if (draggingShotId && draggingShotId !== shot.id) setDragOverShotId(shot.id)
                    }}
                    onDragLeave={() => {
                      if (dragOverShotId === shot.id) setDragOverShotId(null)
                    }}
                    onDrop={(e) => {
                      e.preventDefault()
                      if (draggingShotId) handleDropReorderShot(draggingShotId, shot.id)
                      setDraggingShotId(null)
                      setDragOverShotId(null)
                    }}
                    onDragEnd={() => {
                      setDraggingShotId(null)
                      setDragOverShotId(null)
                    }}
                    onClick={() => setActiveShotId(shot.id)}
                    className={cn(
                      'group relative flex w-[238px] shrink-0 cursor-pointer flex-col overflow-hidden rounded-xl border bg-[var(--studio-surface)] transition-all',
                      isActive
                        ? 'border-[var(--studio-accent)] ring-2 ring-blue-500/20 shadow-md'
                        : 'border-[var(--studio-border)] hover:border-[var(--studio-border-strong)]',
                      draggingShotId === shot.id && 'opacity-50 scale-[0.98]',
                      dragOverShotId === shot.id && 'ring-2 ring-blue-500 border-blue-500'
                    )}
                  >
                    <div className="relative aspect-video w-full shrink-0 overflow-hidden bg-[#141518]">
                      {thumbUrl ? (
                        <img
                          src={thumbUrl}
                          alt={shot.title}
                          className="absolute inset-0 size-full object-contain"
                        />
                      ) : (
                        <div className="absolute inset-0 flex items-center justify-center px-3 text-center text-xs text-white/45 line-clamp-2">
                          {shot.prompt || '待生成画面'}
                        </div>
                      )}
                      {running && (
                        <div className="absolute inset-0 z-10 flex flex-col items-center justify-center gap-1.5 bg-black/65 text-white">
                          <IconLoader2 className="size-6 animate-spin text-blue-400" />
                          <span className="font-mono text-xs font-semibold text-blue-200">
                            {live.progress}%
                          </span>
                        </div>
                      )}
                      <div
                        onClick={(e) => e.stopPropagation()}
                        className="absolute left-2 top-2 z-10 inline-flex items-center gap-1.5 rounded-md bg-black/75 px-2 py-0.5 text-xs font-semibold text-white"
                      >
                        <Checkbox
                          checked={shot.selectedForRun}
                          onCheckedChange={(checked) =>
                            updateProject((p) => ({
                              ...p,
                              shots: p.shots.map((s) =>
                                s.id === shot.id
                                  ? { ...s, selectedForRun: Boolean(checked) }
                                  : s
                              )
                            }))
                          }
                          className="size-3.5 border-white/45 bg-transparent"
                        />
                        <span>
                          #{String(idx + 1).padStart(2, '0')} · {modeLabel}
                        </span>
                      </div>
                      <span className="absolute bottom-2 right-2 z-10 rounded-md bg-black/75 px-2 py-0.5 font-mono text-xs font-semibold text-white tabular-nums">
                        {shot.durationSec.toFixed(1)}s
                      </span>
                    </div>

                    <div className="flex items-center justify-between gap-2 px-3 py-2">
                      <span className="truncate text-[13.5px] font-semibold text-foreground">
                        {shot.title}
                      </span>
                      {shot.continuityFromPrev && idx > 0 && (
                        <span className="shrink-0 rounded-md bg-blue-500/12 px-1.5 py-0.5 text-xs font-medium text-blue-600 dark:text-blue-400">
                          续拍
                        </span>
                      )}
                    </div>
                  </div>
                </ContextMenuTrigger>
                {renderShotContextMenu(shot, idx, take)}
              </ContextMenu>
            )
          })}

          <button
            type="button"
            onClick={handleAddShot}
            className="flex h-[168px] w-[124px] shrink-0 flex-col items-center justify-center gap-2 rounded-xl border border-dashed border-[var(--studio-border-strong)] bg-[var(--studio-surface)]/60 text-[13px] font-medium text-muted-foreground transition hover:border-[var(--studio-accent)] hover:text-foreground cursor-pointer"
          >
            <IconPlus className="size-6" />
            <span>新增分镜</span>
          </button>
        </div>
      )}

      {/* 剧本拆镜 Dialog */}
      <Dialog open={scriptModalOpen} onOpenChange={setScriptModalOpen}>
        <DialogContent className="max-w-lg">
          <DialogHeader>
            <DialogTitle>剧本一键拆分为分镜</DialogTitle>
            <DialogDescription>每行或每段输入一个镜头画面，确认后自动追加到时间轴</DialogDescription>
          </DialogHeader>
          <Textarea
            rows={8}
            value={scriptText}
            onChange={(e) => setScriptText(e.target.value)}
            placeholder={
              '镜头1：雨夜古街，主角撑伞缓步走过青石板路，霓虹倒影晃动\n镜头2：特写，主角微微抬头看向屋檐，雨滴顺着伞沿滑落'
            }
            className="text-[15px]"
          />
          <DialogFooter>
            <Button variant="secondary" onClick={() => setScriptModalOpen(false)}>
              取消
            </Button>
            <Button disabled={!scriptText.trim()} onClick={handleImportScript}>
              拆分并加入时间轴
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </section>
  )
}
