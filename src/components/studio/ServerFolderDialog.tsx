import React, { useCallback, useEffect, useState } from 'react'
import { IconArrowUp, IconFolder, IconLoader2 } from '@tabler/icons-react'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle
} from '@/components/ui/dialog'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { telaApi } from '@/shared/lib/telaBridge'
import type { ServerDirListing } from '@/shared/types/director'

interface Props {
  open: boolean
  title?: string
  description?: string
  initialPath?: string | null
  onOpenChange: (open: boolean) => void
  onSelect: (path: string) => void
}

export const ServerFolderDialog: React.FC<Props> = ({
  open,
  title = '选择服务器模型目录',
  description = '浏览云端目录或输入路径，兼容权重将零复制直接复用',
  initialPath,
  onOpenChange,
  onSelect
}) => {
  const [listing, setListing] = useState<ServerDirListing | null>(null)
  const [pathDraft, setPathDraft] = useState('')
  const [loading, setLoading] = useState(false)
  const [error, setError] = useState<string | null>(null)

  const browse = useCallback(async (target?: string | null) => {
    setLoading(true)
    setError(null)
    try {
      const res = await telaApi.browseServerDir(target || undefined)
      setListing(res)
      setPathDraft(res.current)
    } catch (err) {
      setError(String(err))
    } finally {
      setLoading(false)
    }
  }, [])

  useEffect(() => {
    if (open) {
      void browse(initialPath || undefined)
    }
  }, [open, initialPath, browse])

  const handleConfirm = () => {
    const chosen = pathDraft.trim() || listing?.current || ''
    if (!chosen) return
    onSelect(chosen)
    onOpenChange(false)
  }

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="max-w-lg">
        <DialogHeader>
          <DialogTitle>{title}</DialogTitle>
          <DialogDescription>{description}</DialogDescription>
        </DialogHeader>

        <div className="flex flex-col gap-3 pt-1">
          {listing && listing.presets.length > 0 && (
            <div className="flex flex-wrap gap-1.5">
              {listing.presets.map((p) => (
                <button
                  key={p.path}
                  type="button"
                  onClick={() => void browse(p.path)}
                  className="rounded-full border border-[var(--studio-border)] bg-[var(--studio-surface-2)] px-2.5 py-1 text-xs font-medium text-foreground transition hover:border-[var(--studio-accent)] cursor-pointer"
                >
                  {p.name}
                </button>
              ))}
            </div>
          )}

          <div className="flex items-center gap-2">
            <Input
              value={pathDraft}
              onChange={(e) => setPathDraft(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === 'Enter' && !e.nativeEvent.isComposing) {
                  e.preventDefault()
                  void browse(pathDraft)
                }
              }}
              placeholder="/root/cloud/models"
              className="font-mono text-xs"
            />
            <Button
              variant="secondary"
              size="sm"
              disabled={loading}
              onClick={() => void browse(pathDraft)}
            >
              跳转
            </Button>
          </div>

          {error && (
            <div className="rounded-lg border border-rose-500/30 bg-rose-500/10 px-3 py-2 text-xs text-rose-600 dark:text-rose-300">
              {error}
            </div>
          )}

          <div className="flex h-60 flex-col overflow-hidden rounded-xl border border-[var(--studio-border)] bg-[var(--studio-surface-2)]/40">
            <div className="flex items-center justify-between border-b border-[var(--studio-border)] px-3 py-2 text-xs text-muted-foreground">
              <span className="truncate font-mono">{listing?.current || '…'}</span>
              {listing?.parent && (
                <button
                  type="button"
                  onClick={() => void browse(listing.parent)}
                  className="inline-flex shrink-0 items-center gap-1 rounded-md px-2 py-0.5 text-xs font-medium text-foreground hover:bg-[var(--studio-surface-3)] cursor-pointer"
                >
                  <IconArrowUp className="size-3.5" />
                  上一级
                </button>
              )}
            </div>

            <div className="flex-1 overflow-y-auto p-1.5">
              {loading ? (
                <div className="flex h-full items-center justify-center gap-2 text-xs text-muted-foreground">
                  <IconLoader2 className="size-4 animate-spin text-[var(--studio-accent)]" />
                  读取目录中…
                </div>
              ) : !listing || listing.dirs.length === 0 ? (
                <div className="flex h-full items-center justify-center text-xs text-muted-foreground">
                  该目录下无子文件夹
                </div>
              ) : (
                <div className="flex flex-col gap-0.5">
                  {listing.dirs.map((d) => (
                    <button
                      key={d.path}
                      type="button"
                      onClick={() => void browse(d.path)}
                      className="flex items-center gap-2 rounded-lg px-2.5 py-2 text-left text-xs font-medium text-foreground transition hover:bg-[var(--studio-surface)] cursor-pointer"
                    >
                      <IconFolder className="size-4 shrink-0 text-[var(--studio-accent)]" />
                      <span className="truncate">{d.name}</span>
                    </button>
                  ))}
                </div>
              )}
            </div>
          </div>
        </div>

        <DialogFooter>
          <Button variant="secondary" onClick={() => onOpenChange(false)}>
            取消
          </Button>
          <Button disabled={!pathDraft.trim() && !listing?.current} onClick={handleConfirm}>
            选择此目录
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
