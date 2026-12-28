import React, { useCallback, useEffect, useMemo, useState } from 'react'
import {
  IconAt,
  IconCamera,
  IconDownload,
  IconEye,
  IconFolderOpen,
  IconHistory,
  IconMovie,
  IconMusic,
  IconPhoto,
  IconPlus,
  IconReplace,
  IconScissors,
  IconSparkles,
  IconTimeline,
  IconTrash,
  IconUserCheck,
  IconVideo,
  IconWand
} from '@tabler/icons-react'
import {
  MediaHistoryGallery,
  openMediaLightbox,
  StudioImage,
  type SharedHistoryMediaItem
} from '@pixlab-studio/studio'
import { HistoryAssetPickerModal } from '@/components/studio/HistoryAssetPickerModal'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Tabs, TabsList, TabsTrigger } from '@/components/ui/controls'
import { Badge } from '@/components/ui/badge'
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuLabel,
  ContextMenuSeparator,
  ContextMenuTrigger
} from '@/components/ui/menus'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle
} from '@/components/ui/dialog'
import { buildMediaUrl, buildThumbUrl, isTauriRuntime, telaApi } from '@/shared/lib/telaBridge'
import {
  createAssetId,
  createAudioClipId,
  createAudioTrack,
  createEmptyShot,
  getNextSlotIndex,
  isProjectRelPathReferenced,
  MAX_SHOT_DURATION_SEC,
  officialTagForAsset
} from '@/shared/lib/directorHelpers'
import { useStudioStore } from '@/stores/useStudioStore'
import type { DirectorAsset, DirectorAssetKind, HistoryAssetItem } from '@/shared/types/director'
import { cn } from '@/lib/utils'

interface Props {
  width: number
  onOpenWorkshop: (target: 'sharedCast' | 'startFrame' | 'endFrame') => void
}

type PanelView = 'cast' | 'history'
type BinTab = 'image' | 'video' | 'audio' | 'refmod'

interface LocalHistoryGalleryItem extends SharedHistoryMediaItem {
  raw: HistoryAssetItem
}

export const DirectorAssetBin: React.FC<Props> = ({ width, onOpenWorkshop }) => {
  const project = useStudioStore((s) => s.activeProject)
  const refmodInfos = useStudioStore((s) => s.refmodInfos)
  const updateProject = useStudioStore((s) => s.updateProject)
  const updateActiveShot = useStudioStore((s) => s.updateActiveShot)
  const requestInsertMention = useStudioStore((s) => s.requestInsertMention)
  const refreshModels = useStudioStore((s) => s.refreshModels)
  const pushToast = useStudioStore((s) => s.pushToast)

  const [panelView, setPanelView] = useState<PanelView>('cast')
  const [tab, setTab] = useState<BinTab>('image')
  const [importing, setImporting] = useState(false)
  const [detecting, setDetecting] = useState(false)
  const [previewAsset, setPreviewAsset] = useState<DirectorAsset | null>(null)

  const [historyItems, setHistoryItems] = useState<HistoryAssetItem[]>([])
  const [loadingHistory, setLoadingHistory] = useState(false)

  const [creatingRefmod, setCreatingRefmod] = useState(false)
  const [refmodName, setRefmodName] = useState('')
  const [selectedRefPaths, setSelectedRefPaths] = useState<string[]>([])
  const [thumbPickerRefmod, setThumbPickerRefmod] = useState<string | null>(null)

  const loadHistory = useCallback(async () => {
    setLoadingHistory(true)
    try {
      const list = await telaApi.listHistoryAssets(160)
      setHistoryItems(list)
    } catch {
      // ignore
    } finally {
      setLoadingHistory(false)
    }
  }, [])

  useEffect(() => {
    if (panelView === 'history') {
      void loadHistory()
    }
  }, [panelView, loadHistory])

  const galleryItems = useMemo<LocalHistoryGalleryItem[]>(
    () =>
      historyItems.map((h) => ({
        id: h.id,
        mediaType: h.mediaType,
        url: buildMediaUrl(h.relPath),
        thumbUrl:
          h.mediaType === 'audio'
            ? undefined
            : buildThumbUrl(h.relPath, h.thumbRelPath, 320),
        filename: h.filename,
        sourceLabel: h.sourceLabel,
        subtitle: h.subtitle || undefined,
        raw: h
      })),
    [historyItems]
  )

  if (!project) return null

  const currentList: DirectorAsset[] =
    tab === 'image'
      ? project.shared.images
      : tab === 'video'
        ? project.shared.videos
        : tab === 'audio'
          ? project.shared.audios
          : []

  const handleImportAssets = async (kind: DirectorAssetKind) => {
    const files = await telaApi.pickMediaFiles(kind, true)
    if (!files.length) return
    setImporting(true)
    try {
      const added: DirectorAsset[] = []
      const existing =
        kind === 'image'
          ? project.shared.images
          : kind === 'video'
            ? project.shared.videos
            : project.shared.audios
      const tempList = [...existing]

      for (const filePath of files) {
        const res = await telaApi.importProjectMedia(project.id, filePath, kind)
        const nextSlot = getNextSlotIndex(tempList, 0)
        const rawName = (res.media.originalName || '').replace(/\.[^.]+$/, '')
        const asset: DirectorAsset = {
          id: createAssetId(),
          kind,
          slotIndex: nextSlot,
          alias: rawName.slice(0, 16) || (kind === 'image' ? '角色' : kind === 'video' ? '参考视频' : '参考音色'),
          relPath: res.media.relPath,
          originalName: res.media.originalName,
          thumbRelPath: res.thumbRelPath
        }
        tempList.push(asset)
        added.push(asset)
      }

      updateProject((p) => ({
        ...p,
        shared: {
          ...p.shared,
          images: kind === 'image' ? [...p.shared.images, ...added] : p.shared.images,
          videos: kind === 'video' ? [...p.shared.videos, ...added] : p.shared.videos,
          audios: kind === 'audio' ? [...p.shared.audios, ...added] : p.shared.audios
        }
      }))
      pushToast('success', `已导入 ${added.length} 份素材`)
    } catch (err) {
      pushToast('error', `导入失败：${String(err)}`)
    } finally {
      setImporting(false)
    }
  }

  const handleDeleteAsset = async (asset: DirectorAsset) => {
    const nextProj = {
      ...project,
      shared: {
        ...project.shared,
        images: asset.kind === 'image' ? project.shared.images.filter((a) => a.id !== asset.id) : project.shared.images,
        videos: asset.kind === 'video' ? project.shared.videos.filter((a) => a.id !== asset.id) : project.shared.videos,
        audios: asset.kind === 'audio' ? project.shared.audios.filter((a) => a.id !== asset.id) : project.shared.audios
      }
    }
    updateProject(() => nextProj, true)
    if (!isProjectRelPathReferenced(nextProj, asset.relPath)) {
      await telaApi.removeProjectFile(project.id, asset.relPath).catch(() => {})
    }
    if (asset.thumbRelPath && !isProjectRelPathReferenced(nextProj, asset.thumbRelPath)) {
      await telaApi.removeProjectFile(project.id, asset.thumbRelPath).catch(() => {})
    }
  }

  const handleReplaceAsset = async (asset: DirectorAsset) => {
    const files = await telaApi.pickMediaFiles(asset.kind, false)
    if (!files.length) return
    setImporting(true)
    try {
      const res = await telaApi.importProjectMedia(project.id, files[0], asset.kind)
      const oldRelPath = asset.relPath
      const oldThumbRelPath = asset.thumbRelPath
      const latestProj = useStudioStore.getState().activeProject
      if (!latestProj || latestProj.id !== project.id) return
      const mapFn = (list: DirectorAsset[]) =>
        list.map((a) =>
          a.id === asset.id
            ? {
                ...a,
                relPath: res.media.relPath,
                originalName: res.media.originalName,
                thumbRelPath: res.thumbRelPath
              }
            : a
        )
      const nextProj = {
        ...latestProj,
        shared: {
          ...latestProj.shared,
          images: asset.kind === 'image' ? mapFn(latestProj.shared.images) : latestProj.shared.images,
          videos: asset.kind === 'video' ? mapFn(latestProj.shared.videos) : latestProj.shared.videos,
          audios: asset.kind === 'audio' ? mapFn(latestProj.shared.audios) : latestProj.shared.audios
        }
      }
      updateProject(() => nextProj, true)
      if (oldRelPath && oldRelPath !== res.media.relPath && !isProjectRelPathReferenced(nextProj, oldRelPath)) {
        await telaApi.removeProjectFile(project.id, oldRelPath).catch(() => {})
      }
      if (oldThumbRelPath && oldThumbRelPath !== res.thumbRelPath && !isProjectRelPathReferenced(nextProj, oldThumbRelPath)) {
        await telaApi.removeProjectFile(project.id, oldThumbRelPath).catch(() => {})
      }
      pushToast('success', `已替换「${asset.alias || '素材'}」（名称与引用已保留）`)
    } catch (err) {
      pushToast('error', `替换失败：${String(err)}`)
    } finally {
      setImporting(false)
    }
  }

  const handleAddAudioAssetToTimeline = async (asset: DirectorAsset) => {
    if (asset.kind !== 'audio') return
    try {
      const info = await telaApi.probeProjectAudio(asset.relPath)
      const dur = Math.max(0.4, Number(info.durationSec) || 5)
      const existingTracks = project.audioTracks || []
      let targetTrack = existingTracks.find((t) => !t.locked)
      let createdTrack = null as ReturnType<typeof createAudioTrack> | null
      if (!targetTrack) {
        createdTrack = createAudioTrack('sfx', existingTracks.length + 1)
        targetTrack = createdTrack
      }
      const nextStart = targetTrack.clips.reduce(
        (maxEnd, c) => Math.max(maxEnd, c.startSec + c.durationSec),
        0
      )
      const clip = {
        id: createAudioClipId(),
        relPath: asset.relPath,
        name: (asset.alias || asset.originalName || '音频').slice(0, 24),
        startSec: Number(nextStart.toFixed(2)),
        trimStartSec: 0,
        durationSec: Number(dur.toFixed(2)),
        sourceDurationSec: Number(dur.toFixed(2)),
        volume: 1.0,
        fadeInSec: 0,
        fadeOutSec: 0,
        muted: false,
        peaks: info.peaks || []
      }
      const targetId = targetTrack.id
      updateProject((p) => {
        const list = createdTrack
          ? [...(p.audioTracks || []), createdTrack]
          : [...(p.audioTracks || [])]
        return {
          ...p,
          audioTracks: list.map((t) =>
            t.id === targetId ? { ...t, clips: [...t.clips, clip] } : t
          )
        }
      }, true)
      pushToast('success', `已将「${clip.name}」加入时间轴音轨`)
    } catch (err) {
      pushToast('error', `加入音轨失败：${String(err)}`)
    }
  }

  const handleSetAsFrame = (asset: DirectorAsset, field: 'startFrame' | 'endFrame') => {
    if (asset.kind !== 'image') return
    updateActiveShot((s) => ({
      ...s,
      mode: field === 'endFrame' ? 'fl2v' : s.mode === 't2v' ? 'i2v' : s.mode,
      [field]: {
        relPath: asset.relPath,
        originalName: asset.originalName || asset.alias
      }
    }))
    pushToast('success', field === 'startFrame' ? '已设为当前分镜首帧' : '已设为当前分镜尾帧')
  }

  const handleRenameAsset = (asset: DirectorAsset, alias: string) => {
    updateProject((p) => {
      const mapFn = (list: DirectorAsset[]) => list.map((a) => (a.id === asset.id ? { ...a, alias } : a))
      return {
        ...p,
        shared: {
          ...p.shared,
          images: asset.kind === 'image' ? mapFn(p.shared.images) : p.shared.images,
          videos: asset.kind === 'video' ? mapFn(p.shared.videos) : p.shared.videos,
          audios: asset.kind === 'audio' ? mapFn(p.shared.audios) : p.shared.audios
        }
      }
    })
  }

  const handleImportSourceVideo = async () => {
    const files = await telaApi.pickMediaFiles('video', false)
    if (!files.length) return
    setImporting(true)
    try {
      const clip = await telaApi.importSourceClip(project.id, files[0])
      updateProject((p) => ({
        ...p,
        sourceTimeline: { clips: [clip] }
      }), true)
      pushToast('success', `已载入源视频（${clip.durationSec.toFixed(1)}s）`)
    } catch (err) {
      pushToast('error', String(err))
    } finally {
      setImporting(false)
    }
  }

  const handleAutoDetectScenes = async () => {
    const clip = project.sourceTimeline.clips[0]
    if (!clip) return
    setDetecting(true)
    try {
      const res = await telaApi.detectVideoScenes(clip.relPath, 0.32, 1.5)
      if (!res.segments.length) {
        pushToast('info', '未检测到明显转场切点')
        return
      }
      const newShots = res.segments.map((seg, i) => ({
        ...createEmptyShot(i + 1, 'v2v', ''),
        durationSec: Math.max(1, Math.min(MAX_SHOT_DURATION_SEC, Number(seg.durationSec.toFixed(1)))),
        sourceStartSec: seg.startSec,
        sourceEndSec: seg.endSec,
        continuityFromPrev: false
      }))
      updateProject((p) => ({ ...p, shots: newShots }), true)
      pushToast('success', `已智能切分生成 ${newShots.length} 个重绘分镜`)
    } catch (err) {
      pushToast('error', String(err))
    } finally {
      setDetecting(false)
    }
  }

  const handleCreateRefmod = async () => {
    if (!refmodName.trim() || selectedRefPaths.length === 0) {
      pushToast('error', '请输入英文名称并勾选 1–4 张角色参考图')
      return
    }
    setCreatingRefmod(true)
    try {
      const created = await telaApi.createRefmod(refmodName.trim(), selectedRefPaths)
      await refreshModels()
      setRefmodName('')
      setSelectedRefPaths([])
      pushToast('success', `角色卡「${created}」制作完成`)
    } catch (err) {
      pushToast('error', String(err))
    } finally {
      setCreatingRefmod(false)
    }
  }

  const handleDeleteRefmod = async (name: string) => {
    try {
      await telaApi.deleteRefmod(name)
      await refreshModels()
      pushToast('info', `已删除角色卡「${name}」`)
    } catch (err) {
      pushToast('error', String(err))
    }
  }

  const handleAddHistoryToShared = async (item: LocalHistoryGalleryItem) => {
    try {
      const kind = item.mediaType
      const res = await telaApi.importProjectMediaFromRel(project.id, item.raw.relPath, kind)
      const existing =
        kind === 'image'
          ? project.shared.images
          : kind === 'video'
            ? project.shared.videos
            : project.shared.audios
      const nextSlot = getNextSlotIndex(existing, 0)
      const alias =
        item.filename.replace(/\.[^.]+$/, '').slice(0, 14) ||
        (kind === 'image' ? '角色' : kind === 'video' ? '参考视频' : '参考音色')
      const asset: DirectorAsset = {
        id: createAssetId(),
        kind,
        slotIndex: nextSlot,
        alias,
        relPath: res.media.relPath,
        originalName: res.media.originalName || item.filename,
        thumbRelPath: res.thumbRelPath
      }
      updateProject(
        (p) => ({
          ...p,
          shared: {
            ...p.shared,
            commonEnabled: true,
            images: kind === 'image' ? [...p.shared.images, asset] : p.shared.images,
            videos: kind === 'video' ? [...p.shared.videos, asset] : p.shared.videos,
            audios: kind === 'audio' ? [...p.shared.audios, asset] : p.shared.audios
          }
        }),
        true
      )
      pushToast('success', `已将「${alias}」加入剧组公共资产池`)
    } catch (err) {
      pushToast('error', `加入剧组失败：${String(err)}`)
    }
  }

  const handleSendHistoryToShot = async (
    item: LocalHistoryGalleryItem,
    target: 'startFrame' | 'endFrame' | 'ref'
  ) => {
    try {
      const kind = item.mediaType
      const res = await telaApi.importProjectMediaFromRel(project.id, item.raw.relPath, kind)
      if (target === 'startFrame' || target === 'endFrame') {
        if (kind !== 'image') return
        updateActiveShot((s) => ({
          ...s,
          mode: target === 'endFrame' ? 'fl2v' : s.mode === 't2v' ? 'i2v' : s.mode,
          [target]: res.media
        }))
        pushToast('success', target === 'startFrame' ? '已设为当前分镜首帧' : '已设为当前分镜尾帧')
        return
      }
      const listKey = kind === 'image' ? 'refs' : kind === 'video' ? 'refVideos' : 'refAudios'
      const sharedOffset =
        kind === 'image'
          ? project.shared.images.length
          : kind === 'video'
            ? project.shared.videos.length
            : project.shared.audios.length
      updateActiveShot((s) => {
        const nextSlot = getNextSlotIndex(s[listKey], sharedOffset)
        const nextAsset: DirectorAsset = {
          id: createAssetId(),
          kind,
          slotIndex: nextSlot,
          alias: item.filename.replace(/\.[^.]+$/, '').slice(0, 12) || `素材${nextSlot + 1}`,
          relPath: res.media.relPath,
          originalName: res.media.originalName || item.filename,
          thumbRelPath: res.thumbRelPath
        }
        const isVideoEdit = s.mode === 'v2v' || s.mode === 'rv2v'
        return {
          ...s,
          [listKey]: [...s[listKey], nextAsset],
          mode: isVideoEdit ? (kind === 'image' ? 'rv2v' : s.mode) : 'r2v',
          remakeEnabled: false
        }
      })
      pushToast('success', '已添加到当前分镜参考素材')
    } catch (err) {
      pushToast('error', `载入素材失败：${String(err)}`)
    }
  }

  const handleUseHistoryVideoAsSource = async (item: LocalHistoryGalleryItem) => {
    try {
      const clip = await telaApi.importSourceClipFromRel(project.id, item.raw.relPath)
      updateProject((p) => ({ ...p, sourceTimeline: { clips: [clip] } }), true)
      updateActiveShot((s) => ({
        ...s,
        mode: s.mode === 'rv2v' ? 'rv2v' : 'v2v',
        sourceStartSec: 0,
        sourceEndSec: Number(clip.durationSec.toFixed(2)),
        durationSec: Math.max(1, Math.min(MAX_SHOT_DURATION_SEC, Number(clip.durationSec.toFixed(1))))
      }))
      pushToast('success', `已载入为源视频（${clip.durationSec.toFixed(1)}s）`)
    } catch (err) {
      pushToast('error', `载入源视频失败：${String(err)}`)
    }
  }

  const handleAddHistoryAudioToTimeline = async (item: LocalHistoryGalleryItem) => {
    try {
      const res = await telaApi.importProjectMediaFromRel(project.id, item.raw.relPath, 'audio')
      await handleAddAudioAssetToTimeline({
        id: createAssetId(),
        kind: 'audio',
        slotIndex: 0,
        alias: item.filename.replace(/\.[^.]+$/, '').slice(0, 20) || '历史音频',
        relPath: res.media.relPath,
        originalName: res.media.originalName || item.filename
      })
    } catch (err) {
      pushToast('error', `加入音轨失败：${String(err)}`)
    }
  }

  const sourceClip = project.sourceTimeline.clips[0] || null

  return (
    <aside
      style={{ width }}
      className="flex h-full shrink-0 flex-col overflow-hidden bg-[var(--studio-surface)]"
    >
      {/* 顶栏：主视图切换（剧组资产 / 历史作品） + AI 造图 */}
      <div className="flex h-12 shrink-0 items-center justify-between gap-2 border-b border-[var(--studio-border)] px-2.5">
        <Tabs
          value={panelView}
          onValueChange={(v) => setPanelView(v as PanelView)}
          className="min-w-0 flex-1"
        >
          <TabsList className="grid h-8.5 w-full grid-cols-2 p-0.5">
            <TabsTrigger value="cast" className="gap-1 px-2 text-xs font-semibold">
              <IconPhoto className="size-3.5 shrink-0" />
              <span>剧组资产</span>
            </TabsTrigger>
            <TabsTrigger value="history" className="gap-1 px-2 text-xs font-semibold">
              <IconHistory className="size-3.5 shrink-0" />
              <span>历史生成</span>
            </TabsTrigger>
          </TabsList>
        </Tabs>

        <Button
          variant="secondary"
          size="xs"
          className="shrink-0 rounded-full px-2.5"
          onClick={() => onOpenWorkshop('sharedCast')}
        >
          <IconSparkles className="size-3.5 text-[var(--studio-accent)]" />
          造图
        </Button>
      </div>

      {panelView === 'history' ? (
        <MediaHistoryGallery
          items={galleryItems}
          loading={loadingHistory}
          emptyText="暂无历史生成作品（快去生成分镜或快速创作吧）"
          refreshTitle="刷新历史生成资产"
          onRefresh={() => void loadHistory()}
          onAddToShared={handleAddHistoryToShared}
          onSendToShot={handleSendHistoryToShot}
          onUseAsSourceVideo={handleUseHistoryVideoAsSource}
          onAddAudioToTimeline={handleAddHistoryAudioToTimeline}
        />
      ) : (
        <>
          {/* 图标 + 完整文字分类 Tabs */}
          <div className="border-b border-[var(--studio-border)] p-2.5">
            <Tabs value={tab} onValueChange={(v) => setTab(v as BinTab)}>
              <TabsList className="w-full grid grid-cols-4 h-auto p-1 gap-1">
                <TabsTrigger value="image" className="flex-col gap-1 py-2 px-1 text-xs leading-none">
                  <IconPhoto className="size-[19px]" />
                  <span>图片{project.shared.images.length > 0 ? ` ${project.shared.images.length}` : ''}</span>
                </TabsTrigger>
                <TabsTrigger value="video" className="flex-col gap-1 py-2 px-1 text-xs leading-none">
                  <IconVideo className="size-[19px]" />
                  <span>视频{project.shared.videos.length > 0 ? ` ${project.shared.videos.length}` : ''}</span>
                </TabsTrigger>
                <TabsTrigger value="audio" className="flex-col gap-1 py-2 px-1 text-xs leading-none">
                  <IconMusic className="size-[19px]" />
                  <span>音频{project.shared.audios.length > 0 ? ` ${project.shared.audios.length}` : ''}</span>
                </TabsTrigger>
                <TabsTrigger value="refmod" className="flex-col gap-1 py-2 px-1 text-xs leading-none">
                  <IconUserCheck className="size-[19px]" />
                  <span>角色卡</span>
                </TabsTrigger>
              </TabsList>
            </Tabs>
          </div>

      {/* 资产卡片网格 */}
      <div className="flex-1 overflow-y-auto p-3 flex flex-col gap-3">
        {tab !== 'refmod' ? (
          <>
            <button
              type="button"
              disabled={importing}
              onClick={() => handleImportAssets(tab)}
              className="flex w-full items-center justify-center gap-2 rounded-xl border border-dashed border-[var(--studio-border-strong)] bg-[var(--studio-surface-2)]/45 py-3 text-[13.5px] font-medium text-muted-foreground transition hover:border-[var(--studio-accent)] hover:text-foreground disabled:opacity-50 cursor-pointer"
            >
              <IconPlus className="size-4.5" />
              {importing
                ? '导入中…'
                : tab === 'image'
                  ? '导入角色 / 场景图片'
                  : tab === 'video'
                    ? '导入参考视频'
                    : '导入参考音色'}
            </button>

            {currentList.length === 0 ? (
              <div className="flex flex-1 flex-col items-center justify-center gap-1.5 py-12 text-center text-[13px] text-muted-foreground">
                <span>支持直接拖入本地图片 / 视频 / 音频</span>
                <span className="text-xs opacity-80">点击卡片即可 @ 引用，右键可预览或设为首尾帧</span>
              </div>
            ) : (
              <div className="grid grid-cols-2 gap-2.5">
                {currentList.map((asset) => {
                  const tag = officialTagForAsset(asset.kind, asset.slotIndex + 1)
                  const preview =
                    asset.kind === 'audio'
                      ? ''
                      : buildThumbUrl(asset.relPath, asset.thumbRelPath, 320)
                  const fallbackOrig = asset.kind === 'image' ? buildMediaUrl(asset.relPath) : ''
                  return (
                    <ContextMenu key={asset.id}>
                      <ContextMenuTrigger asChild>
                        <div
                          draggable={asset.kind === 'audio'}
                          onDragStart={(e) => {
                            if (asset.kind !== 'audio') return
                            e.dataTransfer.effectAllowed = 'copy'
                            e.dataTransfer.setData(
                              'application/x-tela-audio',
                              JSON.stringify({
                                relPath: asset.relPath,
                                name: asset.alias || asset.originalName || '音频'
                              })
                            )
                          }}
                          className="group relative flex flex-col overflow-hidden rounded-xl border border-[var(--studio-border)] bg-[var(--studio-surface-2)]/50 transition hover:border-[var(--studio-accent)]"
                        >
                          <button
                            type="button"
                            onClick={() => requestInsertMention(tag)}
                            title="点击插入 @ 引用到当前分镜"
                            className="relative aspect-[4/3] w-full overflow-hidden bg-[#141518] cursor-pointer"
                          >
                            {preview ? (
                              <StudioImage
                                src={preview}
                                fallbackSrc={fallbackOrig || null}
                                compact
                                loading="lazy"
                                decoding="async"
                                draggable={false}
                                alt={asset.alias}
                                className="size-full object-cover"
                              />
                            ) : (
                              <div className="flex size-full items-center justify-center">
                                {asset.kind === 'video' ? (
                                  <IconVideo className="size-8 text-sky-400/80" />
                                ) : asset.kind === 'audio' ? (
                                  <IconMusic className="size-8 text-amber-400/80" />
                                ) : (
                                  <IconPhoto className="size-8 text-emerald-400/80" />
                                )}
                              </div>
                            )}
                            <span className="absolute bottom-2 left-2 rounded-full bg-black/80 px-2.5 py-0.5 text-xs font-medium text-white opacity-0 transition-opacity group-hover:opacity-100">
                              @ 引用
                            </span>
                          </button>

                          {/* 预览 / 替换 / 删除按钮 */}
                          <button
                            type="button"
                            onClick={() => setPreviewAsset(asset)}
                            title="预览素材"
                            className="absolute left-2 top-2 flex size-7 items-center justify-center rounded-full bg-black/70 text-white opacity-0 transition hover:bg-blue-600 group-hover:opacity-100 cursor-pointer"
                          >
                            <IconEye className="size-4" />
                          </button>

                          <div className="absolute right-2 top-2 flex items-center gap-1 opacity-0 transition group-hover:opacity-100">
                            <button
                              type="button"
                              disabled={importing}
                              onClick={() => void handleReplaceAsset(asset)}
                              title="替换素材（名称不变）"
                              className="flex size-7 items-center justify-center rounded-full bg-black/70 text-white transition hover:bg-blue-600 disabled:opacity-50 cursor-pointer"
                            >
                              <IconReplace className="size-3.5" />
                            </button>
                            <button
                              type="button"
                              onClick={() => handleDeleteAsset(asset)}
                              title="删除素材"
                              className="flex size-7 items-center justify-center rounded-full bg-black/70 text-white transition hover:bg-rose-600 cursor-pointer"
                            >
                              <IconTrash className="size-4" />
                            </button>
                          </div>

                          <div className="bg-[var(--studio-surface)] px-2 py-1.5">
                            <input
                              type="text"
                              value={asset.alias}
                              onChange={(e) => handleRenameAsset(asset, e.target.value)}
                              className="w-full truncate rounded px-1 py-0.5 text-[13px] font-medium text-foreground bg-transparent outline-none focus:bg-[var(--studio-surface-2)]"
                            />
                          </div>
                        </div>
                      </ContextMenuTrigger>

                      <ContextMenuContent>
                        <ContextMenuLabel>{asset.alias || asset.originalName || '素材'}</ContextMenuLabel>
                        <ContextMenuItem onClick={() => requestInsertMention(tag)}>
                          <IconAt className="text-emerald-500" />
                          插入 @ 引用到提示词
                        </ContextMenuItem>
                        <ContextMenuItem onClick={() => setPreviewAsset(asset)}>
                          <IconEye className="text-[var(--studio-accent)]" />
                          预览 / 播放素材
                        </ContextMenuItem>
                        <ContextMenuItem onClick={() => void handleReplaceAsset(asset)}>
                          <IconReplace className="text-blue-500" />
                          替换素材（名称不变）
                        </ContextMenuItem>
                        {asset.kind === 'audio' && (
                          <ContextMenuItem onClick={() => void handleAddAudioAssetToTimeline(asset)}>
                            <IconTimeline className="text-amber-500" />
                            添加到时间轴音轨
                          </ContextMenuItem>
                        )}
                        {asset.kind === 'image' && (
                          <>
                            <ContextMenuSeparator />
                            <ContextMenuItem onClick={() => handleSetAsFrame(asset, 'startFrame')}>
                              <IconPhoto className="text-muted-foreground" />
                              设为当前镜首帧
                            </ContextMenuItem>
                            <ContextMenuItem onClick={() => handleSetAsFrame(asset, 'endFrame')}>
                              <IconPhoto className="text-muted-foreground" />
                              设为当前镜尾帧
                            </ContextMenuItem>
                          </>
                        )}
                        <ContextMenuSeparator />
                        <ContextMenuItem
                          onClick={() => void telaApi.revealProjectFile(asset.relPath).catch(() => {})}
                        >
                          {isTauriRuntime() ? (
                            <IconFolderOpen className="text-muted-foreground" />
                          ) : (
                            <IconDownload className="text-muted-foreground" />
                          )}
                          {isTauriRuntime() ? '在文件夹中定位' : '下载此素材'}
                        </ContextMenuItem>
                        <ContextMenuItem variant="destructive" onClick={() => void handleDeleteAsset(asset)}>
                          <IconTrash />
                          删除此素材
                        </ContextMenuItem>
                      </ContextMenuContent>
                    </ContextMenu>
                  )
                })}
              </div>
            )}
          </>
        ) : (
          <div className="flex flex-col gap-3.5">
            <div className="flex flex-col gap-2.5 rounded-xl border border-[var(--studio-border)] bg-[var(--studio-surface-2)]/50 p-3">
              <div className="flex items-center gap-2 text-[13.5px] font-semibold text-foreground">
                <IconUserCheck className="size-4.5 text-[var(--studio-accent)]" />
                新建角色固定卡
              </div>
              <Input
                value={refmodName}
                onChange={(e) => setRefmodName(e.target.value)}
                placeholder="英文名称，如 hero_lin"
              />
              <div className="grid grid-cols-3 gap-2 max-h-36 overflow-y-auto">
                {project.shared.images.map((img) => {
                  const checked = selectedRefPaths.includes(img.relPath)
                  return (
                    <button
                      key={img.id}
                      type="button"
                      onClick={() =>
                        setSelectedRefPaths((prev) =>
                          checked ? prev.filter((p) => p !== img.relPath) : [...prev.slice(0, 3), img.relPath]
                        )
                      }
                      className={cn(
                        'relative aspect-square overflow-hidden rounded-lg border-2 transition cursor-pointer',
                        checked ? 'border-[var(--studio-accent)]' : 'border-transparent opacity-70 hover:opacity-100'
                      )}
                    >
                      <StudioImage
                        src={buildThumbUrl(img.relPath, img.thumbRelPath, 240)}
                        fallbackSrc={buildMediaUrl(img.relPath)}
                        compact
                        loading="lazy"
                        draggable={false}
                        alt=""
                        className="size-full object-cover"
                      />
                    </button>
                  )
                })}
              </div>
              <Button
                size="default"
                disabled={creatingRefmod || project.shared.images.length === 0}
                onClick={handleCreateRefmod}
                className="w-full"
              >
                {creatingRefmod ? '编译中…' : `制作角色卡（已选 ${selectedRefPaths.length} 张）`}
              </Button>
            </div>

            <div className="flex flex-col gap-2">
              <div className="flex items-center justify-between text-xs font-semibold text-muted-foreground">
                <span>已编译角色卡</span>
                {refmodInfos.length > 0 && (
                  <span className="font-mono tabular-nums">{refmodInfos.length}</span>
                )}
              </div>
              {refmodInfos.length === 0 ? (
                <div className="py-5 text-center text-[13px] text-muted-foreground">暂无角色卡</div>
              ) : (
                refmodInfos.map((rm) => {
                  const thumbUrl = rm.thumbRelPath
                    ? buildThumbUrl(rm.thumbRelPath, null, 160)
                    : ''
                  const fullThumbUrl = rm.thumbRelPath ? buildMediaUrl(rm.thumbRelPath) : ''
                  return (
                    <div
                      key={rm.name}
                      className="group flex items-center gap-2.5 rounded-xl border border-[var(--studio-border)] bg-[var(--studio-surface-2)]/50 p-2 transition hover:border-[var(--studio-accent)]/50"
                    >
                      <div className="relative size-12 shrink-0 overflow-hidden rounded-lg border border-[var(--studio-border)] bg-[var(--studio-surface)]">
                        {thumbUrl ? (
                          <button
                            type="button"
                            title="点击放大查看角色卡封面"
                            onClick={() =>
                              openMediaLightbox(
                                [
                                  {
                                    id: `refmod_${rm.name}`,
                                    url: fullThumbUrl,
                                    kind: 'image',
                                    title: rm.name,
                                    badge: '角色固定卡'
                                  }
                                ],
                                0
                              )
                            }
                            className="size-full cursor-zoom-in overflow-hidden"
                          >
                            <StudioImage
                              src={thumbUrl}
                              fallbackSrc={fullThumbUrl}
                              compact
                              loading="lazy"
                              draggable={false}
                              alt={rm.name}
                              className="size-full object-cover"
                            />
                          </button>
                        ) : (
                          <button
                            type="button"
                            title="从图片中设置角色卡封面"
                            onClick={() => setThumbPickerRefmod(rm.name)}
                            className="flex size-full flex-col items-center justify-center gap-0.5 text-muted-foreground transition hover:bg-[var(--studio-surface-2)] hover:text-[var(--studio-accent)] cursor-pointer"
                          >
                            <IconUserCheck className="size-4.5 opacity-75" />
                            <span className="text-[9.5px] font-medium">设封面</span>
                          </button>
                        )}
                        {thumbUrl && (
                          <button
                            type="button"
                            title="更换角色卡封面"
                            onClick={() => setThumbPickerRefmod(rm.name)}
                            className="absolute bottom-0.5 right-0.5 flex size-5 items-center justify-center rounded-md bg-black/70 text-white opacity-0 transition hover:bg-[var(--studio-accent)] group-hover:opacity-100 cursor-pointer"
                          >
                            <IconCamera className="size-3" />
                          </button>
                        )}
                      </div>

                      <div className="min-w-0 flex-1">
                        <div className="truncate text-[13.5px] font-semibold text-foreground">
                          {rm.name}
                        </div>
                        <div className="mt-0.5 truncate text-[11px] text-muted-foreground">
                          {rm.description
                            ? rm.description
                            : rm.refCount
                              ? `${rm.refCount} 张参考图编译`
                              : rm.isExternal
                                ? '外部共享目录'
                                : '已就绪角色卡'}
                        </div>
                      </div>

                      <div className="flex shrink-0 items-center gap-1">
                        <Button
                          variant="secondary"
                          size="xs"
                          onClick={() => {
                            updateActiveShot((s) => ({ ...s, refmodId: rm.name }))
                            pushToast('success', `已为当前分镜挂载角色卡「${rm.name}」`)
                          }}
                        >
                          套用
                        </Button>
                        <Button
                          variant="ghost"
                          size="icon-xs"
                          title="删除角色卡"
                          onClick={() => void handleDeleteRefmod(rm.name)}
                        >
                          <IconTrash className="size-3.5 text-muted-foreground hover:text-rose-500" />
                        </Button>
                      </div>
                    </div>
                  )
                })
              )}
            </div>
          </div>
        )}
      </div>

      {/* 底部源视频区 */}
      <div className="shrink-0 border-t border-[var(--studio-border)] bg-[var(--studio-surface-2)]/40 p-3 flex flex-col gap-2.5">
        <div className="flex items-center justify-between">
          <span className="flex items-center gap-2 text-[13.5px] font-semibold text-foreground">
            <IconMovie className="size-4.5 text-[var(--studio-accent)]" />
            源视频轨
          </span>
          <button
            type="button"
            onClick={handleImportSourceVideo}
            className="text-[13px] font-medium text-[var(--studio-accent)] hover:underline cursor-pointer"
          >
            {sourceClip ? '更换' : '导入'}
          </button>
        </div>

        {sourceClip ? (
          <div className="flex flex-col gap-2 rounded-xl border border-[var(--studio-border)] bg-[var(--studio-surface)] p-2.5">
            <div className="flex items-center justify-between gap-2">
              <span className="truncate text-[13px] font-medium text-foreground">
                {sourceClip.originalName || '源视频'}
              </span>
              <Badge variant="secondary" className="font-mono text-xs px-2">
                {sourceClip.durationSec.toFixed(1)}s
              </Badge>
            </div>
            <Button variant="secondary" size="sm" disabled={detecting} onClick={handleAutoDetectScenes} className="w-full">
              {detecting ? <IconWand className="animate-spin" /> : <IconScissors />}
              {detecting ? '分析转场中…' : '智能拆分为重绘分镜'}
            </Button>
          </div>
        ) : (
          <button
            type="button"
            onClick={handleImportSourceVideo}
            className="w-full rounded-xl border border-dashed border-[var(--studio-border-strong)] py-2.5 text-[13px] text-muted-foreground transition hover:border-[var(--studio-accent)] hover:text-foreground cursor-pointer"
          >
            导入视频用于重绘或无损配音
          </button>
        )}
      </div>
        </>
      )}

      {/* 素材预览弹窗（图/视/音全支持） */}
      <Dialog open={Boolean(previewAsset)} onOpenChange={(v) => !v && setPreviewAsset(null)}>
        <DialogContent className="max-w-3xl">
          <DialogHeader>
            <DialogTitle>{previewAsset?.alias || previewAsset?.originalName || '素材预览'}</DialogTitle>
            <DialogDescription>
              {previewAsset?.originalName || ''}
            </DialogDescription>
          </DialogHeader>

          {previewAsset && (
            <div className="studio-stage-bg flex min-h-[300px] max-h-[65vh] items-center justify-center overflow-hidden rounded-xl border border-[var(--studio-border)] p-4">
              {previewAsset.kind === 'image' ? (
                <StudioImage
                  src={buildMediaUrl(previewAsset.relPath)}
                  fallbackLabel="图片加载失败"
                  alt={previewAsset.alias}
                  draggable={false}
                  className="max-h-[58vh] max-w-full rounded-lg object-contain shadow-lg"
                />
              ) : previewAsset.kind === 'video' ? (
                <video
                  src={buildMediaUrl(previewAsset.relPath)}
                  controls
                  autoPlay
                  playsInline
                  className="max-h-[58vh] max-w-full rounded-lg bg-black shadow-lg"
                />
              ) : (
                <div className="flex w-full max-w-md flex-col items-center gap-5 py-8">
                  <div className="flex size-20 items-center justify-center rounded-2xl bg-amber-500/15 text-amber-500">
                    <IconMusic className="size-10" />
                  </div>
                  <audio src={buildMediaUrl(previewAsset.relPath)} controls autoPlay className="w-full" />
                </div>
              )}
            </div>
          )}

          {previewAsset && (
            <DialogFooter className="justify-between sm:justify-between">
              <Button
                variant="secondary"
                onClick={() => void telaApi.revealProjectFile(previewAsset.relPath).catch(() => {})}
              >
                {isTauriRuntime() ? <IconFolderOpen /> : <IconDownload />}
                {isTauriRuntime() ? '定位文件' : '下载素材'}
              </Button>
              <div className="flex items-center gap-2">
                {previewAsset.kind === 'image' && (
                  <>
                    <Button
                      variant="secondary"
                      onClick={() => {
                        handleSetAsFrame(previewAsset, 'startFrame')
                        setPreviewAsset(null)
                      }}
                    >
                      设为首帧
                    </Button>
                    <Button
                      variant="secondary"
                      onClick={() => {
                        handleSetAsFrame(previewAsset, 'endFrame')
                        setPreviewAsset(null)
                      }}
                    >
                      设为尾帧
                    </Button>
                  </>
                )}
                <Button
                  onClick={() => {
                    requestInsertMention(
                      officialTagForAsset(previewAsset.kind, previewAsset.slotIndex + 1)
                    )
                    setPreviewAsset(null)
                  }}
                >
                  <IconAt />
                  插入 @ 引用
                </Button>
              </div>
            </DialogFooter>
          )}
        </DialogContent>
      </Dialog>

      {/* 为角色固定卡选择或更换封面缩略图 */}
      {thumbPickerRefmod && (
        <HistoryAssetPickerModal
          open={Boolean(thumbPickerRefmod)}
          onClose={() => setThumbPickerRefmod(null)}
          allowedTypes={['image']}
          defaultType="image"
          multiple={false}
          maxSelect={1}
          title={`为角色卡「${thumbPickerRefmod}」选择封面图`}
          onConfirm={async (picked) => {
            const targetName = thumbPickerRefmod
            setThumbPickerRefmod(null)
            if (!targetName || !picked[0]) return
            try {
              await telaApi.setRefmodThumb(targetName, picked[0].relPath)
              await refreshModels()
              pushToast('success', `已更新角色卡「${targetName}」封面`)
            } catch (err) {
              pushToast('error', `设置封面失败：${String(err)}`)
            }
          }}
        />
      )}
    </aside>
  )
}
