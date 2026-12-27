import React, { useState } from 'react'
import { IconSparkles } from '@tabler/icons-react'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle
} from '../ui/dialog'
import { Button } from '../ui/button'
import { Textarea } from '../ui/input'

export interface TimelineScriptDialogProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  onSubmitScript: (scriptText: string) => void
}

export const TimelineScriptDialog: React.FC<TimelineScriptDialogProps> = ({
  open,
  onOpenChange,
  onSubmitScript
}) => {
  const [text, setText] = useState('')

  const handleConfirm = () => {
    const clean = text.trim()
    if (!clean) return
    onSubmitScript(clean)
    setText('')
    onOpenChange(false)
  }

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="max-w-xl">
        <DialogHeader>
          <DialogTitle>按剧本批量拆镜</DialogTitle>
          <DialogDescription>
            每行或每个空行段落将自动生成一个分镜；支持直接保留「镜头 1：...」前缀，系统会自动剥离并填充提示词。
          </DialogDescription>
        </DialogHeader>

        <Textarea
          rows={8}
          value={text}
          onChange={(e) => setText(e.target.value)}
          placeholder={
            '镜头 1：黄昏海边防波堤，少女转身望向镜头，海风吹起发丝...\n\n镜头 2：特写推镜，她举起汽水瓶轻笑开口...'
          }
          className="mt-2 min-h-[200px] text-[14.5px] leading-relaxed"
        />

        <DialogFooter>
          <Button variant="secondary" onClick={() => onOpenChange(false)}>
            取消
          </Button>
          <Button disabled={!text.trim()} onClick={handleConfirm}>
            <IconSparkles />
            拆分为分镜
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
