import React from 'react'
import {
  IconAt,
  IconMusic,
  IconPhoto,
  IconPlayerPlayFilled,
  IconUpload,
  IconVideo,
  IconX,
  IconZoomIn
} from '@tabler/icons-react'
import { openMediaLightbox } from './useMediaLightbox'
import type { MediaLightboxItem, SharedAssetKind } from '../types/shared'
import { cn } from '../lib/utils'

export interface SharedRefAssetItem {
  id: string
  kind: SharedAssetKind
  slotIndex: number
  /** 显示编号（优先取本镜紧凑编号） */
  displayNumber: number
  alias: string
  mediaUrl: string
  /** 可选轻量缩略图地址（网格展示提速，点击灯箱仍用 mediaUrl 原图） */
  thumbUrl?: string
  downloadName?: string
  /** 插入到提示词时的标准标签，如 <Picture 1> */
  mentionTag: string
}

export interface ShotRefUsageSummary {
  image: { count: number; limit: number }
  audio: { count: number; limit: number }
  video: { count: number; limit: number }
}

export interface ShotReferenceSectionProps {
  title?: string
  usage: ShotRefUsageSummary
  images: SharedRefAssetItem[]
  audios: SharedRefAssetItem[]
  videos: SharedRefAssetItem[]
  allowVideoRef?: boolean
  showEmptyPlaceholder?: boolean
  emptyHint?: string
  uploading?: boolean
  onAddKind: (kind: SharedAssetKind) => void
  onRemoveKind: (kind: SharedAssetKind, assetId: string) => void
  onInsertMention: (tag: string) => void
  onClearAll?: () => void
  onDropFiles?: (files: FileList) => void
  className?: string
}

/**
 * 共享「全能参考 / 视频重绘」参考素材区（与 pixlab-web-ui 保持统一视觉与交互）
 * 含头部配额徽标、+图/+音/+视按钮、3 列方形参考图预览与灯箱、音/视参考胶囊及虚线空态上传占位卡片。
 */
export const ShotReferenceSection: React.FC<ShotReferenceSectionProps> = ({
  title = '参考素材',
  usage,
  images,
  audios,
  videos,
  allowVideoRef = true,
  showEmptyPlaceholder = true,
  emptyHint = '左侧剧组资产可直接 @ 引用',
  uploading = false,
  onAddKind,
  onRemoveKind,
  onInsertMention,
  onClearAll,
  onDropFiles,
  className
}) => {
  const previewImages = (startIndex: number) => {
    const list: MediaLightboxItem[] = images.map((img) => ({
      id: img.id,
      url: img.mediaUrl,
      kind: 'image',
      title: img.alias || img.downloadName || `图${img.displayNumber}`,
      badge: `图${img.displayNumber} · 本镜参考`,
      downloadName: img.downloadName
    }))
    openMediaLightbox(list, startIndex)
  }

  const previewVideos = (startIndex: number) => {
    const list: MediaLightboxItem[] = videos.map((vid) => ({
      id: vid.id,
      url: vid.mediaUrl,
      kind: 'video',
      title: vid.alias || vid.downloadName || `视${vid.displayNumber}`,
      badge: `视${vid.displayNumber} · 本镜参考视频`,
      downloadName: vid.downloadName
    }))
    openMediaLightbox(list, startIndex)
  }

  const isEmpty = images.length === 0 && audios.length === 0 && videos.length === 0

  return (
    <div
      className={cn('flex flex-col gap-2.5', className)}
      onDragOver={onDropFiles ? (e) => e.preventDefault() : undefined}
      onDrop={
        onDropFiles
          ? (e) => {
              e.preventDefault()
              if (e.dataTransfer?.files?.length) onDropFiles(e.dataTransfer.files)
            }
          : undefined
      }
    >
      {/* 头部：标题 + 配额徽标 + +图/+音/+视 按钮 */}
      <div className="flex items-center justify-between gap-2">
        <div className="flex min-w-0 items-center gap-1.5">
          <span className="text-[13.5px] font-semibold text-foreground">{title}</span>
          <span
            className={cn(
              'rounded-full px-2 py-0.5 font-mono text-[11px] font-semibold tabular-nums',
              usage.image.count >= usage.image.limit
                ? 'bg-amber-500/15 text-amber-700 dark:text-amber-300'
                : 'bg-[var(--studio-surface-2)] text-muted-foreground'
            )}
            title={`全局 @ 引用与本镜参考图片合计上限 ${usage.image.limit} 张`}
          >
            图 {usage.image.count}/{usage.image.limit}
          </span>
          {usage.audio.count > 0 && (
            <span
              className={cn(
                'rounded-full px-2 py-0.5 font-mono text-[11px] font-semibold tabular-nums',
                usage.audio.count >= usage.audio.limit
                  ? 'bg-amber-500/15 text-amber-700 dark:text-amber-300'
                  : 'bg-[var(--studio-surface-2)] text-muted-foreground'
              )}
            >
              音 {usage.audio.count}/{usage.audio.limit}
            </span>
          )}
          {allowVideoRef && usage.video.count > 0 && (
            <span
              className={cn(
                'rounded-full px-2 py-0.5 font-mono text-[11px] font-semibold tabular-nums',
                usage.video.count >= usage.video.limit
                  ? 'bg-amber-500/15 text-amber-700 dark:text-amber-300'
                  : 'bg-[var(--studio-surface-2)] text-muted-foreground'
              )}
            >
              视 {usage.video.count}/{usage.video.limit}
            </span>
          )}
        </div>

        <div className="flex items-center gap-1">
          <button
            type="button"
            className="inline-flex items-center gap-1 rounded-full bg-[var(--studio-surface-2)] px-2.5 py-1 text-xs font-medium text-foreground hover:bg-[var(--studio-surface-3)] cursor-pointer"
            onClick={() => onAddKind('image')}
          >
            <IconPhoto className="size-3.5 text-emerald-500" />
            +图
          </button>
          <button
            type="button"
            className="inline-flex items-center gap-1 rounded-full bg-[var(--studio-surface-2)] px-2.5 py-1 text-xs font-medium text-foreground hover:bg-[var(--studio-surface-3)] cursor-pointer"
            onClick={() => onAddKind('audio')}
          >
            <IconMusic className="size-3.5 text-amber-500" />
            +音
          </button>
          {allowVideoRef && (
            <button
              type="button"
              className="inline-flex items-center gap-1 rounded-full bg-[var(--studio-surface-2)] px-2.5 py-1 text-xs font-medium text-foreground hover:bg-[var(--studio-surface-3)] cursor-pointer"
              onClick={() => onAddKind('video')}
            >
              <IconVideo className="size-3.5 text-sky-500" />
              +视
            </button>
          )}
        </div>
      </div>

      {/* 参考图 3 列网格（点击全屏灯箱，右下角 @ 插入，右上角移除） */}
      {images.length > 0 && (
        <div className="grid grid-cols-3 gap-2">
          {images.map((img, idx) => (
            <div
              key={img.id}
              className="group relative aspect-square cursor-zoom-in overflow-hidden rounded-xl border border-[var(--studio-border)] bg-[var(--studio-surface-2)] transition hover:border-[var(--studio-accent)]"
              title="点击全屏预览参考图"
              onClick={() => previewImages(idx)}
            >
              <img
                src={img.thumbUrl || img.mediaUrl}
                alt={img.alias}
                loading="lazy"
                decoding="async"
                className="absolute inset-0 size-full object-cover"
              />
              <span className="absolute left-1.5 top-1.5 rounded bg-emerald-600/90 px-1.5 py-0.5 text-[10px] font-bold text-white">
                图{img.displayNumber}
              </span>
              <span className="pointer-events-none absolute inset-0 flex items-center justify-center bg-black/28 text-white opacity-0 transition group-hover:opacity-100">
                <IconZoomIn className="size-4.5" />
              </span>
              <button
                type="button"
                className="absolute bottom-1.5 right-1.5 flex size-5.5 items-center justify-center rounded-full bg-emerald-600/90 text-white opacity-0 shadow-xs transition group-hover:opacity-100 hover:bg-emerald-500 cursor-pointer"
                title="插入到提示词"
                onClick={(e) => {
                  e.stopPropagation()
                  onInsertMention(img.mentionTag)
                }}
              >
                <IconAt className="size-3.5" />
              </button>
              <button
                type="button"
                className="absolute right-1.5 top-1.5 flex size-5.5 items-center justify-center rounded-full bg-black/75 text-white opacity-0 transition group-hover:opacity-100 hover:bg-rose-600 cursor-pointer"
                title="移除参考图"
                onClick={(e) => {
                  e.stopPropagation()
                  onRemoveKind('image', img.id)
                }}
              >
                <IconX className="size-3" />
              </button>
            </div>
          ))}
        </div>
      )}

      {/* 参考音频 & 参考视频标签条 */}
      {(audios.length > 0 || videos.length > 0) && (
        <div className="flex flex-wrap gap-1.5">
          {audios.map((aud) => (
            <span
              key={aud.id}
              className="inline-flex items-center gap-1.5 rounded-full border border-amber-500/30 bg-amber-500/10 px-2.5 py-1 text-xs font-medium text-amber-700 dark:text-amber-300"
            >
              <button
                type="button"
                className="cursor-pointer hover:underline"
                onClick={() => onInsertMention(aud.mentionTag)}
              >
                音{aud.displayNumber} · {aud.alias}
              </button>
              <button
                type="button"
                className="opacity-65 hover:opacity-100 cursor-pointer"
                title="移除参考音频"
                onClick={() => onRemoveKind('audio', aud.id)}
              >
                <IconX className="size-3" />
              </button>
            </span>
          ))}

          {videos.map((vid, vIdx) => (
            <span
              key={vid.id}
              className="inline-flex items-center gap-1.5 rounded-full border border-sky-500/30 bg-sky-500/10 px-2.5 py-1 text-xs font-medium text-sky-700 dark:text-sky-300"
            >
              <button
                type="button"
                className="inline-flex items-center gap-1 hover:underline cursor-pointer"
                title="点击全屏播放预览"
                onClick={() => previewVideos(vIdx)}
              >
                <IconPlayerPlayFilled className="size-3 shrink-0" />
                <span>
                  视{vid.displayNumber} · {vid.alias}
                </span>
              </button>
              <button
                type="button"
                className="flex size-4.5 items-center justify-center rounded-full hover:bg-sky-500/20 cursor-pointer"
                title="插入到提示词"
                onClick={() => onInsertMention(vid.mentionTag)}
              >
                <IconAt className="size-3" />
              </button>
              <button
                type="button"
                className="opacity-65 hover:opacity-100 cursor-pointer"
                title="移除参考视频"
                onClick={() => onRemoveKind('video', vid.id)}
              >
                <IconX className="size-3" />
              </button>
            </span>
          ))}
        </div>
      )}

      {/* 居中虚线上传占位卡片（与 pixlab-web-ui 全能参考占位样式完全一致） */}
      {showEmptyPlaceholder && isEmpty && (
        <button
          type="button"
          className="flex w-full flex-col items-center justify-center gap-1.5 rounded-xl border border-dashed border-[var(--studio-border-strong)] bg-[var(--studio-surface-2)]/50 px-3 py-4 text-center transition hover:border-[var(--studio-accent)] cursor-pointer"
          onClick={() => onAddKind('image')}
        >
          <IconUpload className="size-4.5 text-muted-foreground" />
          <span className="text-[13px] font-medium text-foreground">
            {uploading ? '上传中…' : '上传参考图 / 音 / 视频'}
          </span>
          <span className="text-xs text-muted-foreground">{emptyHint}</span>
        </button>
      )}

      {!isEmpty && onClearAll && (
        <div className="flex items-center justify-between text-xs text-muted-foreground">
          <span>点击标签或 @ 可将素材插入提示词</span>
          <button
            type="button"
            onClick={onClearAll}
            className="text-muted-foreground hover:text-rose-500 cursor-pointer"
          >
            清空全部
          </button>
        </div>
      )}
    </div>
  )
}
