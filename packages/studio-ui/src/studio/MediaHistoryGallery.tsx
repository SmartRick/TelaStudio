import { useEffect, useMemo, useState } from 'react'
import { IconInfoCircle, IconMusic, IconRefresh, IconZoomIn } from '@tabler/icons-react'
import { Button } from '../ui/button'
import { StudioImage } from '../ui/StudioImage'
import { openMediaLightbox } from './useMediaLightbox'
import type { MediaLightboxItem, SharedAssetKind } from '../types/shared'
import { cn } from '../lib/utils'

export interface SharedHistoryMediaItem {
  id: string
  mediaType: SharedAssetKind
  url: string
  thumbUrl?: string
  filename: string
  /** 可选来源角标（如「分镜成片」「快速创作」「剧组资产」） */
  sourceLabel?: string
  /** 可选扩展元信息 */
  subtitle?: string
}

export interface MediaHistoryGalleryProps<T extends SharedHistoryMediaItem = SharedHistoryMediaItem> {
  items: T[]
  loading?: boolean
  emptyText?: string
  refreshTitle?: string
  onRefresh?: () => void
  onAddToShared: (item: T) => void | Promise<void>
  onSendToShot: (item: T, target: 'startFrame' | 'endFrame' | 'ref') => void | Promise<void>
  onUseAsSourceVideo?: (item: T) => void | Promise<void>
  /** 可选：自定义视频重绘操作按钮文案 */
  useAsSourceVideoLabel?: string
  /** 可选：将音频直接加入时间轴音轨 */
  onAddAudioToTimeline?: (item: T) => void | Promise<void>
  /** 可选：查看该历史作品的完整生成参数详情弹窗 */
  onViewDetail?: (item: T) => void | Promise<void>
  className?: string
}

const GALLERY_FILTERS: ReadonlyArray<{ v: 'all' | SharedAssetKind; l: string }> = [
  { v: 'all', l: '全部' },
  { v: 'image', l: '图' },
  { v: 'video', l: '视' },
  { v: 'audio', l: '音' }
]

/**
 * 共享「历史生成资产 / 我的作品」浏览与一键复用面板
 * 供 pixlab-web-ui 与 tela-studio 导演台左侧栏共同复用。
 */
export function MediaHistoryGallery<T extends SharedHistoryMediaItem = SharedHistoryMediaItem>({
  items,
  loading = false,
  emptyText = '暂无可用历史作品',
  refreshTitle = '刷新历史资产',
  onRefresh,
  onAddToShared,
  onSendToShot,
  onUseAsSourceVideo,
  useAsSourceVideoLabel = '载入源视频编辑',
  onAddAudioToTimeline,
  onViewDetail,
  className
}: MediaHistoryGalleryProps<T>) {
  const [filter, setFilter] = useState<'all' | SharedAssetKind>('all')
  const [visibleCount, setVisibleCount] = useState(24)

  useEffect(() => {
    setVisibleCount(24)
  }, [filter, items.length])

  const filtered = useMemo(() => {
    if (filter === 'all') return items
    return items.filter((item) => item.mediaType === filter)
  }, [filter, items])

  const visibleItems = useMemo(() => filtered.slice(0, visibleCount), [filtered, visibleCount])
  const remainingCount = Math.max(0, filtered.length - visibleItems.length)

  const previewItem = (item: T) => {
    if (item.mediaType !== 'image' && item.mediaType !== 'video') return
    const previewable = filtered.filter(
      (g): g is T & { mediaType: 'image' | 'video' } =>
        g.mediaType === 'image' || g.mediaType === 'video'
    )
    const startIdx = Math.max(
      0,
      previewable.findIndex((g) => g.id === item.id)
    )
    const list: MediaLightboxItem[] = previewable.map((g) => ({
      id: g.id,
      url: g.url,
      kind: g.mediaType,
      title: g.filename,
      subtitle: g.subtitle,
      badge: g.sourceLabel || (g.mediaType === 'video' ? '历史视频' : '历史图片'),
      downloadName: g.filename
    }))
    openMediaLightbox(list, startIdx)
  }

  return (
    <div className={cn('flex flex-1 flex-col overflow-hidden', className)}>
      {/* 顶部类型筛选与刷新 */}
      <div className="flex items-center justify-between gap-1.5 border-b border-[var(--studio-border)] px-3 py-2">
        <div className="flex items-center gap-1">
          {GALLERY_FILTERS.map((f) => (
            <Button
              key={f.v}
              variant={filter === f.v ? 'default' : 'secondary'}
              size="xs"
              className="h-7 rounded-full px-2.5 text-xs font-medium"
              onClick={() => setFilter(f.v)}
            >
              {f.l}
            </Button>
          ))}
        </div>
        {onRefresh && (
          <Button
            variant="ghost"
            size="icon-xs"
            className="rounded-full"
            title={refreshTitle}
            onClick={onRefresh}
          >
            <IconRefresh className={cn('size-4', loading && 'animate-spin')} />
          </Button>
        )}
      </div>

      {/* 资产卡片网格 */}
      <div className="flex-1 overflow-y-auto p-2.5">
        {!filtered.length ? (
          <div className="py-10 text-center text-[13px] text-[var(--studio-ink-subtle)]">
            {loading ? '加载中…' : emptyText}
          </div>
        ) : (
          <div className="flex flex-col gap-2.5">
          <div className="grid grid-cols-2 gap-2">
            {visibleItems.map((item) => (
              <div
                key={item.id}
                className="group relative overflow-hidden rounded-xl border border-[var(--studio-border)] bg-[var(--studio-surface-2)]"
              >
                <div className="aspect-square w-full overflow-hidden bg-black/5 dark:bg-black/30">
                  {item.mediaType === 'image' ? (
                    <StudioImage
                      src={item.thumbUrl || item.url}
                      fallbackSrc={item.thumbUrl ? item.url : null}
                      compact
                      loading="lazy"
                      decoding="async"
                      draggable={false}
                      alt={item.filename}
                      className="size-full object-cover"
                    />
                  ) : item.mediaType === 'video' ? (
                    item.thumbUrl ? (
                      <StudioImage
                        src={item.thumbUrl}
                        compact
                        loading="lazy"
                        decoding="async"
                        draggable={false}
                        alt={item.filename}
                        className="size-full object-cover"
                      />
                    ) : (
                      <video
                        src={item.url}
                        muted
                        preload="metadata"
                        className="size-full object-cover"
                      />
                    )
                  ) : (
                    <div className="flex size-full flex-col items-center justify-center gap-1.5 p-2 text-amber-500">
                      <IconMusic className="size-6" />
                      <span className="w-full truncate text-center text-xs text-muted-foreground">
                        {item.filename}
                      </span>
                    </div>
                  )}
                </div>

                {/* 来源或类型微标 */}
                {item.sourceLabel && (
                  <span className="pointer-events-none absolute left-1.5 top-1.5 rounded bg-black/72 px-1.5 py-0.5 text-[10px] font-semibold text-white transition group-hover:opacity-0">
                    {item.sourceLabel}
                  </span>
                )}

                {/* 悬停一键复用操作层 */}
                <div className="absolute inset-0 flex flex-col items-center justify-center gap-1 bg-black/72 p-2 opacity-0 transition group-hover:opacity-100">
                  {onViewDetail && (item.mediaType === 'image' || item.mediaType === 'video') && (
                    <button
                      type="button"
                      className="absolute left-1.5 top-1.5 inline-flex h-6.5 cursor-pointer items-center gap-1 rounded-full bg-black/75 px-2 text-[10.5px] font-semibold text-white backdrop-blur-xs transition hover:bg-blue-600"
                      title="查看生成参数详情"
                      onClick={(e) => {
                        e.stopPropagation()
                        void onViewDetail(item)
                      }}
                    >
                      <IconInfoCircle className="size-3.5" />
                      详情
                    </button>
                  )}
                  {(item.mediaType === 'image' || item.mediaType === 'video') && (
                    <button
                      type="button"
                      className="absolute right-1.5 top-1.5 flex size-7 cursor-pointer items-center justify-center rounded-full bg-black/75 text-white backdrop-blur-xs transition hover:bg-white hover:text-slate-900"
                      title="全屏预览"
                      onClick={(e) => {
                        e.stopPropagation()
                        previewItem(item)
                      }}
                    >
                      <IconZoomIn className="size-4" />
                    </button>
                  )}

                  <button
                    type="button"
                    className="w-full cursor-pointer rounded-md bg-white/95 py-1 text-[11px] font-semibold text-slate-900 transition hover:bg-white"
                    onClick={() => void onAddToShared(item)}
                  >
                    + 剧组公共池
                  </button>

                  {item.mediaType === 'image' && (
                    <>
                      <button
                        type="button"
                        className="w-full cursor-pointer rounded-md bg-blue-600 py-1 text-[11px] font-semibold text-white transition hover:bg-blue-500"
                        onClick={() => void onSendToShot(item, 'startFrame')}
                      >
                        设为本镜首帧
                      </button>
                      <button
                        type="button"
                        className="w-full cursor-pointer rounded-md bg-white/20 py-1 text-[11px] font-semibold text-white transition hover:bg-white/30"
                        onClick={() => void onSendToShot(item, 'endFrame')}
                      >
                        设为本镜尾帧
                      </button>
                      <button
                        type="button"
                        className="w-full cursor-pointer rounded-md bg-emerald-600/90 py-1 text-[11px] font-semibold text-white transition hover:bg-emerald-500"
                        onClick={() => void onSendToShot(item, 'ref')}
                      >
                        + 本镜参考图
                      </button>
                    </>
                  )}

                  {item.mediaType !== 'image' && (
                    <button
                      type="button"
                      className="w-full cursor-pointer rounded-md bg-blue-600 py-1 text-[11px] font-semibold text-white transition hover:bg-blue-500"
                      onClick={() => void onSendToShot(item, 'ref')}
                    >
                      + 本镜参考素材
                    </button>
                  )}

                  {item.mediaType === 'video' && onUseAsSourceVideo && (
                    <button
                      type="button"
                      className="w-full cursor-pointer rounded-md bg-emerald-600 py-1 text-[11px] font-semibold text-white transition hover:bg-emerald-500"
                      onClick={() => void onUseAsSourceVideo(item)}
                    >
                      {useAsSourceVideoLabel}
                    </button>
                  )}

                  {item.mediaType === 'audio' && onAddAudioToTimeline && (
                    <button
                      type="button"
                      className="w-full cursor-pointer rounded-md bg-amber-600 py-1 text-[11px] font-semibold text-white transition hover:bg-amber-500"
                      onClick={() => void onAddAudioToTimeline(item)}
                    >
                      添加到时间轴音轨
                    </button>
                  )}
                </div>
              </div>
            ))}
          </div>
          {remainingCount > 0 && (
            <Button
              type="button"
              variant="secondary"
              size="sm"
              className="w-full"
              onClick={() => setVisibleCount((c) => c + 24)}
            >
              加载更多（还有 {remainingCount} 项）
            </Button>
          )}
          </div>
        )}
      </div>
    </div>
  )
}
