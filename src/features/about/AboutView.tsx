import React, { useState } from 'react'
import {
  IconArrowUpRight,
  IconBrandBilibili,
  IconBrandGithub,
  IconBrandTiktok,
  IconCheck,
  IconCopy,
  IconCpu,
  IconExternalLink,
  IconFolderSymlink,
  IconLayersSubtract,
  IconMovie,
  IconSparkles,
  IconWorld
} from '@tabler/icons-react'
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card'
import { Button } from '@/components/ui/button'
import { Badge } from '@/components/ui/badge'
import { BRAND_CONFIG } from '@/shared/constants/brand'
import { copyTextToClipboard, isTauriRuntime, telaApi } from '@/shared/lib/telaBridge'
import { useStudioStore } from '@/stores/useStudioStore'

export const AboutView: React.FC = () => {
  const doctor = useStudioStore((s) => s.doctor)
  const paths = useStudioStore((s) => s.paths)
  const setHomeSection = useStudioStore((s) => s.setHomeSection)
  const pushToast = useStudioStore((s) => s.pushToast)
  const isDesktop = isTauriRuntime()

  const [copiedId, setCopiedId] = useState<string | null>(null)

  const handleCopy = (id: string, text: string, label: string) => {
    void copyTextToClipboard(text).then((ok) => {
      if (!ok) {
        pushToast('error', '复制失败，请手动选中复制')
        return
      }
      setCopiedId(id)
      pushToast('success', `已复制${label}`)
      setTimeout(() => setCopiedId(null), 1600)
    })
  }

  return (
    <div className="studio-stage-bg flex-1 min-w-0 h-full overflow-y-auto px-8 py-7">
      <div className="mx-auto max-w-4xl flex flex-col gap-6">
        {/* Hero：TELA Studio 项目简介 */}
        <Card className="overflow-hidden">
          <CardContent className="p-7 flex flex-col gap-5">
            <div className="flex flex-wrap items-start justify-between gap-4">
              <div className="flex items-center gap-4">
                <div className="flex size-14 shrink-0 items-center justify-center rounded-2xl bg-[var(--studio-primary)] text-[var(--studio-primary-ink)] shadow-md">
                  <svg viewBox="0 0 24 24" className="size-8" fill="currentColor">
                    <rect x="4" y="4" width="16" height="3.6" rx="1.2" />
                    <rect x="10.2" y="7.6" width="3.6" height="12.4" rx="1.2" />
                    <polygon points="16.2,12 21,15 16.2,18" className="fill-blue-500" />
                  </svg>
                </div>
                <div>
                  <div className="flex flex-wrap items-center gap-2">
                    <h1 className="text-2xl font-bold tracking-tight text-foreground">
                      {BRAND_CONFIG.appName}
                    </h1>
                    <Badge variant="secondary" className="font-mono">
                      v{BRAND_CONFIG.appVersion}
                    </Badge>
                    <Badge variant="success">
                      {!isDesktop ? '云端 WebUI 版' : paths?.portable ? '绿色便携版' : '桌面开发版'}
                    </Badge>
                  </div>
                  <p className="mt-1 text-sm text-muted-foreground">{BRAND_CONFIG.appTagline}</p>
                </div>
              </div>

              {doctor?.telaVersion && (
                <div className="rounded-xl border border-[var(--studio-border)] bg-[var(--studio-surface-2)]/65 px-3.5 py-2 text-right">
                  <div className="text-[11px] text-muted-foreground">内置推理引擎</div>
                  <div className="font-mono text-xs font-semibold text-foreground">
                    TELA v{doctor.telaVersion}
                  </div>
                </div>
              )}
            </div>

            <p className="text-[14.5px] leading-relaxed text-foreground/90">
              <strong>TELA Studio</strong> 是面向视频创作者打造的本地桌面端 AI 导演工作台，底层直接驱动{' '}
              <span className="font-mono text-[13.5px]">sfumato-ai/tela</span> 裸金属 C++20/CUDA 推理引擎，无需配置
              Python、虚拟环境或敲任何命令行，解压双击即可使用。应用完整覆盖多镜故事板与比例时间轴、原生音画同步、首尾帧控制、全能主体参考（@ 资产调用）、视频重绘与 2x 超清放大，并支持与本地 ComfyUI 模型目录零复制共用。
            </p>

            {/* 核心特性小卡片 */}
            <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
              {[
                {
                  icon: <IconMovie className="size-4.5 text-[var(--studio-accent)]" />,
                  title: '导演级多镜创作',
                  desc: '比例时间轴、A/B 卷帘审片、尾帧接力与一键合片导出'
                },
                {
                  icon: <IconCpu className="size-4.5 text-emerald-500" />,
                  title: '极速低显存流式',
                  desc: '裸金属 CUDA 推理，低至 3–6 GB 显存即可稳定生成视频'
                },
                {
                  icon: <IconLayersSubtract className="size-4.5 text-amber-500" />,
                  title: isDesktop ? '开箱绿色便携' : '零依赖即开即用',
                  desc: isDesktop
                    ? '零 Python 依赖、零 C 盘写入，工程包支持整包备份迁移'
                    : '零 Python 依赖、隔离根目录运行，支持浏览器直接创作与工程包迁移'
                }
              ].map((feat) => (
                <div
                  key={feat.title}
                  className="flex flex-col gap-1.5 rounded-xl border border-[var(--studio-border)] bg-[var(--studio-surface-2)]/45 p-3.5"
                >
                  <div className="flex items-center gap-2 text-sm font-semibold text-foreground">
                    {feat.icon}
                    <span>{feat.title}</span>
                  </div>
                  <p className="text-xs leading-relaxed text-muted-foreground">{feat.desc}</p>
                </div>
              ))}
            </div>
          </CardContent>
        </Card>

        {/* 开源地址与项目仓库（预留 GitHub 仓库入口） */}
        <Card>
          <CardHeader className="pb-3">
            <div className="flex items-center justify-between gap-2">
              <div className="flex items-center gap-2.5">
                <IconBrandGithub className="size-5 text-foreground" />
                <CardTitle className="text-base">开源仓库与社区</CardTitle>
              </div>
              {BRAND_CONFIG.githubOpenSoon && <Badge variant="accent">开源地址预留</Badge>}
            </div>
            <CardDescription>
              欢迎关注项目开源进展、提交功能建议或参与代码共建
            </CardDescription>
          </CardHeader>
          <CardContent className="flex flex-col gap-3">
            {/* TELA Studio 预留开源地址行 */}
            <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-[var(--studio-border)] bg-[var(--studio-surface-2)]/50 px-4 py-3">
              <div className="min-w-0 flex-1">
                <div className="flex items-center gap-2 text-sm font-semibold text-foreground">
                  <span>TELA Studio 开源仓库（GitHub）</span>
                  {BRAND_CONFIG.githubOpenSoon && (
                    <span className="rounded bg-blue-500/12 px-1.5 py-0.5 text-[11px] font-medium text-[var(--studio-accent)]">
                      即将公开
                    </span>
                  )}
                </div>
                <div className="allow-select mt-0.5 truncate font-mono text-xs text-muted-foreground">
                  {BRAND_CONFIG.githubUrl}
                </div>
              </div>
              <div className="flex shrink-0 items-center gap-2">
                <Button
                  variant="ghost"
                  size="sm"
                  onClick={() => handleCopy('gh', BRAND_CONFIG.githubUrl, '仓库地址')}
                >
                  {copiedId === 'gh' ? <IconCheck className="text-emerald-500" /> : <IconCopy />}
                  复制
                </Button>
                <Button
                  variant="secondary"
                  size="sm"
                  onClick={() => void telaApi.openExternalUrl(BRAND_CONFIG.githubUrl)}
                >
                  <IconExternalLink />
                  打开仓库
                </Button>
              </div>
            </div>

            {/* 上游 TELA 引擎致谢行 */}
            <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-[var(--studio-border)] bg-[var(--studio-surface-2)]/35 px-4 py-3">
              <div className="min-w-0 flex-1">
                <div className="text-sm font-semibold text-foreground">
                  上游核心推理引擎 · sfumato-ai / tela
                </div>
                <div className="allow-select mt-0.5 truncate font-mono text-xs text-muted-foreground">
                  {BRAND_CONFIG.upstreamTelaUrl}
                </div>
              </div>
              <Button
                variant="ghost"
                size="sm"
                onClick={() => void telaApi.openExternalUrl(BRAND_CONFIG.upstreamTelaUrl)}
              >
                <IconArrowUpRight />
                访问上游
              </Button>
            </div>
          </CardContent>
        </Card>

        {/* 旗舰生态推荐：像素图图（PixLab）官网 */}
        <Card className="overflow-hidden border-[var(--studio-accent)]/45 bg-gradient-to-br from-blue-500/[0.06] via-[var(--studio-surface)] to-indigo-500/[0.05]">
          <CardContent className="p-6 flex flex-col gap-5">
            <div className="flex flex-wrap items-start justify-between gap-4">
              <div className="flex items-start gap-3.5">
                <div className="flex size-12 shrink-0 items-center justify-center rounded-2xl bg-gradient-to-br from-blue-600 to-indigo-600 text-white shadow-md">
                  <IconSparkles className="size-6" />
                </div>
                <div>
                  <div className="flex flex-wrap items-center gap-2">
                    <h2 className="text-lg font-bold tracking-tight text-foreground">
                      {BRAND_CONFIG.pixlab.name}
                    </h2>
                    <Badge variant="accent">同系列生态推荐</Badge>
                    <Badge variant="success">Windows & macOS 免费</Badge>
                  </div>
                  <p className="mt-1 text-sm font-medium text-foreground/85">
                    {BRAND_CONFIG.pixlab.tagline}
                  </p>
                </div>
              </div>

              <Button
                size="pill"
                variant="accent"
                onClick={() => void telaApi.openExternalUrl(BRAND_CONFIG.pixlab.websiteUrl)}
              >
                <IconWorld />
                访问像素图图官网
                <IconArrowUpRight />
              </Button>
            </div>

            <p className="text-[13.5px] leading-relaxed text-muted-foreground">
              {BRAND_CONFIG.pixlab.description}
            </p>

            {/* 四大亮点 */}
            <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
              {BRAND_CONFIG.pixlab.highlights.map((item) => (
                <div
                  key={item.title}
                  className="flex flex-col gap-1 rounded-xl border border-[var(--studio-border)] bg-[var(--studio-surface)]/85 p-3.5"
                >
                  <div className="text-[14px] font-semibold text-foreground">{item.title}</div>
                  <div className="text-xs leading-relaxed text-muted-foreground">{item.desc}</div>
                </div>
              ))}
            </div>

            {/* 底部快捷联动与社交入口 */}
            <div className="flex flex-wrap items-center justify-between gap-3 border-t border-[var(--studio-border)] pt-4">
              <div className="flex flex-wrap items-center gap-2">
                <Button
                  variant="secondary"
                  size="sm"
                  onClick={() =>
                    handleCopy('pixlab', BRAND_CONFIG.pixlab.websiteUrl, '像素图图官网地址')
                  }
                >
                  {copiedId === 'pixlab' ? (
                    <IconCheck className="text-emerald-500" />
                  ) : (
                    <IconCopy />
                  )}
                  {BRAND_CONFIG.pixlab.websiteDisplay}
                </Button>
                <Button
                  variant="ghost"
                  size="sm"
                  onClick={() => void telaApi.openExternalUrl(BRAND_CONFIG.pixlab.bilibiliUrl)}
                >
                  <IconBrandBilibili className="text-sky-500" />
                  哔哩哔哩
                </Button>
                <Button
                  variant="ghost"
                  size="sm"
                  onClick={() => void telaApi.openExternalUrl(BRAND_CONFIG.pixlab.douyinUrl)}
                >
                  <IconBrandTiktok />
                  抖音
                </Button>
              </div>

              <Button
                variant="outline"
                size="sm"
                onClick={() => setHomeSection('models')}
              >
                <IconFolderSymlink className="text-emerald-500" />
                去关联像素图图模型目录
              </Button>
            </div>
          </CardContent>
        </Card>

        {/* 底部技术栈致谢 */}
        <div className="flex flex-wrap items-center justify-between gap-2 px-1 text-xs text-muted-foreground">
          <span>技术架构：Tauri 2 · Rust · React 19 · TailwindCSS · shadcn/ui · TELA CUDA · FFmpeg</span>
          <span>像素图图生态出品</span>
        </div>
      </div>
    </div>
  )
}
