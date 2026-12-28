# 仙宫云 Linux 无头 WebUI 部署与镜像维护

适用：将 TELA Studio 部署到仙宫云（Xiangongyun）或任意 Linux NVIDIA GPU 容器、更新云端 WebUI 二进制、排查仙宫云镜像源与磁盘占用、以及维护 TELA 0.6.1 滑窗长镜参数时参考。
更新：2026-12-28｜状态：已验证

## 架构与编译命令

TELA Studio 通过 Cargo feature 实现**桌面端（`desktop`，默认）与云端无头 WebUI（`web`）双模同源**：

```bash
# 本地验证（Windows/Linux 均可）
cd G:\project\project\web\tela-studio
pnpm build                                                                             # 构建前端 dist/
cargo test --manifest-path src-tauri/Cargo.toml                                        # 桌面模式 30 项单测
cargo test --manifest-path src-tauri/Cargo.toml --no-default-features --features web   # 无头 WebUI 30 项单测

# Linux 云端编译无头 WebUI 二进制（零 GTK/WebKit 依赖，Release LTO 产物 6.0 MB）
bash scripts/build-web-linux.sh /root/tela-studio
```

## 仙宫云平台实测事实与踩坑

1. **端口与外网入口规范**：
   - 仙宫云 WebOS 桌面图标位于 `/.xgcos/desktop/*.app`（YAML 配置 `type: browser` + `props.port: 8188`），对外自动暴露为 `https://<实例ID>-8188.container.x-gpu.com/`。
   - 开机自启脚本目录为 `/scripts/start.d/*.sh`（由 `/scripts/start.sh` 并发拉起）；`/usr/bin/xgc-container-agent-v3` 为平台守护进程严禁动。
   - 替换 ComfyUI 时：停 `screen -S sd`、删 `/scripts/start.d/comfyui.sh`、删 `/root/ComfyUI` 与 `conda env comfyui`（保留 Base `miniconda3` 给 JupyterLab 8888），同时同步 `/root/X-Model/config.yaml` 目录到 `/root/tela-studio/{models,projects,outputs}`。
2. **国内加速与仙宫云内网镜像**：
   - **ModelScope**：实测 **83–121 MB/s**，下载 MiniMax-H3 INT8 全部核心权重约 8–9 分钟。
   - **仙宫云内网 HF 镜像**：`http://hf.x-gpu.com`（`192.168.10.10`），**必须用 HTTP**（HTTPS 443 证书已过期会报 `SSL certificate problem`）；在 `start-webui.sh` 注入 `TELA_HF_MIRROR=http://hf.x-gpu.com` 供 WebUI 模型中心自动回退。
   - **GitHub Release 加速**：`gh-proxy.com` 在仙宫云仅 ~70 KB/s，改用 `https://edgeone.gh-proxy.org/https://github.com/...` 实测可达 **19 MB/s**（备选 `hk.gh-proxy.org`）。
   - **Rust 工具链国内加速**：`RUSTUP_DIST_SERVER=https://rsproxy.cn`、`RUSTUP_UPDATE_ROOT=https://rsproxy.cn/rustup` + `sparse+https://rsproxy.cn/index/`，14 核 1 分 13 秒编译完成；编完后删除临时 `/tmp/rustup`、`/tmp/cargo` 与源码目录避免污染镜像体积。
3. **【必看坑】重启/保存镜像后的 `/.xgcos/.links` (`noexec`) 去重机制**：
   - 仙宫云会在容器重启或保存镜像时自动把 >30 MB 文件替换为指向 `/.xgcos/.links/<uuid>` 的软链接，而 `/.xgcos/.links` 挂载为 `ro,noexec`！
   - 对 56 GB `.safetensors` 模型权重这是好事（只读数据不受 `noexec` 影响，且系统盘直接从 72 GB 降到 **16 GB 已用 / 99 GB 可用**）。
   - 但对 `runtime/tela/bin/tela`（149 MB）和 `runtime/tela/lib/{libcublasLt.so.13,libtela.so,libtela_w4a4*.so}` 会直接触发 **`Permission denied (os error 13)`**！
   - **解法**：在 `/scripts/start.d/tela-studio.sh` 与 `/root/tela-studio/start-webui.sh` 启动前调用仙宫云内置 `/usr/local/bin/links` 还原可执行与 `.so` 目录（`links /root/tela-studio/bin`、`links /root/tela-studio/runtime/tela/bin`、`links /root/tela-studio/runtime/tela/lib`），**不要对 `models/` 执行 `links`**。
4. **保存镜像前必须清理 20 GB `data/spill/`**：
   - `tela serve` 在 48 GiB 主机内存下跑完双 INT8 大模型后会向 `data/spill/run_*/shard_0.spill` 写入约 **20 GB** 换页文件。
   - 务必先调 `POST /api/invoke/engine_stop` 释放句柄，再清理 `/root/tela-studio/data/spill/*`，ZFS 数秒内回收 20 GB 空间；开机脚本 `/scripts/start.d/tela-studio.sh` 已默认启动前清理残留 `spill/run_*`。
4. **上游模型路径坑**：
   - `Comfy-Org/MiniMax-H3` 的 8 步 FL2V LoRA 实际路径为 `loras/minimax_h3_fl2v_turbo_8step_v1.0_comfyui_bf16.safetensors`（无 `_768p_`），已同步修正 `src-tauri/src/models/manager.rs`。
5. **远端 SSH 批量命令避坑**：
   - 通过 `ssh` 执行含 `pkill -f` 的单行命令时，正则务必加字符类如 `pkill -f '[C]omfyUI'`，避免匹配到 `bash -c` 命令行本身导致自杀；多行脚本优先 SFTP 上传为 LF 文件后执行。
6. **仙宫云 `/dev/shm` 为 `noexec`**：
   - 不可将临时 Rustup/Cargo 或编译目标目录放在 `/dev/shm`，否则执行 `rustc` 报 `Permission denied`；应放在 `/tmp/tela-build` 编译并在完成后立即删除。
7. **云端 WebUI 关键架构特性（v2.0 已验证）**：
   - **同端口 `/mcp`**：`McpService::new_embedded` 复用 8188 端口，动态受 `cfg.mcp.enabled`（关闭返 503）、常量时间 Bearer Token 与同源/无 Origin 策略保护；MCP 工具支持 `mediaUrl` / `http(s)://` 远程流式下载落盘并自动回收暂存。
   - **反代防 504 长任务队列**：`POST /api/invoke/{cmd}?async=1` 立即返回 `202 { taskId }`，前端结合 SSE `tela://web-task-done` 与 `GET /api/tasks/{id}` 兜底轮询，彻底避免 60s 网关超时；`GET /api/runtime-state` 在刷新页面后恢复实时进度。
   - **软链真实体积统计**：`compute_models_storage` 必须用 `std::fs::metadata(&p)`（而非 `entry.metadata()`）才能跟随仙宫云 `/.xgcos/.links` 软链统计正确 GB 大小。
   - **可选 WebUI 密码保护**：设置 `TELA_WEB_PASSWORD`（或 `TELA_WEB_TOKEN`）即启用登录门控，不影响 `/mcp` 独立 Bearer 鉴权。
8. **【重要坑】TELA 0.6.1 滑窗长镜（`> 15s`，最长 30s / 736 帧）协议细节**：
   - **`tela serve` `/v1/videos` 不认顶层 `window_frames` / `window_overlap` 字段**，必须经 `options` 数组传连字符格式：`options: ["window-frames=124", "window-overlap=22"]`（同时兼容 HTTP `/v1/videos` 与 CLI `tela render`）。
   - 开启滑窗时 TELA 强约束：**必须 `cfg=1.0`**（不传 `prompt_neg`）、**必须零历史采样器**（`euler` / `lcm`，禁用多步采样器）、**禁用 `spectral` 与 `step-cache`**；且若传入 `first_frame` / `last_frame`，必须加 `keyframe-until=0` 否则报 `pack_windows: --keyframe-until > 0 with keyframes is not supported with windowed MultiDiffusion`。
   - 当原预设依赖 `cfg > 1.0`（如 `standard`/`spectral_fast`/`master_vsr`）且未挂自定义 LoRA 时，进入自动滑窗后需自动挂载对应的 CFG-Free 蒸馏 Turbo LoRA（`minimax_h3_fl2v_turbo_8step` / `pika_h3_flex_ref2va`），否则基座模型在 `cfg=1.0` 下清晰度会明显下降。实测 RTX 4090 上 20.04s（481 帧，`1120×640`，`standard` 自动切换滑窗 + 8 步 FL2V Turbo）耗时 231.9s（含冷启加载）、零 OOM、零 spill。
   - 前端时长上限须同步 `src/shared/lib/directorHelpers.ts`、`packages/studio-ui/src/lib/directorShared.ts` 与 `packages/studio-ui/src/studio/DirectorTimelineDock.tsx`（含 `getMaxShotDuration` 与内部 `snapMinimaxFrames`）。
9. **【重要坑】TELA 0.6.1 特殊模型/适配器调用规范（全部经 `tela render --dry-run` 实测确认）**：
   - **Viggle Remake**：必须切换专用权重 `viggle_remake_swap`（人物替换，需参考图/定锚/角色卡）或 `viggle_remake_edit`（视频编辑擦除，可无参考图），且严格遵守 `viggle-remake.txt`（`lora=none`, `cfg=1.0`, `sampler=euler`, `knots=1.0,0.990476,0.965243,0.923077,0.8,0.631579,0.0`, `spark=on`, 非滑窗加 `keyframe-until=0.9`），绝不可叠加 Pika/FL2V Turbo LoRA。
   - **FastH3-OmniRef-8step**：已内置 8 步蒸馏，必须 `lora=none`, `cfg=1.0`, `steps=8`, `sampler=euler`，不可再叠加 Turbo LoRA。
   - **AnyFlow 2.0 4 步**：必须配 `steps=4`, `sampler=euler`, `cfg=1.0`, `shift=12/3`, `spark=on`。
   - **π-H3 1.5 DWD**：不是 `--lora`，必须经 `dwd-adapter=<file>` 挂载 + `lora=none` + `cfg=1.0` + `steps=4/2`，且与滑窗 (`--window-frames`) / `--dub` 互斥；不可暴露在风格 LoRA 下拉框中。**【实测踩坑】`tela serve` v0.6.1 HTTP 接口禁止 `dwd-adapter`（返回 400 `option 'dwd-adapter' is not allowed over HTTP`），而 `tela render --dwd-adapter <bare_file>` 原生支持**；`client.rs` 与 `quick_lab.rs` 已通过 `requires_cli_render` 主动直连 CLI 渲染并在 HTTP 400 `is not allowed over http` 时自动回退（实测 π-H3 2-step 2.33s 仅 24.1s，TaoMate-RefVSR 2x 潜空间视频超分 66.5s）。
   - **CodecOPSD**：必须 `lora=codecopsd_minimax_h3_ref2va.safetensors:1.00:ref`（`:ref` 模式，不可 `:fold`）+ `ref-tokens=codec`，且与 ControlNet / 滑窗互斥。
   - **ControlNet-Union v2**：`controlnet=<file>:<strength>:<start>:<end>` + `control=<path>`；仅支持 INT8/BF16，与滑窗 / `--dub` / `--mask` / `--spectral` / `--step-cache` / CodecOPSD 互斥。
   - **Latent 3D 2x**：`latent-upscaler=minimax_h3_latent_upscaler_3d_v1_bf16.safetensors:x2:denoise=0.5`（`:denoise` 模式兼容滑窗，但与 `--dub` / `--extend` 互斥）。
   - **Video VAE FP16**：必须传 `--quant vae-video-dec=fp16`（同时校验 `minimax_h3_video_vae_fp16.safetensors` 存在）。
   - **像素超分引擎白名单（图片 + 视频通用，实测 2272×960→4544×1920 仅 3.3s）**：
     - `relayvsr` / `relayvsr-x4` 仅允许 `detail=<0..1>`、`interval=<n>`（视频）、`seed=<n>`、`vae=`、`quant=`（传入 `color-fix`/`tile` 会被拒）。
     - `seedvr2` / `seedvr2-7b` 支持自由倍率 `x1.5`/`x2`/`x3`/`x4`、`color-fix=lab|wavelet|adain|off`、`noise=<0..0.5>`、`tile=<px>`、`tile-overlap=<px>`、`batch=<4k+1>`（视频）、`overlap=<n>`（视频）、`seed=<n>`（传入 `detail`/`interval` 会被拒）。
     - `taomate_refvsr` 专用于视频潜空间 2x 引导超分，支持 `prompt`、`denoise=<0.15..0.85>`、`steps=1|2`、`seed`。
10. **云端宿主机 CUDA 次版本兼容与浏览器 `<img>` 拖拽坑**：
    - 仙宫云容器复用宿主机物理驱动（不同节点可能调度到 Driver `610.43.03` / CUDA `13.3` 或 `615.78.08` / CUDA `13.4`），容器内不可升级宿主机内核驱动；`tela v0.6.1 cu134` 在 CUDA 13.3 宿主机上通过 CUDA 同大版本次版本兼容原生运行（`kernel_image_ok=true`），性能无差异。`doctor.rs` 仅在跨 CUDA 大版本或 `!kernel_ok` 时报驱动警告。
    - Chromium 拖拽页面内默认 `<img>` 时会在 `dataTransfer.types` 中注入 `'Files'`（表现为拖出一张缩略图 `.jpg`），从而误触全局 WebUI 上传蒙层或导致拖拽「最近创作」视频卡片时变成拖入 `.jpg` 缩略图。必须为对比组件与预览图设置 `draggable={false}` + `pointer-events-none`、为全局拖放监听加 `internalDomDrag`（`dragstart`/`dragend`）守卫，并为「最近创作」卡片配置自定义 `application/x-tela-quick-item` 载荷。
    - **4K/8K 超分视频浏览器黑屏（`4096×7168` H.264 High@L6.0）**：RelayVSR 4x 放大竖屏视频后分辨率可达 `4096×7168`，超出 Chromium 硬件 H.264 Level 5.1/5.2 解码上限（4096px），导致 `<video>` 黑屏或仅单侧播放。`/media?compat=1` 已内置按内容哈希去重的 `data/cache/web_preview/` 按需 FFmpeg 兼容预览代理（H.264 High@L5.1 + `faststart`，长边 ≤ 2560，零 base64），前端在分辨率超限或 `onError`/`videoWidth===0` 时自动降级预览流，原始高清文件下载完全不受影响。

    - **Axum SPA 深度路径刷新返回 `200 OK`**：`tower_http::services::ServeDir::not_found_service(ServeFile)` 会返回 **HTTP 404**，必须使用 **`ServeDir::fallback(ServeFile::new(&index_html))`** 让 `/history`、`/quick`、`/projects/:id` 等深度路由直接返回 **HTTP 200**；同时 `media_token` 持久化至 `data/web_media_token`（`0600`）、登录会话哈希持久化至 `data/web_sessions.json`，并在 `doctor.rs` 缓存进程级硬件体检基线（刷新引导从 1.1s 降至 **2.4ms**）。
    - **生成结果自动缩略图 + `/media?thumb=1` 按需落盘缓存**：新建快速创作生图/超清图、工作坊造图与项目导入图片均自动通过 FFmpeg 生成 480px 轻量 JPEG 缩略图并落盘记录 `thumb_rel_path`（零 base64）；`/media?thumb=1&w=<120..960>` 支持对任意历史图片/视频按需生成并缓存缩略图至 `data/cache/thumbs/th_<hash>_<w>.jpg`，列表/最近创作优先加载缩略图、详情/审片加载原图。
    - **导演台 `MentionPromptEditor` 光标跳回开头根因**：`useStudioStore.ts` 的 `flushSave()` 在异步 `saveProject + listProjects` 期间未校验编辑版本号，返回旧 `saved` 对象覆盖 `activeProject` 导致 `MentionPromptEditor` 误判外部变更并执行 `el.replaceChildren()` 将选区重置为 0；已引入单调递增 `projectEditVersion` 并在 `MentionPromptEditor` 中增加 IME 组合期保护、逻辑字符偏移光标恢复及 `@` 芯片 `data-chip-selected` 选中高亮。
    - **TELA 0.6.1 图片二次采样 / 潜空间放大实测事实（RTX 4090）**：
      - `H3-Image`（`minimax_h3_image_pruned_int8_convrot.safetensors`）**原生支持单命令两阶段潜空间放大二次采样**：`--latent-upscaler minimax_h3_latent_upscaler_3d_v1_bf16.safetensors:x2:denoise=<d>:steps=<n>`（实测 `512×512 → 1024×1024`，`t=1`，574ms latent upscale + 2nd DiT pass + 2D H3 Image VAE decode）。
      - `Ideogram 4.6` **不支持** `--latent-upscaler`（引擎白名单：`vae, snapback, canvas, mask, denoise, diff-diffusion, facefix`）。
      - **两者（`H3-Image` 与 `Ideogram 4.6`）均原生支持 ComfyUI 式第二轮精修采样**：`--canvas <img.png> --denoise <0.2..0.6> --size <target_WxH>`（实测 1024×1024 `denoise=0.45` 均直出 PNG，DiT 0.18s–0.30s）。
