import React, { useEffect, useState } from 'react'
import { Loader2 } from 'lucide-react'
import { TooltipProvider } from '@/components/ui/popover'
import { StudioToaster } from '@/components/ui/sonner'
import { StudioTitlebar } from '@/components/studio/StudioTitlebar'
import { HomeShell } from '@/features/home/HomeShell'
import { DirectorStudioView } from '@/features/director/DirectorStudioView'
import { OnboardingModal } from '@/features/onboarding/OnboardingModal'
import { useTheme } from '@/hooks/useTheme'
import { useStudioStore } from '@/stores/useStudioStore'

export const App: React.FC = () => {
  const { theme, setTheme, toggleTheme } = useTheme()
  const initialized = useStudioStore((s) => s.initialized)
  const viewMode = useStudioStore((s) => s.viewMode)
  const activeProject = useStudioStore((s) => s.activeProject)
  const bootstrap = useStudioStore((s) => s.bootstrap)
  const refreshEngineStatus = useStudioStore((s) => s.refreshEngineStatus)

  const [advancedOpen, setAdvancedOpen] = useState(false)

  useEffect(() => {
    void bootstrap()
    const timer = setInterval(() => {
      void refreshEngineStatus()
    }, 6000)
    return () => clearInterval(timer)
  }, [bootstrap, refreshEngineStatus])

  const inImmersiveProject = viewMode === 'project' && Boolean(activeProject)

  return (
    <TooltipProvider delayDuration={300}>
      <div className="flex h-screen w-screen flex-col overflow-hidden bg-[var(--studio-bg)] text-foreground">
        {!initialized ? (
          <div className="studio-stage-bg flex flex-1 flex-col items-center justify-center gap-3.5 text-muted-foreground">
            <Loader2 className="size-7 animate-spin text-[var(--studio-accent)]" />
            <div className="text-sm font-medium">正在初始化 TELA Studio 与硬件体检…</div>
          </div>
        ) : inImmersiveProject ? (
          <>
            <StudioTitlebar
              theme={theme}
              onToggleTheme={toggleTheme}
              onOpenAdvanced={() => setAdvancedOpen(true)}
            />
            <main className="flex min-h-0 flex-1 overflow-hidden">
              <DirectorStudioView
                advancedOpen={advancedOpen}
                onAdvancedOpenChange={setAdvancedOpen}
              />
            </main>
          </>
        ) : (
          <HomeShell theme={theme} onSetTheme={setTheme} onToggleTheme={toggleTheme} />
        )}

        <OnboardingModal />
        <StudioToaster theme={theme} />
      </div>
    </TooltipProvider>
  )
}

export default App
