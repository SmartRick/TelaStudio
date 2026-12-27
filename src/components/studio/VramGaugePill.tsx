import React, { useState } from 'react'
import { Cpu, Power, RefreshCw, Zap } from 'lucide-react'
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover'
import { Button } from '@/components/ui/button'
import { Badge } from '@/components/ui/badge'
import { Progress, Separator } from '@/components/ui/primitives'
import { useStudioStore } from '@/stores/useStudioStore'
import { cn } from '@/lib/utils'

export const VramGaugePill: React.FC = () => {
  const doctor = useStudioStore((s) => s.doctor)
  const engine = useStudioStore((s) => s.engine)
  const startEngine = useStudioStore((s) => s.startEngine)
  const restartEngine = useStudioStore((s) => s.restartEngine)
  const freeVram = useStudioStore((s) => s.freeVram)
  const goHome = useStudioStore((s) => s.goHome)

  const [busy, setBusy] = useState(false)
  const [open, setOpen] = useState(false)

  const totalMb = engine?.vramTotalMb || doctor?.vramTotalMb || 0
  const freeMb = engine?.vramFreeMb || doctor?.vramFreeMb || 0
  const usedMb = Math.max(0, totalMb - freeMb)
  const usedPct = totalMb > 0 ? Math.round((usedMb / totalMb) * 100) : 0
  const usedGb = (usedMb / 1024).toFixed(1)
  const totalGb = (totalMb / 1024).toFixed(0)

  const statusTone = engine?.running
    ? 'bg-emerald-500 shadow-[0_0_8px_rgba(16,185,129,0.65)]'
    : doctor?.inventory.videoReady
      ? 'bg-amber-500'
      : 'bg-rose-500'

  const handleAction = async (fn: () => Promise<void>) => {
    setBusy(true)
    try {
      await fn()
    } finally {
      setBusy(false)
    }
  }

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <button
          type="button"
          className="inline-flex h-9 items-center gap-2 rounded-full border border-[var(--studio-border)] bg-[var(--studio-surface-2)] px-3.5 text-[13px] font-medium text-foreground transition-colors hover:bg-[var(--studio-surface-3)] cursor-pointer"
        >
          <span className={cn('size-2.5 rounded-full shrink-0', statusTone)} />
          <span className="max-w-[128px] truncate hidden lg:inline">{doctor?.gpuName || 'GPU'}</span>
          {totalMb > 0 && (
            <span className="font-mono text-xs text-muted-foreground tabular-nums">
              {usedGb}/{totalGb}G
            </span>
          )}
        </button>
      </PopoverTrigger>

      <PopoverContent align="end" className="w-84 p-4 flex flex-col gap-3.5">
        <div className="flex items-start justify-between gap-2">
          <div className="flex items-center gap-2.5">
            <div className="flex size-10 items-center justify-center rounded-xl bg-[var(--studio-surface-2)] border border-[var(--studio-border)]">
              <Cpu className="size-5 text-[var(--studio-accent)]" />
            </div>
            <div>
              <div className="text-sm font-semibold text-foreground">{doctor?.gpuName || '显卡检测中'}</div>
              <div className="text-xs text-muted-foreground mt-0.5">
                {doctor?.recommendation.tierLabel || '标准档位'}
              </div>
            </div>
          </div>
          <Badge variant={engine?.running ? 'success' : doctor?.inventory.videoReady ? 'warning' : 'destructive'}>
            {engine?.running ? '已就绪' : doctor?.inventory.videoReady ? '待机' : '缺模型'}
          </Badge>
        </div>

        {totalMb > 0 && (
          <div className="flex flex-col gap-2 rounded-xl border border-[var(--studio-border)] bg-[var(--studio-surface-2)]/60 p-3">
            <div className="flex items-center justify-between text-xs">
              <span className="text-muted-foreground">实时显存占用</span>
              <span className="font-mono font-semibold text-foreground tabular-nums">
                {usedGb} / {totalGb} GB ({usedPct}%)
              </span>
            </div>
            <Progress value={usedPct} />
            <div className="flex items-center justify-between text-xs text-muted-foreground">
              <span>{engine?.vramLoaded ? '权重常驻显存中' : '轻量待机状态'}</span>
              <span>空闲 {(freeMb / 1024).toFixed(1)} GB</span>
            </div>
          </div>
        )}

        <Separator />

        {doctor && !doctor.inventory.videoReady ? (
          <Button
            variant="accent"
            size="default"
            className="w-full"
            onClick={() => {
              setOpen(false)
              void goHome('models')
            }}
          >
            前往模型中心配置权重
          </Button>
        ) : (
          <div className="grid grid-cols-2 gap-2">
            <Button
              variant="secondary"
              size="sm"
              disabled={busy}
              onClick={() => handleAction(engine?.running ? restartEngine : startEngine)}
            >
              {engine?.running ? (
                <RefreshCw className={cn(busy && 'animate-spin')} />
              ) : (
                <Power />
              )}
              {engine?.running ? '重启引擎' : '启动引擎'}
            </Button>
            <Button
              variant="secondary"
              size="sm"
              disabled={busy || !engine?.running}
              onClick={() => handleAction(freeVram)}
            >
              <Zap className="text-amber-500" />
              释放显存
            </Button>
          </div>
        )}
      </PopoverContent>
    </Popover>
  )
}
