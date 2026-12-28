import React, { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import {
  IconAlertTriangle,
  IconArrowUpRight,
  IconCheck,
  IconChevronLeft,
  IconChevronRight,
  IconClock,
  IconColumns,
  IconCopy,
  IconDownload,
  IconExternalLink,
  IconFolderOpen,
  IconHistory,
  IconLoader2,
  IconMovie,
  IconMusic,
  IconPhoto,
  IconPlayerPlay,
  IconRefresh,
  IconSearch,
  IconSparkles,
  IconTrash,
  IconVideo,
  IconWand,
  IconX
} from '@tabler/icons-react'
import { Button } from '@/components/ui/button'
import { Badge } from '@/components/ui/badge'
import { Input } from '@/components/ui/input'
import { Card, CardContent } from '@/components/ui/card'
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
  Tabs,
  TabsList,
  TabsTrigger
} from '@/components/ui/controls'
import { Dialog, DialogContent, DialogHeader, DialogTitle } from '@/components/ui/dialog'
import { BeforeAfterSlider } from '@/components/studio/BeforeAfterSlider'
import { MediaZoomViewer } from '@/components/studio/MediaZoomViewer'
import { openMediaLightbox, StudioImage } from '@pixlab-studio/studio'
import {
  buildMediaUrl,
  buildThumbUrl,
  buildVideoPreviewUrl,
  copyTextToClipboard,
  isTauriRuntime,
  needsBrowserCompatVideo,
  telaApi
} from '@/shared/lib/telaBridge'
import { parseStudioRoute, syncStudioUrl } from '@/shared/lib/studioRouter'
import { readLocalJson, writeLocalJson } from '@/shared/lib/studioStorage'
import { useStudioStore } from '@/stores/useStudioStore'
import type {
  DirectorQualityPreset,
  GenerationHistoryPage,
  GenerationRecord,
  QuickVideoRefMode
} from '@/shared/types/director'
import { cn } from '@/lib/utils'

function formatDateTime(ts: number): string {
  if (!ts || ts <= 0) return '—'
  const d = new Date(ts)
  const pad = (n: number) => String(n).padStart(2, '0')
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}`
}

function formatDurationMs(ms: number): string {
  if (!Number.isFinite(ms) || ms <= 0) return '—'
  const sec = ms / 1000
  if (sec < 60) return `${sec.toFixed(1)} 秒`
  const m = Math.floor(sec / 60)
  const s = (sec % 60).toFixed(1)
  return `${m} 分 ${s} 秒`
}

function formatBytes(bytes?: number | null): string {
  if (!bytes || bytes <= 0) return '—'
  if (bytes < 1024) return `${bytes} B`
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`
  if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`
}

const PRESET_LABELS: Record<string, string> = {
  turbo_draft: '极速样片',
  spectral_fast: '光谱加速',
  standard: '电影标准',
  master_vsr: '2x 超清母带',
  generate: '文生图',
  edit: '图片编辑',
  native: '原画质导出',
  canvas: '工程画幅导出',
  '1080p': '1080p 导出',
  '2x': '2x 高清导出'
}

const AUDIO_LABELS: Record<string, string> = {
  generate: 'AI 立体声',
  none: '静音',
  mute: '静音',
  forced: '保留原声',
  source: '保留原声',
  mix: '多轨混音'
}

const REF_MODE_LABELS: Record<string, string> = {
  none: '纯文生',
  keyframes: '首尾帧',
  omni: '全能参考',
  edit: '原图精修',
  refine: '二次采样细化',
  t2v: '文生视频',
  i2v: '图生视频',
  fl2v: '首尾帧过渡',
  r2v: '全能参考',
  v2v: '视频重绘',
  rv2v: '参考视频重绘'
}

function formatPreset(preset?: string | null): string {
  if (!preset) return '—'
  if (preset.startsWith('upscale:')) {
    return `超清放大 (${preset.slice(8)})`
  }
  if (preset.startsWith('refine:')) {
    return `二次采样细化 (${preset.slice(7)})`
  }
  return PRESET_LABELS[preset] || preset
}

function statusMeta(status: GenerationRecord['status']): {
  label: string
  variant: 'success' | 'destructive' | 'secondary'
} {
  if (status === 'succeeded') return { label: '成功', variant: 'success' }
  if (status === 'failed') return { label: '失败', variant: 'destructive' }
  return { label: '已取消', variant: 'secondary' }
}

const HISTORY_PREFS_KEY = 'tela-studio:history-prefs:v1'
const PAGE_SIZE_OPTIONS = [12, 24, 36, 48] as const

interface HistoryFilterPrefs {
  mediaFilter: 'all' | 'video' | 'image'
  sourceFilter: string
  statusFilter: 'all' | 'succeeded' | 'failed' | 'cancelled'
  pageSize?: number
}

function buildPaginationSlots(current: number, totalPages: number): Array<number | 'ellipsis'> {
  if (totalPages <= 7) {
    return Array.from({ length: totalPages }, (_, i) => i + 1)
  }
  const slots: Array<number | 'ellipsis'> = [1]
  const start = Math.max(2, current - 1)
  const end = Math.min(totalPages - 1, current + 1)
  if (start > 2) slots.push('ellipsis')
  for (let p = start; p <= end; p++) slots.push(p)
  if (end < totalPages - 1) slots.push('ellipsis')
  slots.push(totalPages)
  return slots
}

export const GenerationHistoryView: React.FC = () => {
  const historyRevision = useStudioStore((s) => s.historyRevision)
  const openProject = useStudioStore((s) => s.openProject)
  const applyQuickPrefill = useStudioStore((s) => s.applyQuickPrefill)
  const pushToast = useStudioStore((s) => s.pushToast)

  const initialPrefs = useMemo(
    () =>
      readLocalJson<HistoryFilterPrefs>(HISTORY_PREFS_KEY, {
        mediaFilter: 'all',
        sourceFilter: 'all',
        statusFilter: 'all',
        pageSize: 24
      }),
    []
  )
  const initialRoute = useMemo(() => parseStudioRoute(), [])
  const initialPage =
    initialRoute.viewMode === 'home' &&
    initialRoute.homeSection === 'history' &&
    initialRoute.historyPage
      ? initialRoute.historyPage
      : 1

  const [mediaFilter, setMediaFilter] = useState<'all' | 'video' | 'image'>(initialPrefs.mediaFilter)
  const [sourceFilter, setSourceFilter] = useState<string>(initialPrefs.sourceFilter)
  const [statusFilter, setStatusFilter] = useState<'all' | 'succeeded' | 'failed' | 'cancelled'>(
    initialPrefs.statusFilter
  )
  const [pageSize, setPageSize] = useState<number>(
    PAGE_SIZE_OPTIONS.includes(initialPrefs.pageSize as (typeof PAGE_SIZE_OPTIONS)[number])
      ? (initialPrefs.pageSize as number)
      : 24
  )
  const [currentPage, setCurrentPage] = useState<number>(initialPage)
  const [search, setSearch] = useState('')
  const scrollContainerRef = useRef<HTMLDivElement | null>(null)
  const filterKeyRef = useRef(`${initialPrefs.mediaFilter}|${initialPrefs.sourceFilter}|${initialPrefs.statusFilter}||${initialPrefs.pageSize ?? 24}`)

  useEffect(() => {
    writeLocalJson(HISTORY_PREFS_KEY, { mediaFilter, sourceFilter, statusFilter, pageSize })
  }, [mediaFilter, sourceFilter, statusFilter, pageSize])

  useEffect(() => {
    const nextKey = `${mediaFilter}|${sourceFilter}|${statusFilter}|${search.trim()}|${pageSize}`
    if (filterKeyRef.current !== nextKey) {
      filterKeyRef.current = nextKey
      setCurrentPage(1)
    }
  }, [mediaFilter, sourceFilter, statusFilter, search, pageSize])

  useEffect(() => {
    syncStudioUrl(
      {
        viewMode: 'home',
        homeSection: 'history',
        historyPage: currentPage > 1 ? currentPage : undefined
      },
      'replace'
    )
  }, [currentPage])

  const [page, setPage] = useState<GenerationHistoryPage | null>(null)
  const [loading, setLoading] = useState(true)
  const [selected, setSelected] = useState<GenerationRecord | null>(null)
  const [compareOn, setCompareOn] = useState(false)
  const [copiedKey, setCopiedKey] = useState<string | null>(null)
  const [busyDelete, setBusyDelete] = useState(false)
  const [actionBarEl, setActionBarEl] = useState<HTMLDivElement | null>(null)

  useEffect(() => {
    if (!actionBarEl) return
    const onWheel = (e: WheelEvent) => {
      if (actionBarEl.scrollWidth <= actionBarEl.clientWidth) return
      const delta = Math.abs(e.deltaX) > Math.abs(e.deltaY) ? e.deltaX : e.deltaY
      if (delta === 0) return
      e.preventDefault()
      actionBarEl.scrollLeft += delta
    }
    actionBarEl.addEventListener('wheel', onWheel, { passive: false })
    return () => actionBarEl.removeEventListener('wheel', onWheel)
  }, [actionBarEl])

  const fetchList = useCallback(async () => {
    setLoading(true)
    try {
      const offset = Math.max(0, (currentPage - 1) * pageSize)
      const res = await telaApi.listGenerationHistory({
        mediaKind: mediaFilter,
        source: sourceFilter,
        status: statusFilter,
        search: search.trim() || undefined,
        limit: pageSize,
        offset
      })
      const maxPage = Math.max(1, Math.ceil(res.total / pageSize))
      if (currentPage > maxPage) {
        setCurrentPage(maxPage)
        return
      }
      setPage(res)
      setSelected((cur) => {
        if (!cur) return null
        return res.items.find((x) => x.id === cur.id) ?? cur
      })
    } catch (err) {
      pushToast('error', `加载生成历史失败：${String(err)}`)
    } finally {
      setLoading(false)
    }
  }, [mediaFilter, sourceFilter, statusFilter, search, pageSize, currentPage, pushToast])

  const totalPages = useMemo(
    () => Math.max(1, Math.ceil((page?.total ?? 0) / pageSize)),
    [page?.total, pageSize]
  )

  const goToPage = (next: number) => {
    const clamped = Math.max(1, Math.min(totalPages, next))
    if (clamped === currentPage) return
    setCurrentPage(clamped)
    scrollContainerRef.current?.scrollTo({ top: 0, behavior: 'smooth' })
  }

  useEffect(() => {
    const t = setTimeout(() => {
      void fetchList()
    }, 120)
    return () => clearTimeout(t)
  }, [fetchList, historyRevision])

  useEffect(() => {
    setCompareOn(false)
  }, [selected?.id])

  const handleCopy = (key: string, text: string) => {
    if (!text) return
    void copyTextToClipboard(text).then((ok) => {
      if (!ok) {
        pushToast('error', '复制失败，请手动选中复制')
        return
      }
      setCopiedKey(key)
      pushToast('success', '已复制到剪贴板')
      setTimeout(() => {
        setCopiedKey((cur) => (cur === key ? null : cur))
      }, 1400)
    })
  }

  const handleDelete = async (rec: GenerationRecord, deleteFile: boolean) => {
    setBusyDelete(true)
    try {
      await telaApi.deleteGenerationRecord(rec.id, deleteFile)
      if (selected?.id === rec.id) setSelected(null)
      await fetchList()
      pushToast('info', deleteFile ? '已删除历史记录与本地文件' : '已移除该条历史记录')
    } catch (err) {
      pushToast('error', String(err))
    } finally {
      setBusyDelete(false)
    }
  }

  const handleClearFailed = async () => {
    try {
      const count = await telaApi.clearFailedGenerationRecords()
      if (count > 0) {
        await fetchList()
        pushToast('success', `已清理 ${count} 条失败/取消记录`)
      } else {
        pushToast('info', '没有可清理的失败记录')
      }
    } catch (err) {
      pushToast('error', String(err))
    }
  }

  const handleRevealOutput = async (rec: GenerationRecord) => {
    try {
      if (rec.outputRelPath) {
        await telaApi.revealProjectFile(rec.outputRelPath)
      } else if (rec.outputAbsPath) {
        await telaApi.revealLocalPath(rec.outputAbsPath)
      } else {
        pushToast('info', '该记录没有关联的输出文件')
      }
    } catch (err) {
      pushToast('error', String(err))
    }
  }

  const handleReuseInQuick = (rec: GenerationRecord) => {
    const extra = rec.extraParams || {}
    if (rec.taskKind === 'upscale') {
      const upRaw =
        rec.upscaler ||
        (typeof extra.upscaler === 'string' ? extra.upscaler : undefined) ||
        (rec.preset?.startsWith('upscale:') ? rec.preset.slice(8) : undefined)
      const validUp =
        upRaw === 'relayvsr' ||
        upRaw === 'relayvsr-x4' ||
        upRaw === 'seedvr2' ||
        upRaw === 'seedvr2-7b' ||
        upRaw === 'taomate_refvsr'
          ? upRaw
          : undefined
      applyQuickPrefill({
        tab: 'upscale',
        upscaleSourcePath: rec.sourceRelPath || rec.outputRelPath || null,
        upscaler: validUp,
        upscalePrompt: typeof extra.upscalePrompt === 'string' ? extra.upscalePrompt : null,
        upscaleDenoise: typeof extra.upscaleDenoise === 'number' ? extra.upscaleDenoise : null
      })
      setSelected(null)
      return
    }
    if (rec.mediaKind === 'image') {
      const mpRaw = typeof extra.megapixels === 'number' ? extra.megapixels : 1.0
      const rawModel =
        (typeof extra.imageModel === 'string' ? extra.imageModel : '') || rec.model || ''
      const lowModel = rawModel.toLowerCase()
      const imageModel: 'auto' | 'h3_image' | 'ideogram' =
        lowModel.includes('ideogram')
          ? 'ideogram'
          : lowModel.includes('h3_image') || lowModel.includes('h3-image')
            ? 'h3_image'
            : 'auto'
      applyQuickPrefill({
        tab: 'image',
        imageMode: rec.taskKind === 'i2i' ? 'edit' : 'generate',
        imageModel,
        prompt: rec.prompt,
        aspectRatio: rec.aspectRatio || '16:9',
        megapixels: mpRaw,
        sourceImagePath: rec.taskKind === 'i2i' ? rec.sourceRelPath || null : null,
        refImagePaths: rec.refImageRels || [],
        snapback: typeof extra.snapback === 'boolean' ? extra.snapback : null,
        secondPass: Boolean(extra.secondPass),
        secondPassScale: typeof extra.secondPassScale === 'number' ? extra.secondPassScale : undefined,
        secondPassDenoise:
          typeof extra.secondPassDenoise === 'number' ? extra.secondPassDenoise : undefined,
        secondPassSteps: typeof extra.secondPassSteps === 'number' ? extra.secondPassSteps : null,
        seed: rec.seed ?? null
      })
      setSelected(null)
      return
    }

    let refMode: QuickVideoRefMode = 'none'
    const hasOmniRefs =
      (rec.refImageRels && rec.refImageRels.length > 0) ||
      (rec.refVideoRels && rec.refVideoRels.length > 0) ||
      (rec.refAudioRels && rec.refAudioRels.length > 0)
    if (hasOmniRefs) {
      refMode = 'omni'
    } else if (rec.firstFrameRel || rec.lastFrameRel) {
      refMode = 'keyframes'
    }
    const validPreset: DirectorQualityPreset =
      rec.preset === 'turbo_draft' ||
      rec.preset === 'spectral_fast' ||
      rec.preset === 'standard' ||
      rec.preset === 'master_vsr'
        ? rec.preset
        : 'turbo_draft'
    const rawEngine = typeof extra.turboEngine === 'string' ? extra.turboEngine : 'auto'
    const turboEngine =
      rawEngine === 'anyflow2' ||
      rawEngine === 'pih3_4step' ||
      rawEngine === 'pih3_2step' ||
      rawEngine === 'fasth3'
        ? rawEngine
        : 'auto'

    applyQuickPrefill({
      tab: 'video',
      prompt: rec.prompt,
      aspectRatio: rec.aspectRatio || '16:9',
      durationSec: rec.mediaDurationSec || 5,
      preset: validPreset,
      turboEngine,
      latentUpscale: Boolean(extra.latentUpscale),
      codecOpsd: Boolean(extra.codecOpsd),
      seed: rec.seed ?? null,
      audioMode: rec.audioMode === 'none' || rec.audioMode === 'mute' ? 'mute' : 'generate',
      refMode,
      firstFramePath: refMode === 'keyframes' ? rec.firstFrameRel || null : null,
      lastFramePath: refMode === 'keyframes' ? rec.lastFrameRel || null : null,
      refImagePaths: refMode === 'omni' ? rec.refImageRels : [],
      refVideoPaths: refMode === 'omni' ? rec.refVideoRels || [] : [],
      refAudioPaths: refMode === 'omni' ? rec.refAudioRels || [] : []
    })
    setSelected(null)
  }

  const detailParams = useMemo(() => {
    if (!selected) return []
    const rows: Array<{ label: string; value: string; mono?: boolean; copy?: boolean }> = []
    if (selected.model) rows.push({ label: '使用模型', value: selected.model, mono: true })
    rows.push({ label: '任务类型', value: selected.taskLabel })
    if (selected.preset) rows.push({ label: '画质/预设', value: formatPreset(selected.preset) })
    if (selected.refMode) {
      rows.push({
        label: '参考模式',
        value: REF_MODE_LABELS[selected.refMode] || selected.refMode
      })
    }
    if (selected.width && selected.height) {
      rows.push({
        label: '输出分辨率',
        value: `${selected.width} × ${selected.height}${selected.aspectRatio ? ` (${selected.aspectRatio})` : ''}`,
        mono: true
      })
    } else if (selected.aspectRatio) {
      rows.push({ label: '画幅比例', value: selected.aspectRatio, mono: true })
    }
    if (selected.mediaDurationSec) {
      rows.push({
        label: '成片时长',
        value: `${selected.mediaDurationSec.toFixed(1)} 秒${selected.frames ? ` · ${selected.frames} 帧` : ''}${selected.fps ? ` · ${selected.fps} fps` : ''}`,
        mono: true
      })
    } else if (selected.frames && selected.frames > 1) {
      rows.push({ label: '总帧数', value: `${selected.frames} 帧`, mono: true })
    }
    if (selected.sampler || selected.steps || selected.cfg !== null && selected.cfg !== undefined) {
      const parts: string[] = []
      if (selected.sampler) parts.push(selected.sampler)
      if (selected.steps) parts.push(`${selected.steps} 步`)
      if (selected.cfg !== null && selected.cfg !== undefined) {
        parts.push(`CFG ${Number(selected.cfg).toFixed(1)}`)
      }
      rows.push({ label: '采样参数', value: parts.join(' · '), mono: true })
    }
    if (selected.seed !== null && selected.seed !== undefined) {
      rows.push({ label: '随机种子', value: String(selected.seed), mono: true, copy: true })
    }
    if (selected.audioMode) {
      rows.push({
        label: '声音模式',
        value: AUDIO_LABELS[selected.audioMode] || selected.audioMode
      })
    }
    if (selected.upscaler) {
      rows.push({ label: '超清引擎', value: selected.upscaler, mono: true })
    }
    if (selected.extraParams && typeof selected.extraParams === 'object') {
      if (selected.extraParams.secondPass) {
        const sc =
          typeof selected.extraParams.secondPassScale === 'number'
            ? `${selected.extraParams.secondPassScale}x`
            : ''
        const dn =
          typeof selected.extraParams.secondPassDenoise === 'number'
            ? `denoise ${selected.extraParams.secondPassDenoise.toFixed(2)}`
            : ''
        const method =
          selected.extraParams.secondPassMethod === 'latent_upscaler'
            ? '潜空间放大'
            : '两轮精修'
        rows.push({
          label: '二次采样',
          value: [method, sc, dn].filter(Boolean).join(' · '),
          mono: true
        })
      }
      const vb = selected.extraParams.vramBudget
      const qp = selected.extraParams.quantProfile
      if (typeof vb === 'string' && vb) {
        rows.push({
          label: '显存与量化',
          value: `${vb === 'auto' ? '自动预算' : vb}${typeof qp === 'string' && qp ? ` · ${qp.toUpperCase()}` : ''}`,
          mono: true
        })
      }
    }
    if (selected.fileSizeBytes) {
      rows.push({ label: '文件大小', value: formatBytes(selected.fileSizeBytes), mono: true })
    }
    if (selected.outputRelPath || selected.outputAbsPath) {
      rows.push({
        label: '文件位置',
        value: selected.outputRelPath || selected.outputAbsPath || '',
        mono: true,
        copy: true
      })
    }
    return rows
  }, [selected])

  const detailRefMedia = useMemo(() => {
    if (!selected) return []
    const refs: Array<{ label: string; relPath: string; kind: 'image' | 'video' | 'audio' }> = []
    if (selected.firstFrameRel) {
      refs.push({ label: '首帧图', relPath: selected.firstFrameRel, kind: 'image' })
    }
    if (selected.lastFrameRel) {
      refs.push({ label: '尾帧图', relPath: selected.lastFrameRel, kind: 'image' })
    }
    selected.refImageRels.forEach((rel, i) => {
      refs.push({ label: `参考图 ${i + 1}`, relPath: rel, kind: 'image' })
    })
    ;(selected.refVideoRels || []).forEach((rel, i) => {
      refs.push({ label: `参考视频 ${i + 1}`, relPath: rel, kind: 'video' })
    })
    ;(selected.refAudioRels || []).forEach((rel, i) => {
      refs.push({ label: `参考音频 ${i + 1}`, relPath: rel, kind: 'audio' })
    })
    if (selected.sourceRelPath && selected.mediaKind === 'image') {
      refs.push({ label: '修图原图', relPath: selected.sourceRelPath, kind: 'image' })
    }
    return refs
  }, [selected])

  const canDeleteFile = Boolean(selected?.outputRelPath?.startsWith('outputs/'))

  return (
    <div className="flex min-h-0 flex-1 flex-col overflow-hidden bg-[var(--studio-bg)]">
      {/* 顶部标题与筛选栏 */}
      <div className="flex shrink-0 flex-col gap-3.5 border-b border-[var(--studio-border)] bg-[var(--studio-surface)] px-6 py-4">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="flex items-center gap-3">
            <h1 className="text-xl font-bold tracking-tight text-foreground">生成历史</h1>
            {page && (
              <div className="flex flex-wrap items-center gap-1.5">
                <Badge variant="secondary" className="font-mono tabular-nums">
                  共 {page.videoCount + page.imageCount} 条
                </Badge>
                <Badge variant="secondary" className="gap-1 font-mono tabular-nums">
                  <IconMovie className="size-3.5" />
                  {page.videoCount}
                </Badge>
                <Badge variant="secondary" className="gap-1 font-mono tabular-nums">
                  <IconPhoto className="size-3.5" />
                  {page.imageCount}
                </Badge>
                {page.failedCount > 0 && (
                  <Badge variant="destructive" className="font-mono tabular-nums">
                    失败 {page.failedCount}
                  </Badge>
                )}
              </div>
            )}
          </div>

          <div className="flex items-center gap-2">
            {page && page.failedCount > 0 && (
              <Button variant="outline" size="sm" onClick={() => void handleClearFailed()}>
                <IconTrash />
                清理失败记录
              </Button>
            )}
            <Button variant="secondary" size="sm" onClick={() => void fetchList()} disabled={loading}>
              {loading ? <IconLoader2 className="animate-spin" /> : <IconRefresh />}
              刷新
            </Button>
          </div>
        </div>

        <div className="flex flex-wrap items-center gap-2.5">
          <Tabs
            value={mediaFilter}
            onValueChange={(v) => setMediaFilter(v as 'all' | 'video' | 'image')}
          >
            <TabsList>
              <TabsTrigger value="all">全部媒介</TabsTrigger>
              <TabsTrigger value="video" className="gap-1.5">
                <IconMovie className="size-4" />
                视频
              </TabsTrigger>
              <TabsTrigger value="image" className="gap-1.5">
                <IconPhoto className="size-4" />
                图片
              </TabsTrigger>
            </TabsList>
          </Tabs>

          <Select value={sourceFilter} onValueChange={setSourceFilter}>
            <SelectTrigger className="w-36">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectGroup>
                <SelectItem value="all">全部来源</SelectItem>
                <SelectItem value="quick_lab">快速创作</SelectItem>
                <SelectItem value="director">导演台项目</SelectItem>
                <SelectItem value="director_shot">导演台分镜</SelectItem>
                <SelectItem value="director_workshop">项目工作坊</SelectItem>
                <SelectItem value="director_export">影片导出</SelectItem>
                <SelectItem value="mcp">MCP 触发</SelectItem>
              </SelectGroup>
            </SelectContent>
          </Select>

          <Select
            value={statusFilter}
            onValueChange={(v) =>
              setStatusFilter(v as 'all' | 'succeeded' | 'failed' | 'cancelled')
            }
          >
            <SelectTrigger className="w-32">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectGroup>
                <SelectItem value="all">全部状态</SelectItem>
                <SelectItem value="succeeded">生成成功</SelectItem>
                <SelectItem value="failed">生成失败</SelectItem>
                <SelectItem value="cancelled">已取消</SelectItem>
              </SelectGroup>
            </SelectContent>
          </Select>

          <div className="relative min-w-[220px] flex-1 max-w-sm">
            <IconSearch className="pointer-events-none absolute left-3 top-1/2 size-4 -translate-y-1/2 text-muted-foreground" />
            <Input
              value={search}
              onChange={(e) => setSearch(e.target.value)}
              placeholder="搜索提示词、项目名或模型…"
              className="pl-9 pr-8"
            />
            {search && (
              <button
                type="button"
                onClick={() => setSearch('')}
                className="absolute right-2.5 top-1/2 -translate-y-1/2 text-muted-foreground hover:text-foreground cursor-pointer"
              >
                <IconX className="size-3.5" />
              </button>
            )}
          </div>
        </div>
      </div>

      {/* 历史卡片网格 */}
      <div ref={scrollContainerRef} className="min-h-0 flex-1 overflow-y-auto p-6">
        {loading && !page ? (
          <div className="flex h-64 items-center justify-center gap-2.5 text-muted-foreground">
            <IconLoader2 className="size-5 animate-spin text-[var(--studio-accent)]" />
            <span className="text-sm">正在加载生成历史…</span>
          </div>
        ) : !page || page.items.length === 0 ? (
          <div className="flex h-72 flex-col items-center justify-center gap-3 rounded-2xl border border-dashed border-[var(--studio-border-strong)] bg-[var(--studio-surface)]/50 text-center px-6">
            <div className="flex size-12 items-center justify-center rounded-2xl bg-[var(--studio-surface-2)] text-muted-foreground">
              <IconHistory className="size-6" />
            </div>
            <div className="text-base font-semibold text-foreground">暂无匹配的生成记录</div>
            <div className="text-sm text-muted-foreground">
              在「快速创作」、导演台项目或 MCP 触发的每一张图片与每一段视频都会自动记录在这里
            </div>
          </div>
        ) : (
          <div className="grid grid-cols-[repeat(auto-fill,minmax(265px,1fr))] gap-4">
            {page.items.map((rec) => {
              const sm = statusMeta(rec.status)
              const thumbUrl =
                rec.status === 'succeeded'
                  ? buildThumbUrl(rec.outputRelPath, rec.thumbRelPath, 480)
                  : ''
              const origImageUrl =
                rec.status === 'succeeded' && rec.mediaKind === 'image'
                  ? buildMediaUrl(rec.outputRelPath)
                  : ''

              return (
                <button
                  key={rec.id}
                  type="button"
                  onClick={() => setSelected(rec)}
                  className="group flex flex-col overflow-hidden rounded-2xl border border-[var(--studio-border)] bg-[var(--studio-surface)] text-left transition hover:border-[var(--studio-accent)]/60 hover:shadow-md cursor-pointer"
                >
                  {/* 顶部缩略图区（优先加载轻量缩略图，失败显示清晰兜底态） */}
                  <div className="relative aspect-[16/10] w-full overflow-hidden bg-[var(--studio-surface-2)]">
                    {rec.status === 'succeeded' && thumbUrl ? (
                      <StudioImage
                        src={thumbUrl}
                        fallbackSrc={origImageUrl || null}
                        fallbackLabel={rec.mediaKind === 'video' ? '封面加载失败' : '缩略图加载失败'}
                        alt={rec.prompt || rec.taskLabel}
                        loading="lazy"
                        decoding="async"
                        draggable={false}
                        className="size-full object-cover transition-transform duration-300 group-hover:scale-[1.03]"
                      />
                    ) : (
                      <div className="flex size-full flex-col items-center justify-center gap-2 p-4 text-center text-muted-foreground">
                        {rec.status === 'failed' ? (
                          <IconAlertTriangle className="size-7 text-rose-500" />
                        ) : rec.mediaKind === 'image' ? (
                          <IconPhoto className="size-7 opacity-60" />
                        ) : (
                          <IconMovie className="size-7 opacity-60" />
                        )}
                        <span className="line-clamp-2 text-xs">
                          {rec.error || (rec.status === 'cancelled' ? '任务已停止' : '无预览图')}
                        </span>
                      </div>
                    )}

                    {/* 左上角媒介与模式 */}
                    <div className="absolute left-2.5 top-2.5 flex items-center gap-1.5">
                      <span className="inline-flex items-center gap-1 rounded-md bg-black/70 px-2 py-0.5 text-[11px] font-semibold text-white backdrop-blur-xs">
                        {rec.mediaKind === 'video' ? (
                          <IconMovie className="size-3" />
                        ) : (
                          <IconPhoto className="size-3" />
                        )}
                        {rec.taskLabel}
                      </span>
                    </div>

                    {/* 右上角状态与耗时 */}
                    <div className="absolute right-2.5 top-2.5 flex items-center gap-1.5">
                      {rec.status !== 'succeeded' ? (
                        <Badge variant={sm.variant}>{sm.label}</Badge>
                      ) : rec.durationMs > 0 ? (
                        <span className="inline-flex items-center gap-1 rounded-md bg-black/70 px-2 py-0.5 font-mono text-[11px] font-medium tabular-nums text-white backdrop-blur-xs">
                          <IconClock className="size-3" />
                          {formatDurationMs(rec.durationMs)}
                        </span>
                      ) : null}
                    </div>

                    {/* 视频居中播放角标 */}
                    {rec.mediaKind === 'video' && rec.status === 'succeeded' && (
                      <div className="pointer-events-none absolute inset-0 flex items-center justify-center opacity-0 transition-opacity group-hover:opacity-100">
                        <div className="flex size-11 items-center justify-center rounded-full bg-black/65 text-white backdrop-blur-xs">
                          <IconPlayerPlay className="size-5 translate-x-0.5" />
                        </div>
                      </div>
                    )}

                    {/* 底部尺寸角标 */}
                    {rec.width && rec.height && (
                      <span className="absolute bottom-2 right-2 rounded bg-black/65 px-1.5 py-0.5 font-mono text-[10px] tabular-nums text-white/90">
                        {rec.width}×{rec.height}
                      </span>
                    )}
                  </div>

                  {/* 卡片信息体 */}
                  <div className="flex flex-1 flex-col justify-between gap-2.5 p-3.5">
                    <div className="line-clamp-2 text-[13.5px] font-medium leading-snug text-foreground">
                      {rec.prompt || '（无提示词描述）'}
                    </div>

                    <div className="flex flex-col gap-1.5 pt-1 text-xs text-muted-foreground">
                      <div className="flex items-center justify-between gap-2">
                        <span className="truncate font-medium text-foreground/80">
                          {rec.projectTitle
                            ? `${rec.sourceLabel} · ${rec.projectTitle}`
                            : rec.sourceLabel}
                        </span>
                        {rec.model && (
                          <span className="max-w-[130px] truncate font-mono text-[11px] opacity-80">
                            {rec.model.replace(/\.safetensors$/i, '')}
                          </span>
                        )}
                      </div>
                      <div className="flex items-center justify-between gap-2 font-mono text-[11px] tabular-nums">
                        <span>{formatDateTime(rec.submittedAt)}</span>
                        <span>耗时 {formatDurationMs(rec.durationMs)}</span>
                      </div>
                    </div>
                  </div>
                </button>
              )
            })}
          </div>
        )}
      </div>

      {/* 底部分页栏 */}
      {page && page.total > 0 && (
        <div className="flex shrink-0 flex-wrap items-center justify-between gap-3 border-t border-[var(--studio-border)] bg-[var(--studio-surface)] px-6 py-2.5 text-xs">
          <div className="flex items-center gap-3 text-muted-foreground tabular-nums">
            <span>
              第{' '}
              <strong className="font-semibold text-foreground">
                {(currentPage - 1) * pageSize + 1}–{Math.min(currentPage * pageSize, page.total)}
              </strong>{' '}
              条 / 共 <strong className="font-semibold text-foreground">{page.total}</strong> 条
            </span>
            <Select
              value={String(pageSize)}
              onValueChange={(v) => {
                const nextSize = Number(v)
                if (Number.isInteger(nextSize) && nextSize > 0) setPageSize(nextSize)
              }}
            >
              <SelectTrigger className="h-7.5 w-[92px] text-xs">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectGroup>
                  {PAGE_SIZE_OPTIONS.map((sz) => (
                    <SelectItem key={sz} value={String(sz)}>
                      {sz} 条/页
                    </SelectItem>
                  ))}
                </SelectGroup>
              </SelectContent>
            </Select>
          </div>

          {totalPages > 1 && (
            <div className="flex items-center gap-1">
              <Button
                variant="outline"
                size="xs"
                disabled={currentPage <= 1 || loading}
                onClick={() => goToPage(currentPage - 1)}
                className="h-7.5 px-2"
              >
                <IconChevronLeft className="size-3.5" />
                上一页
              </Button>

              {buildPaginationSlots(currentPage, totalPages).map((slot, idx) =>
                slot === 'ellipsis' ? (
                  <span
                    key={`el-${idx}`}
                    className="px-1.5 text-muted-foreground select-none"
                  >
                    …
                  </span>
                ) : (
                  <button
                    key={slot}
                    type="button"
                    disabled={loading}
                    onClick={() => goToPage(slot)}
                    className={cn(
                      'flex h-7.5 min-w-7.5 items-center justify-center rounded-lg px-2 font-mono text-xs font-semibold tabular-nums transition cursor-pointer disabled:opacity-50',
                      slot === currentPage
                        ? 'bg-[var(--studio-primary)] text-[var(--studio-primary-ink)] shadow-xs'
                        : 'text-muted-foreground hover:bg-[var(--studio-surface-2)] hover:text-foreground'
                    )}
                  >
                    {slot}
                  </button>
                )
              )}

              <Button
                variant="outline"
                size="xs"
                disabled={currentPage >= totalPages || loading}
                onClick={() => goToPage(currentPage + 1)}
                className="h-7.5 px-2"
              >
                下一页
                <IconChevronRight className="size-3.5" />
              </Button>
            </div>
          )}
        </div>
      )}

      {/* 详情弹窗：左侧媒体预览 + 右侧时间/耗时/提示词/参考素材/完整参数 */}
      <Dialog open={Boolean(selected)} onOpenChange={(open) => !open && setSelected(null)}>
        <DialogContent className="flex max-h-[88vh] w-[96vw] max-w-5xl flex-col gap-0 overflow-hidden p-0">
          <DialogHeader className="shrink-0 border-b border-[var(--studio-border)] px-5 py-3.5 pr-12">
            <div className="flex flex-wrap items-center gap-2">
              <DialogTitle className="text-base font-bold">
                {selected ? `${selected.taskLabel} · 生成详情` : '生成详情'}
              </DialogTitle>
              {selected && (
                <>
                  <Badge variant={statusMeta(selected.status).variant}>
                    {statusMeta(selected.status).label}
                  </Badge>
                  <Badge variant="secondary">{selected.sourceLabel}</Badge>
                  {selected.projectTitle && (
                    <Badge variant="outline">
                      {selected.projectTitle}
                      {selected.shotTitle ? ` / ${selected.shotTitle}` : ''}
                    </Badge>
                  )}
                </>
              )}
            </div>
          </DialogHeader>

          {selected && (
            <div className="grid min-h-0 flex-1 grid-cols-1 overflow-hidden lg:grid-cols-[minmax(0,1.15fr)_minmax(340px,0.85fr)]">
              {/* 左侧：媒体预览与快捷操作 */}
              <div className="flex min-h-0 min-w-0 flex-col border-b border-[var(--studio-border)] bg-[var(--studio-bg)] lg:border-b-0 lg:border-r">
                <div className="relative flex min-h-[260px] flex-1 items-center justify-center overflow-hidden bg-[var(--studio-stage)] p-2">
                  {selected.status === 'succeeded' && selected.outputRelPath ? (
                    compareOn && selected.sourceRelPath ? (
                      <div className="size-full">
                        <BeforeAfterSlider
                          kind={selected.mediaKind}
                          leftUrl={
                            selected.mediaKind === 'video'
                              ? buildVideoPreviewUrl(selected.sourceRelPath)
                              : buildMediaUrl(selected.sourceRelPath)
                          }
                          rightUrl={
                            selected.mediaKind === 'video'
                              ? buildVideoPreviewUrl(
                                  selected.outputRelPath,
                                  selected.width,
                                  selected.height
                                )
                              : buildMediaUrl(selected.outputRelPath)
                          }
                          leftLabel="原素材"
                          rightLabel="生成结果"
                        />
                      </div>
                    ) : selected.mediaKind === 'video' ? (
                      <MediaZoomViewer
                        key={selected.outputRelPath}
                        kind="video"
                        src={buildVideoPreviewUrl(
                          selected.outputRelPath,
                          selected.width,
                          selected.height
                        )}
                        alt={selected.prompt}
                        compatHint={
                          needsBrowserCompatVideo(selected.width, selected.height)
                            ? `兼容预览 · 下载为原画 ${selected.width}×${selected.height}`
                            : null
                        }
                      />
                    ) : (
                      <MediaZoomViewer
                        kind="image"
                        src={buildMediaUrl(selected.outputRelPath)}
                        alt={selected.prompt}
                        onOpenLightbox={() =>
                          openMediaLightbox({
                            url: buildMediaUrl(selected.outputRelPath!),
                            kind: 'image',
                            title: selected.prompt || selected.taskLabel
                          })
                        }
                      />
                    )
                  ) : (
                    <div className="flex flex-col items-center gap-2.5 p-6 text-center text-zinc-400">
                      <IconAlertTriangle className="size-9 text-rose-400" />
                      <div className="text-sm font-medium text-zinc-200">
                        {selected.status === 'failed'
                          ? '本次任务生成失败'
                          : selected.status === 'cancelled'
                            ? '本次任务已手动停止'
                            : '输出文件不可用'}
                      </div>
                      {selected.error && (
                        <div className="allow-select max-w-md text-xs leading-relaxed text-rose-300">
                          {selected.error}
                        </div>
                      )}
                    </div>
                  )}
                </div>

                {/* 底部快捷操作栏（单行展示，超出时支持鼠标滚轮横向滚动） */}
                <div
                  ref={setActionBarEl}
                  className="flex min-w-0 shrink-0 items-center overflow-x-auto overflow-y-hidden border-t border-[var(--studio-border)] bg-[var(--studio-surface)] px-4 py-3 [scrollbar-width:none] [&::-webkit-scrollbar]:hidden"
                >
                  <div className="flex min-w-max flex-1 flex-nowrap items-center justify-between gap-2">
                    <div className="flex shrink-0 flex-nowrap items-center gap-2">
                      {selected.sourceRelPath && selected.outputRelPath && (
                        <Button
                          size="sm"
                          variant={compareOn ? 'accent' : 'secondary'}
                          className="shrink-0 whitespace-nowrap"
                          onClick={() => setCompareOn((v) => !v)}
                        >
                          <IconColumns />
                          {compareOn ? '退出对比' : 'A/B 对比'}
                        </Button>
                      )}
                      {(selected.outputRelPath || selected.outputAbsPath) && (
                        <Button
                          size="sm"
                          variant="secondary"
                          className="shrink-0 whitespace-nowrap"
                          onClick={() => void handleRevealOutput(selected)}
                        >
                          {isTauriRuntime() ? <IconFolderOpen /> : <IconDownload />}
                          {isTauriRuntime() ? '打开所在文件夹' : '下载文件'}
                        </Button>
                      )}
                      {selected.projectId && (
                        <Button
                          size="sm"
                          variant="secondary"
                          className="shrink-0 whitespace-nowrap"
                          onClick={() => {
                            const pid = selected.projectId!
                            setSelected(null)
                            void openProject(pid)
                          }}
                        >
                          <IconExternalLink />
                          打开所属项目
                        </Button>
                      )}
                      {selected.taskKind !== 'export' && (
                        <Button
                          size="sm"
                          variant="accent"
                          className="shrink-0 whitespace-nowrap"
                          onClick={() => handleReuseInQuick(selected)}
                        >
                          {selected.mediaKind === 'image' ? (
                            <IconWand />
                          ) : selected.taskKind === 'upscale' ? (
                            <IconSparkles />
                          ) : (
                            <IconArrowUpRight />
                          )}
                          复用参数再生成
                        </Button>
                      )}
                    </div>

                    <Button
                      size="sm"
                      variant="destructive"
                      className="shrink-0 whitespace-nowrap"
                      disabled={busyDelete}
                      onClick={() => void handleDelete(selected, canDeleteFile)}
                    >
                      <IconTrash />
                      删除
                    </Button>
                  </div>
                </div>
              </div>

              {/* 右侧：结构化元数据详情 */}
              <div className="flex min-h-0 flex-col gap-4 overflow-y-auto p-5 bg-[var(--studio-surface)]">
                {/* 1. 提交时间与生成耗时 */}
                <Card>
                  <CardContent className="grid grid-cols-2 gap-3 p-3.5">
                    <div className="flex flex-col gap-0.5">
                      <span className="text-xs text-muted-foreground">提交时间</span>
                      <span className="allow-select font-mono text-[13px] font-semibold tabular-nums text-foreground">
                        {formatDateTime(selected.submittedAt)}
                      </span>
                    </div>
                    <div className="flex flex-col gap-0.5">
                      <span className="text-xs text-muted-foreground">生成耗时</span>
                      <span className="font-mono text-[13px] font-semibold tabular-nums text-[var(--studio-accent)]">
                        {formatDurationMs(selected.durationMs)}
                      </span>
                    </div>
                    <div className="flex flex-col gap-0.5">
                      <span className="text-xs text-muted-foreground">完成时间</span>
                      <span className="allow-select font-mono text-xs tabular-nums text-muted-foreground">
                        {formatDateTime(selected.finishedAt)}
                      </span>
                    </div>
                    <div className="flex flex-col gap-0.5">
                      <span className="text-xs text-muted-foreground">来源入口</span>
                      <span className="truncate text-xs font-medium text-foreground">
                        {selected.sourceLabel}
                        {selected.projectTitle ? ` · ${selected.projectTitle}` : ''}
                      </span>
                    </div>
                  </CardContent>
                </Card>

                {/* 2. 失败原因（若有） */}
                {selected.error && (
                  <div className="allow-select rounded-xl border border-rose-500/35 bg-rose-500/8 p-3.5 text-xs leading-relaxed text-rose-600 dark:text-rose-300">
                    <div className="mb-1 font-semibold">错误信息</div>
                    {selected.error}
                  </div>
                )}

                {/* 3. 正向 / 负向提示词 */}
                <div className="flex flex-col gap-2">
                  <div className="flex items-center justify-between">
                    <span className="text-xs font-semibold text-foreground">提示词</span>
                    {selected.prompt && (
                      <Button
                        size="xs"
                        variant="ghost"
                        onClick={() => handleCopy('prompt', selected.prompt)}
                      >
                        {copiedKey === 'prompt' ? (
                          <IconCheck className="text-emerald-500" />
                        ) : (
                          <IconCopy />
                        )}
                        复制提示词
                      </Button>
                    )}
                  </div>
                  <div className="allow-select max-h-40 overflow-y-auto whitespace-pre-wrap rounded-xl border border-[var(--studio-border)] bg-[var(--studio-surface-2)]/60 p-3 text-[13px] leading-relaxed text-foreground">
                    {selected.prompt || '（无）'}
                  </div>
                </div>

                {selected.negativePrompt && (
                  <div className="flex flex-col gap-1.5">
                    <div className="flex items-center justify-between">
                      <span className="text-xs font-semibold text-muted-foreground">负向提示词</span>
                      <Button
                        size="xs"
                        variant="ghost"
                        onClick={() => handleCopy('neg', selected.negativePrompt || '')}
                      >
                        {copiedKey === 'neg' ? (
                          <IconCheck className="text-emerald-500" />
                        ) : (
                          <IconCopy />
                        )}
                        复制
                      </Button>
                    </div>
                    <div className="allow-select max-h-24 overflow-y-auto whitespace-pre-wrap rounded-xl border border-[var(--studio-border)] bg-[var(--studio-surface-2)]/40 p-2.5 text-xs leading-relaxed text-muted-foreground">
                      {selected.negativePrompt}
                    </div>
                  </div>
                )}

                {/* 4. 用到的参考素材 */}
                {detailRefMedia.length > 0 && (
                  <div className="flex flex-col gap-2">
                    <span className="text-xs font-semibold text-foreground">
                      参考素材 ({detailRefMedia.length})
                    </span>
                    {detailRefMedia.some((m) => m.kind === 'image') && (
                      <div className="grid grid-cols-3 gap-2">
                        {detailRefMedia
                          .filter((m) => m.kind === 'image')
                          .map((m, idx) => {
                            const fullUrl = buildMediaUrl(m.relPath)
                            const thumbUrl = buildThumbUrl(m.relPath, null, 320)
                            return (
                              <button
                                key={`${m.relPath}-${idx}`}
                                type="button"
                                onClick={() =>
                                  openMediaLightbox({
                                    url: fullUrl,
                                    kind: 'image',
                                    title: m.label
                                  })
                                }
                                className="group relative aspect-square overflow-hidden rounded-xl border border-[var(--studio-border)] bg-[var(--studio-surface-2)] cursor-zoom-in"
                              >
                                <StudioImage
                                  src={thumbUrl}
                                  fallbackSrc={fullUrl}
                                  compact
                                  alt={m.label}
                                  loading="lazy"
                                  draggable={false}
                                  className="size-full object-cover transition-transform group-hover:scale-105"
                                />
                                <span className="absolute bottom-1 left-1 rounded bg-black/70 px-1.5 py-0.5 text-[10px] font-medium text-white">
                                  {m.label}
                                </span>
                              </button>
                            )
                          })}
                      </div>
                    )}
                    {detailRefMedia.some((m) => m.kind !== 'image') && (
                      <div className="flex flex-wrap gap-1.5">
                        {detailRefMedia
                          .filter((m) => m.kind !== 'image')
                          .map((m, idx) => {
                            const url = buildMediaUrl(m.relPath)
                            if (m.kind === 'video') {
                              return (
                                <button
                                  key={`${m.relPath}-${idx}`}
                                  type="button"
                                  onClick={() =>
                                    openMediaLightbox({
                                      url,
                                      kind: 'video',
                                      title: m.label
                                    })
                                  }
                                  className="inline-flex items-center gap-1.5 rounded-full border border-sky-500/30 bg-sky-500/10 px-2.5 py-1 text-xs font-medium text-sky-700 dark:text-sky-300 hover:bg-sky-500/15 cursor-pointer"
                                >
                                  <IconVideo className="size-3.5" />
                                  <span>{m.label}</span>
                                </button>
                              )
                            }
                            return (
                              <span
                                key={`${m.relPath}-${idx}`}
                                className="inline-flex items-center gap-1.5 rounded-full border border-amber-500/30 bg-amber-500/10 px-2.5 py-1 text-xs font-medium text-amber-700 dark:text-amber-300"
                              >
                                <IconMusic className="size-3.5" />
                                <span>{m.label}</span>
                              </span>
                            )
                          })}
                      </div>
                    )}
                  </div>
                )}

                {/* 5. 完整生成参数明细 */}
                <div className="flex flex-col gap-2">
                  <span className="text-xs font-semibold text-foreground">生成参数明细</span>
                  <div className="flex flex-col divide-y divide-[var(--studio-border)] rounded-xl border border-[var(--studio-border)] bg-[var(--studio-surface-2)]/40">
                    {detailParams.map((row) => (
                      <div
                        key={row.label}
                        className="flex items-start justify-between gap-3 px-3.5 py-2.5 text-xs"
                      >
                        <span className="shrink-0 text-muted-foreground">{row.label}</span>
                        <div className="flex min-w-0 items-center gap-1.5">
                          <span
                            className={cn(
                              'allow-select break-all text-right text-foreground',
                              row.mono && 'font-mono text-[11.5px]'
                            )}
                          >
                            {row.value}
                          </span>
                          {row.copy && (
                            <button
                              type="button"
                              title="复制"
                              onClick={() => handleCopy(row.label, row.value)}
                              className="shrink-0 text-muted-foreground hover:text-foreground cursor-pointer"
                            >
                              {copiedKey === row.label ? (
                                <IconCheck className="size-3.5 text-emerald-500" />
                              ) : (
                                <IconCopy className="size-3.5" />
                              )}
                            </button>
                          )}
                        </div>
                      </div>
                    ))}
                  </div>
                </div>
              </div>
            </div>
          )}
        </DialogContent>
      </Dialog>
    </div>
  )
}
