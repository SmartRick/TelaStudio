import React, { useMemo, useState } from 'react'
import { AlertTriangle, CheckCircle2, Download, Film, FolderOpen, Loader2, Play } from 'lucide-react'
import { openMediaLightbox } from '@pixlab-studio/studio'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle
} from '@/components/ui/dialog'
import { Button } from '@/components/ui/button'
import { Badge } from '@/components/ui/badge'
import { Switch } from '@/components/ui/primitives'
import {
  buildMediaUrlFromExportPath,
  isTauriRuntime,
  telaApi,
  triggerBrowserDownload
} from '@/shared/lib/telaBridge'
import { computeCanvasDimensions, getActiveShotTake } from '@/shared/lib/directorHelpers'
import { useStudioStore } from '@/stores/useStudioStore'
import { cn } from '@/lib/utils'

interface Props {
  open: boolean
  onOpenChange: (open: boolean) => void
}

type ScaleMode = 'native' | 'canvas' | '1080p' | '2x'

export const ExportMovieDialog: React.FC<Props> = ({ open, onOpenChange }) => {
  const project = useStudioStore((s) => s.activeProject)
  const paths = useStudioStore((s) => s.paths)
  const pushToast = useStudioStore((s) => s.pushToast)
  const isDesktop = isTauriRuntime()

  const [scaleMode, setScaleMode] = useState<ScaleMode>('native')
  const [keepAudio, setKeepAudio] = useState(true)
  const [exporting, setExporting] = useState(false)
  const [exportedPath, setExportedPath] = useState<string | null>(null)

  const stats = useMemo(() => {
    if (!project) return null
    const rendered: Array<{ title: string; dur: number; w: number; h: number }> = []
    let skipped = 0
    let maxW = 0
    let maxH = 0
    for (const s of project.shots) {
      const t = getActiveShotTake(s)
      if (t) {
        const w = t.width || 0
        const h = t.height || 0
        if (w * h > maxW * maxH) {
          maxW = w
          maxH = h
        }
        rendered.push({
          title: s.title,
          dur: t.durationSec || s.durationSec,
          w,
          h
        })
      } else {
        skipped += 1
      }
    }
    const base = computeCanvasDimensions(
      project.canvas.aspectRatio,
      project.canvas.megapixels,
      project.canvas.customWidth,
      project.canvas.customHeight
    )
    const ratio = base.width / Math.max(1, base.height)
    const dims1080 =
      ratio >= 1
        ? { w: Math.round((1080 * ratio) / 2) * 2, h: 1080 }
        : { w: 1080, h: Math.round(1080 / ratio / 2) * 2 }

    const tracks = project.audioTracks || []
    const anySolo = tracks.some((t) => t.solo)
    const activeAudioClips = tracks
      .filter((t) => !t.muted && (!anySolo || t.solo))
      .reduce((acc, t) => acc + t.clips.filter((c) => !c.muted).length, 0)

    return {
      rendered,
      skipped,
      activeAudioClips,
      totalDur: rendered.reduce((acc, x) => acc + x.dur, 0),
      base,
      nativeDims: maxW >= 256 && maxH >= 256 ? { w: maxW, h: maxH } : { w: base.width, h: base.height },
      dims1080,
      dims2x: { w: Math.min(3840, base.width * 2), h: Math.min(2160, base.height * 2) }
    }
  }, [project])

  if (!project || !stats) return null

  const scaleOptions: Array<{ key: ScaleMode; title: string; res: string; desc: string }> = [
    {
      key: 'native',
      title: '保持成片最高清晰度',
      res: `${stats.nativeDims.w}×${stats.nativeDims.h}`,
      desc: '自动匹配已超清或原始成片最高分辨率'
    },
    {
      key: '1080p',
      title: '1080p 全高清',
      res: `${stats.dims1080.w}×${stats.dims1080.h}`,
      desc: '适合 B站 / 抖音 / YouTube 标准发布'
    },
    {
      key: '2x',
      title: '2x 超清导出',
      res: `${stats.dims2x.w}×${stats.dims2x.h}`,
      desc: '双倍画布尺寸封装，保留更多细节'
    },
    {
      key: 'canvas',
      title: '匹配工程画布',
      res: `${stats.base.width}×${stats.base.height}`,
      desc: '按当前工程画布规格轻量快速导出'
    }
  ]

  const handleStartExport = async () => {
    const targetPath = await telaApi.pickExportMoviePath(project.title || 'TELA成片')
    if (!targetPath) return
    setExporting(true)
    setExportedPath(null)
    try {
      const saved = await telaApi.exportProjectMovie(project.id, targetPath, scaleMode, !keepAudio)
      setExportedPath(saved)
      pushToast('success', '完整影片已合并导出')
    } catch (err) {
      pushToast('error', String(err))
    } finally {
      setExporting(false)
    }
  }

  return (
    <Dialog
      open={open}
      onOpenChange={(v) => {
        if (!v) setExportedPath(null)
        onOpenChange(v)
      }}
    >
      <DialogContent className="max-w-xl">
        <DialogHeader>
          <div className="flex items-center gap-2.5">
            <DialogTitle>合并导出完整影片 (MP4)</DialogTitle>
            <Badge variant="secondary" className="font-mono tabular-nums">
              {project.canvas.fps}fps · H.264
            </Badge>
          </div>
          <DialogDescription>
            将所有已渲染分镜按时间轴顺序无缝合并，自动统一画面尺寸与立体声音轨
          </DialogDescription>
        </DialogHeader>

        <div className="flex flex-col gap-4 pt-2">
          {/* 汇总条 */}
          <div className="flex items-center justify-between rounded-xl border border-[var(--studio-border)] bg-[var(--studio-surface-2)]/55 px-4 py-3 text-sm">
            <div className="flex items-center gap-2.5">
              <Film className="size-5 text-[var(--studio-accent)]" />
              <span className="font-semibold text-foreground">
                将导出 {stats.rendered.length} / {project.shots.length} 个分镜
              </span>
            </div>
            <span className="font-mono text-xs font-semibold tabular-nums text-muted-foreground">
              总时长约 {stats.totalDur.toFixed(1)}s
            </span>
          </div>

          {stats.skipped > 0 && (
            <div className="flex items-center gap-2.5 rounded-xl border border-amber-500/30 bg-amber-500/10 px-3.5 py-2.5 text-[13px] text-amber-800 dark:text-amber-200">
              <AlertTriangle className="size-4 shrink-0" />
              <span>有 {stats.skipped} 个分镜尚未生成成片，导出时将自动跳过。</span>
            </div>
          )}

          {/* 分辨率档位 */}
          <div className="flex flex-col gap-2">
            <span className="text-sm font-semibold text-foreground">导出分辨率规格</span>
            <div className="grid grid-cols-2 gap-2.5">
              {scaleOptions.map((opt) => {
                const active = scaleMode === opt.key
                return (
                  <button
                    key={opt.key}
                    type="button"
                    onClick={() => setScaleMode(opt.key)}
                    className={cn(
                      'flex flex-col gap-1 rounded-xl border p-3 text-left transition cursor-pointer',
                      active
                        ? 'border-[var(--studio-accent)] bg-blue-500/8 ring-1 ring-blue-500/20'
                        : 'border-[var(--studio-border)] bg-[var(--studio-surface-2)]/45 hover:bg-[var(--studio-surface-2)]'
                    )}
                  >
                    <div className="flex items-center justify-between gap-2">
                      <span className="text-sm font-semibold text-foreground">{opt.title}</span>
                      <span className="font-mono text-xs text-muted-foreground tabular-nums">{opt.res}</span>
                    </div>
                    <span className="text-xs text-muted-foreground">{opt.desc}</span>
                  </button>
                )
              })}
            </div>
          </div>

          {/* 音频开关 */}
          <div className="flex items-center justify-between rounded-xl border border-[var(--studio-border)] bg-[var(--studio-surface-2)]/45 px-4 py-3 text-sm">
            <div>
              <div className="font-medium text-foreground">
                保留并混音立体声音轨 (AAC 192k)
              </div>
              <div className="text-xs text-muted-foreground mt-0.5">
                {stats.activeAudioClips > 0
                  ? `将同步混入时间轴上 ${stats.activeAudioClips} 段独立音频（音效 / 旁白 / 音乐）${project.videoTrackMuted ? '，主视频原声已静音' : ''}`
                  : project.videoTrackMuted
                    ? '主视频音轨当前已静音，无额外独立音轨'
                    : '无音轨分镜自动补齐静音过渡，关闭则输出纯画面 MP4'}
              </div>
            </div>
            <Switch checked={keepAudio} onCheckedChange={setKeepAudio} />
          </div>

          {/* 导出完成结果卡 */}
          {exportedPath && (
            <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-emerald-500/35 bg-emerald-500/10 p-3.5">
              <div className="flex items-center gap-2.5 min-w-0 flex-1">
                <CheckCircle2 className="size-5 shrink-0 text-emerald-600 dark:text-emerald-400" />
                <div className="min-w-0">
                  <div className="text-sm font-semibold text-foreground">成片导出成功</div>
                  <div className="truncate font-mono text-xs text-muted-foreground">{exportedPath}</div>
                </div>
              </div>
              <div className="flex items-center gap-2 shrink-0">
                {isDesktop ? (
                  <>
                    <Button size="sm" variant="secondary" onClick={() => void telaApi.openLocalPath(exportedPath)}>
                      <Play className="fill-current" />
                      立即播放
                    </Button>
                    <Button size="sm" variant="secondary" onClick={() => void telaApi.revealLocalPath(exportedPath)}>
                      <FolderOpen />
                      打开目录
                    </Button>
                  </>
                ) : (
                  <>
                    {buildMediaUrlFromExportPath(exportedPath, paths?.rootDir) && (
                      <Button
                        size="sm"
                        variant="secondary"
                        onClick={() => {
                          const url = buildMediaUrlFromExportPath(exportedPath, paths?.rootDir)
                          if (url) {
                            openMediaLightbox({
                              url,
                              kind: 'video',
                              title: `${project.title} · 导出成片`
                            })
                          }
                        }}
                      >
                        <Play className="fill-current" />
                        在线预览
                      </Button>
                    )}
                    <Button
                      size="sm"
                      variant="secondary"
                      onClick={() => triggerBrowserDownload(exportedPath)}
                    >
                      <Download />
                      下载 MP4
                    </Button>
                  </>
                )}
              </div>
            </div>
          )}
        </div>

        <DialogFooter>
          <Button variant="secondary" onClick={() => onOpenChange(false)}>
            关闭
          </Button>
          <Button
            size="default"
            disabled={exporting || stats.rendered.length === 0}
            onClick={() => void handleStartExport()}
          >
            {exporting ? <Loader2 className="animate-spin" /> : <Film />}
            {exporting ? '正在合成 MP4…' : isDesktop ? '选择路径并导出' : '合并并下载 MP4'}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
