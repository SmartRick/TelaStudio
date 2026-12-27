# @pixlab/studio-ui

PixLab Cloud Web UI (`comfyui-rick-launcher/comfyui-bridge/pixlab-web-ui`) 与 TELA Studio (`tela-studio`) 共享的 React 19 + shadcn/ui 组件库与专业导演工作台内核。

## 目录结构

- `src/styles/tokens.css` — 统一明暗主题语义 Token、字体（14px 基准 / 15.5px 提示词编辑）与微交互样式
- `src/ui/` — shadcn/ui 基础组件（Radix UI + CVA）：`Button`, `Badge`, `Card`, `Select`, `Tabs`, `Slider`, `Dialog`, `HoverCard`, `Input`, `Textarea`, `ContextMenu`, `DropdownMenu`, `Popover`, `Tooltip`, `Separator`, `Progress`, `Switch`, `Checkbox`, `Sheet`, `StudioToaster`
- `src/studio/` — 跨端复用工作台高阶组件：
  - `MediaLightbox` + `useMediaLightbox` — 全屏图片/视频预览（缩放、拖拽、缩略图条、键盘导航、下载）
  - `MentionPromptEditor` — 原子级 `@` 资产引用编辑器 + 224px 悬浮预览窗 + 双击全屏 + 可视化对白构造器 + 运镜快捷芯片
  - `TimelineRulerCanvas` — 60/120fps 自适应高清 Canvas 时间标尺
  - `useTimelineNavigation` — 惯性平移（Shift+滚轮/触控板）+ 光标锚定平滑缩放（Ctrl+滚轮）+ 一键适配全片
  - `TimelineTransportBar` / `TimelineScriptDialog` — 通用 NLE 播放控制栏与剧本批量拆镜弹窗
  - `AudioClipCard` + `useTimelineAudioEngine` — 多轨波形音频片段与 Web Audio 实时同步引擎
  - `BeforeAfterSlider` — 图片/视频卷帘对比
  - `ResizerHandle` — 可拖拽分栏手柄（含实时像素浮标与双击复位）
  - `MaskEditorModal` — 局部重绘蒙版画笔弹窗（同时输出黑白蒙版 PNG 与 ComfyUI Alpha 抠洞 PNG）
