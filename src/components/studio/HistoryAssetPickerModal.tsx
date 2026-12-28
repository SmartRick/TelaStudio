import React, { useCallback, useEffect, useMemo, useState } from 'react'
import {
  IconCheck,
  IconHistory,
  IconLoader2,
  IconMovie,
  IconMusic,
  IconPhoto,
  IconRefresh,
  IconSearch,
  IconUpload,
  IconX
} from '@tabler/icons-react'
import { Dialog, DialogContent, DialogHeader, DialogTitle } from '@/components/ui/dialog'
import { Button } from '@/components/ui/button'
import { Badge } from '@/components/ui/badge'
import { Input } from '@/components/ui/input'
import { Tabs, TabsList, TabsTrigger } from '@/components/ui/controls'
import { StudioImage } from '@pixlab-studio/studio'
import { buildMediaUrl, buildThumbUrl, telaApi } from '@/shared/lib/telaBridge'
import { formatRelativeTime } from '@/shared/lib/directorHelpers'
import type { DirectorAssetKind, HistoryAssetItem } from '@/shared/types/director'
import { cn } from '@/lib/utils'

const UPLOADED_SOURCE_LABELS = new Set([
  '历史上传',
  '剧组图片',
  '剧组视频',
  '剧组音频'
])

export function isUploadedHistoryAsset(item: HistoryAssetItem): boolean {
  return (
    UPLOADED_SOURCE_LABELS.has(item.sourceLabel) ||
    item.relPath.includes('/inputs/') ||
    item.relPath.includes('/sources/')
  )
}

export interface HistoryAssetPickerModalProps {
  open: boolean
  onClose: () => void
  allowedTypes: DirectorAssetKind[]
  defaultType?: 'all' | DirectorAssetKind
  defaultSource?: 'all' | 'uploaded' | 'generated'
  multiple?: boolean
  maxSelect?: number
  title?: string
  onConfirm: (items: HistoryAssetItem[]) => void | Promise<void>
}

export const HistoryAssetPickerModal: React.FC<HistoryAssetPickerModalProps> = ({
  open,
  onClose,
  allowedTypes,
  defaultType,
  defaultSource = 'all',
  multiple = false,
  maxSelect = 16,
  title = '从历史素材中选择',
  onConfirm
}) => {
  const [items, setItems] = useState<HistoryAssetItem[]>([])
  const [loading, setLoading] = useState(false)
  const [confirming, setConfirming] = useState(false)
  const [sourceTab, setSourceTab] = useState<'all' | 'uploaded' | 'generated'>(defaultSource)
  const [typeFilter, setTypeFilter] = useState<'all' | DirectorAssetKind>(
    defaultType ?? (allowedTypes.length === 1 ? allowedTypes[0] : 'all')
  )
  const [search, setSearch] = useState('')
  const [selectedRels, setSelectedRels] = useState<string[]>([])

  const loadAssets = useCallback(async () => {
    setLoading(true)
    try {
      const list = await telaApi.listHistoryAssets(260)
      setItems(list)
    } catch {
      setItems([])
    } finally {
      setLoading(false)
    }
  }, [])

  useEffect(() => {
    if (!open) return
    setSelectedRels([])
    setSearch('')
    setSourceTab(defaultSource)
    setTypeFilter(defaultType ?? (allowedTypes.length === 1 ? allowedTypes[0] : 'all'))
    void loadAssets()
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, defaultSource, defaultType, allowedTypes.join(',')])

  const allowedSet = useMemo(() => new Set(allowedTypes), [allowedTypes])

  const typeEligibleItems = useMemo(
    () => items.filter((it) => allowedSet.has(it.mediaType)),
    [items, allowedSet]
  )

  const uploadedCount = useMemo(
    () => typeEligibleItems.filter(isUploadedHistoryAsset).length,
    [typeEligibleItems]
  )
  const generatedCount = Math.max(0, typeEligibleItems.length - uploadedCount)

  const filteredItems = useMemo(() => {
    const q = search.trim().toLowerCase()
    return typeEligibleItems.filter((it) => {
      if (typeFilter !== 'all' && it.mediaType !== typeFilter) return false
      if (sourceTab === 'uploaded' && !isUploadedHistoryAsset(it)) return false
      if (sourceTab === 'generated' && isUploadedHistoryAsset(it)) return false
      if (q) {
        const hay = `${it.filename} ${it.sourceLabel} ${it.subtitle || ''}`.toLowerCase()
        if (!hay.includes(q)) return false
      }
      return true
    })
  }, [typeEligibleItems, typeFilter, sourceTab, search])

  const handleSelectItem = async (item: HistoryAssetItem) => {
    if (!multiple) {
      setConfirming(true)
      try {
        await onConfirm([item])
        onClose()
      } finally {
        setConfirming(false)
      }
      return
    }
    setSelectedRels((prev) => {
      if (prev.includes(item.relPath)) {
        return prev.filter((x) => x !== item.relPath)
      }
      if (prev.length >= maxSelect) return prev
      return [...prev, item.relPath]
    })
  }

  const handleConfirmMulti = async () => {
    if (selectedRels.length === 0) return
    const relMap = new Map(items.map((it) => [it.relPath, it]))
    const picked = selectedRels
      .map((r) => relMap.get(r))
      .filter((x): x is HistoryAssetItem => Boolean(x))
    if (!picked.length) return
    setConfirming(true)
    try {
      await onConfirm(picked)
      onClose()
    } finally {
      setConfirming(false)
    }
  }

  return (
    <Dialog open={open} onOpenChange={(next) => !next && onClose()}>
      <DialogContent className="flex max-h-[84vh] w-[94vw] max-w-4xl flex-col gap-0 overflow-hidden p-0">
        <DialogHeader className="shrink-0 border-b border-[var(--studio-border)] px-5 py-3.5 pr-12">
          <div className="flex items-center justify-between gap-3">
            <div className="flex items-center gap-2">
              <IconHistory className="size-4.5 text-[var(--studio-accent)]" />
              <DialogTitle className="text-base font-bold">{title}</DialogTitle>
              <Badge variant="secondary" className="font-mono tabular-nums">
                {filteredItems.length}
              </Badge>
            </div>
            <Button
              size="xs"
              variant="ghost"
              disabled={loading}
              onClick={() => void loadAssets()}
            >
              {loading ? <IconLoader2 className="animate-spin" /> : <IconRefresh />}
              刷新
            </Button>
          </div>
        </DialogHeader>

        {/* 筛选栏：来源（全部 / 历史上传 / 生成历史） + 媒介类型 + 搜索 */}
        <div className="flex shrink-0 flex-wrap items-center gap-2.5 border-b border-[var(--studio-border)] bg-[var(--studio-surface)] px-5 py-3">
          <Tabs
            value={sourceTab}
            onValueChange={(v) => setSourceTab(v as 'all' | 'uploaded' | 'generated')}
          >
            <TabsList>
              <TabsTrigger value="all">全部 ({typeEligibleItems.length})</TabsTrigger>
              <TabsTrigger value="uploaded" className="gap-1">
                <IconUpload className="size-3.5" />
                历史上传 ({uploadedCount})
              </TabsTrigger>
              <TabsTrigger value="generated">生成历史 ({generatedCount})</TabsTrigger>
            </TabsList>
          </Tabs>

          {allowedTypes.length > 1 && (
            <Tabs
              value={typeFilter}
              onValueChange={(v) => setTypeFilter(v as 'all' | DirectorAssetKind)}
            >
              <TabsList>
                <TabsTrigger value="all">全部类型</TabsTrigger>
                {allowedSet.has('image') && (
                  <TabsTrigger value="image" className="gap-1">
                    <IconPhoto className="size-3.5 text-emerald-500" />
                    图片
                  </TabsTrigger>
                )}
                {allowedSet.has('video') && (
                  <TabsTrigger value="video" className="gap-1">
                    <IconMovie className="size-3.5 text-sky-500" />
                    视频
                  </TabsTrigger>
                )}
                {allowedSet.has('audio') && (
                  <TabsTrigger value="audio" className="gap-1">
                    <IconMusic className="size-3.5 text-amber-500" />
                    音频
                  </TabsTrigger>
                )}
              </TabsList>
            </Tabs>
          )}

          <div className="relative min-w-[180px] flex-1">
            <IconSearch className="pointer-events-none absolute left-2.5 top-1/2 size-3.5 -translate-y-1/2 text-muted-foreground" />
            <Input
              value={search}
              onChange={(e) => setSearch(e.target.value)}
              placeholder="搜索文件名、来源或提示词…"
              className="h-8.5 pl-8 pr-7 text-xs"
            />
            {search && (
              <button
                type="button"
                onClick={() => setSearch('')}
                className="absolute right-2 top-1/2 -translate-y-1/2 cursor-pointer text-muted-foreground hover:text-foreground"
              >
                <IconX className="size-3.5" />
              </button>
            )}
          </div>
        </div>

        {/* 缩略图网格 */}
        <div className="min-h-0 flex-1 overflow-y-auto bg-[var(--studio-bg)] p-4">
          {loading && items.length === 0 ? (
            <div className="flex h-52 items-center justify-center gap-2 text-sm text-muted-foreground">
              <IconLoader2 className="size-5 animate-spin text-[var(--studio-accent)]" />
              正在扫描历史素材…
            </div>
          ) : filteredItems.length === 0 ? (
            <div className="flex h-52 flex-col items-center justify-center gap-2 rounded-2xl border border-dashed border-[var(--studio-border-strong)] bg-[var(--studio-surface)]/50 text-center text-muted-foreground">
              <IconHistory className="size-7 opacity-60" />
              <div className="text-sm font-medium text-foreground">暂无符合条件的历史素材</div>
              <div className="text-xs">
                上传过的参考素材、工作坊图片与生成作品都会自动归档在此供随时复用
              </div>
            </div>
          ) : (
            <div className="grid grid-cols-[repeat(auto-fill,minmax(146px,1fr))] gap-3">
              {filteredItems.map((it) => {
                const selectedIdx = selectedRels.indexOf(it.relPath)
                const isSelected = selectedIdx >= 0
                const isUploaded = isUploadedHistoryAsset(it)
                const thumb =
                  it.mediaType === 'audio'
                    ? ''
                    : buildThumbUrl(it.relPath, it.thumbRelPath, 320)
                const origFallback = it.mediaType === 'image' ? buildMediaUrl(it.relPath) : null
                return (
                  <button
                    key={it.id}
                    type="button"
                    disabled={confirming}
                    onClick={() => void handleSelectItem(it)}
                    className={cn(
                      'group relative flex cursor-pointer flex-col overflow-hidden rounded-xl border bg-[var(--studio-surface)] text-left transition',
                      isSelected
                        ? 'border-[var(--studio-accent)] ring-2 ring-[var(--studio-accent)]/35'
                        : 'border-[var(--studio-border)] hover:border-[var(--studio-accent)]/70 hover:shadow-sm'
                    )}
                  >
                    <div className="relative aspect-[4/3] w-full overflow-hidden bg-[var(--studio-surface-2)]">
                      {it.mediaType === 'audio' ? (
                        <div className="flex size-full flex-col items-center justify-center gap-1.5 bg-gradient-to-br from-amber-500/14 via-[var(--studio-surface-2)] to-amber-500/6 text-amber-600 dark:text-amber-300">
                          <IconMusic className="size-7" />
                          <span className="text-[11px] font-medium">音频素材</span>
                        </div>
                      ) : (
                        <StudioImage
                          src={thumb}
                          fallbackSrc={origFallback}
                          compact
                          loading="lazy"
                          decoding="async"
                          alt={it.filename}
                          draggable={false}
                          className="size-full object-cover transition-transform duration-200 group-hover:scale-[1.03]"
                        />
                      )}

                      <span
                        className={cn(
                          'pointer-events-none absolute left-1.5 top-1.5 rounded px-1.5 py-0.5 text-[10px] font-semibold text-white',
                          isUploaded ? 'bg-blue-600/90' : 'bg-black/70'
                        )}
                      >
                        {it.sourceLabel}
                      </span>

                      {multiple && (
                        <span
                          className={cn(
                            'absolute right-1.5 top-1.5 flex size-5.5 items-center justify-center rounded-full border text-[10.5px] font-bold transition',
                            isSelected
                              ? 'border-[var(--studio-accent)] bg-[var(--studio-accent)] text-white shadow-xs'
                              : 'border-white/80 bg-black/45 text-white opacity-75 group-hover:opacity-100'
                          )}
                        >
                          {isSelected ? selectedIdx + 1 : ''}
                        </span>
                      )}
                    </div>

                    <div className="flex flex-col gap-0.5 p-2">
                      <span className="truncate text-xs font-medium text-foreground">
                        {it.filename}
                      </span>
                      <div className="flex items-center justify-between gap-1 text-[10.5px] text-muted-foreground">
                        <span className="truncate">{it.subtitle || '本地素材'}</span>
                        {it.createdAt > 0 && (
                          <span className="shrink-0 tabular-nums">
                            {formatRelativeTime(it.createdAt)}
                          </span>
                        )}
                      </div>
                    </div>
                  </button>
                )
              })}
            </div>
          )}
        </div>

        {/* 底部确认栏（多选模式或状态提示） */}
        <div className="flex shrink-0 items-center justify-between gap-3 border-t border-[var(--studio-border)] bg-[var(--studio-surface)] px-5 py-3 text-xs">
          <span className="text-muted-foreground">
            {multiple
              ? `已选 ${selectedRels.length} / 最多 ${maxSelect} 项`
              : '点击任意素材卡片即可直接选用'}
          </span>
          <div className="flex items-center gap-2">
            <Button size="sm" variant="ghost" onClick={onClose}>
              取消
            </Button>
            {multiple && (
              <Button
                size="sm"
                variant="accent"
                disabled={selectedRels.length === 0 || confirming}
                onClick={() => void handleConfirmMulti()}
              >
                {confirming ? <IconLoader2 className="animate-spin" /> : <IconCheck />}
                确认选用 ({selectedRels.length})
              </Button>
            )}
          </div>
        </div>
      </DialogContent>
    </Dialog>
  )
}
