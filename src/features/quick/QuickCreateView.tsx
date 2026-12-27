import React, { useEffect, useMemo, useState } from 'react'
import {
  IconArrowUpRight,
  IconBolt,
  IconChevronDown,
  IconChevronUp,
  IconColumns,
  IconFolderOpen,
  IconLoader2,
  IconMovie,
  IconPhoto,
  IconPlayerStop,
  IconPlus,
  IconSparkles,
  IconTrash,
  IconUpload,
  IconVolume,
  IconVolumeOff,
  IconWand,
  IconX
} from '@tabler/icons-react'
import { Button } from '@/components/ui/button'
import { Badge } from '@/components/ui/badge'
import { Textarea } from '@/components/ui/input'
import { Tabs, TabsList, TabsTrigger } from '@/components/ui/controls'
import { Progress, Switch } from '@/components/ui/primitives'
import { BeforeAfterSlider } from '@/components/studio/BeforeAfterSlider'
import {
  openMediaLightbox,
  ShotReferenceSection,
  type SharedRefAssetItem
} from '@pixlab-studio/studio'
import { buildMediaUrl, telaApi } from '@/shared/lib/telaBridge'
import {
  formatRelativeTime,
  officialTagForAsset,
  QUALITY_PRESETS
} from '@/shared/lib/directorHelpers'
import { useStudioStore } from '@/stores/useStudioStore'
import type {
  DirectorAssetKind,
  DirectorQualityPreset,
  QuickOutputItem,
  QuickVideoRefMode
} from '@/shared/types/director'
import { cn } from '@/lib/utils'

type QuickMode = 'video' | 'image' | 'upscale'

interface QuickRatioOption {
  value: string
  /** 光学平衡后的整数像素框尺寸，保证不同画幅一目了然且无亚像素模糊 */
  iconW: number
  iconH: number
}

const QUICK_RATIO_OPTIONS: QuickRatioOption[] = [
  { value: '16:9', iconW: 17, iconH: 10 },
  { value: '9:16', iconW: 10, iconH: 17 },
  { value: '1:1', iconW: 13, iconH: 13 },
  { value: '4:3', iconW: 16, iconH: 12 },
  { value: '3:4', iconW: 12, iconH: 16 },
  { value: '3:2', iconW: 17, iconH: 11 },
  { value: '2:3', iconW: 11, iconH: 17 },
  { value: '4:5', iconW: 12, iconH: 15 },
  { value: '5:4', iconW: 15, iconH: 12 },
  { value: '21:9', iconW: 18, iconH: 8 }
]

const QUICK_RATIO_VALUES = new Set(QUICK_RATIO_OPTIONS.map((r) => r.value))

/** TELA 引擎各模态参考素材上限（对齐 native/src/models/h3/stages.h: k_max_guides=16, k_max_audio_refs=16） */
const QUICK_OMNI_LIMITS: Record<DirectorAssetKind, number> = {
  image: 16,
  video: 16,
  audio: 16
}

/** 底部「最近快速创作」抽屉收起 / 展开高度（确保单行缩略图 + 横向滚动条绝不出现纵向滚动或裁切） */
const RECENT_DRAWER_COLLAPSED_H = 40
const RECENT_DRAWER_EXPANDED_H = 160
const RECENT_DRAWER_MID_H = (RECENT_DRAWER_COLLAPSED_H + RECENT_DRAWER_EXPANDED_H) / 2

const AspectRatioFrameIcon: React.FC<{ iconW: number; iconH: number; active: boolean }> = ({
  iconW,
  iconH,
  active
}) => (
  <span className="flex size-5 shrink-0 items-center justify-center" aria-hidden="true">
    <span
      style={{ width: `${iconW}px`, height: `${iconH}px` }}
      className={cn(
        'rounded-[2.5px] border-[1.5px] transition-colors',
        active ? 'border-current bg-current/18' : 'border-current/70 bg-current/6'
      )}
    />
  </span>
)

export const QuickCreateView: React.FC = () => {
  const doctor = useStudioStore((s) => s.doctor)
  const liveJobs = useStudioStore((s) => s.liveJobs)
  const setHomeSection = useStudioStore((s) => s.setHomeSection)
  const promoteQuickItemToProject = useStudioStore((s) => s.promoteQuickItemToProject)
  const cancelRender = useStudioStore((s) => s.cancelRender)
  const clearJobError = useStudioStore((s) => s.clearJobError)
  const refreshEngineStatus = useStudioStore((s) => s.refreshEngineStatus)
  const quickPrefill = useStudioStore((s) => s.quickPrefill)
  const clearQuickPrefill = useStudioStore((s) => s.clearQuickPrefill)
  const pushToast = useStudioStore((s) => s.pushToast)

  const hasRelayvsr = Boolean(doctor?.inventory.hasRelayvsr)
  const hasRelayvsrX4 = Boolean(doctor?.inventory.hasRelayvsrX4)
  const hasSeedvr23b = Boolean(doctor?.inventory.hasSeedvr23b ?? doctor?.inventory.hasSeedvr2)
  const hasSeedvr27b = Boolean(doctor?.inventory.hasSeedvr27b)
  const hasIdeogram = Boolean(doctor?.inventory.hasIdeogram)
  const anyUpscalerReady = hasRelayvsr || hasRelayvsrX4 || hasSeedvr23b || hasSeedvr27b

  const [tab, setTab] = useState<QuickMode>('video')
  const [history, setHistory] = useState<QuickOutputItem[]>([])
  const [selectedId, setSelectedId] = useState<string | null>(null)
  const [compareOn, setCompareOn] = useState(false)
  const [busy, setBusy] = useState(false)
  const [recentCollapsed, setRecentCollapsed] = useState(false)
  const [recentDragHeight, setRecentDragHeight] = useState<number | null>(null)
  const [recentStripEl, setRecentStripEl] = useState<HTMLDivElement | null>(null)

  useEffect(() => {
    if (!recentStripEl) return
    const onWheel = (e: WheelEvent) => {
      if (recentStripEl.scrollWidth <= recentStripEl.clientWidth) return
      const delta = Math.abs(e.deltaX) > Math.abs(e.deltaY) ? e.deltaX : e.deltaY
      if (delta === 0) return
      e.preventDefault()
      recentStripEl.scrollLeft += delta
    }
    recentStripEl.addEventListener('wheel', onWheel, { passive: false })
    return () => recentStripEl.removeEventListener('wheel', onWheel)
  }, [recentStripEl])

  const startRecentDrawerDrag = (e: React.PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return
    if ((e.target as HTMLElement).closest('button')) return
    e.preventDefault()
    const startY = e.clientY
    const startH = recentCollapsed ? RECENT_DRAWER_COLLAPSED_H : RECENT_DRAWER_EXPANDED_H
    let moved = false
    let latestH = startH

    const onMove = (ev: PointerEvent) => {
      const dy = ev.clientY - startY
      if (!moved && Math.abs(dy) < 4) return
      moved = true
      latestH = Math.max(
        RECENT_DRAWER_COLLAPSED_H,
        Math.min(RECENT_DRAWER_EXPANDED_H, startH - dy)
      )
      setRecentDragHeight(latestH)
    }

    const onUp = (ev: PointerEvent) => {
      window.removeEventListener('pointermove', onMove)
      window.removeEventListener('pointerup', onUp)
      window.removeEventListener('pointercancel', onUp)
      setRecentDragHeight(null)
      if (!moved) {
        setRecentCollapsed((v) => !v)
        return
      }
      const dy = ev.clientY - startY
      if (!recentCollapsed) {
        setRecentCollapsed(dy >= 24 || latestH < RECENT_DRAWER_MID_H)
      } else {
        setRecentCollapsed(!(dy <= -24 || latestH > RECENT_DRAWER_MID_H))
      }
    }

    window.addEventListener('pointermove', onMove)
    window.addEventListener('pointerup', onUp)
    window.addEventListener('pointercancel', onUp)
  }

  // 视频参数（首尾帧与全能参考互斥切换，避免同时传参导致底层权重冲突或额外显存开销）
  const [vidPrompt, setVidPrompt] = useState('')
  const [vidRatio, setVidRatio] = useState('16:9')
  const [vidDuration, setVidDuration] = useState(5)
  const [vidPreset, setVidPreset] = useState<DirectorQualityPreset>('turbo_draft')
  const [vidAudio, setVidAudio] = useState<'generate' | 'mute'>('generate')
  const [vidRefMode, setVidRefMode] = useState<QuickVideoRefMode>('none')
  const [firstFramePath, setFirstFramePath] = useState<string | null>(null)
  const [lastFramePath, setLastFramePath] = useState<string | null>(null)
  const [refPaths, setRefPaths] = useState<string[]>([])
  const [refVideoPaths, setRefVideoPaths] = useState<string[]>([])
  const [refAudioPaths, setRefAudioPaths] = useState<string[]>([])
  const [refLabels, setRefLabels] = useState<Record<string, string>>({})
  const [stagingRefs, setStagingRefs] = useState(false)
  const totalOmniRefs = refPaths.length + refVideoPaths.length + refAudioPaths.length

  // 图像参数
  const [imgMode, setImgMode] = useState<'generate' | 'edit'>('generate')
  const [imgPrompt, setImgPrompt] = useState('')
  const [imgRatio, setImgRatio] = useState('16:9')
  const [imgMp, setImgMp] = useState(1.0)
  const [imgSrcPath, setImgSrcPath] = useState<string | null>(null)
  const [imgSnapback, setImgSnapback] = useState(true)

  // 超清参数
  const [upSourcePath, setUpSourcePath] = useState<string | null>(null)
  const [upscaler, setUpscaler] = useState<'relayvsr' | 'relayvsr-x4' | 'seedvr2' | 'seedvr2-7b'>('relayvsr')

  // 当模型清单就绪后，自动选中已安装的超分引擎，避免停留在未安装选项导致提交失败
  useEffect(() => {
    if (!doctor) return
    const readyMap: Record<typeof upscaler, boolean> = {
      relayvsr: hasRelayvsr,
      'relayvsr-x4': hasRelayvsrX4,
      seedvr2: hasSeedvr23b,
      'seedvr2-7b': hasSeedvr27b
    }
    if (!readyMap[upscaler]) {
      const firstReady = (['relayvsr', 'relayvsr-x4', 'seedvr2', 'seedvr2-7b'] as const).find(
        (k) => readyMap[k]
      )
      if (firstReady) setUpscaler(firstReady)
    }
  }, [doctor, hasRelayvsr, hasRelayvsrX4, hasSeedvr23b, hasSeedvr27b, upscaler])

  const loadHistory = async () => {
    try {
      const items = await telaApi.listQuickOutputs()
      setHistory(items)
      if (!selectedId && items.length > 0) setSelectedId(items[0].id)
    } catch {
      // ignore
    }
  }

  useEffect(() => {
    void loadHistory()
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  // 从「生成历史」点击复用参数时自动填充当前表单
  useEffect(() => {
    if (!quickPrefill) return
    setTab(quickPrefill.tab)
    if (quickPrefill.tab === 'video') {
      if (quickPrefill.prompt !== undefined) setVidPrompt(quickPrefill.prompt)
      if (quickPrefill.aspectRatio && QUICK_RATIO_VALUES.has(quickPrefill.aspectRatio)) {
        setVidRatio(quickPrefill.aspectRatio)
      }
      if (quickPrefill.durationSec) {
        const nearest = [3, 5, 8, 10].reduce((a, b) =>
          Math.abs(b - quickPrefill.durationSec!) < Math.abs(a - quickPrefill.durationSec!) ? b : a
        )
        setVidDuration(nearest)
      }
      if (quickPrefill.preset) setVidPreset(quickPrefill.preset)
      if (quickPrefill.audioMode) setVidAudio(quickPrefill.audioMode)
      if (quickPrefill.refMode) setVidRefMode(quickPrefill.refMode)
      if (quickPrefill.firstFramePath !== undefined) setFirstFramePath(quickPrefill.firstFramePath)
      if (quickPrefill.lastFramePath !== undefined) setLastFramePath(quickPrefill.lastFramePath)
      if (quickPrefill.refImagePaths !== undefined) setRefPaths(quickPrefill.refImagePaths)
      if (quickPrefill.refVideoPaths !== undefined) setRefVideoPaths(quickPrefill.refVideoPaths)
      if (quickPrefill.refAudioPaths !== undefined) setRefAudioPaths(quickPrefill.refAudioPaths)
    } else if (quickPrefill.tab === 'image') {
      if (quickPrefill.imageMode) setImgMode(quickPrefill.imageMode)
      if (quickPrefill.prompt !== undefined) setImgPrompt(quickPrefill.prompt)
      if (quickPrefill.aspectRatio && QUICK_RATIO_VALUES.has(quickPrefill.aspectRatio)) {
        setImgRatio(quickPrefill.aspectRatio)
      }
      if (quickPrefill.megapixels) setImgMp(quickPrefill.megapixels)
      if (quickPrefill.sourceImagePath !== undefined) setImgSrcPath(quickPrefill.sourceImagePath)
    } else if (quickPrefill.tab === 'upscale') {
      if (quickPrefill.upscaleSourcePath !== undefined) {
        setUpSourcePath(quickPrefill.upscaleSourcePath)
      }
    }
    clearQuickPrefill()
    pushToast('info', '已从生成历史载入参数')
  }, [quickPrefill, clearQuickPrefill, pushToast])

  const stagePickedMedia = async (rawPath: string): Promise<string> => {
    try {
      const staged = await telaApi.stageQuickInput(rawPath)
      const originalName = rawPath.split(/[\\/]/).pop()
      if (originalName && staged !== rawPath) {
        setRefLabels((prev) => (prev[staged] ? prev : { ...prev, [staged]: originalName }))
      }
      return staged
    } catch {
      return rawPath
    }
  }

  const previewUrlForPath = (p: string | null): string => {
    if (!p) return ''
    const norm = p.trim().replace(/\\/g, '/')
    if (norm.startsWith('outputs/') || norm.startsWith('projects/')) {
      return buildMediaUrl(norm)
    }
    return ''
  }

  const selectedItem = history.find((x) => x.id === selectedId) || history[0] || null
  const liveJob = liveJobs['quick_lab']
  const activeLiveJob =
    liveJob &&
    (liveJob.status === 'queued' || liveJob.status === 'in_progress' || liveJob.status === 'saving')
      ? liveJob
      : null
  const isLiveRunning = busy || Boolean(activeLiveJob)

  type UpscalerChoice = 'relayvsr' | 'relayvsr-x4' | 'seedvr2' | 'seedvr2-7b'
  const upscalerReadyMap: Record<UpscalerChoice, boolean> = {
    relayvsr: hasRelayvsr,
    'relayvsr-x4': hasRelayvsrX4,
    seedvr2: hasSeedvr23b,
    'seedvr2-7b': hasSeedvr27b
  }

  const resolveReadyUpscaler = (preferred: UpscalerChoice): UpscalerChoice | null => {
    if (doctor) {
      if (upscalerReadyMap[preferred]) return preferred
      const order: UpscalerChoice[] = ['relayvsr', 'relayvsr-x4', 'seedvr2', 'seedvr2-7b']
      return order.find((k) => upscalerReadyMap[k]) ?? null
    }
    return preferred
  }

  useEffect(() => {
    if (!selectedItem?.sourceRelPath && compareOn) {
      setCompareOn(false)
    }
  }, [selectedItem, compareOn])

  const ensureReady = () => {
    if (doctor && !doctor.inventory.videoReady) {
      pushToast('error', '请先在「模型中心」安装或关联核心模型权重')
      setHomeSection('models')
      return false
    }
    return true
  }

  const handleRunVideo = async () => {
    if (!ensureReady()) return
    if (!vidPrompt.trim()) {
      pushToast('error', '请先输入画面描述')
      return
    }
    if (vidPreset === 'master_vsr' && doctor && !hasRelayvsr) {
      pushToast('error', '「2x 超清母带」需先安装 RelayVSR 2x 超分包，请前往「模型中心」安装或切换其他档位')
      setHomeSection('models')
      return
    }
    if (vidRefMode === 'keyframes' && !firstFramePath && !lastFramePath) {
      pushToast('error', '首尾帧模式请至少上传首帧图或尾帧图，或切换为「文生视频」')
      return
    }
    if (vidRefMode === 'omni' && totalOmniRefs === 0) {
      pushToast('error', '全能参考模式请至少添加 1 个参考素材（图片、视频或音频），或切换为「文生视频」')
      return
    }
    clearJobError('quick_lab')
    setBusy(true)
    try {
      const item = await telaApi.quickRunVideo({
        prompt: vidPrompt.trim(),
        aspectRatio: vidRatio,
        durationSec: vidDuration,
        preset: vidPreset,
        audioMode: vidAudio,
        refMode: vidRefMode,
        firstFramePath: vidRefMode === 'keyframes' ? firstFramePath : null,
        lastFramePath: vidRefMode === 'keyframes' ? lastFramePath : null,
        refImagePaths: vidRefMode === 'omni' ? refPaths : [],
        refVideoPaths: vidRefMode === 'omni' ? refVideoPaths : [],
        refAudioPaths: vidRefMode === 'omni' ? refAudioPaths : []
      })
      setHistory((prev) => [item, ...prev.filter((x) => x.id !== item.id)])
      setSelectedId(item.id)
      setCompareOn(false)
      await refreshEngineStatus()
      pushToast('success', '视频创作完成')
    } catch (err) {
      const msg = String(err)
      if (!msg.includes('已取消')) pushToast('error', msg)
    } finally {
      setBusy(false)
    }
  }

  const handleRunImage = async () => {
    if (!ensureReady()) return
    if (!imgPrompt.trim()) {
      pushToast('error', '请先输入图像描述')
      return
    }
    if (imgMode === 'edit' && !imgSrcPath) {
      pushToast('error', '请先选择需要修改的原图')
      return
    }
    clearJobError('quick_lab')
    setBusy(true)
    try {
      const item = await telaApi.quickRunImage({
        mode: imgMode,
        prompt: imgPrompt.trim(),
        aspectRatio: imgRatio,
        megapixels: imgMp,
        sourceImagePath: imgMode === 'edit' ? imgSrcPath : null,
        snapback: imgMode === 'edit' && hasIdeogram ? imgSnapback : null
      })
      setHistory((prev) => [item, ...prev.filter((x) => x.id !== item.id)])
      setSelectedId(item.id)
      setCompareOn(Boolean(item.sourceRelPath))
      await refreshEngineStatus()
      pushToast('success', imgMode === 'edit' ? '图像精修完成' : '原生静帧生成完成')
    } catch (err) {
      const msg = String(err)
      if (!msg.includes('已取消')) pushToast('error', msg)
    } finally {
      setBusy(false)
    }
  }

  const handleRunUpscale = async (targetPath?: string, allowFallback = false) => {
    const src = targetPath || upSourcePath
    if (!src) {
      pushToast('error', '请先选择需要 2x 超清放大的视频文件')
      return
    }
    let chosen: UpscalerChoice = upscaler
    if (doctor) {
      const selectedReady = upscalerReadyMap[chosen]
      if (!selectedReady) {
        if (allowFallback) {
          const fallback = resolveReadyUpscaler(chosen)
          if (!fallback) {
            pushToast('error', '尚未安装超清放大模型，请先前往「模型中心 → 高清放大」按需下载')
            setHomeSection('models')
            return
          }
          chosen = fallback
        } else {
          const fallback = resolveReadyUpscaler(chosen)
          pushToast(
            'error',
            fallback
              ? '当前所选超分引擎尚未安装，请前往「模型中心 → 高清放大」下载或切换为已就绪引擎'
              : '尚未安装超清放大模型，请前往「模型中心 → 高清放大」按需下载'
          )
          if (!fallback) setHomeSection('models')
          return
        }
      }
    }
    clearJobError('quick_lab')
    setBusy(true)
    try {
      const item = await telaApi.quickUpscaleVideo(src, chosen)
      setHistory((prev) => [item, ...prev.filter((x) => x.id !== item.id)])
      setSelectedId(item.id)
      setCompareOn(true)
      await refreshEngineStatus()
      pushToast('success', '2x 超清放大完成')
    } catch (err) {
      const msg = String(err)
      if (!msg.includes('已取消')) pushToast('error', msg)
    } finally {
      setBusy(false)
    }
  }

  const handleDelete = async (id: string) => {
    try {
      await telaApi.deleteQuickOutput(id)
      setHistory((prev) => {
        const next = prev.filter((x) => x.id !== id)
        if (selectedId === id) setSelectedId(next[0]?.id ?? null)
        return next
      })
      pushToast('info', '已删除记录与本地文件')
    } catch (err) {
      pushToast('error', String(err))
    }
  }

  const shortName = (p: string | null) => {
    if (!p) return ''
    return p.split(/[\\/]/).pop() || p
  }

  const labelForRef = (p: string) => refLabels[p] || shortName(p)

  const omniImageItems = useMemo<SharedRefAssetItem[]>(
    () =>
      refPaths.map((rp, idx) => ({
        id: `img:${idx}`,
        kind: 'image',
        slotIndex: idx,
        displayNumber: idx + 1,
        alias: labelForRef(rp) || `图${idx + 1}`,
        mediaUrl: previewUrlForPath(rp),
        downloadName: labelForRef(rp) || undefined,
        mentionTag: officialTagForAsset('image', idx + 1)
      })),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [refPaths, refLabels]
  )

  const omniVideoItems = useMemo<SharedRefAssetItem[]>(
    () =>
      refVideoPaths.map((rp, idx) => ({
        id: `vid:${idx}`,
        kind: 'video',
        slotIndex: idx,
        displayNumber: idx + 1,
        alias: labelForRef(rp) || `视${idx + 1}`,
        mediaUrl: previewUrlForPath(rp),
        downloadName: labelForRef(rp) || undefined,
        mentionTag: officialTagForAsset('video', idx + 1)
      })),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [refVideoPaths, refLabels]
  )

  const omniAudioItems = useMemo<SharedRefAssetItem[]>(
    () =>
      refAudioPaths.map((rp, idx) => ({
        id: `aud:${idx}`,
        kind: 'audio',
        slotIndex: idx,
        displayNumber: idx + 1,
        alias: labelForRef(rp) || `音${idx + 1}`,
        mediaUrl: previewUrlForPath(rp),
        downloadName: labelForRef(rp) || undefined,
        mentionTag: officialTagForAsset('audio', idx + 1)
      })),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [refAudioPaths, refLabels]
  )

  const handleAddOmniRef = async (kind: DirectorAssetKind) => {
    const limit = QUICK_OMNI_LIMITS[kind]
    const current =
      kind === 'image' ? refPaths : kind === 'video' ? refVideoPaths : refAudioPaths
    const remaining = limit - current.length
    const kindLabel = kind === 'image' ? '图片' : kind === 'video' ? '视频' : '音频'
    if (remaining <= 0) {
      pushToast('info', `参考${kindLabel}已达模型上限（${limit} 个）`)
      return
    }
    const files = await telaApi.pickMediaFiles(kind, true)
    if (!files.length) return
    setStagingRefs(true)
    try {
      const picked = files.slice(0, remaining)
      const staged = await Promise.all(picked.map(stagePickedMedia))
      const appendUnique = (prev: string[]) => {
        const seen = new Set(prev)
        const next = [...prev]
        for (const p of staged) {
          if (!seen.has(p) && next.length < limit) {
            seen.add(p)
            next.push(p)
          }
        }
        return next
      }
      if (kind === 'image') setRefPaths(appendUnique)
      else if (kind === 'video') setRefVideoPaths(appendUnique)
      else setRefAudioPaths(appendUnique)

      if (files.length > remaining) {
        pushToast('info', `参考${kindLabel}上限 ${limit} 个，已自动截取前 ${remaining} 个`)
      }
    } finally {
      setStagingRefs(false)
    }
  }

  const handleRemoveOmniRef = (kind: DirectorAssetKind, assetId: string) => {
    const idx = Number(assetId.split(':')[1])
    if (!Number.isInteger(idx) || idx < 0) return
    if (kind === 'image') setRefPaths((prev) => prev.filter((_, i) => i !== idx))
    else if (kind === 'video') setRefVideoPaths((prev) => prev.filter((_, i) => i !== idx))
    else setRefAudioPaths((prev) => prev.filter((_, i) => i !== idx))
  }

  const handleInsertOmniMention = (tag: string) => {
    setVidPrompt((prev) => (prev.trim() ? `${prev.trim()} ${tag}` : `${tag} `))
  }

  const handleClearAllOmniRefs = () => {
    setRefPaths([])
    setRefVideoPaths([])
    setRefAudioPaths([])
  }

  return (
    <div className="flex min-h-0 flex-1 overflow-hidden">
      {/* 左侧创作控制面板 */}
      <aside className="flex w-[430px] shrink-0 flex-col border-r border-[var(--studio-border)] bg-[var(--studio-surface)]">
        <div className="border-b border-[var(--studio-border)] p-4">
          <Tabs value={tab} onValueChange={(v) => setTab(v as QuickMode)}>
            <TabsList className="grid w-full grid-cols-3">
              <TabsTrigger value="video" className="gap-1.5">
                <IconMovie className="size-4.5" />
                视频创作
              </TabsTrigger>
              <TabsTrigger value="image" className="gap-1.5">
                <IconPhoto className="size-4.5" />
                静帧生图
              </TabsTrigger>
              <TabsTrigger value="upscale" className="gap-1.5">
                <IconSparkles className="size-4.5" />
                2x 超清
              </TabsTrigger>
            </TabsList>
          </Tabs>
        </div>

        <div className="flex-1 overflow-y-auto p-5 flex flex-col gap-5">
          {tab === 'video' && (
            <>
              <div className="flex flex-col gap-2">
                <label className="text-sm font-semibold text-foreground">画面与动作描述</label>
                <Textarea
                  rows={5}
                  value={vidPrompt}
                  onChange={(e) => setVidPrompt(e.target.value)}
                  placeholder="一句话描述你想生成的视频画面、运镜、声音或对白，例如：雨夜东京街头，少女撑透明雨伞缓缓回头微笑，霓虹灯在雨滴中闪烁，电影级胶片质感…"
                  className="text-[15.5px] leading-relaxed min-h-[132px]"
                />
              </div>

              {/* 参考模式互斥切换（文生视频 / 首尾帧 / 全能参考） */}
              <div className="flex flex-col gap-3">
                <div className="flex items-center justify-between gap-2">
                  <span className="text-sm font-semibold text-foreground">参考模式</span>
                  <span className="text-xs text-muted-foreground">
                    {vidRefMode === 'none'
                      ? '纯文本驱动'
                      : vidRefMode === 'keyframes'
                        ? '首帧图生 / 首尾帧过渡'
                        : '图 / 音 / 视多模态参考'}
                  </span>
                </div>

                <Tabs
                  value={vidRefMode}
                  onValueChange={(v) => setVidRefMode(v as QuickVideoRefMode)}
                >
                  <TabsList className="grid w-full grid-cols-3">
                    <TabsTrigger value="none">文生视频</TabsTrigger>
                    <TabsTrigger value="keyframes">
                      首尾帧
                      {(firstFramePath || lastFramePath) && (
                        <span className="ml-1 size-1.5 rounded-full bg-[var(--studio-accent)]" />
                      )}
                    </TabsTrigger>
                    <TabsTrigger value="omni">
                      全能参考
                      {totalOmniRefs > 0 && (
                        <span className="ml-1 text-[11px] font-mono tabular-nums text-[var(--studio-accent)]">
                          {totalOmniRefs}
                        </span>
                      )}
                    </TabsTrigger>
                  </TabsList>
                </Tabs>

                {vidRefMode === 'keyframes' && (
                  <div className="grid grid-cols-2 gap-2.5">
                    {(
                      [
                        {
                          key: 'first',
                          label: '首帧图',
                          path: firstFramePath,
                          setPath: setFirstFramePath
                        },
                        {
                          key: 'last',
                          label: '尾帧图（选填）',
                          path: lastFramePath,
                          setPath: setLastFramePath
                        }
                      ] as const
                    ).map((slot) => {
                      const url = previewUrlForPath(slot.path)
                      return (
                        <div
                          key={slot.key}
                          className="group relative aspect-video overflow-hidden rounded-xl border border-dashed border-[var(--studio-border-strong)] bg-[var(--studio-surface-2)]/50 transition hover:border-[var(--studio-accent)]"
                        >
                          {slot.path ? (
                            <>
                              {url ? (
                                <img
                                  src={url}
                                  alt={slot.label}
                                  onClick={() =>
                                    openMediaLightbox({
                                      url,
                                      kind: 'image',
                                      title: slot.label
                                    })
                                  }
                                  className="size-full object-cover cursor-zoom-in"
                                />
                              ) : (
                                <div className="flex size-full flex-col items-center justify-center gap-1 p-2 text-center text-xs text-muted-foreground">
                                  <IconPhoto className="size-5 text-[var(--studio-accent)]" />
                                  <span className="max-w-full truncate">{shortName(slot.path)}</span>
                                </div>
                              )}
                              <div className="pointer-events-none absolute inset-x-0 bottom-0 bg-gradient-to-t from-black/75 via-black/30 to-transparent px-2.5 py-1.5 text-[11px] font-medium text-white">
                                {slot.label}
                              </div>
                              <div className="absolute right-1.5 top-1.5 flex items-center gap-1 opacity-0 transition-opacity group-hover:opacity-100">
                                <button
                                  type="button"
                                  title="更换图片"
                                  onClick={async () => {
                                    const res = await telaApi.pickMediaFiles('image', false)
                                    if (res[0]) slot.setPath(await stagePickedMedia(res[0]))
                                  }}
                                  className="flex size-6 items-center justify-center rounded-md bg-black/65 text-white hover:bg-black/85 cursor-pointer"
                                >
                                  <IconUpload className="size-3.5" />
                                </button>
                                <button
                                  type="button"
                                  title="移除"
                                  onClick={() => slot.setPath(null)}
                                  className="flex size-6 items-center justify-center rounded-md bg-black/65 text-white hover:bg-rose-600 cursor-pointer"
                                >
                                  <IconX className="size-3.5" />
                                </button>
                              </div>
                            </>
                          ) : (
                            <button
                              type="button"
                              onClick={async () => {
                                const res = await telaApi.pickMediaFiles('image', false)
                                if (res[0]) slot.setPath(await stagePickedMedia(res[0]))
                              }}
                              className="flex size-full flex-col items-center justify-center gap-1.5 p-3 text-muted-foreground transition hover:text-foreground cursor-pointer"
                            >
                              <IconPlus className="size-5 text-[var(--studio-accent)]" />
                              <span className="text-xs font-medium">{slot.label}</span>
                            </button>
                          )}
                        </div>
                      )
                    })}
                  </div>
                )}

                {vidRefMode === 'omni' && (
                  <ShotReferenceSection
                    title="参考素材"
                    usage={{
                      image: { count: refPaths.length, limit: QUICK_OMNI_LIMITS.image },
                      video: { count: refVideoPaths.length, limit: QUICK_OMNI_LIMITS.video },
                      audio: { count: refAudioPaths.length, limit: QUICK_OMNI_LIMITS.audio }
                    }}
                    images={omniImageItems}
                    videos={omniVideoItems}
                    audios={omniAudioItems}
                    allowVideoRef
                    showEmptyPlaceholder
                    emptyHint="支持图片 / 视频 / 音频各最多 16 个"
                    uploading={stagingRefs}
                    onAddKind={(kind) => void handleAddOmniRef(kind)}
                    onRemoveKind={handleRemoveOmniRef}
                    onInsertMention={handleInsertOmniMention}
                    onClearAll={handleClearAllOmniRefs}
                  />
                )}
              </div>

              {/* 画幅与时长 */}
              <div className="flex flex-col gap-2">
                <span className="text-sm font-semibold text-foreground">画幅比例</span>
                <div className="grid grid-cols-5 gap-1.5">
                  {QUICK_RATIO_OPTIONS.map((opt) => {
                    const active = vidRatio === opt.value
                    return (
                      <button
                        key={opt.value}
                        type="button"
                        onClick={() => setVidRatio(opt.value)}
                        className={cn(
                          'flex flex-col items-center justify-center gap-1 rounded-xl py-2 px-1 text-[12px] font-medium tabular-nums transition cursor-pointer',
                          active
                            ? 'bg-[var(--studio-primary)] text-[var(--studio-primary-ink)] shadow-xs'
                            : 'bg-[var(--studio-surface-2)] text-muted-foreground hover:bg-[var(--studio-surface-3)] hover:text-foreground'
                        )}
                      >
                        <AspectRatioFrameIcon
                          iconW={opt.iconW}
                          iconH={opt.iconH}
                          active={active}
                        />
                        <span className="leading-none">{opt.value}</span>
                      </button>
                    )
                  })}
                </div>
              </div>

              <div className="grid grid-cols-2 gap-3.5">
                <div className="flex flex-col gap-2">
                  <span className="text-sm font-semibold text-foreground">时长</span>
                  <div className="grid grid-cols-4 gap-1">
                    {[3, 5, 8, 10].map((sec) => (
                      <button
                        key={sec}
                        type="button"
                        onClick={() => setVidDuration(sec)}
                        className={cn(
                          'rounded-lg py-2 text-xs font-semibold tabular-nums transition cursor-pointer',
                          vidDuration === sec
                            ? 'bg-[var(--studio-primary)] text-[var(--studio-primary-ink)]'
                            : 'bg-[var(--studio-surface-2)] text-muted-foreground hover:text-foreground'
                        )}
                      >
                        {sec}s
                      </button>
                    ))}
                  </div>
                </div>

                <div className="flex flex-col gap-2">
                  <span className="text-sm font-semibold text-foreground">声音轨</span>
                  <div className="grid grid-cols-2 gap-1.5">
                    <button
                      type="button"
                      onClick={() => setVidAudio('generate')}
                      className={cn(
                        'inline-flex items-center justify-center gap-1.5 rounded-lg py-2 text-xs font-semibold transition cursor-pointer',
                        vidAudio === 'generate'
                          ? 'bg-[var(--studio-primary)] text-[var(--studio-primary-ink)]'
                          : 'bg-[var(--studio-surface-2)] text-muted-foreground'
                      )}
                    >
                      <IconVolume className="size-4" />
                      AI 立体声
                    </button>
                    <button
                      type="button"
                      onClick={() => setVidAudio('mute')}
                      className={cn(
                        'inline-flex items-center justify-center gap-1.5 rounded-lg py-2 text-xs font-semibold transition cursor-pointer',
                        vidAudio === 'mute'
                          ? 'bg-[var(--studio-primary)] text-[var(--studio-primary-ink)]'
                          : 'bg-[var(--studio-surface-2)] text-muted-foreground'
                      )}
                    >
                      <IconVolumeOff className="size-4" />
                      静音
                    </button>
                  </div>
                </div>
              </div>

              {/* 4 档画质预设 */}
              <div className="flex flex-col gap-2">
                <span className="text-sm font-semibold text-foreground">出片档位</span>
                <div className="grid grid-cols-2 gap-2">
                  {QUALITY_PRESETS.map((q) => {
                    const active = vidPreset === q.key
                    const missingVsr = q.key === 'master_vsr' && Boolean(doctor) && !hasRelayvsr
                    return (
                      <button
                        key={q.key}
                        type="button"
                        onClick={() => setVidPreset(q.key)}
                        className={cn(
                          'flex flex-col gap-0.5 rounded-xl border p-3 text-left transition cursor-pointer',
                          active
                            ? 'border-[var(--studio-accent)] bg-blue-500/8 ring-1 ring-blue-500/20'
                            : 'border-[var(--studio-border)] bg-[var(--studio-surface-2)]/45 hover:bg-[var(--studio-surface-2)]',
                          missingVsr && 'opacity-70'
                        )}
                      >
                        <div className="flex items-center justify-between gap-1">
                          <span className="text-sm font-semibold text-foreground">{q.label}</span>
                          <Badge variant={missingVsr ? 'warning' : active ? 'accent' : 'secondary'}>
                            {missingVsr ? '需装超分' : q.badge}
                          </Badge>
                        </div>
                        <span className="text-xs text-muted-foreground line-clamp-1 mt-0.5">{q.desc}</span>
                      </button>
                    )
                  })}
                </div>
              </div>
            </>
          )}

          {tab === 'image' && (
            <>
              <Tabs value={imgMode} onValueChange={(v) => setImgMode(v as 'generate' | 'edit')}>
                <TabsList className="grid w-full grid-cols-2">
                  <TabsTrigger value="generate">文生高清静帧</TabsTrigger>
                  <TabsTrigger value="edit">参考无蒙版修图</TabsTrigger>
                </TabsList>
              </Tabs>

              {imgMode === 'edit' && (
                <div className="flex flex-col gap-2.5">
                  {imgSrcPath && previewUrlForPath(imgSrcPath) ? (
                    <div className="group relative aspect-video overflow-hidden rounded-xl border border-[var(--studio-border)] bg-[var(--studio-surface-2)]">
                      <img
                        src={previewUrlForPath(imgSrcPath)}
                        alt="修图原图"
                        onClick={() =>
                          openMediaLightbox({
                            url: previewUrlForPath(imgSrcPath),
                            kind: 'image',
                            title: '修图原图'
                          })
                        }
                        className="size-full object-cover cursor-zoom-in"
                      />
                      <div className="absolute right-2 top-2 flex items-center gap-1.5">
                        <Button
                          size="xs"
                          variant="secondary"
                          onClick={async () => {
                            const files = await telaApi.pickMediaFiles('image', false)
                            if (files[0]) setImgSrcPath(await stagePickedMedia(files[0]))
                          }}
                        >
                          更换原图
                        </Button>
                        <button
                          type="button"
                          title="清除原图"
                          onClick={() => setImgSrcPath(null)}
                          className="flex size-7 items-center justify-center rounded-lg bg-black/65 text-white hover:bg-rose-600 cursor-pointer"
                        >
                          <IconX className="size-4" />
                        </button>
                      </div>
                    </div>
                  ) : (
                    <div className="relative flex items-center">
                      <button
                        type="button"
                        onClick={async () => {
                          const files = await telaApi.pickMediaFiles('image', false)
                          if (files[0]) setImgSrcPath(await stagePickedMedia(files[0]))
                        }}
                        className="flex flex-1 items-center justify-center gap-2 rounded-xl border border-dashed border-[var(--studio-border-strong)] bg-[var(--studio-surface-2)]/45 py-4 px-4 text-sm font-medium text-foreground transition hover:border-[var(--studio-accent)] cursor-pointer"
                      >
                        <IconUpload className="size-5 shrink-0 text-[var(--studio-accent)]" />
                        <span className="truncate max-w-[260px]">
                          {imgSrcPath ? shortName(imgSrcPath) : '选择需要精修的原图'}
                        </span>
                      </button>
                      {imgSrcPath && (
                        <button
                          type="button"
                          title="清除原图"
                          onClick={() => setImgSrcPath(null)}
                          className="absolute right-2.5 rounded-md p-1 text-muted-foreground hover:bg-[var(--studio-surface-3)] hover:text-rose-500 cursor-pointer"
                        >
                          <IconX className="size-4" />
                        </button>
                      )}
                    </div>
                  )}
                  {hasIdeogram && (
                    <div className="flex items-center justify-between rounded-xl border border-[var(--studio-border)] bg-[var(--studio-surface-2)]/50 px-3.5 py-2.5 text-sm">
                      <span>锁死未修改区域背景 (Snapback)</span>
                      <Switch checked={imgSnapback} onCheckedChange={setImgSnapback} />
                    </div>
                  )}
                </div>
              )}

              <div className="flex flex-col gap-2">
                <label className="text-sm font-semibold text-foreground">
                  {imgMode === 'edit' ? '修图指令' : '画面描述'}
                </label>
                <Textarea
                  rows={5}
                  value={imgPrompt}
                  onChange={(e) => setImgPrompt(e.target.value)}
                  placeholder={
                    imgMode === 'edit'
                      ? '例如：把外套换成黑色皮衣，黄昏暖光，其余人脸和背景保持不变'
                      : '例如：中画幅电影剧照，雨后玻璃窗前的咖啡馆，温暖琥珀灯光，85mm 浅景深'
                  }
                  className="text-[15.5px] leading-relaxed min-h-[132px]"
                />
              </div>

              <div className="flex flex-col gap-2">
                <span className="text-sm font-semibold text-foreground">画幅比例</span>
                <div className="grid grid-cols-5 gap-1.5">
                  {QUICK_RATIO_OPTIONS.map((opt) => {
                    const active = imgRatio === opt.value
                    return (
                      <button
                        key={opt.value}
                        type="button"
                        onClick={() => setImgRatio(opt.value)}
                        className={cn(
                          'flex flex-col items-center justify-center gap-1 rounded-xl py-2 px-1 text-[12px] font-medium tabular-nums transition cursor-pointer',
                          active
                            ? 'bg-[var(--studio-primary)] text-[var(--studio-primary-ink)] shadow-xs'
                            : 'bg-[var(--studio-surface-2)] text-muted-foreground hover:bg-[var(--studio-surface-3)] hover:text-foreground'
                        )}
                      >
                        <AspectRatioFrameIcon
                          iconW={opt.iconW}
                          iconH={opt.iconH}
                          active={active}
                        />
                        <span className="leading-none">{opt.value}</span>
                      </button>
                    )
                  })}
                </div>
              </div>

              <div className="flex flex-col gap-2">
                <span className="text-sm font-semibold text-foreground">输出分辨率等级</span>
                <div className="grid grid-cols-3 gap-2">
                  {[
                    { mp: 1.0, label: '1K 标准' },
                    { mp: 2.2, label: '2K 高清' },
                    { mp: 4.0, label: '4K 海报级' }
                  ].map((opt) => (
                    <button
                      key={opt.mp}
                      type="button"
                      onClick={() => setImgMp(opt.mp)}
                      className={cn(
                        'rounded-xl py-2.5 text-[13px] font-semibold transition cursor-pointer',
                        imgMp === opt.mp
                          ? 'bg-[var(--studio-primary)] text-[var(--studio-primary-ink)]'
                          : 'bg-[var(--studio-surface-2)] text-muted-foreground hover:text-foreground'
                      )}
                    >
                      {opt.label}
                    </button>
                  ))}
                </div>
              </div>
            </>
          )}

          {tab === 'upscale' && (
            <>
              <div className="flex flex-col gap-2.5">
                <div className="flex items-center justify-between">
                  <span className="text-sm font-semibold text-foreground">选择待超清放大的视频</span>
                  {upSourcePath && (
                    <button
                      type="button"
                      onClick={() => setUpSourcePath(null)}
                      className="text-xs text-muted-foreground hover:text-rose-500 cursor-pointer"
                    >
                      清除已选
                    </button>
                  )}
                </div>
                <button
                  type="button"
                  onClick={async () => {
                    const files = await telaApi.pickMediaFiles('video', false)
                    if (files[0]) setUpSourcePath(files[0])
                  }}
                  className="flex flex-col items-center justify-center gap-2.5 rounded-2xl border-2 border-dashed border-[var(--studio-border-strong)] bg-[var(--studio-surface-2)]/45 px-4 py-9 text-center transition hover:border-[var(--studio-accent)] cursor-pointer"
                >
                  <IconUpload className="size-8 text-[var(--studio-accent)]" />
                  <div className="max-w-full truncate text-sm font-semibold text-foreground">
                    {upSourcePath ? shortName(upSourcePath) : '点击选择本地 MP4 / MOV 视频'}
                  </div>
                  <div className="text-xs text-muted-foreground">
                    自动保留原始帧率与立体声音轨，放大后支持直接卷帘对比
                  </div>
                </button>
              </div>

              <div className="flex flex-col gap-2">
                <div className="flex items-center justify-between">
                  <span className="text-sm font-semibold text-foreground">超分引擎</span>
                  <button
                    type="button"
                    onClick={() => setHomeSection('models')}
                    className="text-xs text-[var(--studio-accent)] hover:underline cursor-pointer"
                  >
                    去模型中心下载更多
                  </button>
                </div>
                <div className="grid grid-cols-2 gap-2">
                  {(
                    [
                      {
                        key: 'relayvsr' as const,
                        label: 'RelayVSR 2x',
                        desc: '极速 2 倍放大，低显存友好',
                        ready: hasRelayvsr
                      },
                      {
                        key: 'relayvsr-x4' as const,
                        label: 'RelayVSR 4x',
                        desc: '1 步直出 4 倍高清画质',
                        ready: hasRelayvsrX4
                      },
                      {
                        key: 'seedvr2' as const,
                        label: 'SeedVR2 3B',
                        desc: '3D 时序质感超分，纹理自然',
                        ready: hasSeedvr23b
                      },
                      {
                        key: 'seedvr2-7b' as const,
                        label: 'SeedVR2 7B',
                        desc: '旗舰锐化，特写细节拉满',
                        ready: hasSeedvr27b
                      }
                    ] as const
                  ).map((opt) => (
                    <button
                      key={opt.key}
                      type="button"
                      onClick={() => {
                        if (doctor && !opt.ready) {
                          pushToast(
                            'info',
                            `未安装「${opt.label}」权重，请前往「模型中心 → 高清放大」一键下载`
                          )
                          return
                        }
                        setUpscaler(opt.key)
                      }}
                      className={cn(
                        'flex flex-col gap-1 rounded-xl border p-3 text-left transition',
                        doctor && !opt.ready
                          ? 'cursor-not-allowed border-[var(--studio-border)] bg-[var(--studio-surface-2)]/30 opacity-55'
                          : upscaler === opt.key
                            ? 'cursor-pointer border-[var(--studio-accent)] bg-blue-500/8'
                            : 'cursor-pointer border-[var(--studio-border)] bg-[var(--studio-surface-2)]/45 hover:border-[var(--studio-border-strong)]'
                      )}
                    >
                      <div className="flex items-center justify-between gap-1">
                        <span className="text-[13.5px] font-semibold text-foreground">{opt.label}</span>
                        {doctor && (
                          <Badge variant={opt.ready ? 'success' : 'secondary'}>
                            {opt.ready ? '已就绪' : '未安装'}
                          </Badge>
                        )}
                      </div>
                      <span className="text-[11.5px] text-muted-foreground">{opt.desc}</span>
                    </button>
                  ))}
                </div>

                {doctor && !anyUpscalerReady && (
                  <div className="flex items-center justify-between gap-2 rounded-xl border border-amber-500/35 bg-amber-500/8 px-3.5 py-2.5 text-xs text-amber-700 dark:text-amber-300">
                    <span>尚未安装超分模型，请前往模型中心按需下载</span>
                    <Button size="xs" variant="secondary" onClick={() => setHomeSection('models')}>
                      前往模型中心
                    </Button>
                  </div>
                )}
              </div>
            </>
          )}
        </div>

        {/* 底部主操作栏 */}
        <div className="shrink-0 border-t border-[var(--studio-border)] p-4">
          {isLiveRunning ? (
            <div className="flex items-center gap-2">
              <Button size="lg" variant="secondary" disabled className="flex-1">
                <IconLoader2 className="size-5 animate-spin text-[var(--studio-accent)]" />
                {activeLiveJob ? activeLiveJob.phaseLabel : '推理生成中…'}
              </Button>
              <Button size="lg" variant="destructive" onClick={() => void cancelRender()}>
                <IconPlayerStop className="size-5" />
                停止
              </Button>
            </div>
          ) : (
            <Button
              size="lg"
              className="w-full h-11 text-[15px]"
              onClick={() => {
                if (tab === 'video') void handleRunVideo()
                else if (tab === 'image') void handleRunImage()
                else void handleRunUpscale()
              }}
            >
              {tab === 'video' ? (
                <>
                  <IconBolt className="size-5" />
                  立即生成视频
                </>
              ) : tab === 'image' ? (
                <>
                  <IconWand className="size-5" />
                  {imgMode === 'edit' ? '立即执行精修' : '立即生成高清图片'}
                </>
              ) : (
                <>
                  <IconSparkles className="size-5" />
                  立即 2x 超清放大
                </>
              )}
            </Button>
          )}
        </div>
      </aside>

      {/* 右侧成果审片舞台 + 历史条 */}
      <section className="flex min-w-0 flex-1 flex-col overflow-hidden">
        {/* 顶栏操作 */}
        <div className="flex h-13 shrink-0 items-center justify-between gap-3 border-b border-[var(--studio-border)] bg-[var(--studio-surface)] px-5">
          <div className="flex items-center gap-2.5 min-w-0">
            <span className="truncate text-[15px] font-semibold text-foreground">
              {selectedItem ? selectedItem.prompt : '成果预览舞台'}
            </span>
            {selectedItem?.width && selectedItem.height && (
              <Badge variant="secondary" className="font-mono tabular-nums">
                {selectedItem.width}×{selectedItem.height}
              </Badge>
            )}
            {selectedItem?.wallMs && (
              <Badge variant="success" className="font-mono tabular-nums">
                {(selectedItem.wallMs / 1000).toFixed(1)}s
              </Badge>
            )}
          </div>

          {selectedItem && (
            <div className="flex items-center gap-2 shrink-0">
              {selectedItem.sourceRelPath && (
                <Button
                  variant={compareOn ? 'accent' : 'secondary'}
                  size="sm"
                  onClick={() => setCompareOn((v) => !v)}
                >
                  <IconColumns className="size-4" />
                  卷帘对比
                </Button>
              )}
              {selectedItem.kind === 'video' && (
                <Button
                  variant="secondary"
                  size="sm"
                  disabled={isLiveRunning}
                  onClick={() => void handleRunUpscale(selectedItem.relPath, true)}
                >
                  <IconSparkles className="size-4 text-[var(--studio-accent)]" />
                  2x 超清
                </Button>
              )}
              <Button
                variant="default"
                size="sm"
                onClick={() => void promoteQuickItemToProject(selectedItem.id)}
              >
                <IconArrowUpRight className="size-4" />
                转入导演台精剪
              </Button>
              <Button
                variant="ghost"
                size="icon-sm"
                title="在文件夹中定位"
                onClick={() => void telaApi.revealProjectFile(selectedItem.relPath).catch(() => {})}
              >
                <IconFolderOpen className="size-4.5" />
              </Button>
              <Button
                variant="ghost"
                size="icon-sm"
                title="删除此作品"
                onClick={() => void handleDelete(selectedItem.id)}
              >
                <IconTrash className="size-4.5 text-muted-foreground hover:text-rose-500" />
              </Button>
            </div>
          )}
        </div>

        {/* 主预览区（直角广播审片画框，无圆角裁切） */}
        <div className="studio-stage-bg relative flex min-h-0 flex-1 items-center justify-center overflow-hidden p-4">
          {isLiveRunning && activeLiveJob?.previewUrl ? (
            <div className="flex flex-col items-center gap-4">
              <img
                src={activeLiveJob.previewUrl}
                alt="实时预览"
                className="max-h-[calc(100vh-310px)] max-w-full border border-[var(--studio-border-strong)] object-contain shadow-2xl"
              />
              <div className="flex w-80 flex-col gap-1.5 rounded-xl border border-[var(--studio-border)] bg-[var(--studio-surface)]/95 p-3 shadow-lg">
                <div className="flex items-center justify-between text-xs font-semibold">
                  <span>{activeLiveJob.phaseLabel}</span>
                  <span className="font-mono text-[var(--studio-accent)]">{activeLiveJob.progress}%</span>
                </div>
                <Progress value={Math.max(4, activeLiveJob.progress)} />
              </div>
            </div>
          ) : isLiveRunning ? (
            <div className="flex w-88 flex-col items-center gap-3.5 rounded-2xl border border-[var(--studio-border)] bg-[var(--studio-surface)]/95 p-6 shadow-xl">
              <IconLoader2 className="size-9 animate-spin text-[var(--studio-accent)]" />
              <div className="text-sm font-semibold text-foreground">
                {activeLiveJob?.phaseLabel || '正在准备本地推理引擎…'}
              </div>
              <Progress value={Math.max(8, activeLiveJob?.progress || 8)} className="w-full" />
              <div className="text-xs text-muted-foreground tabular-nums">
                {activeLiveJob?.progress ? `${activeLiveJob.progress}%` : 'GPU 计算中，请稍候'}
              </div>
            </div>
          ) : selectedItem ? (
            compareOn && selectedItem.sourceRelPath ? (
              <BeforeAfterSlider
                kind={selectedItem.kind === 'image' ? 'image' : 'video'}
                leftUrl={buildMediaUrl(selectedItem.sourceRelPath)}
                rightUrl={buildMediaUrl(selectedItem.relPath)}
                leftLabel="处理前原片"
                rightLabel={selectedItem.kind === 'upscale' ? '2x 超清结果' : '精修结果'}
                muted={false}
              />
            ) : selectedItem.kind === 'image' ? (
              <img
                src={buildMediaUrl(selectedItem.relPath)}
                alt={selectedItem.prompt}
                onClick={() =>
                  openMediaLightbox({
                    id: selectedItem.id,
                    url: buildMediaUrl(selectedItem.relPath),
                    kind: 'image',
                    title: selectedItem.prompt,
                    badge:
                      selectedItem.width && selectedItem.height
                        ? `${selectedItem.width}×${selectedItem.height}`
                        : '静帧'
                  })
                }
                className="max-h-full max-w-full cursor-zoom-in object-contain shadow-2xl"
              />
            ) : (
              <video
                key={selectedItem.relPath}
                src={buildMediaUrl(selectedItem.relPath)}
                controls
                autoPlay
                loop
                playsInline
                className="max-h-full max-w-full bg-black shadow-2xl"
              />
            )
          ) : (
            <div className="flex flex-col items-center gap-3 text-center">
              <div className="flex size-16 items-center justify-center rounded-2xl border border-[var(--studio-border)] bg-[var(--studio-surface)] text-muted-foreground">
                <IconBolt className="size-8" />
              </div>
              <div className="text-base font-semibold text-foreground">一屏零门槛快速出片</div>
              <div className="text-sm text-muted-foreground max-w-sm">
                在左侧输入一句话即可生成带原生立体声的视频、原生静帧或 2x 超清放大，满意后一键转入导演台继续精剪
              </div>
            </div>
          )}
        </div>

        {/* 底部历史作品带（仅横向滚动 + 支持下拉收起 / 上拉展开） */}
        <div
          style={{
            height: `${
              recentDragHeight ??
              (recentCollapsed ? RECENT_DRAWER_COLLAPSED_H : RECENT_DRAWER_EXPANDED_H)
            }px`
          }}
          className={cn(
            'relative flex shrink-0 flex-col overflow-hidden border-t border-[var(--studio-border)] bg-[var(--studio-surface)]',
            recentDragHeight === null && 'transition-[height] duration-200 ease-out'
          )}
        >
          {/* 顶部拖拽把手与标题栏（下拉收起 / 上拉展开 / 点击切换） */}
          <div
            onPointerDown={startRecentDrawerDrag}
            title={recentCollapsed ? '上拉或点击展开最近创作' : '下拉或点击收起最近创作'}
            className="group relative flex h-[39px] shrink-0 cursor-ns-resize select-none items-center justify-between gap-2 px-4 text-xs font-semibold text-muted-foreground hover:bg-[var(--studio-surface-2)]/55"
          >
            <span className="pointer-events-none absolute left-1/2 top-1.5 h-1 w-9 -translate-x-1/2 rounded-full bg-[var(--studio-border-strong)] transition-colors group-hover:bg-[var(--studio-accent)]/70" />
            <div className="flex min-w-0 items-center gap-2">
              <span className="text-foreground">最近快速创作</span>
              <span className="font-mono tabular-nums text-muted-foreground">({history.length})</span>
            </div>
            <button
              type="button"
              onClick={() => setRecentCollapsed((v) => !v)}
              className="inline-flex h-6 shrink-0 items-center gap-1 rounded-md px-2 text-xs font-medium text-muted-foreground transition hover:bg-[var(--studio-surface-2)] hover:text-foreground cursor-pointer"
            >
              {recentCollapsed ? (
                <>
                  <IconChevronUp className="size-3.5" />
                  展开
                </>
              ) : (
                <>
                  <IconChevronDown className="size-3.5" />
                  收起
                </>
              )}
            </button>
          </div>

          {/* 严格仅横向滚动的单行作品带（固定 120px 内部空间，彻底消除纵向滚动条与裁切） */}
          {history.length === 0 ? (
            <div className="mx-4 mb-3 flex h-[104px] shrink-0 items-center justify-center rounded-xl border border-dashed border-[var(--studio-border)] text-xs text-muted-foreground">
              暂无历史作品
            </div>
          ) : (
            <div
              ref={setRecentStripEl}
              className="flex h-[120px] shrink-0 flex-nowrap items-center gap-2.5 overflow-x-auto overflow-y-hidden px-4 pt-1 pb-2.5"
            >
              {history.map((item) => {
                const active = item.id === selectedItem?.id
                const thumb =
                  item.kind === 'image'
                    ? buildMediaUrl(item.relPath)
                    : item.thumbRelPath
                      ? buildMediaUrl(item.thumbRelPath)
                      : ''
                return (
                  <button
                    key={item.id}
                    type="button"
                    onClick={() => setSelectedId(item.id)}
                    className={cn(
                      'group relative flex h-[88px] w-[152px] shrink-0 overflow-hidden rounded-xl border-2 bg-[#141518] text-left transition cursor-pointer',
                      active
                        ? 'border-[var(--studio-accent)] shadow-md'
                        : 'border-transparent opacity-80 hover:opacity-100'
                    )}
                  >
                    {thumb ? (
                      <img src={thumb} alt="" className="size-full object-cover" />
                    ) : (
                      <div className="flex size-full items-center justify-center text-white/50">
                        <IconMovie className="size-6" />
                      </div>
                    )}
                    <span className="absolute left-1.5 top-1.5 rounded bg-black/75 px-1.5 py-0.5 text-[11px] font-semibold text-white">
                      {item.kind === 'image' ? '静帧' : item.kind === 'upscale' ? '2x超清' : '视频'}
                    </span>
                    <span className="absolute bottom-1 right-1.5 rounded bg-black/70 px-1.5 py-0.5 text-[10.5px] text-white/85">
                      {formatRelativeTime(item.createdAt)}
                    </span>
                  </button>
                )
              })}
            </div>
          )}
        </div>
      </section>
    </div>
  )
}
