import React, { useCallback, useEffect, useRef, useState } from 'react'
import {
  Columns2,
  Loader2,
  MoveHorizontal,
  Pause,
  Play,
  RotateCcw,
  SkipBack,
  SkipForward,
  SlidersHorizontal,
  Volume2,
  VolumeX,
  ZoomIn,
  ZoomOut
} from 'lucide-react'

export type CompareViewMode = 'curtain' | 'split'

export interface BeforeAfterSliderProps {
  leftUrl: string
  rightUrl: string
  leftLabel: string
  rightLabel: string
  kind: 'video' | 'image'
  muted?: boolean
  /** 默认直角广播审片画框（false），显式开启圆角时传 true */
  rounded?: boolean
  /** 默认对比模式：curtain（卷帘叠加）或 split（中线分屏并排） */
  defaultMode?: CompareViewMode
}

const MIN_ZOOM = 1
const MAX_ZOOM = 8
const FRAME_STEP_SEC = 1 / 24

function appendCompatParam(url: string): string {
  if (!url || !url.includes('/media?') || url.includes('compat=1')) return url
  return `${url}&compat=1`
}

function formatTimecode(sec: number): string {
  if (!Number.isFinite(sec) || sec < 0) return '00:00.0'
  const m = Math.floor(sec / 60)
  const s = sec - m * 60
  return `${String(m).padStart(2, '0')}:${s < 10 ? '0' : ''}${s.toFixed(1)}`
}

function clampPan(
  panX: number,
  panY: number,
  zoom: number,
  paneWidth: number,
  paneHeight: number
): { x: number; y: number } {
  if (zoom <= 1.001) return { x: 0, y: 0 }
  const maxX = Math.max(0, ((zoom - 1) * paneWidth) / 2)
  const maxY = Math.max(0, ((zoom - 1) * paneHeight) / 2)
  return {
    x: Math.max(-maxX, Math.min(maxX, panX)),
    y: Math.max(-maxY, Math.min(maxY, panY))
  }
}

export const BeforeAfterSlider: React.FC<BeforeAfterSliderProps> = ({
  leftUrl,
  rightUrl,
  leftLabel,
  rightLabel,
  kind,
  muted = false,
  rounded = false,
  defaultMode = 'curtain'
}) => {
  const stageRef = useRef<HTMLDivElement | null>(null)
  const leftVidRef = useRef<HTMLVideoElement | null>(null)
  const rightVidRef = useRef<HTMLVideoElement | null>(null)

  const [mode, setMode] = useState<CompareViewMode>(defaultMode)
  const [split, setSplit] = useState(50)
  const [zoom, setZoom] = useState(1)
  const [pan, setPan] = useState<{ x: number; y: number }>({ x: 0, y: 0 })
  const [isPanning, setIsPanning] = useState(false)

  // 视频播放与防黑屏兼容降级状态
  const [leftSrc, setLeftSrc] = useState(leftUrl)
  const [rightSrc, setRightSrc] = useState(rightUrl)
  const [leftCompatFallback, setLeftCompatFallback] = useState(false)
  const [rightCompatFallback, setRightCompatFallback] = useState(false)
  const [leftReady, setLeftReady] = useState(false)
  const [rightReady, setRightReady] = useState(false)
  const [leftWaiting, setLeftWaiting] = useState(false)
  const [rightWaiting, setRightWaiting] = useState(false)
  const [leftErr, setLeftErr] = useState(false)
  const [rightErr, setRightErr] = useState(false)

  const [wantPlay, setWantPlay] = useState(true)
  const [isPlaying, setIsPlaying] = useState(false)
  const [currentTime, setCurrentTime] = useState(0)
  const [duration, setDuration] = useState(0)
  const [isMuted, setIsMuted] = useState(muted)
  const [playbackRate, setPlaybackRate] = useState<0.5 | 1>(1)
  const scrubbingRef = useRef(false)

  // 指针拖拽状态（区分卷帘滑块拖动与画面平移拖动）
  const dragActionRef = useRef<
    | null
    | { type: 'curtain' }
    | { type: 'pan'; startX: number; startY: number; origX: number; origY: number }
  >(null)

  const zoomRef = useRef(zoom)
  zoomRef.current = zoom
  const panRef = useRef(pan)
  panRef.current = pan
  const modeRef = useRef(mode)
  modeRef.current = mode

  // URL 变化时重置流状态
  useEffect(() => {
    setLeftSrc(leftUrl)
    setLeftCompatFallback(false)
    setLeftReady(false)
    setLeftWaiting(false)
    setLeftErr(false)
    setCurrentTime(0)
    setDuration(0)
    setZoom(1)
    setPan({ x: 0, y: 0 })
  }, [leftUrl])

  useEffect(() => {
    setRightSrc(rightUrl)
    setRightCompatFallback(false)
    setRightReady(false)
    setRightWaiting(false)
    setRightErr(false)
    setCurrentTime(0)
    setZoom(1)
    setPan({ x: 0, y: 0 })
  }, [rightUrl])

  const getActivePaneSize = useCallback(() => {
    const el = stageRef.current
    if (!el) return { w: 800, h: 450 }
    const rect = el.getBoundingClientRect()
    return {
      w: modeRef.current === 'split' ? rect.width / 2 : rect.width,
      h: rect.height
    }
  }, [])

  const applyZoom = useCallback(
    (nextZoomRaw: number, focusClientX?: number, focusClientY?: number) => {
      const nextZoom = Math.max(MIN_ZOOM, Math.min(MAX_ZOOM, Number(nextZoomRaw.toFixed(3))))
      if (nextZoom <= 1.001) {
        setZoom(1)
        setPan({ x: 0, y: 0 })
        return
      }
      const el = stageRef.current
      if (!el) {
        setZoom(nextZoom)
        return
      }
      const rect = el.getBoundingClientRect()
      const paneW = modeRef.current === 'split' ? rect.width / 2 : rect.width
      const paneH = rect.height

      if (focusClientX !== undefined && focusClientY !== undefined) {
        // 计算鼠标相对于当前半屏中心的偏移，实现以光标为锚点的自然缩放
        let relX = focusClientX - rect.left
        if (modeRef.current === 'split' && relX > paneW) {
          relX -= paneW
        }
        const offsetX = relX - paneW / 2
        const offsetY = focusClientY - rect.top - paneH / 2
        const ratio = nextZoom / Math.max(1, zoomRef.current)
        const rawX = offsetX - (offsetX - panRef.current.x) * ratio
        const rawY = offsetY - (offsetY - panRef.current.y) * ratio
        setZoom(nextZoom)
        setPan(clampPan(rawX, rawY, nextZoom, paneW, paneH))
      } else {
        setZoom(nextZoom)
        setPan((prev) => clampPan(prev.x, prev.y, nextZoom, paneW, paneH))
      }
    },
    []
  )

  const resetView = useCallback(() => {
    setZoom(1)
    setPan({ x: 0, y: 0 })
  }, [])

  // 切换对比模式时按新面板尺寸重新钳制平移边界
  useEffect(() => {
    const { w, h } = getActivePaneSize()
    setPan((prev) => clampPan(prev.x, prev.y, zoomRef.current, w, h))
  }, [mode, getActivePaneSize])

  // 非 passive 滚轮事件监听，阻止外层页面滚动并平滑缩放
  useEffect(() => {
    const el = stageRef.current
    if (!el) return
    const onWheel = (e: WheelEvent) => {
      e.preventDefault()
      const factor = e.deltaY < 0 ? 1.18 : 1 / 1.18
      applyZoom(zoomRef.current * factor, e.clientX, e.clientY)
    }
    el.addEventListener('wheel', onWheel, { passive: false })
    return () => el.removeEventListener('wheel', onWheel)
  }, [applyZoom])

  // 检测解码失败或 4K/8K 浏览器黑屏（videoWidth === 0），自动降级服务端兼容预览流
  const triggerSideCompatFallback = useCallback(
    (side: 'left' | 'right') => {
      if (side === 'left') {
        const compat = appendCompatParam(leftUrl)
        if (!leftCompatFallback && compat !== leftSrc) {
          setLeftCompatFallback(true)
          setLeftReady(false)
          setLeftErr(false)
          setLeftSrc(compat)
        } else {
          setLeftErr(true)
        }
      } else {
        const compat = appendCompatParam(rightUrl)
        if (!rightCompatFallback && compat !== rightSrc) {
          setRightCompatFallback(true)
          setRightReady(false)
          setRightErr(false)
          setRightSrc(compat)
        } else {
          setRightErr(true)
        }
      }
    },
    [leftUrl, rightUrl, leftCompatFallback, rightCompatFallback, leftSrc, rightSrc]
  )

  // 视频双轨同步：等待双边就绪、任一侧缓冲时暂停另一侧、播放中逐帧校准时间轴
  const bothReady = kind === 'video' ? leftReady && rightReady : true
  const anyBuffering = kind === 'video' ? !leftReady || !rightReady || leftWaiting || rightWaiting : false

  useEffect(() => {
    if (kind !== 'video') return
    const l = leftVidRef.current
    const r = rightVidRef.current
    if (!l || !r) return

    l.playbackRate = playbackRate
    r.playbackRate = playbackRate

    if (!wantPlay || !leftReady || !rightReady || leftWaiting || rightWaiting || scrubbingRef.current) {
      if (!l.paused) l.pause()
      if (!r.paused) r.pause()
      setIsPlaying(false)
      return
    }

    // 播放启动前对齐时间戳
    const targetT = Number.isFinite(l.currentTime) ? l.currentTime : 0
    if (Math.abs(r.currentTime - targetT) > 0.05) {
      try {
        r.currentTime = targetT
      } catch {
        // ignore
      }
    }

    let cancelled = false
    Promise.allSettled([l.play(), r.play()]).then(() => {
      if (!cancelled) {
        setIsPlaying(!l.paused && !r.paused)
      }
    })
    return () => {
      cancelled = true
    }
  }, [kind, wantPlay, leftReady, rightReady, leftWaiting, rightWaiting, playbackRate, leftSrc, rightSrc])

  // 高频时间轴同步与防漂移校准
  useEffect(() => {
    if (kind !== 'video') return
    let rafId = 0
    const tick = () => {
      const l = leftVidRef.current
      const r = rightVidRef.current
      if (l && r && !scrubbingRef.current) {
        const lt = l.currentTime || 0
        setCurrentTime(lt)
        const dur = Math.max(
          Number.isFinite(l.duration) ? l.duration : 0,
          Number.isFinite(r.duration) ? r.duration : 0
        )
        if (dur > 0) setDuration(dur)

        if (!l.paused && !r.paused) {
          const drift = Math.abs(r.currentTime - lt)
          if (drift > 0.045) {
            try {
              r.currentTime = lt
            } catch {
              // ignore
            }
          }
        }
      }
      rafId = requestAnimationFrame(tick)
    }
    rafId = requestAnimationFrame(tick)
    return () => cancelAnimationFrame(rafId)
  }, [kind])

  const seekBoth = useCallback(
    (timeSec: number) => {
      const l = leftVidRef.current
      const r = rightVidRef.current
      const maxDur =
        duration ||
        Math.max(
          l && Number.isFinite(l.duration) ? l.duration : 0,
          r && Number.isFinite(r.duration) ? r.duration : 0
        )
      const clamped = Math.max(0, Math.min(maxDur || timeSec, timeSec))
      setCurrentTime(clamped)
      if (l) {
        try {
          l.currentTime = Math.min(clamped, Number.isFinite(l.duration) ? l.duration : clamped)
        } catch {
          // ignore
        }
      }
      if (r) {
        try {
          r.currentTime = Math.min(clamped, Number.isFinite(r.duration) ? r.duration : clamped)
        } catch {
          // ignore
        }
      }
    },
    [duration]
  )

  const togglePlay = useCallback(() => {
    if (kind !== 'video') return
    setWantPlay((v) => !v)
  }, [kind])

  const stepFrame = useCallback(
    (deltaFrames: number) => {
      if (kind !== 'video') return
      setWantPlay(false)
      const l = leftVidRef.current
      const r = rightVidRef.current
      if (l && !l.paused) l.pause()
      if (r && !r.paused) r.pause()
      setIsPlaying(false)
      const base = l ? l.currentTime : currentTime
      seekBoth(base + deltaFrames * FRAME_STEP_SEC)
    },
    [kind, currentTime, seekBoth]
  )

  const updateSplitFromClientX = (clientX: number) => {
    const el = stageRef.current
    if (!el) return
    const rect = el.getBoundingClientRect()
    const pct = ((clientX - rect.left) / Math.max(1, rect.width)) * 100
    setSplit(Math.max(2, Math.min(98, pct)))
  }

  const handleDividerPointerDown = (e: React.PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return
    e.preventDefault()
    e.stopPropagation()
    stageRef.current?.setPointerCapture(e.pointerId)
    dragActionRef.current = { type: 'curtain' }
    updateSplitFromClientX(e.clientX)
  }

  const handleStagePointerDown = (e: React.PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0 && e.button !== 1) return
    e.preventDefault()
    e.currentTarget.setPointerCapture(e.pointerId)

    const shouldPan = e.button === 1 || zoomRef.current > 1.001 || modeRef.current === 'split'
    if (shouldPan) {
      if (zoomRef.current > 1.001) {
        dragActionRef.current = {
          type: 'pan',
          startX: e.clientX,
          startY: e.clientY,
          origX: panRef.current.x,
          origY: panRef.current.y
        }
        setIsPanning(true)
      }
      return
    }

    // 卷帘模式 100% 缩放下，直接拖动画面即可平滑拉动卷帘
    dragActionRef.current = { type: 'curtain' }
    updateSplitFromClientX(e.clientX)
  }

  const handleStagePointerMove = (e: React.PointerEvent<HTMLDivElement>) => {
    const act = dragActionRef.current
    if (!act) return
    e.preventDefault()
    if (act.type === 'curtain') {
      updateSplitFromClientX(e.clientX)
      return
    }
    const { w, h } = getActivePaneSize()
    const next = clampPan(
      act.origX + (e.clientX - act.startX),
      act.origY + (e.clientY - act.startY),
      zoomRef.current,
      w,
      h
    )
    setPan(next)
  }

  const handleStagePointerUp = (e: React.PointerEvent<HTMLDivElement>) => {
    dragActionRef.current = null
    setIsPanning(false)
    if (e.currentTarget.hasPointerCapture(e.pointerId)) {
      e.currentTarget.releasePointerCapture(e.pointerId)
    }
  }

  const handleStageDoubleClick = (e: React.MouseEvent<HTMLDivElement>) => {
    if (zoomRef.current > 1.001) {
      resetView()
    } else if (kind === 'image') {
      applyZoom(2.5, e.clientX, e.clientY)
    } else {
      togglePlay()
    }
  }

  const mediaTransformStyle: React.CSSProperties = {
    transform: `translate3d(${pan.x}px, ${pan.y}px, 0) scale(${zoom})`,
    transformOrigin: 'center center'
  }

  const renderLeftMedia = () =>
    kind === 'video' ? (
      <video
        ref={leftVidRef}
        src={leftSrc}
        muted={isMuted}
        playsInline
        preload="auto"
        draggable={false}
        style={mediaTransformStyle}
        onLoadedMetadata={(e) => {
          const el = e.currentTarget
          if (el.videoWidth === 0 || el.videoHeight === 0) {
            triggerSideCompatFallback('left')
            return
          }
          if (Number.isFinite(el.duration) && el.duration > 0) {
            setDuration((prev) => Math.max(prev, el.duration))
          }
        }}
        onCanPlay={() => {
          setLeftReady(true)
          setLeftWaiting(false)
          setLeftErr(false)
        }}
        onWaiting={() => setLeftWaiting(true)}
        onPlaying={() => setLeftWaiting(false)}
        onEnded={() => {
          seekBoth(0)
          if (wantPlay) {
            void leftVidRef.current?.play()
            void rightVidRef.current?.play()
          }
        }}
        onError={() => triggerSideCompatFallback('left')}
        className="pointer-events-none select-none size-full object-contain will-change-transform"
      />
    ) : (
      <img
        src={leftSrc}
        alt={leftLabel}
        draggable={false}
        style={mediaTransformStyle}
        className="pointer-events-none select-none size-full object-contain will-change-transform"
      />
    )

  const renderRightMedia = () =>
    kind === 'video' ? (
      <video
        ref={rightVidRef}
        src={rightSrc}
        muted
        playsInline
        preload="auto"
        draggable={false}
        style={mediaTransformStyle}
        onLoadedMetadata={(e) => {
          const el = e.currentTarget
          if (el.videoWidth === 0 || el.videoHeight === 0) {
            triggerSideCompatFallback('right')
            return
          }
          if (Number.isFinite(el.duration) && el.duration > 0) {
            setDuration((prev) => Math.max(prev, el.duration))
          }
        }}
        onCanPlay={() => {
          setRightReady(true)
          setRightWaiting(false)
          setRightErr(false)
        }}
        onWaiting={() => setRightWaiting(true)}
        onPlaying={() => setRightWaiting(false)}
        onError={() => triggerSideCompatFallback('right')}
        className="pointer-events-none select-none size-full object-contain will-change-transform"
      />
    ) : (
      <img
        src={rightSrc}
        alt={rightLabel}
        draggable={false}
        style={mediaTransformStyle}
        className="pointer-events-none select-none size-full object-contain will-change-transform"
      />
    )

  const stageCursorClass =
    zoom > 1.001
      ? isPanning
        ? 'cursor-grabbing'
        : 'cursor-grab'
      : mode === 'curtain'
        ? 'cursor-ew-resize'
        : 'cursor-default'

  return (
    <div
      draggable={false}
      onDragStart={(e) => {
        e.preventDefault()
        e.stopPropagation()
      }}
      className={`relative flex h-full w-full max-h-full max-w-full flex-col overflow-hidden bg-black shadow-2xl select-none${rounded ? ' rounded-2xl' : ''}`}
    >
      {/* 主画面对比舞台 */}
      <div
        ref={stageRef}
        onPointerDown={handleStagePointerDown}
        onPointerMove={handleStagePointerMove}
        onPointerUp={handleStagePointerUp}
        onPointerCancel={handleStagePointerUp}
        onDoubleClick={handleStageDoubleClick}
        className={`relative min-h-0 flex-1 overflow-hidden touch-none ${stageCursorClass}`}
      >
        {mode === 'curtain' ? (
          <>
            {/* 右侧（处理后）底层 */}
            <div className="pointer-events-none absolute inset-0 overflow-hidden">
              {renderRightMedia()}
            </div>

            {/* 左侧（处理前）上层按卷帘百分比裁切视口，保证缩放平移时与底层 1:1 像素对齐 */}
            <div
              className="pointer-events-none absolute inset-0 overflow-hidden"
              style={{ clipPath: `inset(0 ${100 - split}% 0 0)` }}
            >
              {renderLeftMedia()}
            </div>

            {/* 卷帘中线与独立拖拽热区（缩放状态下依然可随时拖动卷帘线） */}
            <div
              onPointerDown={handleDividerPointerDown}
              onDoubleClick={(e) => e.stopPropagation()}
              style={{ left: `${split}%` }}
              className="absolute inset-y-0 z-20 -ml-4 flex w-8 cursor-ew-resize items-center justify-center"
              title="左右拖动对比卷帘"
            >
              <div className="h-full w-0.5 bg-white shadow-[0_0_12px_rgba(0,0,0,0.8)]" />
              <div className="absolute left-1/2 top-1/2 flex size-9 -translate-x-1/2 -translate-y-1/2 items-center justify-center rounded-full bg-white text-slate-900 shadow-lg ring-1 ring-black/15">
                <MoveHorizontal className="size-4.5" />
              </div>
            </div>
          </>
        ) : (
          /* 中线分屏并排对比：左右同时播放、缩放和平移完全同步 */
          <div className="relative grid size-full grid-cols-2">
            <div className="pointer-events-none relative size-full overflow-hidden">
              {renderLeftMedia()}
            </div>
            <div className="pointer-events-none relative size-full overflow-hidden">
              {renderRightMedia()}
            </div>
            {/* 中央竖向分割线 */}
            <div className="pointer-events-none absolute inset-y-0 left-1/2 z-10 w-[2px] -translate-x-1/2 bg-white/85 shadow-[0_0_10px_rgba(0,0,0,0.85)]" />
          </div>
        )}

        {/* 左右身份角标 */}
        <span className="pointer-events-none absolute left-3 top-3 z-20 rounded-full bg-black/75 px-3 py-1 text-xs font-semibold text-white backdrop-blur-xs">
          {leftLabel}
        </span>
        <span className="pointer-events-none absolute right-3 top-3 z-20 rounded-full bg-black/75 px-3 py-1 text-xs font-semibold text-white backdrop-blur-xs">
          {rightLabel}
        </span>

        {/* 顶部悬浮工具胶囊：卷帘/分屏切换 + 缩放倍率 */}
        <div
          onPointerDown={(e) => e.stopPropagation()}
          onDoubleClick={(e) => e.stopPropagation()}
          className="absolute left-1/2 top-3 z-30 flex -translate-x-1/2 items-center gap-1 rounded-full border border-white/15 bg-black/75 px-1.5 py-1 text-xs text-white shadow-lg backdrop-blur-md"
        >
          <button
            type="button"
            onClick={() => setMode('curtain')}
            className={`inline-flex items-center gap-1 rounded-full px-2.5 py-1 font-medium transition cursor-pointer ${
              mode === 'curtain'
                ? 'bg-white text-slate-900 shadow-xs'
                : 'text-white/75 hover:bg-white/10 hover:text-white'
            }`}
          >
            <SlidersHorizontal className="size-3.5" />
            卷帘
          </button>
          <button
            type="button"
            onClick={() => setMode('split')}
            className={`inline-flex items-center gap-1 rounded-full px-2.5 py-1 font-medium transition cursor-pointer ${
              mode === 'split'
                ? 'bg-white text-slate-900 shadow-xs'
                : 'text-white/75 hover:bg-white/10 hover:text-white'
            }`}
          >
            <Columns2 className="size-3.5" />
            分屏
          </button>

          <span className="mx-1 h-3.5 w-px bg-white/20" />

          <button
            type="button"
            title="缩小"
            onClick={() => applyZoom(zoom / 1.35)}
            disabled={zoom <= MIN_ZOOM + 0.01}
            className="flex size-6 items-center justify-center rounded-full text-white/80 hover:bg-white/15 hover:text-white disabled:opacity-35 cursor-pointer disabled:cursor-not-allowed"
          >
            <ZoomOut className="size-3.5" />
          </button>
          <button
            type="button"
            title="点击重置 100%"
            onClick={resetView}
            className="min-w-[44px] rounded-full px-1.5 py-0.5 text-center font-mono text-[11.5px] tabular-nums text-white/95 hover:bg-white/15 cursor-pointer"
          >
            {Math.round(zoom * 100)}%
          </button>
          <button
            type="button"
            title="放大"
            onClick={() => applyZoom(zoom * 1.35)}
            disabled={zoom >= MAX_ZOOM - 0.01}
            className="flex size-6 items-center justify-center rounded-full text-white/80 hover:bg-white/15 hover:text-white disabled:opacity-35 cursor-pointer disabled:cursor-not-allowed"
          >
            <ZoomIn className="size-3.5" />
          </button>
          {zoom > 1.01 && (
            <button
              type="button"
              title="重置视角"
              onClick={resetView}
              className="flex size-6 items-center justify-center rounded-full text-white/80 hover:bg-white/15 hover:text-white cursor-pointer"
            >
              <RotateCcw className="size-3.5" />
            </button>
          )}
        </div>

        {/* 双轨加载 / 4K 兼容预览转码缓冲提示 */}
        {kind === 'video' && (anyBuffering || leftErr || rightErr) && (
          <div className="pointer-events-none absolute inset-x-0 bottom-4 z-20 flex justify-center">
            <div className="inline-flex items-center gap-2 rounded-full border border-white/15 bg-black/80 px-3.5 py-1.5 text-xs font-medium text-white shadow-lg backdrop-blur-md">
              {leftErr || rightErr ? (
                <span className="text-amber-300">视频流解码受限，请直接下载查看原始高清文件</span>
              ) : (
                <>
                  <Loader2 className="size-3.5 animate-spin text-sky-400" />
                  <span>
                    {leftCompatFallback || rightCompatFallback
                      ? '正在准备高分辨率兼容预览流…'
                      : '正在同步缓冲两侧视频…'}
                  </span>
                </>
              )}
            </div>
          </div>
        )}
      </div>

      {/* 底部统一同步时间轴控制条（仅视频对比） */}
      {kind === 'video' && (
        <div
          onPointerDown={(e) => e.stopPropagation()}
          onDoubleClick={(e) => e.stopPropagation()}
          className="z-30 flex h-11 shrink-0 items-center gap-2.5 border-t border-white/10 bg-[#0d0e11]/95 px-3.5 text-xs text-white"
        >
          <button
            type="button"
            onClick={togglePlay}
            title={wantPlay ? '暂停同步播放' : '同步播放'}
            className="flex size-7 shrink-0 items-center justify-center rounded-lg bg-white/12 text-white hover:bg-white/22 cursor-pointer"
          >
            {isPlaying || (wantPlay && !bothReady) ? (
              <Pause className="size-3.5" />
            ) : (
              <Play className="size-3.5 translate-x-[0.5px]" />
            )}
          </button>

          <button
            type="button"
            onClick={() => stepFrame(-1)}
            title="上一帧"
            className="flex size-7 shrink-0 items-center justify-center rounded-lg text-white/75 hover:bg-white/12 hover:text-white cursor-pointer"
          >
            <SkipBack className="size-3.5" />
          </button>
          <button
            type="button"
            onClick={() => stepFrame(1)}
            title="下一帧"
            className="flex size-7 shrink-0 items-center justify-center rounded-lg text-white/75 hover:bg-white/12 hover:text-white cursor-pointer"
          >
            <SkipForward className="size-3.5" />
          </button>

          <span className="w-[96px] shrink-0 font-mono text-[11px] tabular-nums text-white/80">
            {formatTimecode(currentTime)} / {formatTimecode(duration)}
          </span>

          <input
            type="range"
            min={0}
            max={Math.max(duration, 0.01)}
            step={0.01}
            value={Math.min(currentTime, Math.max(duration, 0.01))}
            onPointerDown={() => {
              scrubbingRef.current = true
            }}
            onPointerUp={() => {
              scrubbingRef.current = false
            }}
            onChange={(e) => seekBoth(Number(e.target.value))}
            className="h-1.5 flex-1 cursor-pointer accent-white"
            aria-label="同步对比播放进度"
          />

          <button
            type="button"
            onClick={() => setPlaybackRate((r) => (r === 1 ? 0.5 : 1))}
            title="切换播放倍速"
            className="h-6 shrink-0 rounded-md bg-white/10 px-2 font-mono text-[11px] font-medium text-white/90 hover:bg-white/20 cursor-pointer"
          >
            {playbackRate}x
          </button>

          <button
            type="button"
            onClick={() => setIsMuted((m) => !m)}
            title={isMuted ? '取消静音' : '静音'}
            className="flex size-7 shrink-0 items-center justify-center rounded-lg text-white/80 hover:bg-white/12 hover:text-white cursor-pointer"
          >
            {isMuted ? <VolumeX className="size-3.5" /> : <Volume2 className="size-3.5" />}
          </button>
        </div>
      )}
    </div>
  )
}
