import { useSyncExternalStore } from 'react'
import type { MediaLightboxItem } from '../types/shared'

export interface MediaLightboxSnapshot {
  isOpen: boolean
  items: MediaLightboxItem[]
  currentIndex: number
}

let state: MediaLightboxSnapshot = {
  isOpen: false,
  items: [],
  currentIndex: 0
}

const listeners = new Set<() => void>()

function emit() {
  for (const l of listeners) l()
}

function subscribe(listener: () => void) {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

function getSnapshot(): MediaLightboxSnapshot {
  return state
}

export function openMediaLightbox(
  input: MediaLightboxItem | MediaLightboxItem[],
  startIndex = 0
): void {
  const list = (Array.isArray(input) ? input : [input]).filter(
    (item) => Boolean(item && item.url)
  )
  if (!list.length) return
  const safeIdx = Math.max(0, Math.min(list.length - 1, Math.floor(startIndex)))
  state = {
    isOpen: true,
    items: list,
    currentIndex: safeIdx
  }
  emit()
}

export function closeMediaLightbox(): void {
  if (!state.isOpen) return
  state = { ...state, isOpen: false }
  emit()
}

export function setMediaLightboxIndex(index: number): void {
  if (!state.items.length) return
  const len = state.items.length
  const next = ((index % len) + len) % len
  if (next === state.currentIndex) return
  state = { ...state, currentIndex: next }
  emit()
}

export function useMediaLightbox() {
  const snap = useSyncExternalStore(subscribe, getSnapshot, getSnapshot)
  return {
    ...snap,
    open: openMediaLightbox,
    close: closeMediaLightbox,
    setIndex: setMediaLightboxIndex
  }
}
