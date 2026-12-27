import {
  forwardRef,
  useCallback,
  useEffect,
  useImperativeHandle,
  useMemo,
  useRef,
  useState
} from 'react'
import {
  IconArrowRightCircle,
  IconBrush,
  IconCamera,
  IconColumns,
  IconDots,
  IconGridDots,
  IconLayoutColumns,
  IconLayoutSidebarLeftCollapse,
  IconLayoutSidebarLeftExpand,
  IconLayoutSidebarRightCollapse,
  IconLayoutSidebarRightExpand,
  IconLoader2,
  IconMovie,
  IconMusic,
  IconPhoto,
  IconPlayerPause,
  IconPlayerPlay,
  IconPlayerStop,
  IconScissors,
  IconSparkles,
  IconVideo,
  IconWand,
  IconZoomIn
} from '@tabler/icons-react'
import { Button } from '@/components/ui/button'
import { Badge } from '@/components/ui/badge'
import { Progress } from '@/components/ui/primitives'
import { Select, SelectContent, SelectGroup, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/controls'
import { Popover, PopoverContent, PopoverTrigger, Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/popover'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger
} from '@/components/ui/menus'
import { BeforeAfterSlider } from '@/components/studio/BeforeAfterSlider'
import { useTimelineAudioEngine } from '@/features/director/useTimelineAudioEngine'
import { buildMediaUrl, telaApi } from '@/shared/lib/telaBridge'
import {
  computeCanvasDimensions,
  createAssetId,
  createEmptyShot,
  formatTimecode,
  getActiveShotTake,
  getNextSlotIndex,
  snapMinimaxFrames
} from '@/shared/lib/directorHelpers'
import { useStudioStore } from '@/stores/useStudioStore'
import { cn } from '@/lib/utils'

export interface DirectorPlaybackState {
  mode: 'program' | 'compare' | 'source'
  playScope: 'movie' | 'shot'
  isPlaying: boolean
  loopEnabled: boolean
  muted: boolean
  volume: number
  playbackRate: number
  isFullscreen: boolean
  currentSec: number
  totalSec: number
  globalMovieSec: number
  sourceSec: number
}

export interface DirectorMonitorHandle {
  togglePlay: () => void
  seekGlobal: (globalSec: number) => void
  stepFrame: (delta: number) => void
  jumpShot: (delta: -1 | 1) => void
  cycleSpeed: () => void
  toggleLoop: () => void
  toggleMute: () => void
  setVolume: (vol: number) => void
  setPlayScope: (scope: 'movie' | 'shot') => void
  toggleFullscreen: () => void
  getCurrentShotTime: () => number
}

interface Props {
  showAssetBin: boolean
  showInspector: boolean
  onToggleAssetBin: () => void
  onToggleInspector: () => void
  onOpenMaskEditor: (imageUrl: string) => void
  onPlaybackChange: (state: DirectorPlaybackState) => void
}

interface CompareSource {
  id: string
  label: string
  kind: 'video' | 'image'
  url: string
}

const SPEED_STEPS = [0.5, 1.0, 1.5, 2.0]

function isEditableElement(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false
  const tag = target.tagName
  return tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT' || target.isContentEditable
}

export const DirectorMonitorStage = forwardRef<DirectorMonitorHandle, Props>(
  (
    {
      showAssetBin,
      showInspector,
      onToggleAssetBin,
      onToggleInspector,
      onOpenMaskEditor,
      onPlaybackChange
    },
    ref
  ) => {
    const project = useStudioStore((s) => s.activeProject)
    const activeShotId = useStudioStore((s) => s.activeShotId)
    const setActiveShotId = useStudioStore((s) => s.setActiveShotId)
    const liveJobs = useStudioStore((s) => s.liveJobs)
    const doctor = useStudioStore((s) => s.doctor)
    const updateProject = useStudioStore((s) => s.updateProject)
    const updateActiveShot = useStudioStore((s) => s.updateActiveShot)
    const upscaleTake = useStudioStore((s) => s.upscaleTake)
    const runShot = useStudioStore((s) => s.runShot)
    const cancelRender = useStudioStore((s) => s.cancelRender)
    const clearJobError = useStudioStore((s) => s.clearJobError)
    const pushToast = useStudioStore((s) => s.pushToast)

    const rootRef = useRef<HTMLElement | null>(null)
    const videoRef = useRef<HTMLVideoElement | null>(null)
    const sourceVideoRef = useRef<HTMLVideoElement | null>(null)
    const sideLeftVidRef = useRef<HTMLVideoElement | null>(null)
    const sideRightVidRef = useRef<HTMLVideoElement | null>(null)
    const pendingSeekLocalRef = useRef<number | null>(null)
    const wantAutoPlayNextRef = useRef(false)
    const feedbackTimerRef = useRef<number | null>(null)

    const [mode, setMode] = useState<'program' | 'compare' | 'source'>('program')
    const [playScope, setPlayScope] = useState<'movie' | 'shot'>('movie')
    const [isPlaying, setIsPlaying] = useState(false)
    const [loopEnabled, setLoopEnabled] = useState(true)
    const [muted, setMuted] = useState(false)
    const [volume, setVolume] = useState(1.0)
    const [playbackRate, setPlaybackRate] = useState(1.0)
    const [zoomScale, setZoomScale] = useState<1 | 1.25 | 1.5>(1)
    const [guideMode, setGuideMode] = useState<'none' | 'thirds' | 'safe'>('none')
    const [isFullscreen, setIsFullscreen] = useState(false)
    const [feedbackIcon, setFeedbackIcon] = useState<'play' | 'pause' | null>(null)

    const [currentShotTime, setCurrentShotTime] = useState(0)
    const [sourceTimeSec, setSourceTimeSec] = useState(0)
    const [busyAction, setBusyAction] = useState(false)

    // Compare mode controls
    const [compareLayout, setCompareLayout] = useState<'split' | 'side'>('split')
    const [compareLeftId, setCompareLeftId] = useState('')
    const [compareRightId, setCompareRightId] = useState('')

    // Source equal split popover
    const [splitMenuOpen, setSplitMenuOpen] = useState(false)
    const [equalSplitCount, setEqualSplitCount] = useState(4)
    const [detectingSource, setDetectingSource] = useState(false)

    const shotIndex = useMemo(
      () => project?.shots.findIndex((s) => s.id === activeShotId) ?? -1,
      [project, activeShotId]
    )
    const shot = shotIndex >= 0 && project ? project.shots[shotIndex] : project?.shots[0] || null
    const activeTake = useMemo(() => getActiveShotTake(shot), [shot])
    const sourceClip = project?.sourceTimeline.clips[0] || null
    const showSourceTab = Boolean(sourceClip || shot?.mode === 'v2v' || shot?.mode === 'rv2v')

    const shotOffsets = useMemo(() => {
      const map: Record<string, { start: number; duration: number; index: number }> = {}
      const list: Array<{ id: string; start: number; duration: number; index: number }> = []
      let acc = 0
      ;(project?.shots || []).forEach((s, index) => {
        const dur = Math.max(0.4, Number(s.durationSec) || 5)
        map[s.id] = { start: acc, duration: dur, index }
        list.push({ id: s.id, start: acc, duration: dur, index })
        acc += dur
      })
      return { map, list, total: Math.max(0.1, acc) }
    }, [project?.shots])

    const activeVideoUrl = activeTake ? buildMediaUrl(activeTake.relPath) : ''
    const isSourceFallback = Boolean(
      !activeVideoUrl && sourceClip && (shot?.mode === 'v2v' || shot?.mode === 'rv2v' || shot?.dubMode)
    )
    const programVideoUrl = activeVideoUrl || (isSourceFallback && sourceClip ? buildMediaUrl(sourceClip.relPath) : '')
    const programBaseOffset = isSourceFallback ? Math.max(0, Number(shot?.sourceStartSec ?? 0)) : 0

    const posterUrl = useMemo(() => {
      if (!shot) return ''
      if (activeTake?.thumbRelPath) return buildMediaUrl(activeTake.thumbRelPath)
      if (shot.startFrame?.relPath) return buildMediaUrl(shot.startFrame.relPath)
      if (shot.refs[0]?.relPath) return buildMediaUrl(shot.refs[0].relPath)
      return ''
    }, [shot, activeTake])

    // Build flexible A/B Compare Sources (all takes + source original + start keyframe)
    const compareSources = useMemo<CompareSource[]>(() => {
      if (!shot) return []
      const list: CompareSource[] = []
      shot.takes.forEach((t, idx) => {
        const ver = shot.takes.length - idx
        const res = t.width && t.height ? ` (${t.width}×${t.height})` : ''
        list.push({
          id: `take:${t.id}`,
          label: `版本 V${ver}${res}`,
          kind: 'video',
          url: buildMediaUrl(t.relPath)
        })
      })
      if (sourceClip && (shot.mode === 'v2v' || shot.mode === 'rv2v')) {
        list.push({
          id: 'source:original',
          label: '源视频原片',
          kind: 'video',
          url: buildMediaUrl(sourceClip.relPath)
        })
      }
      if (shot.startFrame?.relPath) {
        list.push({
          id: 'keyframe:start',
          label: '首帧参考图',
          kind: 'image',
          url: buildMediaUrl(shot.startFrame.relPath)
        })
      }
      return list
    }, [shot, sourceClip])

    const canCompare = compareSources.length >= 2

    useEffect(() => {
      if (!canCompare && mode === 'compare') setMode('program')
      if (canCompare) {
        if (!compareSources.some((s) => s.id === compareRightId)) {
          setCompareRightId(compareSources[0].id)
        }
        if (!compareSources.some((s) => s.id === compareLeftId)) {
          setCompareLeftId(compareSources[1].id)
        }
      }
    }, [canCompare, compareSources, compareLeftId, compareRightId, mode])

    useEffect(() => {
      if (!showSourceTab && mode === 'source') setMode('program')
    }, [showSourceTab, mode])

    const compareLeft = compareSources.find((s) => s.id === compareLeftId) || compareSources[1] || null
    const compareRight = compareSources.find((s) => s.id === compareRightId) || compareSources[0] || null

    const liveJob = shot ? liveJobs[shot.id] : undefined
    const isRendering =
      liveJob && (liveJob.status === 'queued' || liveJob.status === 'in_progress' || liveJob.status === 'saving')

    const fps = Math.max(1, project?.canvas.fps || 24)
    const activeShotDur = shot ? shotOffsets.map[shot.id]?.duration || shot.durationSec || 5 : 5
    const globalMovieSec = shot ? (shotOffsets.map[shot.id]?.start || 0) + currentShotTime : 0
    const audioTracks = project?.audioTracks || []
    const videoTrackMuted = Boolean(project?.videoTrackMuted)
    const videoTrackVolume = Math.max(0, Math.min(2, project?.videoTrackVolume ?? 1))

    // 实时同步多轨音频（音效 / 旁白 / 背景音乐）
    useTimelineAudioEngine({
      tracks: audioTracks,
      isPlaying,
      active: mode === 'program',
      globalSec: globalMovieSec,
      playbackRate,
      masterMuted: muted,
      masterVolume: volume
    })

    // Notify parent / Timeline Dock of synced playback state
    useEffect(() => {
      const totalSec =
        mode === 'source'
          ? Math.max(0.1, sourceClip?.durationSec || 5)
          : playScope === 'shot'
            ? activeShotDur
            : shotOffsets.total
      const currentSec =
        mode === 'source'
          ? sourceTimeSec
          : playScope === 'shot'
            ? currentShotTime
            : globalMovieSec

      onPlaybackChange({
        mode,
        playScope,
        isPlaying,
        loopEnabled,
        muted,
        volume,
        playbackRate,
        isFullscreen,
        currentSec,
        totalSec,
        globalMovieSec,
        sourceSec: sourceTimeSec
      })
    }, [
      mode,
      playScope,
      isPlaying,
      loopEnabled,
      muted,
      volume,
      playbackRate,
      isFullscreen,
      currentShotTime,
      globalMovieSec,
      sourceTimeSec,
      activeShotDur,
      shotOffsets.total,
      sourceClip?.durationSec,
      onPlaybackChange
    ])

    // Apply media playback properties (respecting V1 video track mute & volume)
    useEffect(() => {
      const apply = (el: HTMLVideoElement | null, muteOverride?: boolean, volScale = 1) => {
        if (!el) return
        el.playbackRate = playbackRate
        el.volume = Math.max(0, Math.min(1, volume * volScale))
        el.muted = muteOverride !== undefined ? muteOverride : muted
      }
      apply(videoRef.current, muted || videoTrackMuted, videoTrackVolume)
      apply(sourceVideoRef.current)
      apply(sideRightVidRef.current)
      apply(sideLeftVidRef.current, true)
    }, [playbackRate, volume, muted, videoTrackMuted, videoTrackVolume, programVideoUrl, mode, compareLayout])

    // 60fps 平滑播放头采样 + 无视频成片时的纯时间轴/音频轨试听时钟
    useEffect(() => {
      if (!isPlaying || mode !== 'program') return
      let rafId = 0
      let lastTs = performance.now()

      const tick = (now: number) => {
        const dt = Math.min(0.1, (now - lastTs) / 1000)
        lastTs = now
        const v = videoRef.current
        if (v && programVideoUrl && !v.paused) {
          const local = Math.max(0, (v.currentTime || 0) - programBaseOffset)
          setCurrentShotTime(local)
        } else if (!programVideoUrl) {
          // 当前分镜尚未生成成片时，用柔和虚拟时钟推进播放头以试听独立音轨
          setCurrentShotTime((prev) => {
            const next = prev + dt * playbackRate
            if (next >= activeShotDur) {
              if (playScope === 'shot') {
                if (loopEnabled) return 0
                setIsPlaying(false)
                return activeShotDur
              }
              const nextShot = project?.shots[shotIndex + 1]
              if (nextShot) {
                pendingSeekLocalRef.current = 0
                wantAutoPlayNextRef.current = true
                setActiveShotId(nextShot.id)
                return 0
              }
              if (loopEnabled && project?.shots[0]) {
                if (project.shots[0].id !== shot?.id) {
                  pendingSeekLocalRef.current = 0
                  wantAutoPlayNextRef.current = true
                  setActiveShotId(project.shots[0].id)
                }
                return 0
              }
              setIsPlaying(false)
              return activeShotDur
            }
            return next
          })
        }
        rafId = window.requestAnimationFrame(tick)
      }

      rafId = window.requestAnimationFrame(tick)
      return () => window.cancelAnimationFrame(rafId)
    }, [
      isPlaying,
      mode,
      programVideoUrl,
      programBaseOffset,
      playbackRate,
      activeShotDur,
      playScope,
      loopEnabled,
      project?.shots,
      shotIndex,
      shot?.id,
      setActiveShotId
    ])

    // Fullscreen listener
    useEffect(() => {
      const onFsChange = () => {
        setIsFullscreen(Boolean(document.fullscreenElement))
      }
      document.addEventListener('fullscreenchange', onFsChange)
      return () => document.removeEventListener('fullscreenchange', onFsChange)
    }, [])

    // When active shot changes: reset time or jump to pending seek, and continue playing if in movie sequence
    useEffect(() => {
      const localTarget = pendingSeekLocalRef.current ?? 0
      pendingSeekLocalRef.current = null
      setCurrentShotTime(localTarget)

      const v = videoRef.current
      if (!v) return
      const applySeek = () => {
        v.currentTime = programBaseOffset + localTarget
        if (wantAutoPlayNextRef.current) {
          wantAutoPlayNextRef.current = false
          void v.play().catch(() => setIsPlaying(false))
        }
      }
      if (v.readyState >= 1) applySeek()
      else v.addEventListener('loadedmetadata', applySeek, { once: true })
    }, [shot?.id, programVideoUrl, programBaseOffset])

    const flashPlayFeedback = (icon: 'play' | 'pause') => {
      setFeedbackIcon(icon)
      if (feedbackTimerRef.current) window.clearTimeout(feedbackTimerRef.current)
      feedbackTimerRef.current = window.setTimeout(() => setFeedbackIcon(null), 550)
    }

    const togglePlay = useCallback(() => {
      if (mode === 'source') {
        const sv = sourceVideoRef.current
        if (!sv) return
        if (sv.paused) {
          void sv.play().catch(() => {})
          flashPlayFeedback('play')
        } else {
          sv.pause()
          flashPlayFeedback('pause')
        }
        return
      }
      if (mode === 'compare' && compareLayout === 'side') {
        const l = sideLeftVidRef.current
        const r = sideRightVidRef.current
        const driver = r || l
        if (!driver) return
        if (driver.paused) {
          if (l && r) l.currentTime = r.currentTime
          void l?.play().catch(() => {})
          void r?.play().catch(() => {})
          setIsPlaying(true)
        } else {
          l?.pause()
          r?.pause()
          setIsPlaying(false)
        }
        return
      }
      const v = videoRef.current
      if (!v || !programVideoUrl) {
        // 允许在无视频成片时直接播放时间轴以试听配音 / 音效 / 背景音乐
        setIsPlaying((prev) => {
          const next = !prev
          flashPlayFeedback(next ? 'play' : 'pause')
          return next
        })
        return
      }
      if (v.paused) {
        void v.play().catch(() => {})
        flashPlayFeedback('play')
      } else {
        v.pause()
        flashPlayFeedback('pause')
      }
    }, [mode, compareLayout, programVideoUrl])

    const seekGlobal = useCallback(
      (globalSec: number) => {
        if (mode === 'source') {
          const clamped = Math.max(0, Math.min(sourceClip?.durationSec || 5, globalSec))
          setSourceTimeSec(clamped)
          if (sourceVideoRef.current) sourceVideoRef.current.currentTime = clamped
          return
        }
        const list = shotOffsets.list
        if (!list.length) return
        const clamped = Math.max(0, Math.min(shotOffsets.total, globalSec))
        let target = list[list.length - 1]
        for (let i = 0; i < list.length; i++) {
          const seg = list[i]
          if (clamped < seg.start + seg.duration - 0.001 || i === list.length - 1) {
            target = seg
            break
          }
        }
        const local = Math.max(0, Math.min(target.duration, clamped - target.start))
        if (target.id !== shot?.id) {
          pendingSeekLocalRef.current = local
          wantAutoPlayNextRef.current = isPlaying
          setActiveShotId(target.id)
        } else {
          setCurrentShotTime(local)
          if (videoRef.current) {
            videoRef.current.currentTime = programBaseOffset + local
          }
        }
      },
      [mode, sourceClip?.durationSec, shotOffsets, shot?.id, isPlaying, setActiveShotId, programBaseOffset]
    )

    const stepFrame = useCallback(
      (delta: number) => {
        const step = 1 / fps
        if (mode === 'source') {
          const sv = sourceVideoRef.current
          if (!sv) return
          sv.pause()
          const next = Math.max(0, Math.min(sourceClip?.durationSec || 999, sv.currentTime + delta * step))
          sv.currentTime = next
          setSourceTimeSec(next)
          return
        }
        const v = videoRef.current
        if (!v || !programVideoUrl) return
        v.pause()
        const nextLocal = Math.max(0, Math.min(activeShotDur, currentShotTime + delta * step))
        v.currentTime = programBaseOffset + nextLocal
        setCurrentShotTime(nextLocal)
      },
      [fps, mode, sourceClip?.durationSec, programVideoUrl, activeShotDur, currentShotTime, programBaseOffset]
    )

    const jumpShot = useCallback(
      (delta: -1 | 1) => {
        if (!project || project.shots.length <= 1) return
        const nextIdx = Math.max(0, Math.min(project.shots.length - 1, shotIndex + delta))
        if (nextIdx !== shotIndex) {
          pendingSeekLocalRef.current = 0
          wantAutoPlayNextRef.current = isPlaying
          setActiveShotId(project.shots[nextIdx].id)
        }
      },
      [project, shotIndex, isPlaying, setActiveShotId]
    )

    const cycleSpeed = useCallback(() => {
      setPlaybackRate((cur) => {
        const idx = SPEED_STEPS.indexOf(cur)
        return SPEED_STEPS[(idx + 1) % SPEED_STEPS.length]
      })
    }, [])

    const toggleFullscreen = useCallback(() => {
      const el = rootRef.current
      if (!el) return
      if (document.fullscreenElement) {
        void document.exitFullscreen().catch(() => {})
      } else {
        void el.requestFullscreen().catch(() => {})
      }
    }, [])

    useImperativeHandle(
      ref,
      () => ({
        togglePlay,
        seekGlobal,
        stepFrame,
        jumpShot,
        cycleSpeed,
        toggleLoop: () => setLoopEnabled((v) => !v),
        toggleMute: () => setMuted((v) => !v),
        setVolume: (v: number) => {
          setVolume(v)
          if (v > 0 && muted) setMuted(false)
        },
        setPlayScope,
        toggleFullscreen,
        getCurrentShotTime: () => currentShotTime
      }),
      [togglePlay, seekGlobal, stepFrame, jumpShot, cycleSpeed, toggleFullscreen, muted, currentShotTime]
    )

    // Keyboard shortcuts: Space, ArrowLeft/Right
    useEffect(() => {
      const onKeyDown = (e: KeyboardEvent) => {
        if (isEditableElement(e.target) || e.ctrlKey || e.metaKey || e.altKey || e.shiftKey) return
        if (e.code === 'Space') {
          e.preventDefault()
          togglePlay()
        } else if (e.key === 'ArrowLeft') {
          e.preventDefault()
          stepFrame(-1)
        } else if (e.key === 'ArrowRight') {
          e.preventDefault()
          stepFrame(1)
        }
      }
      window.addEventListener('keydown', onKeyDown)
      return () => window.removeEventListener('keydown', onKeyDown)
    }, [togglePlay, stepFrame])

    if (!project || !shot) return null

    const dims = computeCanvasDimensions(
      project.canvas.aspectRatio,
      project.canvas.megapixels,
      project.canvas.customWidth,
      project.canvas.customHeight
    )
    const plannedFrames = snapMinimaxFrames(shot.durationSec, fps)

    const handleProgramEnded = () => {
      if (playScope === 'shot') {
        if (loopEnabled && videoRef.current) {
          videoRef.current.currentTime = programBaseOffset
          void videoRef.current.play().catch(() => {})
        } else {
          setIsPlaying(false)
        }
        return
      }
      // Movie sequence scope: find next playable shot
      const nextPlayable = project.shots
        .slice(shotIndex + 1)
        .find((s) => Boolean(getActiveShotTake(s)) || (sourceClip && (s.mode === 'v2v' || s.mode === 'rv2v')))
      if (nextPlayable) {
        pendingSeekLocalRef.current = 0
        wantAutoPlayNextRef.current = true
        setActiveShotId(nextPlayable.id)
      } else if (loopEnabled) {
        const firstPlayable = project.shots.find(
          (s) => Boolean(getActiveShotTake(s)) || (sourceClip && (s.mode === 'v2v' || s.mode === 'rv2v'))
        )
        if (firstPlayable && firstPlayable.id !== shot.id) {
          pendingSeekLocalRef.current = 0
          wantAutoPlayNextRef.current = true
          setActiveShotId(firstPlayable.id)
        } else if (videoRef.current) {
          videoRef.current.currentTime = programBaseOffset
          void videoRef.current.play().catch(() => {})
        }
      } else {
        setIsPlaying(false)
      }
    }

    const handleCaptureFrame = async (target: 'sharedCast' | 'nextStartFrame' | 'currentStartFrame') => {
      const srcRel = mode === 'source' && sourceClip ? sourceClip.relPath : activeTake?.relPath || (isSourceFallback ? sourceClip?.relPath : '')
      if (!srcRel) return
      const capTime = mode === 'source' ? sourceTimeSec : programBaseOffset + currentShotTime
      setBusyAction(true)
      try {
        const res = await telaApi.captureVideoFrame(project.id, srcRel, capTime)
        if (target === 'sharedCast') {
          updateProject((p) => ({
            ...p,
            shared: {
              ...p.shared,
              images: [
                ...p.shared.images,
                {
                  id: createAssetId(),
                  kind: 'image',
                  slotIndex: getNextSlotIndex(p.shared.images, 0),
                  alias: `${shot.title}_截帧`,
                  relPath: res.media.relPath,
                  originalName: res.media.originalName
                }
              ]
            }
          }))
          pushToast('success', '当前帧已保存到剧组图片库')
        } else if (target === 'currentStartFrame') {
          updateActiveShot((s) => ({
            ...s,
            mode: s.mode === 't2v' ? 'i2v' : s.mode,
            startFrame: res.media
          }))
          pushToast('success', '已设为当前分镜首帧')
        } else {
          const nextShot = project.shots[shotIndex + 1]
          if (nextShot) {
            updateProject((p) => ({
              ...p,
              shots: p.shots.map((s) =>
                s.id === nextShot.id
                  ? { ...s, mode: s.mode === 't2v' ? 'i2v' : s.mode, startFrame: res.media }
                  : s
              )
            }), true)
            setActiveShotId(nextShot.id)
            pushToast('success', `已截帧设为「${nextShot.title}」首帧`)
          } else {
            const created = {
              ...createEmptyShot(project.shots.length + 1, 'i2v', ''),
              startFrame: res.media
            }
            updateProject((p) => ({ ...p, shots: [...p.shots, created] }), true)
            setActiveShotId(created.id)
            pushToast('success', `已截帧并新建接力分镜「${created.title}」`)
          }
        }
      } catch (err) {
        pushToast('error', String(err))
      } finally {
        setBusyAction(false)
      }
    }

    const handleExtractAudio = async () => {
      const srcRel = mode === 'source' && sourceClip ? sourceClip.relPath : activeTake?.relPath
      if (!srcRel) return
      setBusyAction(true)
      try {
        const res = await telaApi.extractVideoAudio(project.id, srcRel)
        updateProject((p) => ({
          ...p,
          shared: {
            ...p.shared,
            audios: [
              ...p.shared.audios,
              {
                id: createAssetId(),
                kind: 'audio',
                slotIndex: getNextSlotIndex(p.shared.audios, 0),
                alias: `${shot.title}_音轨`,
                relPath: res.media.relPath,
                originalName: res.media.originalName
              }
            ]
          }
        }))
        pushToast('success', '已提取音轨至剧组音频库')
      } catch (err) {
        pushToast('error', String(err))
      } finally {
        setBusyAction(false)
      }
    }

    const handleOpenMaskFromMonitor = async () => {
      if (shot.startFrame?.relPath) {
        onOpenMaskEditor(buildMediaUrl(shot.startFrame.relPath))
        return
      }
      if (activeTake) {
        try {
          const res = await telaApi.captureVideoFrame(project.id, activeTake.relPath, currentShotTime)
          onOpenMaskEditor(res.url)
          return
        } catch (err) {
          pushToast('error', String(err))
          return
        }
      }
      if (posterUrl) onOpenMaskEditor(posterUrl)
      else pushToast('info', '请先设置首帧或生成样片后再绘制局部蒙版')
    }

    const handleEqualSplitSource = () => {
      if (!sourceClip) return
      const count = Math.max(2, Math.min(20, equalSplitCount))
      const segDur = sourceClip.durationSec / count
      const generated = Array.from({ length: count }, (_, i) => ({
        ...createEmptyShot(i + 1, 'v2v', ''),
        durationSec: Math.max(1, Math.min(12, Number(segDur.toFixed(1)))),
        sourceStartSec: Number((i * segDur).toFixed(2)),
        sourceEndSec: Number(((i + 1) * segDur).toFixed(2)),
        continuityFromPrev: false
      }))
      updateProject((p) => ({ ...p, shots: generated }), true)
      setActiveShotId(generated[0].id)
      setSplitMenuOpen(false)
      setMode('program')
      pushToast('success', `已将源视频等分为 ${count} 个重绘分镜`)
    }

    const handleSplitSourceAtPlayhead = () => {
      if (!sourceClip) return
      const cut = Math.max(0.5, Math.min(sourceClip.durationSec - 0.5, sourceTimeSec))
      const s1 = {
        ...createEmptyShot(1, 'v2v', ''),
        durationSec: Math.max(1, Math.min(12, Number(cut.toFixed(1)))),
        sourceStartSec: 0,
        sourceEndSec: Number(cut.toFixed(2)),
        continuityFromPrev: false
      }
      const s2 = {
        ...createEmptyShot(2, 'v2v', ''),
        durationSec: Math.max(1, Math.min(12, Number((sourceClip.durationSec - cut).toFixed(1)))),
        sourceStartSec: Number(cut.toFixed(2)),
        sourceEndSec: Number(sourceClip.durationSec.toFixed(2)),
        continuityFromPrev: false
      }
      updateProject((p) => ({ ...p, shots: [s1, s2] }), true)
      setActiveShotId(s1.id)
      setMode('program')
      pushToast('success', `已在 ${cut.toFixed(1)}s 处拆分为两段重绘分镜`)
    }

    const handleAutoDetectSource = async () => {
      if (!sourceClip) return
      setDetectingSource(true)
      try {
        const res = await telaApi.detectVideoScenes(sourceClip.relPath, 0.32, 1.5)
        if (!res.segments.length) {
          pushToast('info', '未检测到明显转场切点')
          return
        }
        const generated = res.segments.map((seg, i) => ({
          ...createEmptyShot(i + 1, 'v2v', ''),
          durationSec: Math.max(1, Math.min(12, Number(seg.durationSec.toFixed(1)))),
          sourceStartSec: seg.startSec,
          sourceEndSec: seg.endSec,
          continuityFromPrev: false
        }))
        updateProject((p) => ({ ...p, shots: generated }), true)
        setActiveShotId(generated[0].id)
        setMode('program')
        pushToast('success', `已智能识别并拆分出 ${generated.length} 个分镜`)
      } catch (err) {
        pushToast('error', String(err))
      } finally {
        setDetectingSource(false)
      }
    }

    const cycleGuide = () => {
      setGuideMode((g) => (g === 'none' ? 'thirds' : g === 'thirds' ? 'safe' : 'none'))
    }

    const cycleZoom = () => {
      setZoomScale((z) => (z === 1 ? 1.25 : z === 1.25 ? 1.5 : 1))
    }

    const hasVideoForActions = Boolean(activeTake || (mode === 'source' && sourceClip) || isSourceFallback)

    return (
      <section ref={rootRef} className="@container flex min-w-0 flex-1 flex-col overflow-hidden bg-[var(--studio-stage)]">
        {/* 容器自适应监视器顶栏（所有按钮严格不换行，窄宽下自动收起进阶审片工具） */}
        <div className="flex h-12 shrink-0 items-center justify-between gap-2 border-b border-[var(--studio-border)] bg-[var(--studio-surface)] px-3 overflow-hidden">
          <div className="flex items-center gap-2 min-w-0">
            <Tooltip>
              <TooltipTrigger asChild>
                <Button
                  variant={showAssetBin ? 'secondary' : 'ghost'}
                  size="icon-sm"
                  className="shrink-0"
                  onClick={onToggleAssetBin}
                >
                  {showAssetBin ? <IconLayoutSidebarLeftCollapse /> : <IconLayoutSidebarLeftExpand />}
                </Button>
              </TooltipTrigger>
              <TooltipContent>{showAssetBin ? '收起左侧资产库' : '展开左侧资产库'}</TooltipContent>
            </Tooltip>

            {/* 三模式审片切换胶囊（严格 whitespace-nowrap，绝不折行） */}
            <div className="inline-flex shrink-0 items-center rounded-xl border border-[var(--studio-border)] bg-[var(--studio-surface-2)] p-0.5">
              <button
                type="button"
                onClick={() => setMode('program')}
                title="成片审片"
                className={cn(
                  'inline-flex h-7.5 shrink-0 items-center gap-1.5 whitespace-nowrap rounded-lg px-2.5 text-[13px] font-medium transition cursor-pointer',
                  mode === 'program'
                    ? 'bg-[var(--studio-surface)] text-foreground shadow-xs font-semibold'
                    : 'text-muted-foreground hover:text-foreground'
                )}
              >
                <IconMovie className="size-4 shrink-0" />
                <span className="hidden @[440px]:inline">成片</span>
              </button>
              <button
                type="button"
                disabled={!canCompare}
                onClick={() => setMode('compare')}
                title="A/B 卷帘与并排对比"
                className={cn(
                  'inline-flex h-7.5 shrink-0 items-center gap-1.5 whitespace-nowrap rounded-lg px-2.5 text-[13px] font-medium transition cursor-pointer disabled:opacity-35 disabled:pointer-events-none',
                  mode === 'compare'
                    ? 'bg-[var(--studio-surface)] text-foreground shadow-xs font-semibold'
                    : 'text-muted-foreground hover:text-foreground'
                )}
              >
                <IconColumns className="size-4 shrink-0" />
                <span className="hidden @[440px]:inline">对比</span>
              </button>
              {showSourceTab && (
                <button
                  type="button"
                  onClick={() => setMode('source')}
                  title="查看源视频"
                  className={cn(
                    'inline-flex h-7.5 shrink-0 items-center gap-1.5 whitespace-nowrap rounded-lg px-2.5 text-[13px] font-medium transition cursor-pointer',
                    mode === 'source'
                      ? 'bg-[var(--studio-surface)] text-foreground shadow-xs font-semibold'
                      : 'text-muted-foreground hover:text-foreground'
                  )}
                >
                  <IconVideo className="size-4 shrink-0" />
                  <span className="hidden @[440px]:inline">源片</span>
                </button>
              )}
            </div>

            <span className="hidden @[620px]:inline truncate text-[13.5px] font-semibold text-foreground ml-1">
              {shot.title}
            </span>
            <Badge
              variant="secondary"
              className="hidden @[800px]:inline-flex shrink-0 whitespace-nowrap font-mono text-xs tabular-nums"
            >
              {dims.width}×{dims.height} · {plannedFrames}f
            </Badge>
            {activeTake?.wallMs && (
              <Badge
                variant="success"
                className="hidden @[960px]:inline-flex shrink-0 whitespace-nowrap font-mono text-xs tabular-nums"
              >
                {(activeTake.wallMs / 1000).toFixed(1)}s
              </Badge>
            )}
          </div>

          <div className="flex items-center gap-1 shrink-0">
            {/* 宽屏直接平铺审片与编辑工具 */}
            <div className="hidden @[740px]:flex items-center gap-1 shrink-0">
              <Tooltip>
                <TooltipTrigger asChild>
                  <Button
                    variant={guideMode !== 'none' ? 'accent' : 'ghost'}
                    size="icon-sm"
                    className="shrink-0"
                    onClick={cycleGuide}
                  >
                    <IconGridDots />
                  </Button>
                </TooltipTrigger>
                <TooltipContent>
                  {guideMode === 'none'
                    ? '开启三分构图网格'
                    : guideMode === 'thirds'
                      ? '切换电影安全框'
                      : '关闭构图辅助线'}
                </TooltipContent>
              </Tooltip>

              <Tooltip>
                <TooltipTrigger asChild>
                  <Button
                    variant={zoomScale > 1 ? 'accent' : 'ghost'}
                    size="sm"
                    onClick={cycleZoom}
                    className="shrink-0 whitespace-nowrap px-2 font-mono text-xs"
                  >
                    <IconZoomIn className="size-4 shrink-0" />
                    {zoomScale > 1 ? `${Math.round(zoomScale * 100)}%` : ''}
                  </Button>
                </TooltipTrigger>
                <TooltipContent>切换审片放大倍率 (100% / 125% / 150%)</TooltipContent>
              </Tooltip>

              {hasVideoForActions && (
                <DropdownMenu>
                  <DropdownMenuTrigger asChild>
                    <Button variant="ghost" size="sm" disabled={busyAction} className="shrink-0 whitespace-nowrap">
                      <IconCamera />
                      <span className="hidden @[940px]:inline">截帧</span>
                    </Button>
                  </DropdownMenuTrigger>
                  <DropdownMenuContent align="end" className="w-56">
                    <DropdownMenuItem onClick={() => void handleCaptureFrame('sharedCast')}>
                      <IconPhoto className="text-emerald-500" />
                      截当前帧 → 剧组图片库
                    </DropdownMenuItem>
                    <DropdownMenuItem onClick={() => void handleCaptureFrame('nextStartFrame')}>
                      <IconArrowRightCircle className="text-[var(--studio-accent)]" />
                      截当前帧 → 设为下一镜首帧
                    </DropdownMenuItem>
                    <DropdownMenuSeparator />
                    <DropdownMenuItem onClick={() => void handleCaptureFrame('currentStartFrame')}>
                      <IconPhoto className="text-muted-foreground" />
                      截当前帧 → 设为本镜首帧
                    </DropdownMenuItem>
                  </DropdownMenuContent>
                </DropdownMenu>
              )}

              {hasVideoForActions && (
                <Tooltip>
                  <TooltipTrigger asChild>
                    <Button
                      variant="ghost"
                      size="sm"
                      disabled={busyAction}
                      className="shrink-0 whitespace-nowrap"
                      onClick={handleExtractAudio}
                    >
                      <IconMusic />
                      <span className="hidden @[1040px]:inline">提音轨</span>
                    </Button>
                  </TooltipTrigger>
                  <TooltipContent>提取当前视频音轨至音频库</TooltipContent>
                </Tooltip>
              )}

              {activeTake && doctor?.inventory.hasRelayvsr && mode === 'program' && (
                <Button
                  variant="secondary"
                  size="sm"
                  disabled={Boolean(isRendering)}
                  className="shrink-0 whitespace-nowrap"
                  onClick={() => void upscaleTake(shot.id, activeTake.id, 'relayvsr')}
                >
                  <IconSparkles className="text-[var(--studio-accent)]" />
                  <span>2x 超清</span>
                </Button>
              )}

              <Button
                variant={shot.maskRelPath ? 'destructive' : 'ghost'}
                size="sm"
                className="shrink-0 whitespace-nowrap"
                onClick={handleOpenMaskFromMonitor}
              >
                <IconBrush />
                <span className="hidden @[940px]:inline">{shot.maskRelPath ? '已设蒙版' : '局部蒙版'}</span>
              </Button>
            </div>

            {/* 窄宽收拢：保留常用截帧入口 + 「更多审片工具」下拉菜单 */}
            <div className="flex @[740px]:hidden items-center gap-1 shrink-0">
              {hasVideoForActions && (
                <DropdownMenu>
                  <DropdownMenuTrigger asChild>
                    <Button variant="ghost" size="icon-sm" disabled={busyAction} title="截取当前帧">
                      <IconCamera />
                    </Button>
                  </DropdownMenuTrigger>
                  <DropdownMenuContent align="end" className="w-56">
                    <DropdownMenuItem onClick={() => void handleCaptureFrame('sharedCast')}>
                      <IconPhoto className="text-emerald-500" />
                      截当前帧 → 剧组图片库
                    </DropdownMenuItem>
                    <DropdownMenuItem onClick={() => void handleCaptureFrame('nextStartFrame')}>
                      <IconArrowRightCircle className="text-[var(--studio-accent)]" />
                      截当前帧 → 设为下一镜首帧
                    </DropdownMenuItem>
                    <DropdownMenuSeparator />
                    <DropdownMenuItem onClick={() => void handleCaptureFrame('currentStartFrame')}>
                      <IconPhoto className="text-muted-foreground" />
                      截当前帧 → 设为本镜首帧
                    </DropdownMenuItem>
                  </DropdownMenuContent>
                </DropdownMenu>
              )}

              <DropdownMenu>
                <DropdownMenuTrigger asChild>
                  <Button variant="ghost" size="icon-sm" title="更多审片与画面工具">
                    <IconDots />
                  </Button>
                </DropdownMenuTrigger>
                <DropdownMenuContent align="end" className="w-52">
                  <DropdownMenuItem onClick={cycleGuide}>
                    <IconGridDots className={cn(guideMode !== 'none' && 'text-[var(--studio-accent)]')} />
                    构图线：{guideMode === 'none' ? '关' : guideMode === 'thirds' ? '三分网格' : '安全框'}
                  </DropdownMenuItem>
                  <DropdownMenuItem onClick={cycleZoom}>
                    <IconZoomIn className={cn(zoomScale > 1 && 'text-[var(--studio-accent)]')} />
                    画面缩放：{Math.round(zoomScale * 100)}%
                  </DropdownMenuItem>
                  <DropdownMenuSeparator />
                  <DropdownMenuItem onClick={handleOpenMaskFromMonitor}>
                    <IconBrush className={cn(shot.maskRelPath && 'text-rose-500')} />
                    {shot.maskRelPath ? '编辑局部重绘蒙版' : '绘制局部重绘蒙版'}
                  </DropdownMenuItem>
                  {hasVideoForActions && (
                    <DropdownMenuItem disabled={busyAction} onClick={handleExtractAudio}>
                      <IconMusic className="text-amber-500" />
                      提取音轨到音频库
                    </DropdownMenuItem>
                  )}
                  {activeTake && doctor?.inventory.hasRelayvsr && mode === 'program' && (
                    <DropdownMenuItem
                      disabled={Boolean(isRendering)}
                      onClick={() => void upscaleTake(shot.id, activeTake.id, 'relayvsr')}
                    >
                      <IconSparkles className="text-[var(--studio-accent)]" />
                      RelayVSR 2x 超清放大
                    </DropdownMenuItem>
                  )}
                </DropdownMenuContent>
              </DropdownMenu>
            </div>

            <Tooltip>
              <TooltipTrigger asChild>
                <Button
                  variant={showInspector ? 'secondary' : 'ghost'}
                  size="icon-sm"
                  className="shrink-0"
                  onClick={onToggleInspector}
                >
                  {showInspector ? <IconLayoutSidebarRightCollapse /> : <IconLayoutSidebarRightExpand />}
                </Button>
              </TooltipTrigger>
              <TooltipContent>{showInspector ? '收起右侧镜头面板' : '展开右侧镜头面板'}</TooltipContent>
            </Tooltip>
          </div>
        </div>

        {/* 主审片舞台 */}
        <div className="studio-stage-bg relative flex min-h-0 flex-1 flex-col items-center justify-center overflow-hidden p-4">
          {/* 渲染失败浮窗 */}
          {liveJob?.status === 'failed' && liveJob.error && (
            <div className="absolute left-5 right-5 top-4 z-30 flex items-start justify-between gap-3 rounded-2xl border border-rose-500/35 bg-[var(--studio-surface)]/95 px-4 py-3 shadow-xl backdrop-blur-md">
              <div className="text-sm leading-relaxed text-foreground break-all">
                <span className="mr-1.5 font-semibold text-rose-600 dark:text-rose-400">渲染失败：</span>
                {liveJob.error}
              </div>
              <div className="flex shrink-0 items-center gap-2">
                <Button variant="accent" size="sm" onClick={() => void runShot(shot.id)}>
                  重试
                </Button>
                <Button variant="ghost" size="sm" onClick={() => clearJobError(shot.id)}>
                  关闭
                </Button>
              </div>
            </div>
          )}

          {/* MODE 1: A/B 对比舞台（卷帘 + 并排 + 自由选源） */}
          {mode === 'compare' && compareLeft && compareRight ? (
            <div className="flex h-full w-full flex-col gap-3 min-h-0">
              <div className="flex flex-wrap items-center justify-center gap-2.5 shrink-0">
                <Select value={compareLeft.id} onValueChange={setCompareLeftId}>
                  <SelectTrigger className="w-52 h-8.5 text-xs">
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    <SelectGroup>
                      {compareSources.map((s) => (
                        <SelectItem key={s.id} value={s.id}>
                          左：{s.label}
                        </SelectItem>
                      ))}
                    </SelectGroup>
                  </SelectContent>
                </Select>

                <div className="inline-flex rounded-xl border border-[var(--studio-border)] bg-[var(--studio-surface)] p-0.5">
                  <button
                    type="button"
                    onClick={() => setCompareLayout('split')}
                    className={cn(
                      'inline-flex items-center gap-1.5 rounded-lg px-2.5 py-1 text-xs font-medium cursor-pointer',
                      compareLayout === 'split'
                        ? 'bg-[var(--studio-primary)] text-[var(--studio-primary-ink)]'
                        : 'text-muted-foreground'
                    )}
                  >
                    <IconColumns className="size-3.5" />
                    卷帘
                  </button>
                  <button
                    type="button"
                    onClick={() => setCompareLayout('side')}
                    className={cn(
                      'inline-flex items-center gap-1.5 rounded-lg px-2.5 py-1 text-xs font-medium cursor-pointer',
                      compareLayout === 'side'
                        ? 'bg-[var(--studio-primary)] text-[var(--studio-primary-ink)]'
                        : 'text-muted-foreground'
                    )}
                  >
                    <IconLayoutColumns className="size-3.5" />
                    并排
                  </button>
                </div>

                <Select value={compareRight.id} onValueChange={setCompareRightId}>
                  <SelectTrigger className="w-52 h-8.5 text-xs">
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    <SelectGroup>
                      {compareSources.map((s) => (
                        <SelectItem key={s.id} value={s.id}>
                          右：{s.label}
                        </SelectItem>
                      ))}
                    </SelectGroup>
                  </SelectContent>
                </Select>
              </div>

              <div className="flex-1 min-h-0 flex items-center justify-center">
                {compareLayout === 'split' && compareLeft.kind === compareRight.kind ? (
                  <BeforeAfterSlider
                    kind={compareRight.kind}
                    leftUrl={compareLeft.url}
                    rightUrl={compareRight.url}
                    leftLabel={compareLeft.label}
                    rightLabel={compareRight.label}
                    muted={muted}
                  />
                ) : (
                  <div className="grid h-full w-full grid-cols-2 gap-3 min-h-0">
                    {[
                      { src: compareLeft, vRef: sideLeftVidRef, tag: '左侧对比' },
                      { src: compareRight, vRef: sideRightVidRef, tag: '右侧对比' }
                    ].map(({ src, vRef, tag }) => (
                      <div
                        key={tag}
                        onClick={togglePlay}
                        className="relative flex items-center justify-center overflow-hidden rounded-2xl bg-black shadow-xl cursor-pointer"
                      >
                        {src.kind === 'video' ? (
                          <video
                            ref={vRef}
                            src={src.url}
                            muted={tag === '左侧对比' ? true : muted}
                            loop
                            autoPlay
                            playsInline
                            className="max-h-full max-w-full object-contain"
                          />
                        ) : (
                          <img src={src.url} alt="" className="max-h-full max-w-full object-contain" />
                        )}
                        <span className="absolute left-3 top-3 rounded-full bg-black/75 px-3 py-1 text-xs font-semibold text-white">
                          {src.label}
                        </span>
                      </div>
                    ))}
                  </div>
                )}
              </div>
            </div>
          ) : mode === 'source' && sourceClip ? (
            /* MODE 2: 源片监看与播放头拆镜 */
            <div className="flex h-full w-full flex-col items-center justify-center gap-3 min-h-0">
              <div className="flex flex-wrap items-center gap-2 shrink-0">
                <Badge variant="secondary" className="font-mono">
                  源片 · {sourceClip.width}×{sourceClip.height} · {formatTimecode(sourceTimeSec, fps)} / {formatTimecode(sourceClip.durationSec, fps)}
                </Badge>
                <Button variant="secondary" size="sm" onClick={handleSplitSourceAtPlayhead}>
                  <IconScissors className="size-4 text-[var(--studio-accent)]" />
                  在当前播放头拆分为 2 镜
                </Button>
                <Popover open={splitMenuOpen} onOpenChange={setSplitMenuOpen}>
                  <PopoverTrigger asChild>
                    <Button variant="secondary" size="sm">
                      等分拆镜
                    </Button>
                  </PopoverTrigger>
                  <PopoverContent className="w-64 flex flex-col gap-3">
                    <div className="text-sm font-semibold">将源视频均匀拆分</div>
                    <div className="grid grid-cols-4 gap-1.5">
                      {[2, 3, 4, 6].map((n) => (
                        <button
                          key={n}
                          type="button"
                          onClick={() => setEqualSplitCount(n)}
                          className={cn(
                            'rounded-lg py-1.5 text-xs font-semibold cursor-pointer',
                            equalSplitCount === n
                              ? 'bg-[var(--studio-primary)] text-[var(--studio-primary-ink)]'
                              : 'bg-[var(--studio-surface-2)] text-muted-foreground'
                          )}
                        >
                          {n} 段
                        </button>
                      ))}
                    </div>
                    <Button size="sm" onClick={handleEqualSplitSource}>
                      确认拆分为 {equalSplitCount} 个分镜
                    </Button>
                  </PopoverContent>
                </Popover>
                <Button
                  variant="secondary"
                  size="sm"
                  disabled={detectingSource}
                  onClick={() => void handleAutoDetectSource()}
                >
                  {detectingSource ? <IconLoader2 className="animate-spin" /> : <IconWand />}
                  智能识别切点
                </Button>
              </div>

              <div className="relative flex flex-1 min-h-0 w-full items-center justify-center overflow-hidden rounded-2xl bg-black shadow-2xl">
                <video
                  ref={sourceVideoRef}
                  src={buildMediaUrl(sourceClip.relPath)}
                  muted={muted}
                  playsInline
                  onClick={togglePlay}
                  onPlay={() => setIsPlaying(true)}
                  onPause={() => setIsPlaying(false)}
                  onTimeUpdate={(e) => setSourceTimeSec(e.currentTarget.currentTime || 0)}
                  className="max-h-full max-w-full cursor-pointer object-contain"
                />
              </div>
            </div>
          ) : programVideoUrl ? (
            /* MODE 3: 成片审片舞台 */
            <div
              onDoubleClick={toggleFullscreen}
              style={{ transform: `scale(${zoomScale})` }}
              className="relative flex max-h-full max-w-full items-center justify-center overflow-hidden rounded-2xl bg-black shadow-[0_18px_50px_-18px_rgba(0,0,0,0.45)] transition-transform duration-200"
            >
              <video
                ref={videoRef}
                key={programVideoUrl}
                src={programVideoUrl}
                poster={posterUrl || undefined}
                muted={muted || videoTrackMuted}
                playsInline
                onClick={togglePlay}
                onPlay={() => setIsPlaying(true)}
                onPause={() => setIsPlaying(false)}
                onEnded={handleProgramEnded}
                onTimeUpdate={(e) => {
                  const local = Math.max(0, (e.currentTarget.currentTime || 0) - programBaseOffset)
                  setCurrentShotTime(local)
                  if (isSourceFallback && local >= activeShotDur) {
                    handleProgramEnded()
                  }
                }}
                className="max-h-[calc(100vh-370px)] max-w-full cursor-pointer object-contain"
              />

              {isSourceFallback && (
                <span className="pointer-events-none absolute left-3 top-3 rounded-full bg-black/75 px-3 py-1 text-xs font-medium text-amber-300 backdrop-blur-xs">
                  源视频片段预览 · 待生成重绘成片
                </span>
              )}

              {/* 构图辅助线覆盖层 */}
              {guideMode === 'thirds' && (
                <div className="pointer-events-none absolute inset-0">
                  <div className="absolute inset-y-0 left-1/3 w-px bg-white/35" />
                  <div className="absolute inset-y-0 left-2/3 w-px bg-white/35" />
                  <div className="absolute inset-x-0 top-1/3 h-px bg-white/35" />
                  <div className="absolute inset-x-0 top-2/3 h-px bg-white/35" />
                </div>
              )}
              {guideMode === 'safe' && (
                <div className="pointer-events-none absolute inset-0">
                  <div className="absolute inset-[5%] border border-dashed border-white/45" />
                  <div className="absolute inset-[10%] border border-dashed border-amber-300/55" />
                </div>
              )}

              {/* 播放/暂停点击反馈动效 */}
              {feedbackIcon && (
                <div className="pointer-events-none absolute inset-0 flex items-center justify-center">
                  <div className="flex size-16 items-center justify-center rounded-full bg-black/65 text-white backdrop-blur-xs animate-in fade-in-0 zoom-in-75 duration-150">
                    {feedbackIcon === 'play' ? (
                      <IconPlayerPlay className="size-8 fill-current ml-0.5" />
                    ) : (
                      <IconPlayerPause className="size-8 fill-current" />
                    )}
                  </div>
                </div>
              )}
            </div>
          ) : isRendering && liveJob.previewUrl ? (
            <div className="relative flex max-h-full max-w-full flex-col items-center gap-3">
              <img
                src={liveJob.previewUrl}
                alt="实时预览"
                className="max-h-[calc(100vh-370px)] max-w-full rounded-2xl border border-[var(--studio-border-strong)] object-contain shadow-2xl"
              />
            </div>
          ) : posterUrl ? (
            <div className="relative flex max-h-full max-w-full items-center justify-center">
              <img
                src={posterUrl}
                alt=""
                className="max-h-[calc(100vh-370px)] max-w-full rounded-2xl border border-[var(--studio-border)] object-contain opacity-85 shadow-lg"
              />
              <span className="absolute bottom-4 rounded-full bg-black/80 px-4 py-1.5 text-[13px] font-medium text-white backdrop-blur-xs">
                参考画面预览 · 点击右上角「生成本镜」
              </span>
            </div>
          ) : (
            <div className="flex flex-col items-center gap-3 text-center">
              <div className="flex size-16 items-center justify-center rounded-2xl border border-[var(--studio-border)] bg-[var(--studio-surface)] text-muted-foreground shadow-xs">
                <IconMovie className="size-8" />
              </div>
              <div className="text-base font-semibold text-foreground">等待创作画面</div>
              <div className="text-sm text-muted-foreground">
                在右侧填写分镜描述或 @ 引用角色后点击「生成本镜」
              </div>
            </div>
          )}

          {/* 非阻塞悬浮实时渲染 HUD */}
          {isRendering && (
            <div className="absolute right-4 top-4 z-30 flex w-80 items-center gap-3 rounded-2xl border border-blue-500/35 bg-black/85 p-3 text-white shadow-2xl backdrop-blur-md">
              {liveJob.previewUrl ? (
                <img
                  src={liveJob.previewUrl}
                  alt=""
                  className="h-12 w-18 shrink-0 rounded-lg bg-black object-cover"
                />
              ) : (
                <div className="flex size-12 shrink-0 items-center justify-center rounded-xl bg-blue-500/20 text-blue-400">
                  <IconLoader2 className="size-6 animate-spin" />
                </div>
              )}
              <div className="min-w-0 flex-1">
                <div className="flex items-center justify-between gap-2 text-[13px] font-semibold">
                  <span className="truncate">{liveJob.shotTitle}</span>
                  <div className="flex items-center gap-2 shrink-0">
                    <span className="font-mono tabular-nums text-blue-400">{liveJob.progress}%</span>
                    <button
                      type="button"
                      title="停止生成"
                      onClick={() => void cancelRender()}
                      className="flex size-6 items-center justify-center rounded-full bg-rose-600/85 text-white transition hover:bg-rose-500 cursor-pointer"
                    >
                      <IconPlayerStop className="size-3.5 fill-current" />
                    </button>
                  </div>
                </div>
                <div className="mt-0.5 truncate text-xs text-white/75">
                  {liveJob.phaseLabel} · {liveJob.elapsedS.toFixed(1)}s
                </div>
                <Progress value={Math.max(4, liveJob.progress)} className="mt-2 h-1.5 bg-white/15" />
              </div>
            </div>
          )}
        </div>
      </section>
    )
  }
)

DirectorMonitorStage.displayName = 'DirectorMonitorStage'
