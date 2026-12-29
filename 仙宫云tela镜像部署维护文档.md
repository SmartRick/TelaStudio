# 仙宫云 TELA Studio 镜像部署与维护文档

> 文档版本：v2.3（全套 33/33 高配模型 100% 适配 + TaoMate-RefVSR / 静图超清 / Ideogram 多图 / 41 项 MCP 异步架构 + 30 秒滑窗长镜）  
> 部署日期：2026-12-27（更新于 2026-12-28）  
> 适用项目：`TELA Studio`（`G:\project\project\web\tela-studio` / `L:\pack\TelaStudio-Portable`）  
> 目标平台：仙宫云（Xiangongyun / XGC）Linux GPU 容器镜像（对外提供 WebUI + 同端口 MCP 访问入口）  
> 已上架镜像链接：[像素图图 x Rick - TELA Studio（仙宫云）](https://www.xiangongyun.com/image/detail/af439645-b38a-4f51-bd51-5c627a263bb3)

---

## 一、云平台镜像环境现状

### 1.1 硬件与基础系统

| 项目 | 实测规格 | 说明 |
|---|---|---|
| 操作系统 | Ubuntu 22.04.5 LTS (`x86_64`) | 内核 `5.15.0-217-generic`，容器运行于 `/sbin/docker-init -- /scripts/start.sh` |
| GPU | NVIDIA GeForce RTX 4090（24,564 MiB） | Compute Capability `sm_89`，支持 FP8/INT8 满血全块常驻与 CUDA Graph |
| NVIDIA 驱动 / CUDA | Driver `610.43.03` / CUDA `13.3`（不同宿主机节点可能为 `615.78.08` / `13.4`） | 宿主机内核驱动由云平台统一托管，容器内不可修改；CUDA 13.x 同大版本次版本兼容原生全速运行 `tela cu134`（`kernel_image_ok=true`、`l2_hints=true`） |
| CPU / 内存 | 14 vCPU / 48 GiB RAM | 可锁页内存约 36 GiB；`/dev/shm` 30 GiB |
| 系统盘（`/`） | ZFS `115 GiB` 总配额 | 全套 33 个满血高配模型（总计 **215.8 GiB / 231.7 GB**）已全量落盘校验；前两批经仙宫云自动去重入 `/.xgcos/.links/`，当前仅占 `96 GiB` / 剩余 `20 GiB`（**再重启/保存一次镜像后，最后一批 79.3 GiB 也将自动去重，系统盘占用将回落至 ~16 GiB / 剩余 ~99 GiB**） |
| 云存储（`/root/cloud`） | WebDAV `1.0 TiB` | 用户个人云盘挂载点，按需用于归档工程或额外权重 |
| 系统媒体工具 | FFmpeg `4.4.2` / FFprobe `4.4.2` | 位于 `/usr/bin/ffmpeg`、`/usr/bin/ffprobe`，`tela doctor` 实测 `codec_gazer=true` |

### 1.2 容器端口与服务总表

| 端口 | 监听地址 | 对应服务 | 进程管理方式 | 说明 |
|---|---|---|---|---|
| **8188** | `0.0.0.0:8188` | **TELA Studio WebUI**（主入口） | `screen -S tela-studio`（开机由 `/scripts/start.d/tela-studio.sh` 拉起） | 原 ComfyUI 端口已完全切换给 TELA Studio，仙宫云自动映射为对外 HTTPS 入口 |
| 8888 | `0.0.0.0:8888` | JupyterLab | `/scripts/start.d/jupyter.sh` | 使用 Base `miniconda3`（Python 3.12），保留供运维调试 |
| 61300 | `0.0.0.0:61300` | X-Model 文件与模型管理 | `screen -S xmodel`（`/scripts/start.d/xmodel.sh`） | 已将浏览与下载目录从 ComfyUI 迁移至 `/root/tela-studio/{models,projects,outputs}` |
| 8081 | `0.0.0.0:8081` | X-Model 旧入口跳转 | `/scripts/start.d/xmodel-redirect.sh` | 302 跳转至 `61300` 端口 |
| 22 | `0.0.0.0:22` | OpenSSH (`sshd`) | 系统服务 | 运维 SSH 登录入口 |
| 65385 | `*:65385` | `xgc-container-agent-v3` | 仙宫云平台守护进程 | **平台核心代理，严禁终止或删除** |
| 动态回环 | `127.0.0.1:<随机端口>` | `tela serve` 推理子进程 | 由 `tela-studio-web` 按需拉起与回收 | 仅监听本机回环并启用随机 Bearer Token，不直接暴露公网 |

### 1.3 网络与国内加速通道实测

| 用途 | 推荐地址 | 实测表现 | 备注 |
|---|---|---|---|
| 主模型权重拉取 | `https://www.modelscope.cn/models/...` | **83–121 MB/s** | 20.97 GB 权重约 4 分钟、27.14 GB 权重约 3.7 分钟，首选国内源 |
| 仙宫云内网 HF 镜像 | `http://hf.x-gpu.com/...`（`192.168.10.10`） | **5+ MB/s**（免外网） | **必须使用 HTTP**（443 端口证书已过期会报 `SSL certificate problem`）；已通过 `TELA_HF_MIRROR` 注入 TELA Studio 模型下载器 |
| HuggingFace 国内镜像 | `https://hf-mirror.com/...` | `200/302` 可达 | 作为 `http://hf.x-gpu.com` 之后的第二回退源 |
| GitHub Release 加速 | `https://edgeone.gh-proxy.org/https://github.com/...` | **最高 19 MB/s**（均速 ~4–9 MB/s） | 备选 `https://hk.gh-proxy.org/`；用于拉取 `sfumato-ai/tela` Linux 二进制包 |
| Rust 工具链与 Crates 镜像 | `https://rsproxy.cn`（sparse index） | 1 分 13 秒完成 Release LTO 全量编译 | 仅在需要重新编译 `tela-studio-web` 时临时使用 |

---

## 二、原 ComfyUI 环境评估与清理记录

### 2.1 卸载依据

`sfumato-ai/tela` 是纯 **C++20 + CUDA** 原生推理引擎，**零 Python、零 PyTorch、零 ComfyUI 依赖**；原镜像预装的 ComfyUI 纯净环境内没有任何可用 `.safetensors` 权重（`/root/ComfyUI/models/*` 全为空目录），且常驻占用 `8188` 端口、`396 MiB` 显存、`1.08 GiB` 内存和约 `4 GB` 系统盘空间。

### 2.2 已执行的清理操作

1. 终止 ComfyUI 常驻 `screen` 会话（`sd`）及 Python 主进程，释放 `8188` 端口与全部 GPU 显存（`nvidia-smi` 回落至 `1 MiB / 24564 MiB`）。
2. 删除开机自启脚本 `/scripts/start.d/comfyui.sh` 与日志 `/tmp/sd.log`。
3. 删除 `/root/ComfyUI`（约 136 MB）与无关残留 `/root/__MACOSX`。
4. 移除专用 Conda 环境 `/root/miniconda3/envs/comfyui`（3.5 GB）并执行 `conda clean -a -y` 清理 `/root/miniconda3/pkgs`（1.1 GB），累计释放 **4+ GB** 磁盘空间。
5. 替换 `/.xgcos/desktop/` 下所有 ComfyUI 桌面图标为 TELA Studio 专属入口，删除仅属于 ComfyUI 的 `e.app`（ComfyUI 节点）与 `h.app`（ComfyUI 输入目录）。

### 2.3 保留的平台基础设施

- 保留 `/scripts/start.sh` 与 `xgc-container-agent-v3`（保障仙宫云开机初始化、SSH、WebOS 桌面与端口转发正常）。
- 保留 `/root/miniconda3` Base 环境（保障 `8888` 端口 JupyterLab 正常）。
- 保留 `/root/X-Model`（`61300` 端口）并将其 `config.yaml` 中的目录路径替换为 `/root/tela-studio/models`、`/root/tela-studio/projects`、`/root/tela-studio/outputs`，方便通过网页或百度/夸克网盘管理模型与成片。

---

## 三、部署架构与目录结构

### 3.1 桌面端与云端 WebUI 双模同源架构

`G:\project\project\web\tela-studio` 已升级为**桌面端（Windows Tauri 2）+ 云端无头 WebUI（Linux Axum）双模同源架构**，共用同一份 Rust 业务代码与 React 前端：

```text
浏览器 / 外部 MCP 客户端 / 仙宫云 HTTPS 入口 (https://<实例ID>-8188.container.x-gpu.com/)
        │
        ▼ (同端口 HTTP/HTTPS，零跨域，无需额外交付端口)
┌────────────────────────────────────────────────────────────────────┐
│  /root/tela-studio/bin/tela-studio-web  (6.0 MB 原生静态优化二进制)  │
│  ├─ GET  /                  → 静态 React SPA (/root/tela-studio/web)│
│  ├─ GET  /api/health        → 健康检查、引擎/MCP 状态与鉴权开关       │
│  ├─ GET/POST /api/auth/*    → 可选 WebUI 访问密码（TELA_WEB_PASSWORD）│
│  ├─ GET  /api/runtime-state → 刷新页面后即时恢复渲染/下载进度快照     │
│  ├─ POST /api/invoke/{cmd}  → 68 条完整业务命令（?async=1 防 504）   │
│  ├─ GET  /api/tasks/{id}    → 异步长任务结果查询（与 SSE 双保险）     │
│  ├─ GET  /api/events        → SSE 实时推送（进度/预览帧/下载/任务完成）│
│  ├─ POST /api/upload        → 流式 multipart 落盘（导入后自动回收）   │
│  ├─ GET  /api/download      → 成片 MP4 与 .mmxpack.zip 附件下载      │
│  ├─ GET  /media             → HTTP 206 Partial Content 秒拖视频流    │
│  └─ ANY  /mcp               → 标准 MCP Streamable HTTP（Bearer 鉴权） │
└───────────────────────────────┬────────────────────────────────────┘
                                │ 127.0.0.1:<随机端口> + Bearer Token
                                ▼
┌────────────────────────────────────────────────────────────────────┐
│  /root/tela-studio/runtime/tela/bin/tela  (v0.6.1 Linux cu134)     │
│  --start-free --idle-unload-seconds 300 --allow-local-paths        │
│  完全隔离环境变量：TELA_MODELS / TELA_CACHE / TELA_SPILL_DIR / ...  │
└────────────────────────────────────────────────────────────────────┘
```

**仓库内对应工程改造点（保留 Windows 便携打包 100% 兼容，桌面/Web 双目标 30/30 单测全过）：**

- `src-tauri/Cargo.toml` & `src-tauri/build.rs`：将 `tauri` / `tauri-plugin-*` 归入默认 `desktop` feature，新增零 GUI 依赖的 `web` feature 与二进制目标 `tela-studio-web`。
- `src-tauri/src/events.rs`：抽象 `AppEventSink`，桌面端转发至 Tauri `AppHandle::emit`，WebUI 模式转发至 Tokio `broadcast` 供 `/api/events` SSE 推送。
- `src-tauri/src/commands.rs`：抽离平台无关 `pub mod ops` 业务层，并新增 `get_storage_diagnostics`、`cleanup_temp_caches`、`browse_server_dir` 及上传暂存文件自动清理。
- `src-tauri/src/mcp/access.rs` & `server.rs` & `tasks.rs` & `tools.rs`：新增 `McpService::new_embedded` 云端同端口 `/mcp` 挂载、同源/无 Origin 校验、动态开关门控（关闭时返回 `503`）、`McpTaskRegistry` 异步后台任务（`async: true` + `tela_get_task_status`，8 个耗时工具防 504 超时）与 `Accept: text/event-stream` 15 秒 SSE 保活流；共提供 **41 项 MCP 工具**（新增 `tela_get_task_status`、`tela_get_storage_diagnostics`、`tela_cleanup_caches`、`tela_delete_refmod`），支持 `mediaUrl` / `http(s)://` 远程流式拉取落盘、全部高级分镜字段、源视频时间轴与全套新模型能力。
- `src-tauri/src/tela/doctor.rs` & `compiler.rs` & `quick_lab.rs` & `client.rs` & `supervisor.rs`：
  - **30 秒单镜滑窗长镜**：MiniMax-H3 `17k+5` 帧上限扩展至 **30s（736 帧 @ 24fps）**；超过 15s（362 帧）自动经原生 `options[]` 注入 `window-frames=124`、`window-overlap=22`，自动强制 `cfg=1.0`、零历史采样器、屏蔽互斥加速项、首尾帧补齐 `keyframe-until=0`，并在原预设依赖 `cfg > 1.0` 时自动挂载 CFG-Free 蒸馏 Turbo LoRA。
  - **全套高配模型能力闭环与 GPU 互斥队列**：内置异步 GPU 互斥锁（`RenderController::acquire_gpu`），所有生片/生图/超清/RefMod 任务串行排队不互相抢占；完整适配 **Viggle Remake 双模式**（`swap` / `edit`）、**FastH3-OmniRef 8 步**、**AnyFlow 2.0 4 步**、**π-H3 1.5 4步/2步 DWD**（自动识别 `dwd-adapter` 被 `tela serve` HTTP 禁止并无感直连 `tela render` CLI）、**ControlNet-Union v2**（含作用区间 `controlStart`/`controlEnd` 与互斥防护）、**H3 Latent 3D 潜空间 2x 精修**（防像素超分/Remake/Facefix/Dub 冲突）、**TaoMate-RefVSR 视频提示词引导潜空间 2x 超分**、**静帧图片像素超清（RelayVSR 2x/4x & SeedVR2 3B/7B）**、**CodecOPSD**、**Ideogram 4.6 多参考图编辑**、**H3-Image 最高 16MP 直出**、**参考图尺寸档位 `refImageSize`** 与 **Video VAE FP16**。
- `src-tauri/src/bin/web_server.rs`：无头 WebUI 服务主程序（集成静态 SPA、同端口 `/mcp`、长任务 `?async=1` 异步队列防反代 504 超时、`/api/runtime-state` 刷新状态恢复、可选 `TELA_WEB_PASSWORD` 密码登录与同源安全 CORS、流式上传/下载与 `/media` 206 Range 播放）。
- `src-tauri/src/models/manager.rs`：支持环境变量 `TELA_HF_MIRROR`（仙宫云指向 `http://hf.x-gpu.com`），修复 `fl2v_turbo_8step` 上游 404 文件名，并修正 `compute_models_storage` 使用 `std::fs::metadata` 跟随仙宫云去重软链统计真实权重体积。
- `src-tauri/src/paths.rs`：Linux 路径解析、`LD_LIBRARY_PATH` 注入、`videoVaePrecision` 配置字段，以及 `data/uploads/` 暂存文件即时清理与开机 24h 孤儿清扫。
- 前端全链路云端与全模型适配：`src/shared/lib/telaBridge.ts`、`src/App.tsx`、`ServerFolderDialog.tsx`、`McpSettingsSection.tsx`、`SettingsView.tsx`（含 Video VAE FP16 开关与存储空间清理）、`QuickCreateView.tsx`（3–30s 滑块 + `长镜滑窗` + 极速加速引擎切换 + 潜空间 3D 精修 + 双旗舰生图模型切换 + 动态 2x/4x 超清）、`DirectorShotInspector.tsx`（Viggle Swap/Edit 双模式 + ControlNet 结构控制 + 过滤非法 LoRA）、`DirectorAdvancedSheet.tsx`（全 4 套超分 + 加速引擎 + 潜空间 3D + CodecOPSD + 过滤视频主模型）、`DirectorMonitorStage.tsx`（全 4 套超分下拉菜单）、`DirectorQuickWorkshopModal.tsx`（双旗舰生图模型切换）以及 `ExportMovieDialog.tsx`。
- `scripts/build-web-linux.sh`：一键在 Linux 环境构建并同步 `tela-studio-web` 与 `web/` 前端资源。

### 3.2 容器内目录结构（`/root/tela-studio`）

```text
/root/tela-studio/
├── portable.flag                 # 便携模式标记（保证全部数据与缓存隔离在根目录内）
├── start-webui.sh                # WebUI 启动脚本（注入全部 TELA_* 与 LD_LIBRARY_PATH 环境变量）
├── bin/
│   └── tela-studio-web           # 6.0 MB Linux x86_64 Release 二进制（仅依赖 glibc/libm/libgcc_s）
├── web/                          # React + Vite 生产静态产物（1.3 MB）
├── runtime/
│   └── tela/                     # sfumato-ai/tela v0.6.1 Linux x86_64 cu134 运行时（863 MB）
│       ├── bin/tela              # 主引擎可执行文件（已软链到 /usr/local/bin/tela）
│       ├── lib/                  # libcublasLt.so.13、libcudart.so.13、libtela.so、libav* 及 libtela_w4a4-linux-x86_64-cu134.so
│       ├── assets/               # tokenizer 与 act-scales
│       └── presets/              # 官方预设配方
├── models/                       # 模型权重主目录（已装满全部 33 个高配 safetensors，共 215.8 GiB / 18/23 套件就绪）
│   ├── diffusion_models/
│   ├── text_encoders/
│   ├── vae/
│   ├── vae_approx/
│   ├── upscale_models/
│   ├── latent_upscale_models/
│   ├── model_patches/
│   ├── loras/
│   ├── refmods/
│   ├── plato_keys/
│   └── dials/
├── projects/                     # 导演分镜工程与项目独立素材（零 base64）
├── outputs/                      # 快速创作产物、导出的完整 MP4 与 .mmxpack.zip 工程包
└── data/
    ├── config.json               # WebUI 运行配置（默认 INT8、ModelScope 优先、空闲 300s 卸载显存）
    ├── generation_history.json   # 生成历史元数据账本
    ├── cache/                    # 提示词与内核缓存
    ├── spill/                    # TELA 大模型内存换页目录（开机启动脚本自动清理残留）
    ├── live_preview/             # 实时采样预览帧（no-store）
    ├── uploads/                  # 浏览器上传暂存目录
    └── logs/
        └── webui.log             # WebUI 运行日志
```

### 3.3 开机自启动与仙宫云桌面图标

- **开机自启**：`/scripts/start.d/tela-studio.sh`（容器每次开机或基于本镜像新开实例时，自动先调用仙宫云内置 `links` 命令修复 `bin/`、`runtime/tela/bin/`、`runtime/tela/lib/` 中被去重为 `noexec` 软链的可执行文件与 `.so` 动态库，再清理残留 `spill/run_*` 并在 `screen -S tela-studio` 启动 `0.0.0.0:8188`）。同时 `/root/tela-studio/start-webui.sh` 内部也已内置 `links` 修复，手动启动同样生效。
- **WebOS 桌面快捷方式**（`/.xgcos/desktop/`）：
  - `a.app`：**TELA Studio**（浏览器打开 `8188` 端口）
  - `b.app`：**重启TELA Studio**（优雅重启服务并健康检查等待就绪）
  - `c.app`：**TELA日志**（实时查看 `/root/tela-studio/data/logs/webui.log`）
  - `d.app`：**清理TELA临时缓存**（清理 `cache/spill/live_preview/uploads` 与回收站）
  - `f.app`：**TELA模型目录**（`/root/tela-studio/models`）
  - `g.app`：**TELA工程目录**（`/root/tela-studio/projects`）
  - `i.app`：**TELA输出成片**（`/root/tela-studio/outputs`）
  - `xmodel.app`：**X-Model**（`61300` 端口，已对接 TELA 目录）

---

## 四、公共共享空间核查与模型清单

### 4.1 公共共享空间核查结论

部署前对整个容器文件系统与挂载点进行了完整排查：

1. 容器内未挂载 `/public`、`/share`、`/mnt/public` 等离线公共模型盘；全盘原有 `.safetensors` 文件数量为 **0**。
2. `/root/cloud` 为个人 WebDAV 云盘（1 TB），仅存有 `cyber-xiaoya/cloud-tts-config.tar.gz`，无 TELA 所需权重。
3. `/.xgcos/.links` 为仙宫云平台系统/CUDA/Conda 文件的只读 ZFS 去重链接池（108 个 36–785 MB 系统库文件），不包含 AI 生成模型权重。
4. 仙宫云内网提供了 HuggingFace 缓存镜像 **`http://hf.x-gpu.com`**（`192.168.10.10`），已优先用于拉取 ModelScope 缺失的 HuggingFace 专属模型（如 `sfumato-ai/TAEH3`），并写入环境变量 `TELA_HF_MIRROR=http://hf.x-gpu.com` 供 WebUI 模型中心后续下载自动优先复用；其余核心大权重全部通过国内 **ModelScope（魔搭）** 高速通道（83–121 MB/s）拉取并逐一完成 **SHA256 完整性校验**。

### 4.2 满血高配模型同步清单（遵循「已有高配则跳过低配 INT4 / RTX 50 专属 NVFP4」策略）

针对 RTX 4090（24 GB 显存）采用**全套 INT8 满血高配路线**，**刻意跳过重复的 INT4 低配版（73.6 GB）与 RTX 50 系专属 NVFP4（41.4 GB）**，仅拉取高配满血模型与所有独立加速/超分/控图/生图生态权重（共 33 个文件，分两批借助仙宫云重启去重机制装满）：

1. **基础核心包（9 个文件，55.84 GB，已全部就绪并经去重）**：
   - `diffusion_models/minimax_h3_ref2va_pruned_int8_convrot.safetensors`（20.97 GB，Ref2VA 满血主模型）
   - `text_encoders/qwen3vl_32b_minimax_h3_int8_convrot.safetensors`（27.14 GB，Qwen3-VL 32B 编码器）
   - `vae/minimax_h3_video_vae_int8_convrot.safetensors`（2.81 GB，Video VAE INT8）
   - `vae/minimax_h3_audio_vae_fp32.safetensors`（605 MB，原生立体声 Audio VAE）
   - `vae_approx/taeh3_decoder_int8.safetensors`（9.9 MB，TAEH3 实时预览）
   - `loras/pika_h3_flex_ref2va_v1_bf16.safetensors`（1.96 GB，Pika 6 步加速）
   - `upscale_models/relayvsr_x2_lightx2v_int8_convrot.safetensors`（5.16 GB）+ `vae/relayvsr_flash_vae_x2_fp32.safetensors`（128 MB）
   - `vae/ostris_h3_image_vae_fp16.safetensors`（1.17 GB，Ostris 2D 静帧解码器）

2. **第一批扩充包（`/root/tela-studio/scripts/download_batch1.sh`，20 个文件，~80.7 GiB，全部已校验落盘）**：
   - **全部 4 套加速蒸馏 LoRA**：`fl2v_turbo_8step`（1.96 GB）、`anyflow2_ref2va`（2.78 GB）、`anyflow2_t2va`（2.78 GB）、`pi_h3_1_5_4step`（2.19 GB）、`pi_h3_1_5_2step`（2.19 GB）、`codecopsd_minimax_h3_ref2va`（2.62 GB）
   - **全部 5 套超清放大器**：`relayvsr_x4`（5.16 GB）+ `relayvsr_flash_vae_x4`（128 MB）、`seedvr2_3b`（3.46 GB）+ `seedvr2_7b_sharp`（8.33 GB）+ `seedvr2_ema_vae`（501 MB）、`minimax_h3_latent_upscaler_3d`（691 MB）+ `taomate_refvsr_upsampler`（1.38 GB）+ `taomate_refvsr_adapter`（2.48 GB）
   - **Ideogram 4.6 dev 静帧与修图套件**：`ideogram_4.6_int8`（9.59 GB）+ `qwen3vl_8b_int8`（9.35 GB）+ `flux2-vae`（336 MB）
   - **控图 / 高精解码 / 首尾帧满血主模型**：`fun_controlnet_union_2.0_int8`（4.53 GB）、`minimax_h3_video_vae_fp16`（5.21 GB）、`minimax_h3_fl2va_pruned_int8_convrot`（20.97 GB）

3. **第二批扩充包（`/root/tela-studio/scripts/download_batch2.sh`，最后 4 个 20GB 级高配模型，~79.3 GiB，全部已校验落盘）**：
   - `diffusion_models/fasth3_omniref_8step_pruned_int8_convrot.safetensors`（22.21 GB，内置 8 步一体化）
   - `diffusion_models/minimax_h3_image_pruned_int8_convrot.safetensors`（20.98 GB，16MP 静帧满血）
   - `diffusion_models/viggle_remake_swap_pruned_int8_convrot.safetensors`（20.97 GB，人物替换）
   - `diffusion_models/viggle_remake_edit_pruned_int8_convrot.safetensors`（20.97 GB，视频编辑擦除）
   - **最终状态**：全套 **33/33 个满血高配模型文件（总计 215.82 GiB / 231.74 GB）SHA256 全部校验通过**，模型中心 **18/23 套件亮绿**（其余 5 个为刻意跳过的重复低配 INT4 与 RTX 50 专属 NVFP4：`video_core_int4`、`video_fl2va_int4`、`video_core_nvfp4`、`image_h3_16mp_int4`、`edit_viggle_remake_int4`）。

### 4.3 扩展与外部共享目录

- 在 WebUI「模型中心 → 零复制共享模型目录」点击「关联目录」，可打开内置**服务器目录浏览器**直接挂载 `/root/cloud/models` 等外部路径。

---

## 五、对外暴露入口与访问方式

### 5.1 浏览器直接访问（推荐）

- **当前实例公网 HTTPS 入口**：  
  `https://gp5sv006mv2gn0ug-8188.container.x-gpu.com/`
- **通用规则（基于本镜像新开任意实例时）**：  
  1. 在仙宫云控制台直接点击 **WebOS 桌面 →「TELA Studio」** 图标；  
  2. 或在浏览器直接访问 `https://<实例ID>-8188.container.x-gpu.com/`。
- **健康检查接口**：`GET https://<实例ID>-8188.container.x-gpu.com/api/health`

### 5.2 SSH 隧道本地访问（备用）

```bash
ssh -N -L 8188:127.0.0.1:8188 -p 53979 root@gp5sv006mv2gn0ug.ssh.x-gpu.com
# 随后本地浏览器打开 http://127.0.0.1:8188/
```

### 5.3 WebUI 模式使用说明

- **素材导入**：支持在「导演台」和「快速创作」页面点击选文件，或直接**拖放本地图片/视频/音频到网页窗口**，后端通过 `/api/upload` 流式落盘，导入项目/暂存后立即自动清理临时上传文件，全程零 base64。
- **防超时与断点恢复**：所有耗时渲染、批量生片、2x 超清、成片合并与模型下载均自动走 `?async=1` 异步任务队列（`202 Accepted` + SSE/轮询），彻底消除云端反代 60s `504 Gateway Timeout`；误刷新浏览器会自动通过 `/api/runtime-state` 恢复正在执行的进度条。
- **视频播放与下载**：全部缩略图、实时预览帧、分镜成片均经同源 `/media`（HTTP 206 Partial Content）流式播放；成片导出后可直接「在线预览」或「下载 MP4」。

### 5.4 云端 MCP 远程接入说明

TELA Studio 云端版已将标准 **MCP Streamable HTTP** 直接挂载至主入口同源 `/mcp` 路径，无需另开公网端口：

- **端点地址**：`https://<实例ID>-8188.container.x-gpu.com/mcp`（例如当前实例：`https://gp5sv006mv2gn0ug-8188.container.x-gpu.com/mcp`）
- **管理入口**：进入 WebUI **「系统设置 → MCP 服务」** 一键开关、切换 `完全访问 / 仅只读`、重置 48 位高熵 Bearer Token，并直接复制预填好公网 URL 的客户端 JSON 或 `mcp-remote` 命令。
- **远程素材输入**：外部 AI 客户端可直接向 `tela_director_manage_assets`、`tela_director_manage_audio_tracks`、`tela_quick_run_video`、`tela_quick_run_image`、`tela_quick_upscale_video` 传入 `mediaUrl`（或在路径字段直接传 `http(s)://` 链接），服务端自动流式拉取落盘；也可携带 MCP Bearer Token 调用 `POST /api/upload` 上传本地二进制文件。

### 5.5 可选 WebUI 访问密码保护

如需为公网暴露的 WebUI 入口增加密码门控，在 `/root/tela-studio/start-webui.sh` 中导出环境变量并重启服务即可：

```bash
export TELA_WEB_PASSWORD="你的高强度访问密码"
```

启用后浏览器首次访问会弹出简洁解锁页（`HttpOnly` Cookie 会话，不干扰同端口 `/mcp` 的独立 Bearer Token 鉴权）。

---

## 六、端到端实测与性能基准

所有验证均在当前仙宫云 RTX 4090 实例上实际执行通过：

| 验证项 | 实测结果 |
|---|---|
| `tela doctor --json` | `ok=true`，`RTX 4090 (sm_89)`，CUDA `13.4`（`driver=13040 / runtime=13040`），`l2_hints=true`，`kernel_image_ok=true` |
| WebUI 引擎冷启动 | `engine_start` 耗时 **0.7s**（`--start-free` 模式下秒级就绪，首次生图/生视频时按需加载权重） |
| 静帧生成（`704×704` / 0.47 MP） | 纯推理 **4.1s**（DiT `0.8s` + 编码 `1.3s` + Ostris 2D VAE 解码 `0.7s`），峰值显存 **20.82 GiB**，输出 `686 KB` PNG |
| 视频生成（3.0s / `896×512` / 原生音画 / Pika 6 步） | 纯推理 **11.1s**（**3.6 秒/秒成片**，DiT `6.9s` + 编码 `1.1s` + Video VAE `2.7s`，50/50 全块常驻，CUDA Graph ON），峰值显存 **22.96 GiB**，输出 `1.63 MB` MP4 |
| 滑窗长镜视频（20.04s / 481 帧 / `1120×640` / 原生立体声） | 快捷创作台选 `standard`（0.72MP）+ 20s，自动切换 `window-frames=124` + `window-overlap=22` + `cfg=1.0` + `fl2v_turbo_8step`，端到端耗时 **231.9s**（含冷启模型加载），输出 `10.45 MB` H.264 + AAC 32kHz 立体声 MP4，**零 OOM、零 spill** |
| 全模型能力实测（Ideogram 4.6 / H3-Image / AnyFlow 2.0） | `run_doctor` 全部高配能力检出；Ideogram 4.6 文生图（`992×992`）耗时 **12.7s**、Ideogram 多图参考编辑（2 图）耗时 **14.0s**、MiniMax-H3 Image 16MP 文生图（`1344×736`）耗时 **33.4s**、AnyFlow 2.0 4 步视频（3.04s）耗时 **20.8s** |
| v2.3 新增模型与 MCP 异步全链路实测 | MCP 41 项工具 + `async: true` 轮询 + `text/event-stream` SSE 保活全通过；**RelayVSR 2x 静图超清**（`992→1984` PNG）耗时 **6.0s**；**SeedVR2-7B 静图超清**（`4544×1920` PNG）耗时 **10.9s**；**π-H3 1.5 2-step**（2.33s `896×512`，自动直连 CLI 渲染）耗时 **24.1s**；**TaoMate-RefVSR 引导潜空间 2x 视频超分**（`896×512→1792×1024`）耗时 **66.5s** |
| 图片二次采样与潜空间细化实测 | 快捷创作「图片创作」+ 导演台快捷工坊 + 预览右上角一键「二次采样」+ MCP 全链路打通：**H3-Image 1.5x 原生潜空间放大**（`--latent-upscaler`，`1.0MP→2016×1088` + 19 KB 缩略图）耗时 **23.3s**；**Ideogram 4.6 二次采样精修**（`mode="refine"`，`--canvas + --denoise 0.35`，自动限幅 `2720×1472` + 一轮对比原图与缩略图）耗时 **10.3s** |
| 流式播放与下载 | `/media` 返回 `206 Partial Content`；`/api/download` 返回 `200 OK` + `Content-Disposition: attachment`；`/api/upload` 返回落盘路径（导入后立即自动回收）；`/api/events` SSE 长连接正常 |
| 浏览器外网实测 | 访问 `https://gp5sv006mv2gn0ug-8188.container.x-gpu.com/`，首页、快捷创作（3–30s 滑块 + `长镜滑窗` 标识）、模型中心（33/33 高配权重、215.8 GiB、服务器目录浏览器）、系统设置（`/mcp` 远程端点 + 存储空间清理）全部渲染正常，**0 个控制台报错，44/44 网络请求均返回 200** |

---

## 七、日常运维、更新与排障手册

### 7.1 常用运维命令

```bash
# 1. 查看服务运行状态与端口监听
curl --noproxy '*' -s http://127.0.0.1:8188/api/health
ss -tlnp | grep -E '8188|8888|61300'
screen -ls

# 2. 查看实时日志
tail -f -n 100 /root/tela-studio/data/logs/webui.log

# 3. 重启 TELA Studio WebUI（自动释放显存并重拉）
bash /.xgcos/desktop/b.app/main.sh

# 4. 手动执行 TELA 引擎体检
TELA_MODELS=/root/tela-studio/models \
TELA_CACHE=/root/tela-studio/data/cache \
TELA_SPILL_DIR=/root/tela-studio/data/spill \
TELA_FFMPEG=/usr/bin/ffmpeg TELA_FFPROBE=/usr/bin/ffprobe \
COMFYUI_MODELS=off HF_HOME=off HF_HUB_CACHE=off TELA_OFFLINE=1 \
LD_LIBRARY_PATH=/root/tela-studio/runtime/tela/lib:/root/tela-studio/runtime/tela/bin \
/root/tela-studio/runtime/tela/bin/tela doctor --json

# 5. 查看磁盘与显存占用
df -h /
du -sh /root/tela-studio/*
nvidia-smi
```

### 7.2 制作 / 保存仙宫云自定义镜像前必做清理（重要！）

> **关键经验**：`tela serve` 在 48 GiB 主机内存下运行 20 GB + 27 GB 双 INT8 权重后，若触发 `weight_spill` 会向 `/root/tela-studio/data/spill/run_*/shard_0.spill` 写入约 **20 GB** 临时换页文件。**打包/保存自定义镜像前务必执行以下清理**，可将镜像体积直接瘦身 20 GB 以上：

```bash
# 1. 通过 WebUI 接口优雅停止 tela serve 子进程（释放显存与 spill 句柄）
curl --noproxy '*' -fsS -X POST http://127.0.0.1:8188/api/invoke/engine_stop \
  -H 'Content-Type: application/json' -d '{}'

# 2. 清理临时缓存、换页分片、上传暂存与测试文件
rm -rf /root/tela-studio/data/spill/* \
       /root/tela-studio/data/cache/prompts/* \
       /root/tela-studio/data/live_preview/* \
       /root/tela-studio/data/uploads/* \
       /tmp/*.sh /tmp/*.tar.gz /tmp/*.log

# 3. 确认磁盘与显存均处于干净基线（约 72 GB 已用 / 1 MiB 显存）
sync && df -h / && nvidia-smi
```

### 7.3 升级 TELA Studio WebUI（代码迭代更新）

当本地仓库 `G:\project\project\web\tela-studio` 更新了前端页面或 Rust 后端逻辑时：

1. 在本地开发机执行 `pnpm build` 生成最新 `dist/`。
2. 若**仅修改前端**：直接将 `dist/*` 同步覆盖至服务器 `/root/tela-studio/web/`，浏览器强刷即可生效，无需重启服务。
3. 若**修改了 Rust 后端**（`src-tauri/src/`）：将源码上传至服务器临时目录 `/tmp/tela-build/`，借助 `rsproxy.cn` 临时安装最小 Rust 工具链并执行：
   ```bash
   cd /tmp/tela-build/src-tauri
   cargo build --release --no-default-features --features web --bin tela-studio-web
   bash /.xgcos/desktop/b.app/main.sh   # 停旧服务后替换 /root/tela-studio/bin/tela-studio-web 并重启
   rm -rf /tmp/tela-build /tmp/rustup /tmp/cargo
   ```
   也可在服务器保留源码仓库后直接调用 `bash scripts/build-web-linux.sh /root/tela-studio`。

### 7.4 升级 `sfumato-ai/tela` 推理引擎

```bash
# 通过 EdgeOne GitHub 代理拉取新版 Linux cu134 包（请按实际版本号替换 v0.6.1）
VER="v0.6.1"
curl -fL "https://edgeone.gh-proxy.org/https://github.com/sfumato-ai/tela/releases/download/${VER}/tela-linux-x86_64-cu134.tar.gz" -o /tmp/tela.tar.gz
# 停止服务后解压覆盖
screen -S tela-studio -X quit || true
tar -xzf /tmp/tela.tar.gz -C /root/tela-studio/runtime/tela
rm -f /tmp/tela.tar.gz
bash /scripts/start.d/tela-studio.sh
```

### 7.5 常见故障排查

| 现象 | 原因 | 解决方法 |
|---|---|---|
| 重启容器后网页提示 `初始化失败: 执行引擎体检失败: Permission denied (os error 13)` | 仙宫云在容器重启/保存镜像时会自动将 >30 MB 的大文件去重为指向 `/.xgcos/.links/<uuid>` 的软链接，而 `/.xgcos/.links` 挂载带 **`noexec`** 属性，导致直接执行 `tela` 或加载 `libcublasLt.so.13` 报权限拒绝（模型 `.safetensors` 为只读数据文件不受影响，反而能将系统盘占用从 72 GB 降至 16 GB） | `/scripts/start.d/tela-studio.sh` 与 `/root/tela-studio/start-webui.sh` 已内置自动修复；如手动排查，执行：<br>`links /root/tela-studio/bin && links /root/tela-studio/runtime/tela/bin && links /root/tela-studio/runtime/tela/lib` 后重启服务即可（**切勿对 `models/` 执行 `links`**，保留模型去重可节省 56 GB 系统盘） |
| 磁盘可用空间突然减少 ~20 GB | `tela serve` 运行时生成了 `data/spill/run_*/shard_0.spill` | 正常运行时会自动复用；空闲保存镜像前先调用 `engine_stop` 并清理 `data/spill/*`；开机启动脚本 `/scripts/start.d/tela-studio.sh` 已内置自动清理 |
| 访问 `https://hf.x-gpu.com` 报 SSL 证书过期 | 仙宫云内网镜像站 443 端口证书过期 | 始终使用 **`http://hf.x-gpu.com`**（纯 HTTP）；`start-webui.sh` 已默认配置 `TELA_HF_MIRROR=http://hf.x-gpu.com` |
| 网页无法打开或 502 Bad Gateway | `tela-studio-web` 进程未启动或 8188 被占用 | 检查 `ss -tlnp \| grep 8188` 与 `/root/tela-studio/data/logs/webui.log`，执行 `bash /.xgcos/desktop/b.app/main.sh` 重启 |
| 长时间任务生成时提示显存不足（OOM） | 超长时长或高分辨率超出 24 GB 显存 | 在 WebUI「系统设置」中将显存预算从 `auto` 调整为 `20gb` 或 `16gb` 并重启引擎；或点击顶部显存胶囊「释放显存」 |
| 模型中心提示「当前显卡驱动版本偏低」 | 仙宫云不同物理宿主机可能为 Driver `610.x`（CUDA `13.3`），而 `tela` 二进制使用 CUDA `13.4` 构建；旧版自检仅简单比较 `driver_version < runtime_version` 触发误报 | 容器内无法升级宿主机驱动，且 CUDA 13.x 次版本兼容在 `kernel_image_ok=true` 时原生全速运行、性能无差异；新版 `doctor.rs` 已放行同 CUDA 大版本且内核自检通过的场景，仅在跨大版本或内核校验失败时提示 |
| 4K/8K 超分视频在网页对比时右侧黑屏或单侧卡顿 | RelayVSR 4x 放大后分辨率可达 `4096×7168`（H.264 High@L6.0），超出 Chromium 硬件解码 4096px 限制 | `/media?compat=1` 已内置按需 FFmpeg 兼容预览代理（落盘缓存于 `data/cache/web_preview/`，H.264 High@L5.1 + `faststart`，零 base64），前端遇到超大分辨率或解码失败自动切换兼容预览流，下载仍为原始无损高分文件 |
| 历史记录或最近创作加载缓慢、4K 原图拖垮带宽 | 直接在网格卡片中加载多 MB 原图或单页加载数百条记录 | 后端生成图片/视频均自动落盘 480px JPEG 缩略图，同时 `/media?thumb=1&w=480` 支持对历史素材按需生成并缓存缩略图至 `data/cache/thumbs/`（零 base64）；历史列表支持服务端分页（默认 24 条/页），列表优先加载缩略图、点击详情再加载原图 |
| `tela` 命令行提示找不到 `libcublasLt.so.13` | 直接在终端运行 `tela` 未设置动态库路径 | 添加 `LD_LIBRARY_PATH=/root/tela-studio/runtime/tela/lib:/root/tela-studio/runtime/tela/bin` 前缀，或通过 WebUI 自动托管 |
