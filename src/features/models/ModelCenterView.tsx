import React, { useEffect, useMemo, useState } from 'react'
import {
  IconAlertTriangle,
  IconArrowUpRight,
  IconBolt,
  IconBox,
  IconCheck,
  IconCircleCheck,
  IconCpu,
  IconDatabase,
  IconDownload,
  IconFolderOpen,
  IconFolderSymlink,
  IconPhoto,
  IconPlayerStop,
  IconRefresh,
  IconSparkles,
  IconTrash,
  IconVideo,
  IconX
} from '@tabler/icons-react'
import { Card, CardContent, CardDescription, CardFooter, CardHeader, CardTitle } from '@/components/ui/card'
import { Button } from '@/components/ui/button'
import { Badge } from '@/components/ui/badge'
import { Progress } from '@/components/ui/primitives'
import { Select, SelectContent, SelectGroup, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/controls'
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/popover'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle
} from '@/components/ui/dialog'
import { BRAND_CONFIG } from '@/shared/constants/brand'
import { formatBytes } from '@/shared/lib/directorHelpers'
import { telaApi } from '@/shared/lib/telaBridge'
import { useStudioStore } from '@/stores/useStudioStore'
import type { ModelFileSpec, ModelsStorageSummary } from '@/shared/types/director'
import { cn } from '@/lib/utils'

type PackFilter = 'all' | 'core' | 'turbo' | 'upscale' | 'image' | 'installed'

export const ModelCenterView: React.FC = () => {
  const doctor = useStudioStore((s) => s.doctor)
  const config = useStudioStore((s) => s.config)
  const paths = useStudioStore((s) => s.paths)
  const modelPacks = useStudioStore((s) => s.modelPacks)
  const downloads = useStudioStore((s) => s.downloads)
  const saveConfig = useStudioStore((s) => s.saveConfig)
  const refreshDoctor = useStudioStore((s) => s.refreshDoctor)
  const refreshModels = useStudioStore((s) => s.refreshModels)
  const downloadPack = useStudioStore((s) => s.downloadPack)
  const cancelDownload = useStudioStore((s) => s.cancelDownload)
  const pushToast = useStudioStore((s) => s.pushToast)

  const [filter, setFilter] = useState<PackFilter>('all')
  const [refreshing, setRefreshing] = useState(false)
  const [storage, setStorage] = useState<ModelsStorageSummary | null>(null)
  const [deleteTarget, setDeleteTarget] = useState<ModelFileSpec | null>(null)
  const [deleting, setDeleting] = useState(false)

  const loadStorage = async () => {
    try {
      const s = await telaApi.getModelsStorageSummary()
      setStorage(s)
    } catch {
      // ignore
    }
  }

  useEffect(() => {
    void loadStorage()
  }, [modelPacks, config?.comfyuiModelsDir])

  const handleRefreshAll = async () => {
    setRefreshing(true)
    try {
      await Promise.all([refreshDoctor(), refreshModels(), loadStorage()])
      pushToast('success', '硬件与本地模型库已重新扫描')
    } finally {
      setRefreshing(false)
    }
  }

  const handleLinkComfyModels = async () => {
    const dir = await telaApi.pickFolder('选择本机已有的 ComfyUI / 像素图图 models 目录')
    if (!dir) return
    await saveConfig({ comfyuiModelsDir: dir })
    await loadStorage()
    pushToast('success', '已关联外部模型目录，兼容权重将零复制直接复用')
  }

  const handleUnlinkComfyModels = async () => {
    await saveConfig({ comfyuiModelsDir: null })
    await loadStorage()
    pushToast('info', '已取消外部模型目录关联')
  }

  const confirmDeleteFile = async () => {
    if (!deleteTarget) return
    setDeleting(true)
    try {
      await telaApi.deleteModelFile(deleteTarget.destRel)
      setDeleteTarget(null)
      await Promise.all([refreshModels(), refreshDoctor(), loadStorage()])
      pushToast('info', `已清理本地模型文件：${deleteTarget.label}`)
    } catch (err) {
      pushToast('error', String(err))
    } finally {
      setDeleting(false)
    }
  }

  const vramGb = doctor ? (doctor.vramTotalMb / 1024).toFixed(1) : '--'
  const ramGb = doctor ? (doctor.ramTotalMb / 1024).toFixed(0) : '--'

  const filteredPacks = useMemo(() => {
    if (filter === 'all') return modelPacks
    if (filter === 'installed') return []
    return modelPacks.filter((p) => p.category === filter)
  }, [modelPacks, filter])

  const readinessItems = useMemo(() => {
    const inv = doctor?.inventory
    return [
      { label: '视频主模型', ok: Boolean(inv?.hasRef2va || inv?.hasFl2va) },
      { label: '文本编码器', ok: Boolean(inv?.hasTextEncoder) },
      { label: '音视频解码', ok: Boolean(inv?.hasVideoVae && inv?.hasAudioVae) },
      { label: '极速加速包', ok: Boolean(inv?.defaultRef2vaTurbo || inv?.defaultFl2vaTurbo) },
      { label: '2x 超清增强', ok: Boolean(inv?.hasRelayvsr || inv?.hasSeedvr2) }
    ]
  }, [doctor])

  const inventoryGroups = useMemo(() => {
    const inv = doctor?.inventory
    if (!inv) return []
    return [
      { key: 'dit', title: '视频 / 图像主模型', folder: 'diffusion_models', items: inv.diffusionModels },
      { key: 'te', title: '文本编码器', folder: 'text_encoders', items: inv.textEncoders },
      { key: 'vae', title: '音视频与图像解码器', folder: 'vae', items: inv.vaes },
      { key: 'lora', title: '加速与风格 LoRA', folder: 'loras', items: inv.loras },
      { key: 'up', title: '超清放大模型', folder: 'upscale_models', items: inv.upscalers },
      { key: 'rm', title: '角色固定卡 (RefMod)', folder: 'refmods', items: inv.refmods }
    ]
  }, [doctor])

  const totalInventoryCount = inventoryGroups.reduce((acc, g) => acc + g.items.length, 0)

  const filterTabs: Array<{ key: PackFilter; label: string; icon: React.ReactNode; count?: number }> = [
    { key: 'all', label: '全部方案', icon: <IconBox className="size-4" />, count: modelPacks.length },
    { key: 'core', label: '核心视频', icon: <IconVideo className="size-4" /> },
    { key: 'turbo', label: '极速加速', icon: <IconBolt className="size-4" /> },
    { key: 'upscale', label: '2x 超清', icon: <IconSparkles className="size-4" /> },
    { key: 'image', label: '静帧生图', icon: <IconPhoto className="size-4" /> },
    { key: 'installed', label: '已就绪权重', icon: <IconDatabase className="size-4" />, count: totalInventoryCount }
  ]

  return (
    <div className="studio-stage-bg flex-1 min-w-0 h-full overflow-y-auto px-8 py-7">
      <div className="mx-auto max-w-[1280px] flex flex-col gap-6">
        {/* 顶栏命令条 */}
        <div className="flex flex-wrap items-center justify-between gap-4">
          <div>
            <h1 className="text-2xl font-bold tracking-tight text-foreground">模型中心</h1>
            <p className="mt-1 text-sm text-muted-foreground">
              按显卡自动推荐权重方案，支持国内高速断点续传与 ComfyUI 零复制复用
            </p>
          </div>
          <div className="flex flex-wrap items-center gap-2">
            <Select
              value={config?.downloadMirror || 'modelscope'}
              onValueChange={(v) => void saveConfig({ downloadMirror: v })}
            >
              <SelectTrigger className="w-48 h-9.5 rounded-full bg-[var(--studio-surface)]">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectGroup>
                  <SelectItem value="modelscope">国内高速源 (ModelScope)</SelectItem>
                  <SelectItem value="hf-mirror">HF 镜像站 (hf-mirror)</SelectItem>
                  <SelectItem value="huggingface">官方源 (HuggingFace)</SelectItem>
                </SelectGroup>
              </SelectContent>
            </Select>
            {paths?.modelsDir && (
              <Button
                variant="secondary"
                size="pill"
                onClick={() => void telaApi.openLocalPath(paths.modelsDir)}
              >
                <IconFolderOpen />
                打开模型目录
              </Button>
            )}
            <Button
              variant="secondary"
              size="pill"
              disabled={refreshing}
              onClick={() => void handleRefreshAll()}
            >
              <IconRefresh className={cn(refreshing && 'animate-spin')} />
              刷新扫描
            </Button>
          </div>
        </div>

        {/* 紧凑 3 列大厂状态仪表带 */}
        <div className="grid grid-cols-1 gap-4 lg:grid-cols-3">
          {/* 1. 算力与推荐档位 */}
          <Card className="flex flex-col justify-between">
            <CardContent className="p-5 flex flex-col gap-3">
              <div className="flex items-start justify-between gap-2">
                <div className="flex items-center gap-3 min-w-0">
                  <div className="flex size-10 shrink-0 items-center justify-center rounded-xl bg-blue-500/12 text-[var(--studio-accent)]">
                    <IconCpu className="size-5.5" />
                  </div>
                  <div className="min-w-0">
                    <div className="truncate text-[15px] font-semibold text-foreground">
                      {doctor?.gpuName || '本机显卡检测中'}
                    </div>
                    <div className="font-mono text-xs tabular-nums text-muted-foreground mt-0.5">
                      显存 {vramGb} GB · 内存 {ramGb} GB · v{doctor?.telaVersion || '--'}
                    </div>
                  </div>
                </div>
                {doctor && (
                  <Badge variant={doctor.ok ? 'success' : 'warning'} className="shrink-0">
                    {doctor.ok ? '就绪' : '待补齐'}
                  </Badge>
                )}
              </div>

              {doctor && (
                <div className="flex flex-col gap-1.5">
                  <div className="flex items-center gap-2">
                    <Badge variant="accent">{doctor.recommendation.tierLabel}</Badge>
                  </div>
                  <p className="text-xs leading-relaxed text-muted-foreground line-clamp-2">
                    {doctor.recommendation.summary}
                  </p>
                </div>
              )}
            </CardContent>
          </Card>

          {/* 2. 能力就绪清单 & 本地占用 */}
          <Card className="flex flex-col justify-between">
            <CardContent className="p-5 flex flex-col gap-3">
              <div className="flex items-center justify-between">
                <div className="flex items-center gap-2 text-[14.5px] font-semibold text-foreground">
                  <IconDatabase className="size-4.5 text-[var(--studio-accent)]" />
                  核心权重状态
                </div>
                <span className="font-mono text-xs tabular-nums text-muted-foreground">
                  本地 {formatBytes(storage?.localBytes || 0)}
                </span>
              </div>
              <div className="flex flex-wrap gap-1.5">
                {readinessItems.map((it) => (
                  <span
                    key={it.label}
                    className={cn(
                      'inline-flex items-center gap-1 rounded-full border px-2.5 py-1 text-xs font-medium',
                      it.ok
                        ? 'border-emerald-500/25 bg-emerald-500/10 text-emerald-700 dark:text-emerald-300'
                        : 'border-[var(--studio-border)] bg-[var(--studio-surface-2)] text-muted-foreground'
                    )}
                  >
                    <span
                      className={cn(
                        'size-1.5 rounded-full',
                        it.ok ? 'bg-emerald-500' : 'bg-muted-foreground/45'
                      )}
                    />
                    {it.label}
                  </span>
                ))}
              </div>
              <div className="text-xs text-muted-foreground">
                已识别可用权重 <span className="font-mono font-semibold text-foreground">{totalInventoryCount}</span> 个
              </div>
            </CardContent>
          </Card>

          {/* 3. ComfyUI / 像素图图零复制复用 */}
          <Card className="flex flex-col justify-between">
            <CardContent className="p-5 flex flex-col justify-between gap-3 h-full">
              <div className="flex items-start justify-between gap-2">
                <div className="flex items-center gap-2.5 min-w-0">
                  <div className="flex size-10 shrink-0 items-center justify-center rounded-xl bg-emerald-500/12 text-emerald-600 dark:text-emerald-400">
                    <IconFolderSymlink className="size-5" />
                  </div>
                  <div className="min-w-0">
                    <div className="text-[14.5px] font-semibold text-foreground">零复制共享模型目录</div>
                    <div className="mt-0.5 truncate font-mono text-xs text-muted-foreground">
                      {config?.comfyuiModelsDir || '未关联外部 ComfyUI / 像素图图目录'}
                    </div>
                  </div>
                </div>
                {config?.comfyuiModelsDir && (
                  <Tooltip>
                    <TooltipTrigger asChild>
                      <Button variant="ghost" size="icon-xs" onClick={() => void handleUnlinkComfyModels()}>
                        <IconX />
                      </Button>
                    </TooltipTrigger>
                    <TooltipContent>取消关联</TooltipContent>
                  </Tooltip>
                )}
              </div>

              <div className="flex items-center justify-between gap-2">
                <button
                  type="button"
                  onClick={() => void telaApi.openExternalUrl(BRAND_CONFIG.pixlab.websiteUrl)}
                  className="inline-flex items-center gap-1 text-xs font-medium text-[var(--studio-accent)] hover:underline cursor-pointer truncate"
                >
                  <span>搭配像素图图统一管模型</span>
                  <IconArrowUpRight className="size-3.5 shrink-0" />
                </button>
                <Button size="sm" variant={config?.comfyuiModelsDir ? 'secondary' : 'default'} onClick={() => void handleLinkComfyModels()}>
                  {config?.comfyuiModelsDir ? '更换目录' : '关联目录'}
                </Button>
              </div>
            </CardContent>
          </Card>
        </div>

        {/* 硬件警告条（仅异常时显示） */}
        {doctor && doctor.recommendation.warnings.length > 0 && (
          <div className="flex flex-col gap-1.5 rounded-2xl border border-amber-500/30 bg-amber-500/10 px-4 py-3">
            {doctor.recommendation.warnings.map((w, i) => (
              <div key={i} className="flex items-center gap-2 text-[13px] text-amber-800 dark:text-amber-200">
                <IconAlertTriangle className="size-4 shrink-0" />
                <span>{w}</span>
              </div>
            ))}
          </div>
        )}

        {/* 分类导航胶囊 */}
        <div className="flex flex-wrap items-center justify-between gap-3 border-b border-[var(--studio-border)] pb-3">
          <div className="flex flex-wrap items-center gap-1.5">
            {filterTabs.map((t) => {
              const active = filter === t.key
              return (
                <button
                  key={t.key}
                  type="button"
                  onClick={() => setFilter(t.key)}
                  className={cn(
                    'inline-flex h-9 items-center gap-2 rounded-full px-3.5 text-[13.5px] font-medium transition cursor-pointer',
                    active
                      ? 'bg-[var(--studio-primary)] text-[var(--studio-primary-ink)] shadow-xs'
                      : 'bg-[var(--studio-surface)] border border-[var(--studio-border)] text-muted-foreground hover:text-foreground'
                  )}
                >
                  {t.icon}
                  <span>{t.label}</span>
                  {t.count !== undefined && (
                    <span
                      className={cn(
                        'rounded-full px-1.5 py-0.2 font-mono text-[11px] tabular-nums',
                        active ? 'bg-white/20 text-inherit' : 'bg-[var(--studio-surface-2)] text-muted-foreground'
                      )}
                    >
                      {t.count}
                    </span>
                  )}
                </button>
              )
            })}
          </div>
        </div>

        {/* 视图 A：已就绪权重总表 */}
        {filter === 'installed' ? (
          <div className="grid grid-cols-1 gap-4 md:grid-cols-2">
            {inventoryGroups.map((group) => (
              <Card key={group.key}>
                <CardHeader className="pb-3">
                  <div className="flex items-center justify-between">
                    <CardTitle className="text-[15px]">{group.title}</CardTitle>
                    <Badge variant="secondary" className="font-mono tabular-nums">
                      {group.items.length}
                    </Badge>
                  </div>
                </CardHeader>
                <CardContent className="flex flex-col gap-1.5">
                  {group.items.length === 0 ? (
                    <div className="rounded-xl border border-dashed border-[var(--studio-border)] py-5 text-center text-xs text-muted-foreground">
                      暂未检测到此类权重
                    </div>
                  ) : (
                    group.items.map((name) => (
                      <div
                        key={name}
                        className="flex items-center justify-between gap-2 rounded-lg bg-[var(--studio-surface-2)]/55 px-3 py-2 text-[13px]"
                      >
                        <span className="flex min-w-0 items-center gap-2">
                          <IconCheck className="size-3.5 shrink-0 text-emerald-500" />
                          <span className="truncate font-mono text-xs text-foreground" title={name}>
                            {name}
                          </span>
                        </span>
                      </div>
                    ))
                  )}
                </CardContent>
              </Card>
            ))}
          </div>
        ) : (
          /* 视图 B：模型方案卡片 */
          <div className="grid grid-cols-1 gap-5 lg:grid-cols-2">
            {filteredPacks.map((pack) => {
              const dl = downloads[pack.id]
              const isDownloading = dl && (dl.status === 'downloading' || dl.status === 'verifying')
              const pct =
                dl && dl.totalBytes > 0
                  ? Math.min(100, Math.round((dl.downloadedBytes / dl.totalBytes) * 100))
                  : 0
              const installedCount = pack.files.filter((f) => f.installed).length

              return (
                <Card
                  key={pack.id}
                  className={cn(
                    'flex flex-col justify-between transition-all',
                    pack.recommended && !pack.installed && 'border-[var(--studio-accent)]/60 shadow-sm'
                  )}
                >
                  <CardHeader className="pb-3">
                    <div className="flex items-start justify-between gap-3">
                      <div className="flex flex-wrap items-center gap-2">
                        <CardTitle className="text-[16px]">{pack.title}</CardTitle>
                        {pack.recommended && <Badge variant="accent">本机推荐</Badge>}
                        {pack.installed && (
                          <Badge variant="success">
                            <IconCircleCheck className="size-3.5" />
                            已就绪
                          </Badge>
                        )}
                      </div>
                      <span className="shrink-0 font-mono text-[13px] font-semibold tabular-nums text-muted-foreground">
                        {formatBytes(pack.totalBytes)}
                      </span>
                    </div>
                    <CardDescription className="text-[13px] leading-relaxed">
                      {pack.subtitle}
                    </CardDescription>
                  </CardHeader>

                  <CardContent className="flex flex-col gap-2">
                    <div className="flex flex-col divide-y divide-[var(--studio-border)]/70 rounded-xl border border-[var(--studio-border)] bg-[var(--studio-surface-2)]/40 overflow-hidden">
                      {pack.files.map((f) => (
                        <div
                          key={f.id}
                          className="group flex items-center justify-between gap-2 px-3.5 py-2.5 text-[13px] hover:bg-[var(--studio-surface-2)]/70 transition-colors"
                        >
                          <div className="flex min-w-0 items-center gap-2.5">
                            <span
                              className={cn(
                                'size-2 shrink-0 rounded-full',
                                f.installed ? 'bg-emerald-500' : 'bg-muted-foreground/35'
                              )}
                            />
                            <span
                              className={cn(
                                'truncate font-medium',
                                f.installed ? 'text-foreground' : 'text-muted-foreground'
                              )}
                            >
                              {f.label}
                            </span>
                            {f.installed && f.isExternal && (
                              <span className="shrink-0 rounded bg-emerald-500/12 px-1.5 py-0.5 text-[10.5px] font-medium text-emerald-700 dark:text-emerald-300">
                                复用外部
                              </span>
                            )}
                          </div>

                          <div className="flex shrink-0 items-center gap-1.5">
                            <span className="font-mono text-xs tabular-nums text-muted-foreground">
                              {formatBytes(f.bytes)}
                            </span>
                            {f.installed && f.installedLocation && (
                              <Tooltip>
                                <TooltipTrigger asChild>
                                  <button
                                    type="button"
                                    onClick={() => void telaApi.revealLocalPath(f.installedLocation!).catch(() => {})}
                                    className="flex size-6 items-center justify-center rounded-md text-muted-foreground opacity-0 transition hover:bg-[var(--studio-surface)] hover:text-foreground group-hover:opacity-100 cursor-pointer"
                                  >
                                    <IconFolderOpen className="size-3.5" />
                                  </button>
                                </TooltipTrigger>
                                <TooltipContent>在文件夹中定位</TooltipContent>
                              </Tooltip>
                            )}
                            {f.installed && !f.isExternal && (
                              <Tooltip>
                                <TooltipTrigger asChild>
                                  <button
                                    type="button"
                                    onClick={() => setDeleteTarget(f)}
                                    className="flex size-6 items-center justify-center rounded-md text-muted-foreground opacity-0 transition hover:bg-rose-500/15 hover:text-rose-500 group-hover:opacity-100 cursor-pointer"
                                  >
                                    <IconTrash className="size-3.5" />
                                  </button>
                                </TooltipTrigger>
                                <TooltipContent>删除本地权重释放磁盘</TooltipContent>
                              </Tooltip>
                            )}
                          </div>
                        </div>
                      ))}
                    </div>
                  </CardContent>

                  <CardFooter className="flex-col items-stretch gap-2.5 pt-2">
                    {isDownloading ? (
                      <div className="flex flex-col gap-2">
                        <div className="flex items-center justify-between text-[13px]">
                          <span className="truncate font-medium text-foreground">{dl.message}</span>
                          <span className="shrink-0 font-mono text-xs tabular-nums text-muted-foreground">
                            {dl.status === 'verifying'
                              ? 'SHA256 校验中…'
                              : `${pct}% · ${formatBytes(dl.speedBps)}/s`}
                          </span>
                        </div>
                        <Progress value={Math.max(4, pct)} />
                        <div className="flex justify-end">
                          <Button variant="ghost" size="sm" onClick={() => void cancelDownload(pack.id)}>
                            <IconPlayerStop className="text-rose-500" />
                            暂停下载（保留断点）
                          </Button>
                        </div>
                      </div>
                    ) : (
                      <div className="flex items-center justify-between gap-2">
                        <div className="flex items-center gap-3 text-xs text-muted-foreground tabular-nums">
                          <span>最低显存 {pack.minVramGb} GB</span>
                          <span>·</span>
                          <span>
                            就绪 {installedCount}/{pack.files.length}
                          </span>
                        </div>
                        {pack.installed ? (
                          <span className="inline-flex items-center gap-1.5 text-[13px] font-semibold text-emerald-600 dark:text-emerald-400">
                            <IconCircleCheck className="size-4.5" />
                            已全部就绪
                          </span>
                        ) : (
                          <Button size="pill" onClick={() => void downloadPack(pack.id)}>
                            <IconDownload />
                            {pack.installedBytes > 0 ? '补齐缺失文件' : '一键下载'}
                          </Button>
                        )}
                      </div>
                    )}
                  </CardFooter>
                </Card>
              )
            })}
          </div>
        )}
      </div>

      {/* 安全删除本地权重确认 Dialog */}
      <Dialog open={Boolean(deleteTarget)} onOpenChange={(v) => !v && setDeleteTarget(null)}>
        <DialogContent className="max-w-md">
          <DialogHeader>
            <DialogTitle>确认删除本地模型文件？</DialogTitle>
            <DialogDescription>
              将从便携模型目录中删除「{deleteTarget?.label}」（约{' '}
              {formatBytes(deleteTarget?.bytes || 0)}），释放磁盘空间。外部关联目录中的文件不会受影响。
            </DialogDescription>
          </DialogHeader>
          <DialogFooter>
            <Button variant="secondary" onClick={() => setDeleteTarget(null)}>
              取消
            </Button>
            <Button variant="destructive" disabled={deleting} onClick={() => void confirmDeleteFile()}>
              {deleting ? '清理中…' : '确认删除'}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  )
}
