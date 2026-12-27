# TELA Studio 本地开发与便携整合包构建

适用：运行开发态、编译 Release 或组装绿色便携整合包到 L 盘时参考。
更新：2026-12-27｜状态：已验证

## 验证通过的命令

```powershell
cd G:\project\project\web\tela-studio
pnpm build                                                      # tsc --noEmit && vite build (1.7s)
pnpm cargo:test                                                 # Rust 单元测试 (3 passed, 0 warnings)
pnpm tauri:dev                                                  # 开发模式（自动探测 L:\pack\tela 运行时与模型）
powershell -ExecutionPolicy Bypass -File .\scripts\build-portable.ps1  # 组装 L:\pack\TelaStudio-Portable
```

## 关键工程事实

- **单 exe 体积与 `custom-protocol` 坑**：Release + LTO + `opt-level = "s"` + `strip = true` 产出 `TelaStudio.exe` 仅 **6.76 MB**；`Cargo.toml` 仅保留 `crate-type = ["rlib"]`（避开 Windows `staticlib` `.temp-archive` `os error 32`），且 **必须显式声明并启用 `custom-protocol = ["tauri/custom-protocol"]`**（`cargo build --release --features custom-protocol`），否则即使 Release 构建也会连接 `devUrl` (`127.0.0.1:1420`) 报 `ERR_CONNECTION_REFUSED`。
- **热更新开发模式**：运行 `dev.bat`（或 `pnpm tauri:dev`），Vite 监听 `127.0.0.1:1420` 实现 React/CSS 毫秒级热更新，Rust 改动自动增量重编译。
- **TELA 运行时裁剪**：已验证 `tela.exe` 不导入 `tela.dll`（仅依赖 `cublasLt64_13.dll`、`avcodec-59.dll`、`avformat-59.dll`、`avutil-57.dll`），便携构建脚本跳过 140 MB 的 `tela.dll` / `include/` / `lib/`，轻装总包 871.9 MB（含便携 FFmpeg/FFprobe 与 10 MB 实时预览 TAE）。
- **零 C 盘隔离**：宿主层拉起所有 `tela.exe` 子进程均强制注入 `TELA_MODELS`、`TELA_CACHE`、`TELA_SPILL_DIR`、`TELA_OUTPUT_DIR`、`TELA_FFMPEG`、`TELA_FFPROBE`、`COMFYUI_MODELS`、`HF_HOME=off`、`HF_HUB_CACHE=off`、`TELA_OFFLINE=1` 与动态 `TELA_API_KEY`，经实测 `tela doctor --json` 全部落盘在整合包目录内。
- **零 base64 持久化**：所有图片/视频/音频/蒙版/预览帧均落盘为独立文件，前端通过本地 Axum `127.0.0.1` HTTP Range 流式服务播放；删除素材、Take 或项目时同步删盘清理。
