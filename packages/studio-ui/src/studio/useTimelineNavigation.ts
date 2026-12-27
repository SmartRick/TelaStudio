import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react'
import type { TimelineRulerHandle } from './TimelineRulerCanvas'

export interface UseTimelineNavigationOptions {
  scrollRef: React.RefObject<HTMLDivElement | null>
  rulerRef: React.RefObject<TimelineRulerHandle | null>
  enabled: boolean
  headerW: number
  contentEndSec: number
  playheadSec: number
  /** 读取最新实时播放头（优先于静态 playheadSec，避免高帧率播放时依赖 React 重渲染） */
  getPlayheadSec?: () => number
  minPps?: number
  maxPps?: number
  initialPps?: number
  controlledPps?: number
  onPpsChange?: (nextPps: number) => void
  /** 用户主动平移或缩放视口时通知调用方（用于暂停播放头自动跟随，防止视口抢夺跳动） */
  onUserNavigate?: () => void
}

/**
 * 专业 NLE 时间轴平滑物理导航引擎：
 * - 触控板微增量 1:1 零延迟跟手 + 鼠标档位滚轮 60/120fps 高响应指数平滑平移
 * - 光标锚定平滑缩放（Ctrl / Meta / Alt + 滚轮，光标所指时间点像素级锁定）
 * - 支持中键或空白区抓手拖拽平移（startHandPan）
 * - useLayoutEffect 绘制前同步 scrollLeft + 重绘 Canvas 标尺，零 1 帧抖动
 */
export function useTimelineNavigation({
  scrollRef,
  rulerRef,
  enabled,
  headerW,
  contentEndSec,
  playheadSec,
  getPlayheadSec,
  minPps = 12,
  maxPps = 480,
  initialPps = 56,
  controlledPps,
  onPpsChange,
  onUserNavigate
}: UseTimelineNavigationOptions) {
  const [internalPps, setInternalPps] = useState(initialPps)
  const pxPerSec = controlledPps ?? internalPps

  const [containerWidth, setContainerWidth] = useState(900)
  const [handPanning, setHandPanning] = useState(false)
  const handPanningRef = useRef(false)

  const headerWRef = useRef(headerW)
  headerWRef.current = headerW

  const ppsRef = useRef(pxPerSec)
  ppsRef.current = pxPerSec

  const playheadSecRef = useRef(playheadSec)
  playheadSecRef.current = playheadSec

  const getPlayheadSecRef = useRef(getPlayheadSec)
  getPlayheadSecRef.current = getPlayheadSec

  const onPpsChangeRef = useRef(onPpsChange)
  onPpsChangeRef.current = onPpsChange

  const onUserNavigateRef = useRef(onUserNavigate)
  onUserNavigateRef.current = onUserNavigate

  const scrollLeftRef = useRef(0)
  const pendingScrollLeftRef = useRef<number | null>(null)

  const commitPps = useCallback((nextPps: number) => {
    ppsRef.current = nextPps
    if (onPpsChangeRef.current) onPpsChangeRef.current(nextPps)
    else setInternalPps(nextPps)
  }, [])

  const panAnimRef = useRef<{
    rafId: number
    targetX: number
    lastTs: number
    active: boolean
  }>({ rafId: 0, targetX: 0, lastTs: 0, active: false })

  const zoomAnimRef = useRef<{
    rafId: number
    targetPps: number
    anchorSec: number
    anchorViewportX: number
    lastTs: number
    active: boolean
  }>({
    rafId: 0,
    targetPps: initialPps,
    anchorSec: 0,
    anchorViewportX: 0,
    lastTs: 0,
    active: false
  })

  useEffect(() => {
    const el = scrollRef.current
    if (!el || !enabled) return
    const updateSize = () => {
      setContainerWidth(Math.max(260, el.clientWidth))
      scrollLeftRef.current = el.scrollLeft
      rulerRef.current?.redraw(el.scrollLeft)
    }
    updateSize()
    const obs = new ResizeObserver(updateSize)
    obs.observe(el)
    return () => obs.disconnect()
  }, [scrollRef, rulerRef, enabled])

  useEffect(() => {
    return () => {
      if (panAnimRef.current.rafId) cancelAnimationFrame(panAnimRef.current.rafId)
      if (zoomAnimRef.current.rafId) cancelAnimationFrame(zoomAnimRef.current.rafId)
    }
  }, [])

  useLayoutEffect(() => {
    const el = scrollRef.current
    if (pendingScrollLeftRef.current !== null && el) {
      const maxSl = Math.max(0, el.scrollWidth - el.clientWidth)
      const nextSl = Math.max(0, Math.min(maxSl, pendingScrollLeftRef.current))
      pendingScrollLeftRef.current = null
      el.scrollLeft = nextSl
      scrollLeftRef.current = nextSl
      rulerRef.current?.redraw(nextSl)
    } else if (el) {
      scrollLeftRef.current = el.scrollLeft
      rulerRef.current?.redraw(el.scrollLeft)
    }
  }, [pxPerSec, headerW, containerWidth, scrollRef, rulerRef])

  const stopPanAnim = useCallback(() => {
    if (panAnimRef.current.rafId) {
      cancelAnimationFrame(panAnimRef.current.rafId)
      panAnimRef.current.rafId = 0
    }
    panAnimRef.current.active = false
  }, [])

  const stopZoomAnim = useCallback(() => {
    if (zoomAnimRef.current.rafId) {
      cancelAnimationFrame(zoomAnimRef.current.rafId)
      zoomAnimRef.current.rafId = 0
    }
    zoomAnimRef.current.active = false
  }, [])

  const applyImmediatePan = useCallback(
    (deltaPx: number) => {
      const el = scrollRef.current
      if (!el) return
      stopPanAnim()
      const maxSl = Math.max(0, el.scrollWidth - el.clientWidth)
      const next = Math.max(0, Math.min(maxSl, el.scrollLeft + deltaPx))
      el.scrollLeft = next
      scrollLeftRef.current = next
      rulerRef.current?.redraw(next)
    },
    [scrollRef, rulerRef, stopPanAnim]
  )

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
        if (Math.abs(diff) < 0.5) {
          node.scrollLeft = st.targetX
          scrollLeftRef.current = node.scrollLeft
          rulerRef.current?.redraw(node.scrollLeft)
          st.active = false
          st.rafId = 0
          return
        }
        const alpha = 1 - Math.exp(-dt * 26)
        const next = cur + diff * alpha
        node.scrollLeft = next
        scrollLeftRef.current = node.scrollLeft
        rulerRef.current?.redraw(node.scrollLeft)
        st.rafId = requestAnimationFrame(step)
      }

      st.rafId = requestAnimationFrame(step)
    },
    [scrollRef, rulerRef]
  )

  const impulseSmoothZoom = useCallback(
    (scaleFactor: number, anchorViewportX?: number, immediate = false) => {
      const el = scrollRef.current
      if (!el) return
      stopPanAnim()

      const st = zoomAnimRef.current
      const curPps = ppsRef.current
      const baseTarget = st.active && !immediate ? st.targetPps : curPps
      const nextTarget = Math.max(minPps, Math.min(maxPps, baseTarget * scaleFactor))
      if (Math.abs(nextTarget - curPps) < 0.02 && !st.active) return

      const hw = headerWRef.current
      const sl = el.scrollLeft
      const livePlayhead = getPlayheadSecRef.current
        ? getPlayheadSecRef.current()
        : playheadSecRef.current
      const vx =
        anchorViewportX !== undefined
          ? Math.max(0, Math.min(el.clientWidth, anchorViewportX))
          : Math.max(hw + 16, Math.min(el.clientWidth - 16, hw + livePlayhead * curPps - sl))

      const anchorSec = Math.max(0, (sl + vx - hw) / Math.max(1, curPps))

      // 触控板捏合/高频平滑滚轮：1:1 即时响应，无拖尾延迟
      if (immediate) {
        stopZoomAnim()
        const desiredSl = Math.max(0, hw + anchorSec * nextTarget - vx)
        pendingScrollLeftRef.current = desiredSl
        commitPps(nextTarget)
        return
      }

      st.anchorViewportX = vx
      st.anchorSec = anchorSec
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
          const alpha = 1 - Math.exp(-dt * 28)
          nextPps = cur + diff * alpha
        }

        const desiredSl = Math.max(
          0,
          headerWRef.current + st.anchorSec * nextPps - st.anchorViewportX
        )
        pendingScrollLeftRef.current = desiredSl
        commitPps(nextPps)

        if (st.active) {
          st.rafId = requestAnimationFrame(step)
        }
      }

      st.rafId = requestAnimationFrame(step)
    },
    [scrollRef, stopPanAnim, stopZoomAnim, minPps, maxPps, commitPps]
  )

  const fitToContent = useCallback(() => {
    stopPanAnim()
    const el = scrollRef.current
    if (!el) return
    const avail = Math.max(240, containerWidth - headerW - 80)
    const ideal = Math.max(minPps, Math.min(maxPps, avail / Math.max(1, contentEndSec)))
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
        nextPps = cur + diff * (1 - Math.exp(-dt * 24))
      }
      const curSl = scrollLeftRef.current
      const nextSl = st.active ? curSl * Math.exp(-dt * 24) : 0
      pendingScrollLeftRef.current = nextSl < 0.5 ? 0 : nextSl
      commitPps(nextPps)
      if (st.active) {
        st.rafId = requestAnimationFrame(step)
      }
    }
    st.rafId = requestAnimationFrame(step)
  }, [stopPanAnim, scrollRef, containerWidth, headerW, minPps, maxPps, contentEndSec, commitPps])

  // 抓手拖拽平移（中键拖动或空白轨道拖动，1:1 零延迟）
  const startHandPan = useCallback(
    (e: React.PointerEvent) => {
      const el = scrollRef.current
      if (!el) return
      stopPanAnim()
      stopZoomAnim()
      const startX = e.clientX
      const startY = e.clientY
      const origLeft = el.scrollLeft
      const origTop = el.scrollTop
      let moved = false

      const onMove = (ev: PointerEvent) => {
        const dx = ev.clientX - startX
        const dy = ev.clientY - startY
        if (!moved && Math.abs(dx) < 3 && Math.abs(dy) < 3) return
        if (!moved) {
          moved = true
          handPanningRef.current = true
          setHandPanning(true)
          onUserNavigateRef.current?.()
        }
        const node = scrollRef.current
        if (!node) return
        const maxSl = Math.max(0, node.scrollWidth - node.clientWidth)
        const nextSl = Math.max(0, Math.min(maxSl, origLeft - dx))
        node.scrollLeft = nextSl
        node.scrollTop = Math.max(0, origTop - dy)
        scrollLeftRef.current = nextSl
        rulerRef.current?.redraw(nextSl)
      }

      const onUp = () => {
        window.removeEventListener('pointermove', onMove)
        window.removeEventListener('pointerup', onUp)
        window.removeEventListener('pointercancel', onUp)
        handPanningRef.current = false
        setHandPanning(false)
      }

      window.addEventListener('pointermove', onMove)
      window.addEventListener('pointerup', onUp)
      window.addEventListener('pointercancel', onUp)
    },
    [scrollRef, rulerRef, stopPanAnim, stopZoomAnim]
  )

  useEffect(() => {
    const el = scrollRef.current
    if (!el || !enabled) return

    const onWheel = (e: WheelEvent) => {
      const modeScale = e.deltaMode === 1 ? 32 : e.deltaMode === 2 ? el.clientWidth * 0.8 : 1
      const dx = e.deltaX * modeScale
      const dy = e.deltaY * modeScale

      if (e.ctrlKey || e.metaKey || e.altKey) {
        e.preventDefault()
        const raw = Math.abs(dy) >= Math.abs(dx) ? dy : dx
        if (Math.abs(raw) < 0.01) return
        onUserNavigateRef.current?.()
        const isSmoothTouchpad = e.deltaMode === 0 && Math.abs(raw) < 38
        const clampedDelta = Math.max(-240, Math.min(240, raw))
        const factor = Math.exp(-clampedDelta * (isSmoothTouchpad ? 0.0042 : 0.0024))
        const rect = el.getBoundingClientRect()
        impulseSmoothZoom(factor, e.clientX - rect.left, isSmoothTouchpad)
        return
      }

      const hasVerticalOverflow = el.scrollHeight > el.clientHeight + 3
      const isHorizontalIntent = e.shiftKey || Math.abs(dx) > Math.abs(dy) || !hasVerticalOverflow
      if (isHorizontalIntent) {
        const raw = Math.abs(dx) > Math.abs(dy) ? dx : dy
        if (Math.abs(raw) < 0.01) return
        e.preventDefault()
        onUserNavigateRef.current?.()
        const isSmoothTouchpad = e.deltaMode === 0 && Math.abs(raw) < 42
        if (isSmoothTouchpad) {
          applyImmediatePan(raw * 1.15)
        } else {
          impulseSmoothPan(raw * 1.35)
        }
      }
    }

    el.addEventListener('wheel', onWheel, { passive: false })
    return () => el.removeEventListener('wheel', onWheel)
  }, [scrollRef, enabled, applyImmediatePan, impulseSmoothPan, impulseSmoothZoom])

  const handleScroll = useCallback(
    (e: React.UIEvent<HTMLDivElement>) => {
      const sl = e.currentTarget.scrollLeft
      scrollLeftRef.current = sl
      rulerRef.current?.redraw(sl)
    },
    [rulerRef]
  )

  const isUserNavigating = useCallback(
    () => handPanningRef.current || panAnimRef.current.active || zoomAnimRef.current.active,
    []
  )

  return {
    pxPerSec,
    setPxPerSec: commitPps,
    ppsRef,
    containerWidth,
    scrollLeftRef,
    handPanning,
    isUserNavigating,
    stopPanAnim,
    startHandPan,
    impulseSmoothPan,
    impulseSmoothZoom,
    fitToContent,
    handleScroll
  }
}
