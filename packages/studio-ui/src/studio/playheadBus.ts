export interface PlayheadSnapshot {
  /** 当前展示用时间码（单镜模式为镜内时间，整片模式为全局时间，源片模式为源片时间） */
  currentSec: number
  /** 全局成片时间轴秒数（用于 V1 与 A1..An 精确对齐） */
  globalMovieSec: number
  /** 源视频监看秒数 */
  sourceSec: number
  /** 当前模式总时长 */
  totalSec: number
}

type PlayheadListener = (snap: PlayheadSnapshot) => void

/**
 * 零 React 重渲染高频播放头事件总线：
 * 审片播放（60fps）与标尺拖拽（120Hz）期间直接驱动播放头 DOM transform 与时间码文本，
 * 避免触发整个工作台四栏组件树重渲染。
 */
export class PlayheadBus {
  private snap: PlayheadSnapshot = {
    currentSec: 0,
    globalMovieSec: 0,
    sourceSec: 0,
    totalSec: 5
  }

  private listeners = new Set<PlayheadListener>()

  get(): PlayheadSnapshot {
    return this.snap
  }

  emit(next: PlayheadSnapshot): void {
    const prev = this.snap
    if (
      Math.abs(next.currentSec - prev.currentSec) < 0.0004 &&
      Math.abs(next.globalMovieSec - prev.globalMovieSec) < 0.0004 &&
      Math.abs(next.sourceSec - prev.sourceSec) < 0.0004 &&
      Math.abs(next.totalSec - prev.totalSec) < 0.0004
    ) {
      return
    }
    this.snap = next
    this.listeners.forEach((fn) => fn(next))
  }

  subscribe(fn: PlayheadListener): () => void {
    this.listeners.add(fn)
    fn(this.snap)
    return () => {
      this.listeners.delete(fn)
    }
  }
}
