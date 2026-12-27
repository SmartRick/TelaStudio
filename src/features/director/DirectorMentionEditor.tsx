import React, { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { AtSign, Image as ImageIcon, MessageSquarePlus, Music, Video } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Select, SelectContent, SelectGroup, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/controls'
import {
  buildDialogueSnippet,
  DIALOGUE_LANGUAGES,
  DIRECTOR_CAMERA_CHIPS,
  tokenizePromptWithMentions
} from '@/shared/lib/directorHelpers'
import type { DirectorAssetKind, DirectorMentionItem } from '@/shared/types/director'
import { cn } from '@/lib/utils'

interface Props {
  value: string
  onChange: (next: string) => void
  mentions: DirectorMentionItem[]
  placeholder?: string
  rows?: number
  showCameraChips?: boolean
  showDialogueHelper?: boolean
  canInsertMention?: (tag: string) => { ok: boolean; reason?: string }
  onBlocked?: (reason: string) => void
  externalInsert?: { tag: string; nonce: number } | null
}

const ICON_SVG: Record<DirectorAssetKind, string> = {
  image:
    '<svg xmlns="http://www.w3.org/2000/svg" width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="3" width="18" height="18" rx="3"/><circle cx="9" cy="9" r="2"/><path d="m21 15-3.086-3.086a2 2 0 0 0-2.828 0L6 21"/></svg>',
  video:
    '<svg xmlns="http://www.w3.org/2000/svg" width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="m16 13 5.223 3.482a.5.5 0 0 0 .777-.416V7.87a.5.5 0 0 0-.752-.432L16 10.5"/><rect x="2" y="6" width="14" height="12" rx="2"/></svg>',
  audio:
    '<svg xmlns="http://www.w3.org/2000/svg" width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M9 18V5l12-2v13"/><circle cx="6" cy="18" r="3"/><circle cx="18" cy="16" r="3"/></svg>'
}

function isMentionChip(node: Node | null | undefined): node is HTMLSpanElement {
  return Boolean(
    node &&
      node.nodeType === Node.ELEMENT_NODE &&
      (node as HTMLElement).hasAttribute('data-mention-tag')
  )
}

function serializeDom(root: HTMLElement): string {
  let out = ''
  const walk = (node: Node) => {
    if (node.nodeType === Node.TEXT_NODE) {
      out += (node.textContent || '').replace(/\u200B/g, '')
      return
    }
    if (isMentionChip(node)) {
      out += node.getAttribute('data-mention-tag') || ''
      return
    }
    if (node.nodeType === Node.ELEMENT_NODE) {
      const el = node as HTMLElement
      const tag = el.tagName
      if (tag === 'BR') {
        out += '\n'
        return
      }
      const isBlock = tag === 'DIV' || tag === 'P'
      if (isBlock && out.length > 0 && !out.endsWith('\n')) {
        out += '\n'
      }
      el.childNodes.forEach(walk)
    }
  }
  root.childNodes.forEach(walk)
  return out.replace(/\n+$/, '')
}

export const DirectorMentionEditor: React.FC<Props> = ({
  value,
  onChange,
  mentions,
  placeholder = '描述画面构图、动作、运镜与对白；输入 @ 引用角色/视频/音色…',
  rows = 5,
  showCameraChips = true,
  showDialogueHelper = true,
  canInsertMention,
  onBlocked,
  externalInsert
}) => {
  const editorRef = useRef<HTMLDivElement | null>(null)
  const lastEmittedRef = useRef<string>(value)
  const savedRangeRef = useRef<Range | null>(null)
  const triggerRef = useRef<{ node: Text; atOffset: number; endOffset: number } | null>(null)
  const isComposingRef = useRef(false)
  const lastCompEndTsRef = useRef(0)

  const [menuOpen, setMenuOpen] = useState(false)
  const [menuFilter, setMenuFilter] = useState('')
  const [activeIdx, setActiveIdx] = useState(0)

  const [dialogueOpen, setDialogueOpen] = useState(false)
  const [dlgSpeaker, setDlgSpeaker] = useState('S1')
  const [dlgLang, setDlgLang] = useState('Chinese')
  const [dlgLine, setDlgLine] = useState('')

  const filteredMentions = useMemo(() => {
    const q = menuFilter.trim().toLowerCase()
    if (!q) return mentions
    return mentions.filter(
      (m) =>
        m.pickerLabel.toLowerCase().includes(q) ||
        m.displayLabel.toLowerCase().includes(q) ||
        m.alias.toLowerCase().includes(q)
    )
  }, [mentions, menuFilter])

  const styleChip = useCallback(
    (chip: HTMLSpanElement, tag: string) => {
      const m = tag.match(/^<(Picture|Video|Audio)\s+(\d+)\s*>$/i)
      const rawKind = (m?.[1] || 'picture').toLowerCase()
      const kind: DirectorAssetKind = rawKind === 'video' ? 'video' : rawKind === 'audio' ? 'audio' : 'image'
      const slotNumber = Number(m?.[2]) || 1
      const item = mentions.find((x) => x.kind === kind && x.slotNumber === slotNumber) || null
      const missing = !item

      const renderKey = `${tag}|${missing ? '1' : '0'}|${item?.displayLabel || ''}|${item?.thumbUrl || ''}`
      if (chip.dataset.renderKey === renderKey) return
      chip.dataset.renderKey = renderKey

      chip.setAttribute('data-mention-tag', tag)
      chip.setAttribute('data-mention-kind', kind)
      chip.contentEditable = 'false'
      chip.draggable = false
      chip.title = missing ? '未找到对应素材' : item.displayLabel
      chip.className = [
        'inline-flex items-center gap-1.5 align-middle mx-0.5 my-[1px] rounded-md border px-2 py-[3px] text-[13.5px] font-medium leading-none select-none cursor-default',
        missing
          ? 'border-dashed border-rose-500/55 bg-rose-500/10 text-rose-600 line-through dark:text-rose-300'
          : kind === 'video'
            ? 'border-sky-500/35 bg-sky-500/12 text-sky-700 dark:text-sky-300'
            : kind === 'audio'
              ? 'border-amber-500/35 bg-amber-500/12 text-amber-700 dark:text-amber-300'
              : 'border-emerald-500/35 bg-emerald-500/12 text-emerald-700 dark:text-emerald-300'
      ].join(' ')

      chip.replaceChildren()
      if (item?.thumbUrl) {
        const img = document.createElement('img')
        img.src = item.thumbUrl
        img.alt = ''
        img.draggable = false
        img.className = 'h-[20px] w-[20px] shrink-0 rounded-[4px] object-cover pointer-events-none'
        chip.appendChild(img)
      } else {
        const wrap = document.createElement('span')
        wrap.className =
          'inline-flex h-[20px] w-[20px] shrink-0 items-center justify-center rounded-[4px] bg-black/8 dark:bg-white/10 pointer-events-none'
        wrap.innerHTML = ICON_SVG[kind]
        chip.appendChild(wrap)
      }

      const label = document.createElement('span')
      label.className = 'max-w-[140px] truncate pointer-events-none'
      label.textContent = item?.displayLabel || tag
      chip.appendChild(label)
    },
    [mentions]
  )

  const rebuildDomFromValue = useCallback(
    (text: string) => {
      const el = editorRef.current
      if (!el) return
      el.replaceChildren()
      const segments = tokenizePromptWithMentions(text, mentions)
      for (const seg of segments) {
        if (seg.type === 'mention') {
          const chip = document.createElement('span')
          styleChip(chip, seg.text)
          el.appendChild(chip)
        } else if (seg.text) {
          const lines = seg.text.split('\n')
          lines.forEach((line, idx) => {
            if (idx > 0) el.appendChild(document.createElement('br'))
            if (line) el.appendChild(document.createTextNode(line))
          })
        }
      }
    },
    [mentions, styleChip]
  )

  useEffect(() => {
    if (value !== lastEmittedRef.current) {
      lastEmittedRef.current = value
      rebuildDomFromValue(value)
    }
  }, [value, rebuildDomFromValue])

  useEffect(() => {
    rebuildDomFromValue(value)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  useEffect(() => {
    const el = editorRef.current
    if (!el) return
    el.querySelectorAll<HTMLSpanElement>('span[data-mention-tag]').forEach((chip) => {
      const tag = chip.getAttribute('data-mention-tag')
      if (tag) styleChip(chip, tag)
    })
  }, [mentions, styleChip])

  const emitChange = useCallback(() => {
    const el = editorRef.current
    if (!el) return
    const next = serializeDom(el)
    if (next !== lastEmittedRef.current) {
      lastEmittedRef.current = next
      onChange(next)
    }
  }, [onChange])

  const saveSelection = () => {
    const el = editorRef.current
    const sel = window.getSelection()
    if (!el || !sel || sel.rangeCount === 0) return
    const r = sel.getRangeAt(0)
    if (el.contains(r.commonAncestorContainer)) {
      savedRangeRef.current = r.cloneRange()
    }
  }

  const insertTagAtCaret = useCallback(
    (tag: string) => {
      if (canInsertMention) {
        const chk = canInsertMention(tag)
        if (!chk.ok) {
          onBlocked?.(chk.reason || '已达到素材引用上限')
          setMenuOpen(false)
          triggerRef.current = null
          return
        }
      }
      const el = editorRef.current
      if (!el) return
      el.focus()
      const sel = window.getSelection()
      if (!sel) return

      const chip = document.createElement('span')
      styleChip(chip, tag)
      const trailingSpace = document.createTextNode(' ')

      if (triggerRef.current) {
        const { node, atOffset, endOffset } = triggerRef.current
        if (el.contains(node)) {
          const r = document.createRange()
          r.setStart(node, atOffset)
          r.setEnd(node, endOffset)
          r.deleteContents()
          r.insertNode(trailingSpace)
          r.insertNode(chip)
          const after = document.createRange()
          after.setStartAfter(trailingSpace)
          after.collapse(true)
          sel.removeAllRanges()
          sel.addRange(after)
          savedRangeRef.current = after.cloneRange()
        }
        triggerRef.current = null
      } else {
        let range = savedRangeRef.current
        if (!range || !el.contains(range.commonAncestorContainer)) {
          range = document.createRange()
          range.selectNodeContents(el)
          range.collapse(false)
        }
        range.deleteContents()
        range.insertNode(trailingSpace)
        range.insertNode(chip)
        const after = document.createRange()
        after.setStartAfter(trailingSpace)
        after.collapse(true)
        sel.removeAllRanges()
        sel.addRange(after)
        savedRangeRef.current = after.cloneRange()
      }

      setMenuOpen(false)
      setMenuFilter('')
      emitChange()
    },
    [canInsertMention, onBlocked, styleChip, emitChange]
  )

  const insertPlainText = useCallback(
    (text: string) => {
      const el = editorRef.current
      if (!el || !text) return
      el.focus()
      const sel = window.getSelection()
      if (!sel) return
      let range = savedRangeRef.current
      if (!range || !el.contains(range.commonAncestorContainer)) {
        range = document.createRange()
        range.selectNodeContents(el)
        range.collapse(false)
      }
      const prefix = serializeDom(el).trim().length > 0 ? '，' : ''
      const node = document.createTextNode(prefix + text)
      range.deleteContents()
      range.insertNode(node)
      const after = document.createRange()
      after.setStartAfter(node)
      after.collapse(true)
      sel.removeAllRanges()
      sel.addRange(after)
      savedRangeRef.current = after.cloneRange()
      emitChange()
    },
    [emitChange]
  )

  const lastExternalNonceRef = useRef<number>(0)
  useEffect(() => {
    if (externalInsert && externalInsert.nonce !== lastExternalNonceRef.current) {
      lastExternalNonceRef.current = externalInsert.nonce
      insertTagAtCaret(externalInsert.tag)
    }
  }, [externalInsert, insertTagAtCaret])

  const checkAtTrigger = () => {
    const sel = window.getSelection()
    if (!sel || !sel.isCollapsed || sel.rangeCount === 0) {
      setMenuOpen(false)
      triggerRef.current = null
      return
    }
    const r = sel.getRangeAt(0)
    if (r.startContainer.nodeType !== Node.TEXT_NODE) {
      setMenuOpen(false)
      triggerRef.current = null
      return
    }
    const textNode = r.startContainer as Text
    const before = (textNode.textContent || '').slice(0, r.startOffset)
    const match = before.match(/[@＠]([^\s@＠<>]*)$/)
    if (match) {
      const atOffset = r.startOffset - match[0].length
      triggerRef.current = { node: textNode, atOffset, endOffset: r.startOffset }
      setMenuFilter(match[1] || '')
      setActiveIdx(0)
      setMenuOpen(true)
    } else {
      triggerRef.current = null
      setMenuOpen(false)
    }
  }

  const handleKeyDown = (e: React.KeyboardEvent<HTMLDivElement>) => {
    const native = e.nativeEvent
    const recentlyComposed = Math.abs(native.timeStamp - lastCompEndTsRef.current) < 50
    if (isComposingRef.current || native.isComposing || e.keyCode === 229 || recentlyComposed) {
      return
    }

    if (menuOpen) {
      if (e.key === 'ArrowDown') {
        e.preventDefault()
        setActiveIdx((i) => (filteredMentions.length ? (i + 1) % filteredMentions.length : 0))
        return
      }
      if (e.key === 'ArrowUp') {
        e.preventDefault()
        setActiveIdx((i) =>
          filteredMentions.length ? (i - 1 + filteredMentions.length) % filteredMentions.length : 0
        )
        return
      }
      if (e.key === 'Enter') {
        e.preventDefault()
        const target = filteredMentions[activeIdx]
        if (target) insertTagAtCaret(target.tag)
        return
      }
      if (e.key === 'Escape') {
        e.preventDefault()
        setMenuOpen(false)
        triggerRef.current = null
        return
      }
    }

    if (e.key === 'Backspace') {
      const sel = window.getSelection()
      if (sel && sel.isCollapsed && sel.rangeCount > 0) {
        const r = sel.getRangeAt(0)
        if (r.startContainer.nodeType === Node.TEXT_NODE && r.startOffset === 0) {
          const prev = r.startContainer.previousSibling
          if (isMentionChip(prev)) {
            e.preventDefault()
            prev.remove()
            emitChange()
            return
          }
        } else if (r.startContainer === editorRef.current && r.startOffset > 0) {
          const prev = editorRef.current.childNodes[r.startOffset - 1]
          if (isMentionChip(prev)) {
            e.preventDefault()
            prev.remove()
            emitChange()
          }
        }
      }
    }
  }

  const handlePaste = (e: React.ClipboardEvent<HTMLDivElement>) => {
    e.preventDefault()
    const plain = e.clipboardData.getData('text/plain')
    if (!plain) return
    const sel = window.getSelection()
    if (!sel || sel.rangeCount === 0) return
    const range = sel.getRangeAt(0)
    range.deleteContents()
    const node = document.createTextNode(plain)
    range.insertNode(node)
    const after = document.createRange()
    after.setStartAfter(node)
    after.collapse(true)
    sel.removeAllRanges()
    sel.addRange(after)
    emitChange()
  }

  const handleInsertDialogue = () => {
    const snippet = buildDialogueSnippet(dlgSpeaker, dlgLang, dlgLine)
    if (!snippet) return
    insertPlainText(snippet)
    setDlgLine('')
    setDialogueOpen(false)
  }

  const minHeight = Math.max(118, rows * 26 + 24)

  return (
    <div className="relative flex flex-col gap-2.5">
      <div className="relative rounded-xl border border-[var(--studio-border-strong)] bg-[var(--studio-surface-2)]/45 transition-colors focus-within:border-[var(--studio-accent)] focus-within:bg-[var(--studio-surface)]">
        <div
          ref={editorRef}
          contentEditable
          suppressContentEditableWarning
          data-placeholder={placeholder}
          style={{ minHeight }}
          onInput={() => {
            saveSelection()
            emitChange()
            checkAtTrigger()
          }}
          onKeyUp={() => {
            saveSelection()
            if (!isComposingRef.current) checkAtTrigger()
          }}
          onMouseUp={saveSelection}
          onKeyDown={handleKeyDown}
          onPaste={handlePaste}
          onCompositionStart={() => {
            isComposingRef.current = true
          }}
          onCompositionEnd={(e) => {
            isComposingRef.current = false
            lastCompEndTsRef.current = e.nativeEvent.timeStamp
            emitChange()
            checkAtTrigger()
          }}
          className="mention-editor w-full max-h-[260px] overflow-y-auto px-4 py-3.5 text-[15.5px] leading-[1.72] text-foreground outline-none whitespace-pre-wrap break-words"
        />

        <div className="flex items-center justify-between border-t border-[var(--studio-border)] px-2.5 py-1.5 bg-[var(--studio-surface-2)]/50 rounded-b-xl">
          <div className="flex items-center gap-1">
            <Button
              type="button"
              variant="ghost"
              size="sm"
              onClick={() => {
                setMenuFilter('')
                setActiveIdx(0)
                setMenuOpen((o) => !o)
              }}
            >
              <AtSign className="text-emerald-600 dark:text-emerald-400" />
              引用素材
            </Button>
            {showDialogueHelper && (
              <Button
                type="button"
                variant="ghost"
                size="sm"
                onClick={() => setDialogueOpen((o) => !o)}
              >
                <MessageSquarePlus className="text-[var(--studio-accent)]" />
                插入对白
              </Button>
            )}
          </div>
          <span className="px-1.5 text-xs text-muted-foreground tabular-nums">{value.length} 字</span>
        </div>

        {/* @ 资产弹出菜单 */}
        {menuOpen && (
          <div className="absolute left-0 right-0 top-full mt-1.5 z-40 rounded-xl border border-[var(--studio-border-strong)] bg-[var(--popover)] shadow-2xl overflow-hidden">
            <div className="px-3.5 py-2 text-xs font-semibold text-muted-foreground border-b border-[var(--studio-border)] flex items-center justify-between">
              <span>选择要引用的素材</span>
              <button
                type="button"
                onClick={() => setMenuOpen(false)}
                className="text-muted-foreground hover:text-foreground cursor-pointer"
              >
                关闭
              </button>
            </div>
            {filteredMentions.length === 0 ? (
              <div className="px-3.5 py-6 text-center text-[13px] text-muted-foreground">
                左侧素材库为空，请先导入图片、视频或音色
              </div>
            ) : (
              <div className="max-h-56 overflow-y-auto p-1.5">
                {filteredMentions.map((item, idx) => (
                  <button
                    key={`${item.kind}:${item.slotNumber}`}
                    type="button"
                    onMouseDown={(e) => {
                      e.preventDefault()
                      insertTagAtCaret(item.tag)
                    }}
                    className={cn(
                      'w-full flex items-center gap-3 px-2.5 py-2 rounded-lg text-left transition-colors cursor-pointer',
                      idx === activeIdx
                        ? 'bg-blue-500/12 text-foreground'
                        : 'text-foreground hover:bg-[var(--studio-surface-2)]'
                    )}
                  >
                    {item.thumbUrl ? (
                      <img
                        src={item.thumbUrl}
                        alt=""
                        className="size-9 rounded-lg object-cover border border-[var(--studio-border)] shrink-0"
                      />
                    ) : (
                      <div className="size-9 rounded-lg bg-[var(--studio-surface-2)] flex items-center justify-center shrink-0">
                        {item.kind === 'video' ? (
                          <Video className="size-4.5 text-sky-500" />
                        ) : item.kind === 'audio' ? (
                          <Music className="size-4.5 text-amber-500" />
                        ) : (
                          <ImageIcon className="size-4.5 text-emerald-500" />
                        )}
                      </div>
                    )}
                    <div className="min-w-0 flex-1">
                      <div className="text-[13.5px] font-medium truncate">{item.pickerLabel}</div>
                      <div className="text-xs text-muted-foreground">
                        {item.scope === 'shared' ? '剧组共享库' : '本镜专属'}
                        {item.activeNumber ? ` · 生效编号 ${item.activeNumber}` : ''}
                      </div>
                    </div>
                  </button>
                ))}
              </div>
            )}
          </div>
        )}
      </div>

      {/* 可视化对白构建条 */}
      {dialogueOpen && (
        <div className="rounded-xl border border-[var(--studio-accent)]/35 bg-[var(--studio-surface-2)]/70 p-3 flex flex-col gap-2">
          <div className="flex items-center gap-2">
            <Select value={dlgSpeaker} onValueChange={setDlgSpeaker}>
              <SelectTrigger className="w-26 h-8.5 text-xs">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectGroup>
                  <SelectItem value="S1">说话人 1</SelectItem>
                  <SelectItem value="S2">说话人 2</SelectItem>
                  <SelectItem value="S3">说话人 3</SelectItem>
                </SelectGroup>
              </SelectContent>
            </Select>
            <Select value={dlgLang} onValueChange={setDlgLang}>
              <SelectTrigger className="w-22 h-8.5 text-xs">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectGroup>
                  {DIALOGUE_LANGUAGES.map((l) => (
                    <SelectItem key={l.value} value={l.value}>
                      {l.label}
                    </SelectItem>
                  ))}
                </SelectGroup>
              </SelectContent>
            </Select>
            <Input
              value={dlgLine}
              onChange={(e) => setDlgLine(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === 'Enter' && !e.nativeEvent.isComposing) {
                  e.preventDefault()
                  handleInsertDialogue()
                }
              }}
              placeholder="输入台词，自动同步口型…"
              className="h-8.5 flex-1 text-[13px]"
            />
            <Button size="sm" onClick={handleInsertDialogue}>
              插入
            </Button>
          </div>
        </div>
      )}

      {/* 运镜快捷芯片 */}
      {showCameraChips && (
        <div className="flex flex-wrap gap-1.5">
          {DIRECTOR_CAMERA_CHIPS.map((c) => (
            <button
              key={c.label}
              type="button"
              onClick={() => insertPlainText(c.text)}
              className="rounded-full border border-[var(--studio-border)] bg-[var(--studio-surface-2)]/70 hover:bg-[var(--studio-surface-3)] px-3 py-1 text-xs font-medium text-muted-foreground hover:text-foreground transition-colors cursor-pointer"
            >
              + {c.label}
            </button>
          ))}
        </div>
      )}
    </div>
  )
}
