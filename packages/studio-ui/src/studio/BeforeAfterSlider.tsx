import React, { useRef, useState } from 'react'
import { MoveHorizontal } from 'lucide-react'

export interface BeforeAfterSliderProps {
  leftUrl: string
  rightUrl: string
  leftLabel: string
  rightLabel: string
  kind: 'video' | 'image'
  muted?: boolean
  /** 默认直角广播审片画框（false），显式开启圆角时传 true */
  rounded?: boolean
}

export const BeforeAfterSlider: React.FC<BeforeAfterSliderProps> = ({
  leftUrl,
  rightUrl,
  leftLabel,
  rightLabel,
  kind,
  muted = true,
  rounded = false
}) => {
  const containerRef = useRef<HTMLDivElement | null>(null)
  const leftVidRef = useRef<HTMLVideoElement | null>(null)
  const rightVidRef = useRef<HTMLVideoElement | null>(null)
  const [split, setSplit] = useState(50)

  const updateFromClientX = (clientX: number) => {
    const el = containerRef.current
    if (!el) return
    const rect = el.getBoundingClientRect()
    const pct = ((clientX - rect.left) / Math.max(1, rect.width)) * 100
    setSplit(Math.max(4, Math.min(96, pct)))
  }

  const handlePointerDown = (e: React.PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return
    e.preventDefault()
    e.currentTarget.setPointerCapture(e.pointerId)
    updateFromClientX(e.clientX)
  }

  const handlePointerMove = (e: React.PointerEvent<HTMLDivElement>) => {
    if (e.buttons === 1 || e.currentTarget.hasPointerCapture(e.pointerId)) {
      e.preventDefault()
      updateFromClientX(e.clientX)
    }
  }

  const handlePointerUp = (e: React.PointerEvent<HTMLDivElement>) => {
    if (e.currentTarget.hasPointerCapture(e.pointerId)) {
      e.currentTarget.releasePointerCapture(e.pointerId)
    }
  }

  const syncPlay = () => {
    const l = leftVidRef.current
    const r = rightVidRef.current
    if (!l || !r) return
    if (l.paused) {
      r.currentTime = l.currentTime
      void l.play()
      void r.play()
    } else {
      l.pause()
      r.pause()
    }
  }

  return (
    <div
      ref={containerRef}
      draggable={false}
      onDragStart={(e) => {
        e.preventDefault()
        e.stopPropagation()
      }}
      onPointerDown={handlePointerDown}
      onPointerMove={handlePointerMove}
      onPointerUp={handlePointerUp}
      onPointerCancel={handlePointerUp}
      onDoubleClick={syncPlay}
      className={`relative h-full w-full max-h-full max-w-full select-none touch-none overflow-hidden bg-black shadow-2xl cursor-ew-resize${rounded ? ' rounded-2xl' : ''}`}
    >
      {kind === 'video' ? (
        <video
          ref={rightVidRef}
          src={rightUrl}
          muted
          loop
          autoPlay
          playsInline
          draggable={false}
          className="pointer-events-none select-none absolute inset-0 size-full object-contain"
        />
      ) : (
        <img
          src={rightUrl}
          alt={rightLabel}
          draggable={false}
          className="pointer-events-none select-none absolute inset-0 size-full object-contain"
        />
      )}

      <div
        className="pointer-events-none absolute inset-0 overflow-hidden"
        style={{ clipPath: `inset(0 ${100 - split}% 0 0)` }}
      >
        {kind === 'video' ? (
          <video
            ref={leftVidRef}
            src={leftUrl}
            muted={muted}
            loop
            autoPlay
            playsInline
            draggable={false}
            onTimeUpdate={(e) => {
              const r = rightVidRef.current
              if (r && Math.abs(r.currentTime - e.currentTarget.currentTime) > 0.12) {
                r.currentTime = e.currentTarget.currentTime
              }
            }}
            className="pointer-events-none select-none size-full object-contain"
          />
        ) : (
          <img
            src={leftUrl}
            alt={leftLabel}
            draggable={false}
            className="pointer-events-none select-none size-full object-contain"
          />
        )}
      </div>

      {/* 卷帘中线与拉手 */}
      <div
        className="pointer-events-none absolute inset-y-0 w-0.5 bg-white shadow-[0_0_12px_rgba(0,0,0,0.75)]"
        style={{ left: `${split}%` }}
      >
        <div className="absolute left-1/2 top-1/2 flex size-9 -translate-x-1/2 -translate-y-1/2 items-center justify-center rounded-full bg-white text-slate-900 shadow-lg">
          <MoveHorizontal className="size-4.5" />
        </div>
      </div>

      <span className="pointer-events-none absolute left-3.5 top-3.5 rounded-full bg-black/75 px-3 py-1 text-xs font-semibold text-white backdrop-blur-xs">
        {leftLabel}
      </span>
      <span className="pointer-events-none absolute right-3.5 top-3.5 rounded-full bg-black/75 px-3 py-1 text-xs font-semibold text-white backdrop-blur-xs">
        {rightLabel}
      </span>
    </div>
  )
}
