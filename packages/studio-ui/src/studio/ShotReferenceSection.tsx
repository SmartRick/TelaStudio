import React, { useEffect, useRef, useState } from 'react'
import {
  IconAt,
  IconHistory,
  IconMusic,
  IconPhoto,
  IconPlayerPauseFilled,
  IconPlayerPlayFilled,
  IconPlus,
  IconUpload,
  IconVideo,
  IconX,
  IconZoomIn
} from '@tabler/icons-react'
import { openMediaLightbox } from './useMediaLightbox'
import { StudioImage } from '../ui/StudioImage'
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
  onPickHistory?: (kind: SharedAssetKind) => void
  onRemoveKind: (kind: SharedAssetKind, assetId: string) => void
  onInsertMention: (tag: string) => void
  onClearAll?: () => void
  onDropFiles?: (files: FileList) => void
  className?: string
}

/**
 * 共享「全能参考 / 视频重绘」参考素材区：
 * 图、视频、音频统一采用 3 列等比矩形卡片网格展示，支持预览/试听、右下角 @ 引用与右上角移除；
 * 上传素材后，网格末尾始终保留 1 个包含「图片 / 视频 / 音频」3 个子类型快捷入口的添加矩形框。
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
  onPickHistory,
  onRemoveKind,
  onInsertMention,
  onClearAll,
  onDropFiles,
  className
}) => {
  const audioPlayerRef = useRef<HTMLAudioElement | null>(null)
  const [playingAudioId, setPlayingAudioId] = useState<string | null>(null)

  useEffect(() => {
    return () => {
      if (audioPlayerRef.current) {
        audioPlayerRef.current.pause()
        audioPlayerRef.current = null
      }
    }
  }, [])

  useEffect(() => {
    if (playingAudioId && !audios.some((a) => a.id === playingAudioId)) {
      audioPlayerRef.current?.pause()
      setPlayingAudioId(null)
    }
  }, [audios, playingAudioId])

  const toggleAudition = (aud: SharedRefAssetItem) => {
    if (!aud.mediaUrl) return
    if (playingAudioId === aud.id) {
      audioPlayerRef.current?.pause()
      setPlayingAudioId(null)
      return
    }
    if (!audioPlayerRef.current) {
      audioPlayerRef.current = new Audio()
      audioPlayerRef.current.onended = () => setPlayingAudioId(null)
      audioPlayerRef.current.onerror = () => setPlayingAudioId(null)
    }
    audioPlayerRef.current.pause()
    audioPlayerRef.current.src = aud.mediaUrl
    void audioPlayerRef.current.play().catch(() => setPlayingAudioId(null))
    setPlayingAudioId(aud.id)
  }

  const previewImages = (startIndex: number) => {
    const list: MediaLightboxItem[] = images.map((img) => ({
      id: img.id,
      url: img.mediaUrl,
      kind: 'image',
      title: img.alias || img.downloadName || `图${img.displayNumber}`,
      badge: `图${img.displayNumber} · 参考图`,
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
      badge: `视${vid.displayNumber} · 参考视频`,
      downloadName: vid.downloadName
    }))
    openMediaLightbox(list, startIndex)
  }

  const isEmpty = images.length === 0 && audios.length === 0 && videos.length === 0

  const subTypes: Array<{
    kind: SharedAssetKind
    label: string
    shortLabel: string
    icon: React.ReactNode
    accentClass: string
    full: boolean
  }> = [
    {
      kind: 'image',
      label: '图片',
      shortLabel: '+图',
      icon: <IconPhoto className="size-3.5 shrink-0 text-emerald-500" />,
      accentClass: 'hover:border-emerald-500/50 hover:bg-emerald-500/10',
      full: usage.image.count >= usage.image.limit
    },
    ...(allowVideoRef
      ? [
          {
            kind: 'video' as const,
            label: '视频',
            shortLabel: '+视',
            icon: <IconVideo className="size-3.5 shrink-0 text-sky-500" />,
            accentClass: 'hover:border-sky-500/50 hover:bg-sky-500/10',
            full: usage.video.count >= usage.video.limit
          }
        ]
      : []),
    {
      kind: 'audio',
      label: '音频',
      shortLabel: '+音',
      icon: <IconMusic className="size-3.5 shrink-0 text-amber-500" />,
      accentClass: 'hover:border-amber-500/50 hover:bg-amber-500/10',
      full: usage.audio.count >= usage.audio.limit
    }
  ]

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
      {/* 头部：标题 + 配额徽标 + 历史选择 & 快捷添加按钮 */}
      <div className="flex items-center justify-between gap-2">
        <div className="flex min-w-0 flex-wrap items-center gap-1.5">
          <span className="text-[13.5px] font-semibold text-foreground">{title}</span>
          <span
            className={cn(
              'rounded-full px-2 py-0.5 font-mono text-[11px] font-semibold tabular-nums',
              usage.image.count >= usage.image.limit
                ? 'bg-amber-500/15 text-amber-700 dark:text-amber-300'
                : 'bg-[var(--studio-surface-2)] text-muted-foreground'
            )}
            title={`参考图片上限 ${usage.image.limit} 张`}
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

        <div className="flex shrink-0 items-center gap-1">
          {onPickHistory && (
            <button
              type="button"
              title="从历史上传或生成记录中选择"
              onClick={() => onPickHistory('image')}
              className="inline-flex cursor-pointer items-center gap-1 rounded-full bg-blue-500/10 px-2.5 py-1 text-xs font-medium text-[var(--studio-accent)] transition hover:bg-blue-500/20"
            >
              <IconHistory className="size-3.5" />
              历史
            </button>
          )}
          {subTypes.map((st) => (
            <button
              key={st.kind}
              type="button"
              disabled={st.full}
              className="inline-flex cursor-pointer items-center gap-1 rounded-full bg-[var(--studio-surface-2)] px-2 py-1 text-xs font-medium text-foreground transition hover:bg-[var(--studio-surface-3)] disabled:cursor-not-allowed disabled:opacity-45"
              onClick={() => onAddKind(st.kind)}
            >
              {st.icon}
              {st.shortLabel}
            </button>
          ))}
        </div>
      </div>

      {/* 统一 3 列矩形参考卡片网格（图片 / 视频 / 音频 + 末尾常驻 3 子类添加矩形框） */}
      {!isEmpty && (
        <div className="grid grid-cols-3 gap-2">
          {/* 参考图片矩形卡片 */}
          {images.map((img, idx) => (
            <div
              key={img.id}
              className="group relative aspect-square cursor-zoom-in overflow-hidden rounded-xl border border-[var(--studio-border)] bg-[var(--studio-surface-2)] transition hover:border-[var(--studio-accent)]"
              title={img.alias || `点击预览图${img.displayNumber}`}
              onClick={() => previewImages(idx)}
            >
              <StudioImage
                src={img.thumbUrl || img.mediaUrl}
                fallbackSrc={img.thumbUrl ? img.mediaUrl : null}
                compact
                alt={img.alias}
                loading="lazy"
                decoding="async"
                draggable={false}
                className="pointer-events-none absolute inset-0 size-full object-cover"
              />
              <span className="pointer-events-none absolute left-1.5 top-1.5 rounded bg-emerald-600/90 px-1.5 py-0.5 text-[10px] font-bold text-white">
                图{img.displayNumber}
              </span>
              <span className="pointer-events-none absolute inset-0 flex items-center justify-center bg-black/28 text-white opacity-0 transition group-hover:opacity-100">
                <IconZoomIn className="size-4.5" />
              </span>
              <button
                type="button"
                className="absolute bottom-1.5 right-1.5 flex size-5.5 cursor-pointer items-center justify-center rounded-full bg-emerald-600/90 text-white opacity-0 shadow-xs transition hover:bg-emerald-500 group-hover:opacity-100"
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
                className="absolute right-1.5 top-1.5 flex size-5.5 cursor-pointer items-center justify-center rounded-full bg-black/75 text-white opacity-0 transition hover:bg-rose-600 group-hover:opacity-100"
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

          {/* 参考视频矩形卡片 */}
          {videos.map((vid, vIdx) => (
            <div
              key={vid.id}
              className="group relative aspect-square cursor-pointer overflow-hidden rounded-xl border border-[var(--studio-border)] bg-[#141518] transition hover:border-sky-500"
              title={vid.alias || `点击播放视${vid.displayNumber}`}
              onClick={() => previewVideos(vIdx)}
            >
              {vid.thumbUrl ? (
                <StudioImage
                  src={vid.thumbUrl}
                  compact
                  alt={vid.alias}
                  loading="lazy"
                  decoding="async"
                  draggable={false}
                  className="pointer-events-none absolute inset-0 size-full object-cover"
                />
              ) : vid.mediaUrl ? (
                <video
                  src={vid.mediaUrl}
                  muted
                  playsInline
                  preload="metadata"
                  draggable={false}
                  onError={(e) => {
                    const v = e.currentTarget
                    if (v.src.includes('/media?') && !v.src.includes('compat=1')) {
                      v.src = `${v.src}&compat=1`
                    }
                  }}
                  className="pointer-events-none absolute inset-0 size-full object-cover"
                />
              ) : (
                <div className="pointer-events-none flex size-full items-center justify-center text-sky-400/70">
                  <IconVideo className="size-6" />
                </div>
              )}
              <span className="pointer-events-none absolute left-1.5 top-1.5 rounded bg-sky-600/90 px-1.5 py-0.5 text-[10px] font-bold text-white">
                视{vid.displayNumber}
              </span>
              <span className="pointer-events-none absolute inset-0 flex items-center justify-center">
                <span className="flex size-7 items-center justify-center rounded-full bg-black/55 text-white shadow-sm backdrop-blur-xs transition group-hover:scale-105 group-hover:bg-sky-600/90">
                  <IconPlayerPlayFilled className="size-3.5 translate-x-[0.5px]" />
                </span>
              </span>
              <div className="pointer-events-none absolute inset-x-0 bottom-0 truncate bg-gradient-to-t from-black/80 via-black/35 to-transparent px-1.5 pb-1 pt-3 text-[10px] font-medium text-white/90">
                {vid.alias}
              </div>
              <button
                type="button"
                className="absolute bottom-1.5 right-1.5 flex size-5.5 cursor-pointer items-center justify-center rounded-full bg-sky-600/95 text-white opacity-0 shadow-xs transition hover:bg-sky-500 group-hover:opacity-100"
                title="插入到提示词"
                onClick={(e) => {
                  e.stopPropagation()
                  onInsertMention(vid.mentionTag)
                }}
              >
                <IconAt className="size-3.5" />
              </button>
              <button
                type="button"
                className="absolute right-1.5 top-1.5 flex size-5.5 cursor-pointer items-center justify-center rounded-full bg-black/75 text-white opacity-0 transition hover:bg-rose-600 group-hover:opacity-100"
                title="移除参考视频"
                onClick={(e) => {
                  e.stopPropagation()
                  onRemoveKind('video', vid.id)
                }}
              >
                <IconX className="size-3" />
              </button>
            </div>
          ))}

          {/* 参考音频矩形卡片 */}
          {audios.map((aud) => {
            const playing = playingAudioId === aud.id
            return (
              <div
                key={aud.id}
                className={cn(
                  'group relative flex aspect-square cursor-pointer flex-col items-center justify-center overflow-hidden rounded-xl border bg-gradient-to-br from-amber-500/14 via-[var(--studio-surface-2)] to-amber-500/6 p-2 transition',
                  playing
                    ? 'border-amber-500 ring-1 ring-amber-500/35'
                    : 'border-[var(--studio-border)] hover:border-amber-500'
                )}
                title={aud.alias ? `${aud.alias}（点击试听）` : '点击试听参考音频'}
                onClick={() => toggleAudition(aud)}
              >
                <span className="pointer-events-none absolute left-1.5 top-1.5 rounded bg-amber-600/90 px-1.5 py-0.5 text-[10px] font-bold text-white">
                  音{aud.displayNumber}
                </span>
                <span
                  className={cn(
                    'flex size-8 items-center justify-center rounded-full transition',
                    playing
                      ? 'bg-amber-500 text-white shadow-sm'
                      : 'bg-amber-500/18 text-amber-600 group-hover:bg-amber-500 group-hover:text-white dark:text-amber-300'
                  )}
                >
                  {playing ? (
                    <IconPlayerPauseFilled className="size-4" />
                  ) : (
                    <IconMusic className="size-4" />
                  )}
                </span>
                <div className="pointer-events-none absolute inset-x-0 bottom-0 truncate px-1.5 pb-1.5 text-center text-[10px] font-medium text-foreground/85">
                  {aud.alias}
                </div>
                <button
                  type="button"
                  className="absolute bottom-1.5 right-1.5 flex size-5.5 cursor-pointer items-center justify-center rounded-full bg-amber-600/95 text-white opacity-0 shadow-xs transition hover:bg-amber-500 group-hover:opacity-100"
                  title="插入到提示词"
                  onClick={(e) => {
                    e.stopPropagation()
                    onInsertMention(aud.mentionTag)
                  }}
                >
                  <IconAt className="size-3.5" />
                </button>
                <button
                  type="button"
                  className="absolute right-1.5 top-1.5 flex size-5.5 cursor-pointer items-center justify-center rounded-full bg-black/75 text-white opacity-0 transition hover:bg-rose-600 group-hover:opacity-100"
                  title="移除参考音频"
                  onClick={(e) => {
                    e.stopPropagation()
                    onRemoveKind('audio', aud.id)
                  }}
                >
                  <IconX className="size-3" />
                </button>
              </div>
            )
          })}

          {/* 末尾常驻添加矩形框：始终保留，内含 3 个子类型（图片 / 视频 / 音频）快捷上传与历史入口 */}
          <div className="flex aspect-square flex-col justify-between gap-1 rounded-xl border border-dashed border-[var(--studio-border-strong)] bg-[var(--studio-surface-2)]/40 p-1.5 transition hover:border-[var(--studio-accent)]/70">
            {subTypes.map((st) => (
              <div
                key={st.kind}
                className={cn(
                  'flex flex-1 items-center gap-0.5 overflow-hidden rounded-lg border border-transparent bg-[var(--studio-surface)]/85 transition',
                  !st.full && st.accentClass,
                  st.full && 'opacity-45'
                )}
              >
                <button
                  type="button"
                  disabled={st.full || uploading}
                  title={st.full ? `${st.label}已达上限` : `上传参考${st.label}`}
                  onClick={() => onAddKind(st.kind)}
                  className="flex h-full min-w-0 flex-1 cursor-pointer items-center justify-center gap-1 px-1.5 text-[11px] font-medium text-foreground disabled:cursor-not-allowed"
                >
                  {st.icon}
                  <span className="truncate">{st.label}</span>
                </button>
                {onPickHistory && !st.full && (
                  <button
                    type="button"
                    title={`从历史中选择${st.label}`}
                    onClick={(e) => {
                      e.stopPropagation()
                      onPickHistory(st.kind)
                    }}
                    className="flex h-full w-6 shrink-0 cursor-pointer items-center justify-center border-l border-[var(--studio-border)]/70 text-muted-foreground transition hover:bg-blue-500/12 hover:text-[var(--studio-accent)]"
                  >
                    <IconHistory className="size-3" />
                  </button>
                )}
              </div>
            ))}
          </div>
        </div>
      )}

      {/* 居中虚线上传占位卡片（空状态同样清晰展示 3 个子类型 + 历史选择） */}
      {showEmptyPlaceholder && isEmpty && (
        <div className="flex w-full flex-col items-center justify-center gap-2.5 rounded-xl border border-dashed border-[var(--studio-border-strong)] bg-[var(--studio-surface-2)]/45 px-3 py-4 text-center transition hover:border-[var(--studio-accent)]/70">
          <div className="flex items-center gap-1.5 text-[13px] font-medium text-foreground">
            <IconUpload className="size-4 text-[var(--studio-accent)]" />
            <span>{uploading ? '上传中…' : '添加参考素材'}</span>
          </div>
          <div
            className={cn(
              'grid w-full gap-1.5',
              subTypes.length === 3 ? 'grid-cols-3' : 'grid-cols-2'
            )}
          >
            {subTypes.map((st) => (
              <button
                key={st.kind}
                type="button"
                disabled={uploading}
                onClick={() => onAddKind(st.kind)}
                className={cn(
                  'inline-flex cursor-pointer items-center justify-center gap-1 rounded-lg border border-[var(--studio-border)] bg-[var(--studio-surface)] py-1.5 text-xs font-medium text-foreground transition',
                  st.accentClass
                )}
              >
                <IconPlus className="size-3 opacity-60" />
                {st.icon}
                <span>{st.label}</span>
              </button>
            ))}
          </div>
          <div className="flex flex-wrap items-center justify-center gap-2 text-xs text-muted-foreground">
            <span>{emptyHint}</span>
            {onPickHistory && (
              <button
                type="button"
                onClick={() => onPickHistory('image')}
                className="inline-flex cursor-pointer items-center gap-1 font-medium text-[var(--studio-accent)] hover:underline"
              >
                <IconHistory className="size-3.5" />
                从历史上传中选择
              </button>
            )}
          </div>
        </div>
      )}

      {!isEmpty && onClearAll && (
        <div className="flex items-center justify-between text-xs text-muted-foreground">
          <span>悬浮卡片点击 @ 可插入提示词</span>
          <button
            type="button"
            onClick={onClearAll}
            className="cursor-pointer text-muted-foreground hover:text-rose-500"
          >
            清空全部
          </button>
        </div>
      )}
    </div>
  )
}
