import React from 'react'
import {
  AudioClipCard as SharedAudioClipCard,
  type AudioClipCardProps as SharedAudioClipCardProps
} from '@pixlab-studio/studio'
import { telaApi } from '@/shared/lib/telaBridge'

type Props = Omit<SharedAudioClipCardProps, 'onRevealFile'>

export const AudioClipCard: React.FC<Props> = (props) => {
  return (
    <SharedAudioClipCard
      {...props}
      onRevealFile={(relPath) => {
        void telaApi.revealProjectFile(relPath).catch(() => {})
      }}
    />
  )
}
