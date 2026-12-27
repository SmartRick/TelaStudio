import { useEffect, useRef } from 'react'
import { buildMediaUrl } from '@/shared/lib/telaBridge'
import type { DirectorAudioClip, DirectorAudioTrack } from '@/shared/types/director'

interface AudioEngineParams {
  tracks: DirectorAudioTrack[]
  isPlaying: boolean
  active: boolean
  globalSec: number
  playbackRate: number
  masterMuted: boolean
  masterVolume: number
}

interface ManagedClipNode {
  url: string
  el: HTMLAudioElement
  gainNode: GainNode | null
  sourceNode: MediaElementAudioSourceNode | null
}

/**
 * 多轨独立音频实时同步播放引擎：
 * 与审片监视器播放头精确对齐，支持 Solo/Mute、音量 0%~200% (Web Audio GainNode) 与平滑淡入淡出。
 */
export function useTimelineAudioEngine({
  tracks,
  isPlaying,
  active,
  globalSec,
  playbackRate,
  masterMuted,
  masterVolume
}: AudioEngineParams) {
  const ctxRef = useRef<AudioContext | null>(null)
  const poolRef = useRef<Map<string, ManagedClipNode>>(new Map())

  const ensureAudioContext = (): AudioContext | null => {
    if (typeof window === 'undefined') return null
    if (!ctxRef.current) {
      const AudioCtx = window.AudioContext || (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext
      if (!AudioCtx) return null
      try {
        ctxRef.current = new AudioCtx()
      } catch {
        return null
      }
    }
    if (ctxRef.current && ctxRef.current.state === 'suspended') {
      void ctxRef.current.resume().catch(() => {})
    }
    return ctxRef.current
  }

  // 清理已移除或路径变更的音频节点
  useEffect(() => {
    const alive = new Map<string, string>()
    for (const tr of tracks) {
      for (const cl of tr.clips) {
        const url = buildMediaUrl(cl.relPath)
        if (url) alive.set(cl.id, url)
      }
    }

    const pool = poolRef.current
    for (const [clipId, node] of pool.entries()) {
      const nextUrl = alive.get(clipId)
      if (!nextUrl || nextUrl !== node.url) {
        node.el.pause()
        node.el.src = ''
        try {
          node.sourceNode?.disconnect()
          node.gainNode?.disconnect()
        } catch {
          // ignore
        }
        pool.delete(clipId)
      }
    }
  }, [tracks])

  // 组件卸载时彻底释放全部音频资源
  useEffect(() => {
    return () => {
      const pool = poolRef.current
      for (const node of pool.values()) {
        node.el.pause()
        node.el.src = ''
        try {
          node.sourceNode?.disconnect()
          node.gainNode?.disconnect()
        } catch {
          // ignore
        }
      }
      pool.clear()
      if (ctxRef.current) {
        void ctxRef.current.close().catch(() => {})
        ctxRef.current = null
      }
    }
  }, [])

  // 核心同步循环：根据 globalSec / isPlaying 驱动每个音频片段的播放、跳转与包络增益
  useEffect(() => {
    const pool = poolRef.current

    if (!active || !isPlaying || tracks.length === 0) {
      for (const node of pool.values()) {
        if (!node.el.paused) node.el.pause()
      }
      return
    }

    const anySolo = tracks.some((t) => t.solo)
    const activeIds = new Set<string>()

    const getOrCreateNode = (clip: DirectorAudioClip, url: string): ManagedClipNode => {
      const existing = pool.get(clip.id)
      if (existing && existing.url === url) return existing

      const el = new Audio()
      el.crossOrigin = 'anonymous'
      el.preload = 'auto'
      el.src = url

      let gainNode: GainNode | null = null
      let sourceNode: MediaElementAudioSourceNode | null = null
      const ctx = ensureAudioContext()
      if (ctx) {
        try {
          sourceNode = ctx.createMediaElementSource(el)
          gainNode = ctx.createGain()
          sourceNode.connect(gainNode)
          gainNode.connect(ctx.destination)
        } catch {
          sourceNode = null
          gainNode = null
        }
      }

      const created: ManagedClipNode = { url, el, gainNode, sourceNode }
      pool.set(clip.id, created)
      return created
    }

    for (const track of tracks) {
      if (track.muted || (anySolo && !track.solo)) continue
      const trackVol = Math.max(0, Math.min(2, track.volume ?? 1))
      if (trackVol <= 0.001) continue

      for (const clip of track.clips) {
        if (clip.muted || clip.durationSec <= 0.05) continue
        const clipEnd = clip.startSec + clip.durationSec
        if (globalSec < clip.startSec - 0.02 || globalSec >= clipEnd - 0.01) continue

        const url = buildMediaUrl(clip.relPath)
        if (!url) continue

        activeIds.add(clip.id)
        const node = getOrCreateNode(clip, url)
        const localOffset = Math.max(0, globalSec - clip.startSec)
        const targetSrcTime = Math.max(0, (clip.trimStartSec || 0) + localOffset)

        // 计算淡入淡出与轨道/片段/主控音量
        const fadeIn =
          clip.fadeInSec > 0.01 ? Math.max(0, Math.min(1, localOffset / clip.fadeInSec)) : 1
        const remain = Math.max(0, clip.durationSec - localOffset)
        const fadeOut =
          clip.fadeOutSec > 0.01 ? Math.max(0, Math.min(1, remain / clip.fadeOutSec)) : 1
        const effGain = masterMuted
          ? 0
          : Math.max(0, Math.min(2, (clip.volume ?? 1) * trackVol * masterVolume * fadeIn * fadeOut))

        if (node.gainNode && ctxRef.current) {
          node.gainNode.gain.setTargetAtTime(effGain, ctxRef.current.currentTime, 0.015)
          node.el.volume = 1
          node.el.muted = false
        } else {
          node.el.muted = masterMuted || effGain <= 0.001
          node.el.volume = Math.max(0, Math.min(1, effGain))
        }

        if (Math.abs(node.el.playbackRate - playbackRate) > 0.01) {
          node.el.playbackRate = playbackRate
        }

        const drift = Math.abs((node.el.currentTime || 0) - targetSrcTime)
        if (node.el.paused || drift > 0.16) {
          try {
            if (node.el.readyState >= 1 || !Number.isNaN(targetSrcTime)) {
              node.el.currentTime = targetSrcTime
            }
          } catch {
            // ignore seek before metadata ready
          }
        }
        if (node.el.paused) {
          void node.el.play().catch(() => {})
        }
      }
    }

    for (const [clipId, node] of pool.entries()) {
      if (!activeIds.has(clipId) && !node.el.paused) {
        node.el.pause()
      }
    }
  }, [tracks, isPlaying, active, globalSec, playbackRate, masterMuted, masterVolume])
}
