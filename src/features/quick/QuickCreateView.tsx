import React, { useEffect, useState } from 'react'
import {
  IconArrowUpRight,
  IconBolt,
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
import { openMediaLightbox } from '@pixlab-studio/studio'
import { buildMediaUrl, telaApi } from '@/shared/lib/telaBridge'
import { formatRelativeTime, QUALITY_PRESETS } from '@/shared/lib/directorHelpers'
import { useStudioStore } from '@/stores/useStudioStore'
import type { DirectorQualityPreset, QuickOutputItem } from '@/shared/types/director'
import { cn } from '@/lib/utils'

type QuickMode = 'video' | 'image' | 'upscale'

const RATIOS = ['16:9', '9:16', '1:1', '4:3', '21:9']

export const QuickCreateView: React.FC = () => {
  const doctor = useStudioStore((s) => s.doctor)
  const liveJobs = useStudioStore((s) => s.liveJobs)
  const setHomeSection = useStudioStore((s) => s.setHomeSection)
  const promoteQuickItemToProject = useStudioStore((s) => s.promoteQuickItemToProject)
  const cancelRender = useStudioStore((s) => s.cancelRender)
  const clearJobError = useStudioStore((s) => s.clearJobError)
  const refreshEngineStatus = useStudioStore((s) => s.refreshEngineStatus)
  const pushToast = useStudioStore((s) => s.pushToast)

  const hasRelayvsr = Boolean(doctor?.inventory.hasRelayvsr)
  const hasSeedvr2 = Boolean(doctor?.inventory.hasSeedvr2)
  const hasIdeogram = Boolean(doctor?.inventory.hasIdeogram)
  const anyUpscalerReady = hasRelayvsr || hasSeedvr2

  const [tab, setTab] = useState<QuickMode>('video')
  const [history, setHistory] = useState<QuickOutputItem[]>([])
  const [selectedId, setSelectedId] = useState<string | null>(null)
  const [compareOn, setCompareOn] = useState(false)
  const [busy, setBusy] = useState(false)

  // 视频参数
  const [vidPrompt, setVidPrompt] = useState('')
  const [vidRatio, setVidRatio] = useState('16:9')
  const [vidDuration, setVidDuration] = useState(5)
  const [vidPreset, setVidPreset] = useState<DirectorQualityPreset>('turbo_draft')
  const [vidAudio, setVidAudio] = useState<'generate' | 'mute'>('generate')
  const [firstFramePath, setFirstFramePath] = useState<string | null>(null)
  const [lastFramePath, setLastFramePath] = useState<string | null>(null)
  const [refPaths, setRefPaths] = useState<string[]>([])

  // 图像参数
  const [imgMode, setImgMode] = useState<'generate' | 'edit'>('generate')
  const [imgPrompt, setImgPrompt] = useState('')
  const [imgRatio, setImgRatio] = useState('16:9')
  const [imgMp, setImgMp] = useState(1.0)
  const [imgSrcPath, setImgSrcPath] = useState<string | null>(null)
  const [imgSnapback, setImgSnapback] = useState(true)

  // 超清参数
  const [upSourcePath, setUpSourcePath] = useState<string | null>(null)
  const [upscaler, setUpscaler] = useState<'relayvsr' | 'seedvr2'>('relayvsr')

  // 当模型清单就绪后，自动选中已安装的超分引擎，避免停留在未安装选项导致提交失败
  useEffect(() => {
    if (!doctor) return
    if (upscaler === 'seedvr2' && !hasSeedvr2 && hasRelayvsr) {
      setUpscaler('relayvsr')
    } else if (upscaler === 'relayvsr' && !hasRelayvsr && hasSeedvr2) {
      setUpscaler('seedvr2')
    }
  }, [doctor, hasRelayvsr, hasSeedvr2, upscaler])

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

  const selectedItem = history.find((x) => x.id === selectedId) || history[0] || null
  const liveJob = liveJobs['quick_lab']
  const activeLiveJob =
    liveJob &&
    (liveJob.status === 'queued' || liveJob.status === 'in_progress' || liveJob.status === 'saving')
      ? liveJob
      : null
  const isLiveRunning = busy || Boolean(activeLiveJob)

  const resolveReadyUpscaler = (preferred: 'relayvsr' | 'seedvr2'): 'relayvsr' | 'seedvr2' | null => {
    if (doctor) {
      if (preferred === 'relayvsr' && hasRelayvsr) return 'relayvsr'
      if (preferred === 'seedvr2' && hasSeedvr2) return 'seedvr2'
      if (hasRelayvsr) return 'relayvsr'
      if (hasSeedvr2) return 'seedvr2'
      return null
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
    clearJobError('quick_lab')
    setBusy(true)
    try {
      const item = await telaApi.quickRunVideo({
        prompt: vidPrompt.trim(),
        aspectRatio: vidRatio,
        durationSec: vidDuration,
        preset: vidPreset,
        audioMode: vidAudio,
        firstFramePath,
        lastFramePath,
        refImagePaths: refPaths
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
    let chosen: 'relayvsr' | 'seedvr2' = upscaler
    if (doctor) {
      const selectedReady = chosen === 'relayvsr' ? hasRelayvsr : hasSeedvr2
      if (!selectedReady) {
        if (allowFallback) {
          const fallback = resolveReadyUpscaler(chosen)
          if (!fallback) {
            pushToast('error', '尚未安装超清放大模型，请先前往「模型中心」下载「2x 极速超清增强包（RelayVSR）」')
            setHomeSection('models')
            return
          }
          chosen = fallback
        } else if (chosen === 'seedvr2') {
          pushToast(
            'error',
            hasRelayvsr
              ? '未安装 SeedVR2 超分权重，请切换为已就绪的「RelayVSR 2x」'
              : '未安装超清放大模型，请前往「模型中心」安装 RelayVSR 2x'
          )
          return
        } else {
          pushToast('error', '尚未安装 RelayVSR 2x 超清模型，请先前往「模型中心」一键下载')
          setHomeSection('models')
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

              {/* 参考素材快捷槽 */}
              <div className="flex flex-col gap-2.5">
                <span className="text-sm font-semibold text-foreground">参考画面（选填）</span>
                <div className="grid grid-cols-2 gap-2.5">
                  <div className="flex items-center justify-between gap-2 rounded-xl border border-[var(--studio-border)] bg-[var(--studio-surface-2)]/50 px-3 py-2.5">
                    <button
                      type="button"
                      onClick={async () => {
                        const res = await telaApi.pickMediaFiles('image', false)
                        if (res[0]) setFirstFramePath(res[0])
                      }}
                      className="flex min-w-0 flex-1 items-center gap-2 text-left text-[13px] font-medium text-foreground cursor-pointer"
                    >
                      <IconPhoto className="size-4.5 shrink-0 text-[var(--studio-accent)]" />
                      <span className="truncate">{firstFramePath ? shortName(firstFramePath) : '指定首帧图'}</span>
                    </button>
                    {firstFramePath && (
                      <button type="button" onClick={() => setFirstFramePath(null)} className="text-muted-foreground hover:text-rose-500 cursor-pointer">
                        <IconX className="size-4" />
                      </button>
                    )}
                  </div>

                  <div className="flex items-center justify-between gap-2 rounded-xl border border-[var(--studio-border)] bg-[var(--studio-surface-2)]/50 px-3 py-2.5">
                    <button
                      type="button"
                      onClick={async () => {
                        const res = await telaApi.pickMediaFiles('image', false)
                        if (res[0]) setLastFramePath(res[0])
                      }}
                      className="flex min-w-0 flex-1 items-center gap-2 text-left text-[13px] font-medium text-foreground cursor-pointer"
                    >
                      <IconPhoto className="size-4.5 shrink-0 text-emerald-500" />
                      <span className="truncate">{lastFramePath ? shortName(lastFramePath) : '指定尾帧图'}</span>
                    </button>
                    {lastFramePath && (
                      <button type="button" onClick={() => setLastFramePath(null)} className="text-muted-foreground hover:text-rose-500 cursor-pointer">
                        <IconX className="size-4" />
                      </button>
                    )}
                  </div>
                </div>

                <div className="flex flex-wrap items-center gap-2">
                  <Button
                    variant="secondary"
                    size="sm"
                    onClick={async () => {
                      const files = await telaApi.pickMediaFiles('image', true)
                      if (files.length) setRefPaths((prev) => [...prev, ...files].slice(0, 6))
                    }}
                  >
                    <IconPlus className="size-4" />
                    添加主体参考图 ({refPaths.length}/6)
                  </Button>
                  {refPaths.length > 0 && (
                    <Button variant="ghost" size="sm" onClick={() => setRefPaths([])}>
                      清空参考
                    </Button>
                  )}
                </div>

                {refPaths.length > 0 && (
                  <div className="flex flex-wrap gap-1.5">
                    {refPaths.map((rp, idx) => (
                      <div
                        key={`${rp}-${idx}`}
                        className="inline-flex max-w-full items-center gap-1.5 rounded-lg border border-emerald-500/30 bg-emerald-500/8 px-2 py-1 text-xs"
                      >
                        <button
                          type="button"
                          title="点击插入到描述中"
                          onClick={() => {
                            const tag = `<Picture ${idx + 1}>`
                            setVidPrompt((prev) => (prev.trim() ? `${prev.trim()} ${tag}` : `${tag} `))
                          }}
                          className="truncate max-w-[140px] font-medium text-emerald-700 dark:text-emerald-300 cursor-pointer hover:underline"
                        >
                          图{idx + 1} · {shortName(rp)}
                        </button>
                        <button
                          type="button"
                          title="移除此参考图"
                          onClick={() => setRefPaths((prev) => prev.filter((_, i) => i !== idx))}
                          className="text-muted-foreground hover:text-rose-500 cursor-pointer"
                        >
                          <IconX className="size-3.5" />
                        </button>
                      </div>
                    ))}
                  </div>
                )}
              </div>

              {/* 画幅与时长 */}
              <div className="flex flex-col gap-2">
                <span className="text-sm font-semibold text-foreground">画幅比例</span>
                <div className="grid grid-cols-5 gap-1.5">
                  {RATIOS.map((r) => (
                    <button
                      key={r}
                      type="button"
                      onClick={() => setVidRatio(r)}
                      className={cn(
                        'rounded-xl py-2 text-[13px] font-medium transition cursor-pointer',
                        vidRatio === r
                          ? 'bg-[var(--studio-primary)] text-[var(--studio-primary-ink)]'
                          : 'bg-[var(--studio-surface-2)] text-muted-foreground hover:text-foreground'
                      )}
                    >
                      {r}
                    </button>
                  ))}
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
                  <div className="relative flex items-center">
                    <button
                      type="button"
                      onClick={async () => {
                        const files = await telaApi.pickMediaFiles('image', false)
                        if (files[0]) setImgSrcPath(files[0])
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
                  {RATIOS.map((r) => (
                    <button
                      key={r}
                      type="button"
                      onClick={() => setImgRatio(r)}
                      className={cn(
                        'rounded-xl py-2 text-[13px] font-medium transition cursor-pointer',
                        imgRatio === r
                          ? 'bg-[var(--studio-primary)] text-[var(--studio-primary-ink)]'
                          : 'bg-[var(--studio-surface-2)] text-muted-foreground hover:text-foreground'
                      )}
                    >
                      {r}
                    </button>
                  ))}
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
                <span className="text-sm font-semibold text-foreground">超分引擎</span>
                <div className="grid grid-cols-2 gap-2.5">
                  <button
                    type="button"
                    onClick={() => setUpscaler('relayvsr')}
                    className={cn(
                      'flex flex-col gap-1 rounded-xl border p-3.5 text-left transition cursor-pointer',
                      upscaler === 'relayvsr'
                        ? 'border-[var(--studio-accent)] bg-blue-500/8'
                        : 'border-[var(--studio-border)] bg-[var(--studio-surface-2)]/45',
                      doctor && !hasRelayvsr && 'opacity-70'
                    )}
                  >
                    <div className="flex items-center justify-between gap-1">
                      <span className="text-sm font-semibold text-foreground">RelayVSR 2x</span>
                      {doctor && (
                        <Badge variant={hasRelayvsr ? 'success' : 'secondary'}>
                          {hasRelayvsr ? '已就绪' : '未安装'}
                        </Badge>
                      )}
                    </div>
                    <span className="text-xs text-muted-foreground">极速放大，3 秒出片，低显存友好</span>
                  </button>
                  <button
                    type="button"
                    onClick={() => {
                      if (doctor && !hasSeedvr2) {
                        pushToast(
                          'info',
                          hasRelayvsr
                            ? '当前未安装 TELA 兼容的 SeedVR2 权重（INT8/FP16 + EMA VAE），请使用已就绪的 RelayVSR 2x'
                            : '当前未安装 SeedVR2 权重，建议前往「模型中心」安装 RelayVSR 2x'
                        )
                        return
                      }
                      setUpscaler('seedvr2')
                    }}
                    className={cn(
                      'flex flex-col gap-1 rounded-xl border p-3.5 text-left transition',
                      doctor && !hasSeedvr2
                        ? 'cursor-not-allowed border-[var(--studio-border)] bg-[var(--studio-surface-2)]/30 opacity-55'
                        : upscaler === 'seedvr2'
                          ? 'cursor-pointer border-[var(--studio-accent)] bg-blue-500/8'
                          : 'cursor-pointer border-[var(--studio-border)] bg-[var(--studio-surface-2)]/45'
                    )}
                  >
                    <div className="flex items-center justify-between gap-1">
                      <span className="text-sm font-semibold text-foreground">SeedVR2 2x</span>
                      {doctor && (
                        <Badge variant={hasSeedvr2 ? 'success' : 'secondary'}>
                          {hasSeedvr2 ? '已就绪' : '未安装'}
                        </Badge>
                      )}
                    </div>
                    <span className="text-xs text-muted-foreground">电影质感精修超分，细节拉满</span>
                  </button>
                </div>

                {doctor && !anyUpscalerReady && (
                  <div className="flex items-center justify-between gap-2 rounded-xl border border-amber-500/35 bg-amber-500/8 px-3.5 py-2.5 text-xs text-amber-700 dark:text-amber-300">
                    <span>尚未安装超分模型，请先下载 RelayVSR 2x 包</span>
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

        {/* 底部历史作品带 */}
        <div className="flex h-34 shrink-0 flex-col border-t border-[var(--studio-border)] bg-[var(--studio-surface)] px-4 py-2.5">
          <div className="mb-2 flex items-center justify-between text-xs font-semibold text-muted-foreground">
            <span>最近快速创作 ({history.length})</span>
            <span>点击切换预览 · 支持一键转入导演台</span>
          </div>
          {history.length === 0 ? (
            <div className="flex flex-1 items-center justify-center rounded-xl border border-dashed border-[var(--studio-border)] text-xs text-muted-foreground">
              暂无历史作品
            </div>
          ) : (
            <div className="flex flex-1 items-center gap-2.5 overflow-x-auto pb-0.5">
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
                      'group relative flex h-22 w-38 shrink-0 overflow-hidden rounded-xl border-2 bg-[#141518] text-left transition cursor-pointer',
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
