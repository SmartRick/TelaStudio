import React, { useEffect, useRef, useState } from 'react'
import { Brush, Check, Eraser, RotateCcw, Trash2 } from 'lucide-react'
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from '../ui/dialog'
import { Button } from '../ui/button'
import { Badge } from '../ui/badge'
import { Slider } from '../ui/controls'

export interface MaskEditorSavePayload {
  /** Black-and-white mask PNG bytes (white = painted mask) */
  pngBytes: number[]
  /** Black-and-white mask PNG Blob */
  maskBlob: Blob
  /** ComfyUI-compatible RGBA image where painted region has alpha = 0 */
  comfyAlphaBlob: Blob
  feather: number
  grow: number
  denoise: number
}

export interface MaskEditorModalProps {
  open: boolean
  imageUrl: string
  /** 已有黑白蒙版图片 URL（再次打开蒙版编辑器时自动回显上次涂抹区域，支持继续修改或擦除） */
  existingMaskUrl?: string | null
  title?: string
  showParams?: boolean
  initialFeather?: number
  initialGrow?: number
  initialDenoise?: number
  onClose: () => void
  onSave: (payload: MaskEditorSavePayload) => Promise<void> | void
}

export const MaskEditorModal: React.FC<MaskEditorModalProps> = ({
  open,
  imageUrl,
  existingMaskUrl = null,
  title = '局部重绘蒙版',
  showParams = true,
  initialFeather = 12,
  initialGrow = 0,
  initialDenoise = 0.85,
  onClose,
  onSave
}) => {
  const displayCanvasRef = useRef<HTMLCanvasElement | null>(null)
  const baseCanvasRef = useRef<HTMLCanvasElement | null>(null)
  const maskCanvasRef = useRef<HTMLCanvasElement | null>(null)
  const historyRef = useRef<ImageData[]>([])
  const drawingRef = useRef(false)
  const lastPtRef = useRef<{ x: number; y: number } | null>(null)

  const [tool, setTool] = useState<'brush' | 'eraser'>('brush')
  const [brushSize, setBrushSize] = useState(44)
  const [feather, setFeather] = useState(initialFeather)
  const [grow, setGrow] = useState(initialGrow)
  const [denoise, setDenoise] = useState(initialDenoise)
  const [saving, setSaving] = useState(false)
  const [imgSize, setImgSize] = useState({ w: 0, h: 0 })

  const compositePreview = () => {
    const disp = displayCanvasRef.current
    const base = baseCanvasRef.current
    const mask = maskCanvasRef.current
    if (!disp || !base || !mask) return
    const ctx = disp.getContext('2d')
    if (!ctx) return
    ctx.clearRect(0, 0, disp.width, disp.height)
    ctx.drawImage(base, 0, 0)

    const tmp = document.createElement('canvas')
    tmp.width = mask.width
    tmp.height = mask.height
    const tCtx = tmp.getContext('2d')
    if (tCtx) {
      tCtx.drawImage(mask, 0, 0)
      tCtx.globalCompositeOperation = 'source-in'
      tCtx.fillStyle = 'rgba(244, 63, 94, 0.56)'
      tCtx.fillRect(0, 0, tmp.width, tmp.height)
      ctx.drawImage(tmp, 0, 0)
    }
  }

  useEffect(() => {
    if (!open || !imageUrl) return
    let cancelled = false
    setFeather(initialFeather)
    setGrow(initialGrow)
    setDenoise(initialDenoise)
    historyRef.current = []

    const img = new Image()
    img.crossOrigin = 'anonymous'
    img.onload = () => {
      if (cancelled) return
      const w = img.naturalWidth
      const h = img.naturalHeight
      setImgSize({ w, h })

      const base = document.createElement('canvas')
      base.width = w
      base.height = h
      base.getContext('2d')?.drawImage(img, 0, 0)
      baseCanvasRef.current = base

      const mask = document.createElement('canvas')
      mask.width = w
      mask.height = h
      maskCanvasRef.current = mask

      const disp = displayCanvasRef.current
      if (disp) {
        disp.width = w
        disp.height = h
      }
      compositePreview()

      // 若该分镜已有已保存的黑白蒙版 PNG，自动解码回显到画布（白区还原为可编辑涂抹层，黑区置透明）
      if (existingMaskUrl) {
        const mImg = new Image()
        mImg.crossOrigin = 'anonymous'
        mImg.onload = () => {
          if (cancelled || maskCanvasRef.current !== mask) return
          const tmp = document.createElement('canvas')
          tmp.width = w
          tmp.height = h
          const tCtx = tmp.getContext('2d', { willReadFrequently: true })
          const mCtx = mask.getContext('2d', { willReadFrequently: true })
          if (!tCtx || !mCtx) return
          tCtx.drawImage(mImg, 0, 0, w, h)
          const srcData = tCtx.getImageData(0, 0, w, h)
          const px = srcData.data
          for (let i = 0; i < px.length; i += 4) {
            const lum = Math.round((px[i] + px[i + 1] + px[i + 2]) / 3)
            const effAlpha = Math.round((lum * px[i + 3]) / 255)
            if (effAlpha > 12) {
              px[i] = 255
              px[i + 1] = 255
              px[i + 2] = 255
              px[i + 3] = effAlpha
            } else {
              px[i] = 0
              px[i + 1] = 0
              px[i + 2] = 0
              px[i + 3] = 0
            }
          }
          mCtx.putImageData(srcData, 0, 0)
          compositePreview()
        }
        mImg.src = existingMaskUrl
      }
    }
    img.src = imageUrl

    return () => {
      cancelled = true
    }
  }, [open, imageUrl, existingMaskUrl, initialFeather, initialGrow, initialDenoise])

  // 支持在蒙版弹窗内直接按 Ctrl/Cmd+Z 撤回上一笔涂抹
  useEffect(() => {
    if (!open) return
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey && e.key.toLowerCase() === 'z') {
        const snap = historyRef.current.pop()
        const ctx = maskCanvasRef.current?.getContext('2d')
        if (snap && ctx) {
          e.preventDefault()
          e.stopPropagation()
          ctx.putImageData(snap, 0, 0)
          compositePreview()
        }
      }
    }
    window.addEventListener('keydown', onKeyDown, true)
    return () => window.removeEventListener('keydown', onKeyDown, true)
  }, [open])

  const getCanvasPoint = (e: React.PointerEvent<HTMLCanvasElement>) => {
    const disp = displayCanvasRef.current
    if (!disp) return { x: 0, y: 0 }
    const rect = disp.getBoundingClientRect()
    return {
      x: (e.clientX - rect.left) * (disp.width / Math.max(1, rect.width)),
      y: (e.clientY - rect.top) * (disp.height / Math.max(1, rect.height))
    }
  }

  const pushHistory = () => {
    const mask = maskCanvasRef.current
    const ctx = mask?.getContext('2d', { willReadFrequently: true })
    if (!mask || !ctx) return
    historyRef.current.push(ctx.getImageData(0, 0, mask.width, mask.height))
    if (historyRef.current.length > 25) historyRef.current.shift()
  }

  const drawSegment = (a: { x: number; y: number }, b: { x: number; y: number }) => {
    const mask = maskCanvasRef.current
    const ctx = mask?.getContext('2d')
    if (!ctx) return
    ctx.save()
    ctx.lineCap = 'round'
    ctx.lineJoin = 'round'
    ctx.lineWidth = brushSize
    ctx.globalCompositeOperation = tool === 'eraser' ? 'destination-out' : 'source-over'
    ctx.strokeStyle = tool === 'eraser' ? 'rgba(0,0,0,1)' : '#ffffff'
    ctx.beginPath()
    ctx.moveTo(a.x, a.y)
    ctx.lineTo(b.x, b.y)
    ctx.stroke()
    ctx.restore()
    compositePreview()
  }

  const handleSave = async () => {
    const mask = maskCanvasRef.current
    const base = baseCanvasRef.current
    if (!mask || !base) return
    setSaving(true)
    try {
      // 1. White-on-black mask PNG
      const out = document.createElement('canvas')
      out.width = mask.width
      out.height = mask.height
      const ctx = out.getContext('2d')!
      ctx.fillStyle = '#000000'
      ctx.fillRect(0, 0, out.width, out.height)
      ctx.drawImage(mask, 0, 0)

      const maskBlob = await new Promise<Blob | null>((resolve) => out.toBlob(resolve, 'image/png'))
      if (!maskBlob) throw new Error('生成蒙版 PNG 失败')
      const buf = await maskBlob.arrayBuffer()

      // 2. ComfyUI LoadImage alpha-channel PNG (painted mask area punched to alpha = 0)
      const alphaCanvas = document.createElement('canvas')
      alphaCanvas.width = base.width
      alphaCanvas.height = base.height
      const aCtx = alphaCanvas.getContext('2d')!
      aCtx.drawImage(base, 0, 0)
      aCtx.globalCompositeOperation = 'destination-out'
      aCtx.drawImage(mask, 0, 0)

      const comfyAlphaBlob = await new Promise<Blob | null>((resolve) =>
        alphaCanvas.toBlob(resolve, 'image/png')
      )
      if (!comfyAlphaBlob) throw new Error('生成透明通道蒙版 PNG 失败')

      await onSave({
        pngBytes: Array.from(new Uint8Array(buf)),
        maskBlob,
        comfyAlphaBlob,
        feather,
        grow,
        denoise
      })
      onClose()
    } finally {
      setSaving(false)
    }
  }

  return (
    <Dialog open={open} onOpenChange={(v) => !v && onClose()}>
      <DialogContent className="flex h-[88vh] max-w-5xl flex-col gap-3.5 p-5">
        <DialogHeader className="flex-row items-center justify-between pr-9">
          <div className="flex items-center gap-2.5">
            <DialogTitle>{title}</DialogTitle>
            {imgSize.w > 0 && (
              <Badge variant="secondary" className="font-mono">
                {imgSize.w}×{imgSize.h}
              </Badge>
            )}
            <DialogDescription className="sr-only">涂抹需要局部修改的区域</DialogDescription>
          </div>
          <div className="flex items-center gap-2">
            <Button
              variant="secondary"
              size="sm"
              onClick={() => {
                const snap = historyRef.current.pop()
                const ctx = maskCanvasRef.current?.getContext('2d')
                if (snap && ctx) {
                  ctx.putImageData(snap, 0, 0)
                  compositePreview()
                }
              }}
            >
              <RotateCcw />
              撤销
            </Button>
            <Button
              variant="secondary"
              size="sm"
              onClick={() => {
                const mask = maskCanvasRef.current
                const ctx = mask?.getContext('2d')
                if (!mask || !ctx) return
                pushHistory()
                ctx.clearRect(0, 0, mask.width, mask.height)
                compositePreview()
              }}
            >
              <Trash2 />
              清空
            </Button>
          </div>
        </DialogHeader>

        <div className="checker-bg flex min-h-0 flex-1 items-center justify-center overflow-hidden rounded-xl border border-[var(--studio-border)] p-4">
          <canvas
            ref={displayCanvasRef}
            onPointerDown={(e) => {
              e.currentTarget.setPointerCapture(e.pointerId)
              pushHistory()
              drawingRef.current = true
              const pt = getCanvasPoint(e)
              lastPtRef.current = pt
              drawSegment(pt, { x: pt.x + 0.1, y: pt.y + 0.1 })
            }}
            onPointerMove={(e) => {
              if (!drawingRef.current || !lastPtRef.current) return
              const pt = getCanvasPoint(e)
              drawSegment(lastPtRef.current, pt)
              lastPtRef.current = pt
            }}
            onPointerUp={() => {
              drawingRef.current = false
              lastPtRef.current = null
            }}
            className="max-h-full max-w-full cursor-crosshair rounded-lg object-contain shadow-xl"
          />
        </div>

        <div className="flex flex-wrap items-center justify-between gap-4 rounded-xl border border-[var(--studio-border)] bg-[var(--studio-surface-2)]/50 px-4 py-3 text-[13px]">
          <div className="flex items-center gap-2.5">
            <Button variant={tool === 'brush' ? 'destructive' : 'secondary'} size="sm" onClick={() => setTool('brush')}>
              <Brush />
              涂抹重绘区
            </Button>
            <Button variant={tool === 'eraser' ? 'default' : 'secondary'} size="sm" onClick={() => setTool('eraser')}>
              <Eraser />
              橡皮擦
            </Button>

            <div className="ml-2 flex items-center gap-2">
              <span className="text-muted-foreground">笔刷</span>
              <Slider
                min={8}
                max={160}
                step={2}
                value={[brushSize]}
                onValueChange={([v]) => setBrushSize(v)}
                className="w-26"
              />
              <span className="w-8 font-mono tabular-nums text-muted-foreground">{brushSize}</span>
            </div>
          </div>

          <div className="flex flex-wrap items-center gap-4">
            {showParams && (
              <>
                <div className="flex items-center gap-2">
                  <span className="text-muted-foreground">羽化</span>
                  <Slider min={0} max={64} value={[feather]} onValueChange={([v]) => setFeather(v)} className="w-22" />
                  <span className="w-6 font-mono tabular-nums text-muted-foreground">{feather}</span>
                </div>
                <div className="flex items-center gap-2">
                  <span className="text-muted-foreground">外扩</span>
                  <Slider min={0} max={32} value={[grow]} onValueChange={([v]) => setGrow(v)} className="w-18" />
                  <span className="w-6 font-mono tabular-nums text-muted-foreground">{grow}</span>
                </div>
                <div className="flex items-center gap-2">
                  <span className="text-muted-foreground">幅度</span>
                  <Slider
                    min={0.2}
                    max={1}
                    step={0.05}
                    value={[denoise]}
                    onValueChange={([v]) => setDenoise(v)}
                    className="w-22"
                  />
                  <span className="w-8 font-mono tabular-nums text-muted-foreground">{denoise.toFixed(2)}</span>
                </div>
              </>
            )}

            <Button size="pill" disabled={saving} onClick={handleSave}>
              <Check />
              {saving ? '保存中…' : '应用蒙版'}
            </Button>
          </div>
        </div>
      </DialogContent>
    </Dialog>
  )
}
