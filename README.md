# TELA Studio

基于 `sfumato-ai/tela`（纯 C++20/CUDA 推理引擎）构建的零 Python、零命令行桌面端 AI 视频导演工作台，采用 **Tauri 2 (Rust) + React 19 + TailwindCSS v4**，面向 Windows 绿色免安装整合包分发。

## 核心特性

- **导演工作台优先**：完整迁移多镜头分镜时间线、剧组素材库、原子级 `@` 资产芯片与对白芯片构建器（`(S1) <d>[Chinese] ...</d>`）、监视器播放/抽帧/提音轨、多 Take 管理、剧本拆镜、FFmpeg 智能分镜检测与合并导出成片、`.mmxpack.zip` 工程打包导入导出。
- **TELA 原生增强**：顺延续写（`--extend`）、光谱细节加速（`--spectral`）、无损 AI 配音（`--dub`）、角色固定卡（`RefMod`）、RGB 黑白蒙版局部重绘与人脸精修（`--facefix`）、RelayVSR 2x 超清、快速 AI 造图/修图工作坊（`/v1/images/*` + `--snapback`）。
- **零命令行便携体验**：全隔离便携环境变量注入（零 C 盘写入）、本地 loopback HTTP Range 流式媒体服务（严禁 base64 持久化）、Win32 Job Object 强杀防显存残留、首次启动硬件体检与按显存自动推荐模型档位、一键关联已有 ComfyUI 模型目录、ModelScope/镜像断点续传下载器。

## 开发命令

```powershell
# 安装前端依赖
pnpm install

# 前端类型检查与生产构建
pnpm build

# Rust 单元测试
pnpm cargo:test

# 开发模式启动桌面端（自动探测 L:\pack\tela 运行时与模型）
pnpm tauri:dev

# 一键打包绿色免安装整合包到 L:\pack\TelaStudio-Portable
powershell -ExecutionPolicy Bypass -File .\scripts\build-portable.ps1
```
