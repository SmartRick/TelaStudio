# 润云（SmoothCloud）TELA Studio 镜像部署与维护文档

> 文档版本：v1.0（TELA Studio WebUI v15 + `sfumato-ai/tela` v0.6.1 cu134 + Ceph 公共库零占用软链复用 + RTX 5090 实测）  
> 部署日期：2026-12-28  
> 适用项目：`TELA Studio`（`G:\project\project\web\tela-studio`）  
> 目标平台：润云（SmoothCloud）Linux GPU 容器镜像（`supervisord` 托管，对外提供 `8188` 端口 WebUI 与同端口 `/mcp` 入口）

---

## 一、润云平台环境与存储机制详解

### 1.1 硬件与基础系统实测规格

| 项目 | 实测规格 | 说明 |
|---|---|---|
| 操作系统 | Ubuntu 22.04.5 LTS (`x86_64`) | 内核 `5.15.0-119-generic`，glibc `2.35`，PID 1 为 `/usr/bin/python /usr/local/bin/supervisord` |
| GPU | **NVIDIA GeForce RTX 5090（32,607 MiB）** | Blackwell 架构 `sm_120`，支持 INT8 全块常驻、原生 `sfumato-ai` NVFP4 硬件加速与 L2 Hints |
| NVIDIA 驱动 / CUDA | Driver `590.44.01` / CUDA `13.1` | 宿主机驱动只读挂载进容器，不可修改；`tela v0.6.1 cu134` 要求 CUDA 13.0+ 驱动，实测 `kernel_image_ok=true`、`l2_hints=true` 原生全速运行 |
| CPU / 内存 | 宿主机 64 vCPU Xeon Gold 6426Y；容器可用内存配额 **48 GiB RAM**（`pin=on`，可锁页 36 GiB） | 宿主机总内存 503 GiB，但容器受 cgroup 限制为 `48 GiB`；`/dev/shm` 为 `48 GiB` tmpfs |
| 系统盘（`/`） | `overlayfs`（可写层 `upperdir` 绑定 `20 GiB` Ceph RBD `/dev/rbd2`） | 详见 1.2 节存储机制深度解析 |
| 公共共享存储 | **14 TB CephFS（只读 `ro`）** | 同时挂载至 `/opt/ComfyUI/models`（按 ComfyUI/TELA 标准子目录组织）与 `/smoothcloud`（`models/` + `datasets/`） |
| 媒体工具 | FFmpeg `4.4.2` / FFprobe `4.4.2` | 位于 `/usr/bin/ffmpeg`、`/usr/bin/ffprobe`，`tela doctor` 实测 `codec_gazer=on` |

### 1.2 核心存储机制与「20 GB 系统盘」避坑指南（重要）

润云容器采用 **Kubernetes Containerd OverlayFS + Ceph RBD（20 GiB 可写层）+ CephFS（14 TB 只读公共模型池）** 三层存储架构：

1. **为什么删除预装文件不会把 20 GiB 变大**：
   - 根文件系统 `/` 的 `lowerdir` 是多层只读基础镜像（包含原 `/opt/ComfyUI` 785 MB、`/root/.cache` 3.1 GB、`/usr/local` 16 GB 等）。
   - `df -h /` 显示的 `20G` 仅对应容器的 **`upperdir` 可写卷**（`/dev/rbd2`）。在 OverlayFS 中删除底层已有文件只会写入 whiteout 标记，**不会增加 `20G` 可用空间**（但清理后若保存新镜像，新镜像本身会更干净）。
2. **绝不能删除或破坏 `/opt/ComfyUI/models` 挂载点**：
   - `/opt/ComfyUI/models` 独立挂载了润云 **14 TB Ceph 公共模型库（`ro` 只读）**，里面现成存有大量最新 MiniMax-H3、Qwen3-VL、RelayVSR、SeedVR2、ControlNet、Viggle 等权重。
   - **正确做法**：清空 `/opt/ComfyUI` 中除 `models/` 外的 ComfyUI 程序代码，**保留 `/opt/ComfyUI/models` 只读挂载点**，通过软链接（`ln -sfn`）零空间占用地映射到 `/root/tela-studio/models/`，**仅靠软链即可零成本复用 ~176 GiB 高配大模型！**
3. **利用 `/dev/shm`（48 GiB 内存盘）保护 20 GiB 系统盘**：
   - 源码临时编译（Rust 工具链 + Cargo target）全程在 `/dev/shm/tela-build` 内完成，编译后立即销毁，**不消耗 1 字节系统盘**。
   - 环境变量 `TELA_SPILL_DIR` 指向 `/dev/shm/tela-spill`，避免极端大任务产生临时换页文件写满 20 GiB 系统盘（在 RTX 5090 32 GB 显存下常规任务 0 spill；注意 `/dev/shm` 受容器 48 GiB 内存 cgroup 约束，不存放持久化文件）。

### 1.3 容器服务与端口总表（`supervisord` 托管）

| 端口 | 监听地址 | 服务名（`supervisorctl`） | 配置文件 | 说明 |
|---|---|---|---|---|
| **8188** | `0.0.0.0:8188` | **`tela-studio`**（主入口） | `/etc/supervisor/conf.d/tela-studio.conf` | **已全面替换原 `comfyui`**，对外提供 TELA Studio WebUI 与同端口 `/mcp` |
| 8888 | `0.0.0.0:8888` | `jupyter` | `/etc/supervisor/conf.d/jupyter.conf` | 平台保留 JupyterLab（工作目录 `/root/workspace`） |
| 内部 | — | `filebrowser` | `/etc/supervisor/conf.d/filebrowser.conf`（只读挂载） | 平台文件管理服务，严禁破坏 |
| 22 | `0.0.0.0:22` | `sshd` | `/etc/supervisor/conf.d/sshd.conf` | OpenSSH 运维入口 |
| 启动一次性 | — | `init-workspace` | `/etc/supervisor/conf.d/init-workspace.conf` | 执行 `/opt/bin/init-workspace.sh`，开机自动补建目录与公共模型软链 |

### 1.4 网络连通性与国内加速实测

| 通道 | 实测表现 | 用途 |
|---|---|---|
| `https://www.modelscope.cn` | 直连可达，单连接限速 ~6–7 MiB/s；**12 线程 HTTP Range 并发可达 ~9 MiB/s** | 补齐模型权重（如 Ideogram 4.6、TaoMate-RefVSR），已内置 `/root/tela-studio/scripts/fast_dl.py` 断点多线程工具 |
| `https://hf-mirror.com` | 直连 `200`（0.83s） | 已通过 `TELA_HF_MIRROR=https://hf-mirror.com` 注入 WebUI 模型下载器 |
| `https://rsproxy.cn` | 直连 `200`（0.45s） | Rust 工具链与 Crates 稀疏索引极速镜像 |
| `https://edgeone.gh-proxy.org` | 直连 `200`（支持 HTTP Range，12 线程拉取 481 MB `tela` 二进制约 4 分钟） | 拉取 `sfumato-ai/tela` GitHub Release（`github.com` 直连超时；`hk.gh-proxy.org` 极慢，勿用） |

---

## 二、原 ComfyUI 清理与替换记录

`sfumato-ai/tela` 为纯 **C++20 + CUDA** 原生推理引擎，**零 Python、零 PyTorch、零 ComfyUI 依赖**。已按「全面替换但保留平台设施与公共模型挂载点」原则完成切换：

1. 通过 `supervisorctl stop comfyui` 停止原 ComfyUI 服务，删除 `/etc/supervisor/conf.d/comfyui.conf` 并执行 `supervisorctl reread && supervisorctl update`，彻底释放 `8188` 端口与 `612 MiB` 显存（RTX 5090 空闲显存归零至 `0 / 32607 MiB`）。
2. 删除 `/opt/ComfyUI` 下除 `/opt/ComfyUI/models`（14 TB Ceph 只读挂载点）以外的所有 ComfyUI 程序文件，并清理 `/root/workspace/comfyui`。
3. 更新 `/opt/bin/init-workspace.sh`，改为初始化 `/root/tela-studio` 目录、建立 `/root/workspace/tela-studio` 快捷软链并刷新 Ceph 公共模型软链。
4. 新增 `/etc/supervisor/conf.d/tela-studio.conf`，将 `8188` 端口完整移交 `/root/tela-studio/start-webui.sh`，实现开机自启与异常自动拉起。
5. 保留 `sshd`、`jupyter`、`filebrowser` 与 `stdout` 平台基础守护进程。

---

## 三、部署架构与目录结构

### 3.1 服务目录布局（`/root/tela-studio`）

```text
/root/tela-studio/
├── portable.flag                 # 便携隔离标记
├── start-webui.sh                # 启动脚本（由 supervisord 托管，注入全部 TELA_* 与 LD_LIBRARY_PATH）
├── bin/
│   └── tela-studio-web           # 6.1 MB Linux x86_64 Release 二进制（v15：含实时 nvidia-smi 显存与 4 态状态）
├── web/                          # React + Vite 生产静态产物（index-BfIP3C4q.js）
├── runtime/
│   └── tela/                     # sfumato-ai/tela v0.6.1 Linux x86_64 cu134（~860 MB）
│       ├── bin/tela              # 主引擎（已软链至 /usr/local/bin/tela）
│       ├── lib/                  # libcublasLt.so.13、libcudart.so.13、libtela.so、libtela_w4a4-*.so 等
│       ├── assets/               # tokenizer 与 act-scales
│       └── presets/              # 官方配方预设
├── scripts/
│   ├── link_public_models.sh     # 幂等脚本：零空间软链 22 个已校验兼容的 Ceph 公共高配模型
│   ├── fast_dl.py                # 12 线程 HTTP Range 并发断点续传下载器（含大小/SHA256 校验）
│   └── download_turbo_batch2.sh  # 第二批加速套件一键脚本（AnyFlow 2.0 + pi-H3 1.5 + CodecOPSD，11.70 GiB）
├── models/                       # 22 个 Ceph 软链（0 B 系统盘）+ 5 个系统盘补齐权重（15.76 GiB）
├── projects/                     # 导演分镜工程与项目独立素材（零 base64）
├── outputs/                      # 快捷创作、导出成片与工程包
└── data/
    ├── config.json               # 默认 ModelScope 优先、auto 量化档位、空闲 300s 自动释放显存
    ├── cache/                    # 提示词与缩略图缓存
    ├── live_preview/             # 实时采样预览帧
    ├── uploads/                  # 浏览器临时上传目录（导入后自动回收）
    └── logs/
        └── webui.log             # supervisord 托管的滚动日志（单文件上限 20 MB × 3 份）
```

### 3.2 关键环境变量（配置于 `/root/tela-studio/start-webui.sh`）

- `TELA_STUDIO_HOST=0.0.0.0` / `TELA_STUDIO_PORT=8188`
- `TELA_MODELS=/root/tela-studio/models`
- `TELA_CACHE=/root/tela-studio/data/cache`
- `TELA_SPILL_DIR=/dev/shm/tela-spill`（内存盘换页隔离，保护 20 GiB 系统盘）
- `TELA_HF_MIRROR=https://hf-mirror.com`
- `COMFYUI_MODELS=off` / `HF_HOME=off` / `HF_HUB_CACHE=off`（严格模型路径隔离，仅暴露经校验兼容的权重，杜绝扫到不兼容的 ComfyUI FP8/CUTLASS NVFP4 权重）

---

## 四、模型配置清单（Ceph 零占用软链 + 20 GiB 精准补齐）

### 4.1 公共 Ceph 库零占用软链清单（22 个文件，~176 GiB，占用系统盘 **0 B**）

均已通过字节数、`safetensors` 元数据头与 `tela` 实跑兼容检验，由 `/root/tela-studio/scripts/link_public_models.sh` 维护：

| 类别 | 目标路径（`/root/tela-studio/models/...`） | 来源路径（`/opt/ComfyUI/models/...`） | 体积 |
|---|---|---|---:|
| 视频核心 INT8 | `diffusion_models/minimax_h3_ref2va_pruned_int8_convrot.safetensors` | `diffusion_models/minimax_h3_ref2va_pruned_int8_convrot.safetensors` | 19.53 GiB |
| 视频核心 INT8 | `diffusion_models/minimax_h3_fl2va_pruned_int8_convrot.safetensors` | `diffusion_models/minimax_h3_fl2va_pruned_int8_convrot.safetensors` | 19.53 GiB |
| 文本编码器 INT8 | `text_encoders/qwen3vl_32b_minimax_h3_int8_convrot.safetensors` | `text_encoders/qwen3vl_32b_minimax_h3_int8_convrot.safetensors` | 25.28 GiB |
| 视频解码器 INT8/FP16 | `vae/minimax_h3_video_vae_int8_convrot.safetensors` / `minimax_h3_video_vae_fp16.safetensors` | `vae/...` | 2.62 / 4.85 GiB |
| 原生音频解码器 | `vae/minimax_h3_audio_vae_fp32.safetensors` | `vae/minimax_h3_audio_vae_fp32.safetensors` | 577 MiB |
| 5090 原生 NVFP4 | `diffusion_models/minimax-h3-image-nvfp4.safetensors`（正宗 `sfumato-ai` 格式） | `diffusion_models/minimax-h3-image-nvfp4.safetensors` | 11.95 GiB |
| 5090 人物替换 NVFP4 | `diffusion_models/viggle-remake-swap-nvfp4.safetensors`（正宗 `sfumato-ai` 格式） | `diffusion_models/viggle-remake-swap-nvfp4.safetensors` | 11.95 GiB |
| 16MP 静帧 INT8 + VAE | `diffusion_models/minimax_h3_image_pruned_int8_convrot.safetensors` + `vae/ostris_h3_image_vae_fp16.safetensors` | `diffusion_models/...` + `vae/...` | 19.54 + 1.09 GiB |
| 极速加速 LoRA | `loras/pika_h3_flex_ref2va_v1_bf16.safetensors` + `loras/minimax_h3_fl2v_turbo_8step_v1.0_comfyui_bf16.safetensors` | `loras/minimax/...` + `loras/...` | 1.82 + 1.82 GiB |
| RelayVSR 2x / 4x 超清 | `upscale_models/relayvsr_x2_lightx2v_int8_convrot.safetensors` + `x4` + 配套两套 Flash VAE | `diffusion_models/...` + `vae/...` | 4.81×2 + 0.24 GiB |
| SeedVR2 7B Sharp 超清 | `upscale_models/seedvr2_7b_sharp_int8_convrot.safetensors` + `vae/seedvr2_ema_vae_fp16.safetensors` | `diffusion_models/seedvr2_7b_int8_convrot.safetensors` + `vae/...` | 7.76 + 0.47 GiB |
| 潜空间 3D 放大器 | `latent_upscale_models/minimax_h3_latent_upscaler_3d_v1_bf16.safetensors` | `latent_upscale_models/minimax_h3_latent_upscaler_3d_conv_v1_bf16.safetensors` | 659 MiB |
| ControlNet-Union v2 | `model_patches/minimax_h3_fun_controlnet_union_2.0_pruned_int8_convrot.safetensors` | `model_patches/snail_verified/...` | 4.22 GiB |
| Ideogram 4.6 配套 | `text_encoders/qwen3vl_8b_int8_convrot.safetensors` + `vae/flux2-vae.safetensors` | `text_encoders/...` + `vae/...` | 8.71 + 0.31 GiB |

### 4.2 系统盘精准补齐清单（5 个文件，共 15.76 GiB，已校验落盘）

| 目标路径 | 体积 | 来源 | 作用 |
|---|---:|---|---|
| `diffusion_models/ideogram_4.6_int8_convrot.safetensors` | 8.93 GiB | ModelScope | 与公共库 Qwen3-VL 8B + Flux.2 VAE 组成完整 Ideogram 4.6 静帧/修图套件 |
| `upscale_models/seedvr2_3b_int8_convrot.safetensors` | 3.22 GiB | ModelScope | SeedVR2 3B 质感超清主模型（SHA256 已校验，复用公共库 EMA VAE） |
| `vae_approx/taeh3_decoder_int8.safetensors` | 9.4 MiB | hf-mirror | 实时采样预览解码器（SHA256 已校验） |
| `latent_upscale_models/taomate_refvsr_upsampler.safetensors` | 1.29 GiB | ModelScope | TaoMate-RefVSR 空间残差放大器（SHA256 已校验） |
| `loras/taomate_refvsr_adapter.safetensors` | 2.31 GiB | ModelScope | TaoMate-RefVSR 配套精修 LoRA（SHA256 已校验） |

> **润云保存镜像与 20 GiB 增量卷实测结论（重要）**：
> 经新建实例 `mcpv9i-0` 实测验证：润云保存自定义镜像并开新实例时，底层仍保留原 24 层 `lowerdir`，而旧实例的 `upperdir`（`/.platform/state`）会以 **Ceph RBD 20 GiB 卷快照克隆**的方式直接挂载为新实例的 `/dev/rbd9`（**不会合并进只读层，因此不会重置为全新 20 GiB**）。
> 当前 20 GiB 卷已用 `18 GiB`（剩余 `2.4 GiB`），若需继续安装剩余 3 套加速包（**NVIDIA AnyFlow 2.0 5.18 GiB + Stanford pi-H3 1.5 4.08 GiB + CodecOPSD 2.44 GiB = 11.70 GiB**），需满足以下方式之一：
> 1. **在润云控制台扩容系统盘（至 ≥ 40 GiB）或挂载独立数据盘**后，执行已预置脚本 `bash /root/tela-studio/scripts/download_turbo_batch2.sh`；
> 2. **不扩容则按需取舍**：如视频加速优先级高于 Ideogram 静帧修图（静帧已有零占用的公共库 `H3-Image INT8 + NVFP4`），可删除 `ideogram_4.6_int8_convrot.safetensors`（释放 `9.0 GiB`）或 `TaoMate-RefVSR`（释放 `3.7 GiB`）以换装加速包；
> 3. **申请将常用 TELA 权重纳入润云公共 Ceph 池 `/opt/ComfyUI/models`**（剩余 1.8 TB），入池后即可零空间软链复用。

### 4.3 关键踩坑记录：公共库 ComfyUI NVFP4 权重兼容性

实测排查发现，润云公共库中的 NVFP4 权重分两种截然不同的量化格式：
- **不兼容（已剔除）**：`minimax_h3_ref2va_pruned_nvfp4.safetensors`、`minimax_h3_fl2va_pruned_nvfp4.safetensors` 等文件含 `comfy_quant` 键，采用 ComfyUI CUTLASS `128×4 swizzled scales`，`tela` 引擎会报错拒绝加载（`unsupported ComfyUI NVFP4 checkpoint`）。**严禁直接将整个 `/opt/ComfyUI/models` 作为外部模型目录关联，也不要手动软链上述文件。**
- **100% 原生兼容（已软链并实测通过）**：`minimax-h3-image-nvfp4.safetensors` 与 `viggle-remake-swap-nvfp4.safetensors` 为正宗 `sfumato-ai` 线性 ModelOpt 格式（`__metadata__.self_contained = "true"`），在 RTX 5090 上原生跑通。

---

## 五、RTX 5090 端到端真机实测基准

所有验证均通过在线 `http://127.0.0.1:8188/api/invoke/*` 全链路实测通过（测试产物随后已清理恢复干净基线）：

| 验证项目 | 使用模型 / 参数 | 实测耗时（含首次 Ceph 冷读） | 输出校验 |
|---|---|---:|---|
| 引擎体检 `tela doctor --json` | `tela v0.6.1 cu134` on RTX 5090 (`sm_120`, Driver 590.44.01 / CUDA 13.1) | < 1s | `ok=true`、`kernel_image_ok=true`、`l2_hints=true`、`missing=[]` |
| H3-Image INT8 静帧 | `minimax_h3_image_pruned_int8_convrot`，`704×704` | **28.3s** | 200 OK，PNG + 自动 480px 缩略图 |
| H3-Image 原生 NVFP4 静帧 | `minimax-h3-image-nvfp4`，`704×704`（Blackwell 硬件 FP4） | **55.8s** | 200 OK，原生 ModelOpt NVFP4 实跑通过 |
| Ideogram 4.6 INT8 海报排版 | `ideogram_4.6_int8_convrot` + 公共库 Qwen3-VL 8B + Flux2-VAE，`960×960` | **15.9s** | 200 OK，三件套联动通过 |
| FL2VA INT8 文生视频 | `minimax_h3_fl2va_pruned_int8_convrot` + LightX2V 8 步，`896×512`，`3.04s` | **70.0s**（首冷读） | H.264 + AAC 32kHz 立体声，1.51 MB |
| Ref2VA INT8 全能参考视频 | `minimax_h3_ref2va_pruned_int8_convrot` + Pika 6 步，`896×512`，`3.04s` | **42.0s** | H.264 + AAC 32kHz 立体声，2.41 MB |
| RelayVSR 2x 视频超清 | `relayvsr_x2_lightx2v_int8_convrot`，`896×512 → 1792×1024`，`3.04s` | **10.8s** | H.264 + 无损保留 32kHz 立体声，5.36 MB |
| 实时 GPU / 显存状态 | `POST /api/invoke/engine_status` | < 50ms | 精确同步 `nvidia-smi`（空闲 `0 / 32607 MiB`，推理中实时上报 `gpuBusy` 与 `gpuUtilPct`） |
| 最终交付体检与重启自启 | `supervisorctl restart tela-studio` + `list_model_packs` + `df -h /` | < 4s | SPA 加载 `index-BfIP3C4q.js`；**27 个高配权重（总逻辑体积 ~191.7 GiB）就绪**，**13/23 完整套餐亮绿**（含 Ref2VA/FL2VA/H3-Image/Ideogram 4.6/Viggle Swap NVFP4/ControlNet v2/RelayVSR 2x&4x/SeedVR2 3B&7B/Latent 3D/TaoMate-RefVSR/Video VAE FP16/TAEH3 全部 `true`）；20 GiB 可写层已用 **`18 GiB`（88%）**、剩余 **`2.4 GiB`**，`/dev/shm` `0 B`、显存 `0 MiB` |

---

## 六、对外访问入口与日常运维手册

### 6.1 对外访问方式

1. **润云控制台 WebUI 入口**：在润云实例控制台打开原 **8188 端口（ComfyUI / 自定义服务）** 的对外 HTTP/HTTPS 访问链接，即可直接进入 TELA Studio WebUI。
2. **SSH 端口转发（备用）**：
   ```bash
   ssh -i runyun_key.pem -N -L 8188:127.0.0.1:8188 root@221.5.60.34
   # 浏览器访问 http://127.0.0.1:8188/
   ```
3. **MCP 远程接入**：在 WebUI「系统设置 → MCP 服务」中一键启用并复制预填好的同源 `/mcp` 端点与 Bearer Token；如需为公网页面加密码门控，在 `/root/tela-studio/start-webui.sh` 导出 `export TELA_WEB_PASSWORD="强密码"` 后执行 `supervisorctl restart tela-studio`。

### 6.2 常用运维命令

```bash
# 查看服务状态 / 重启 TELA Studio
supervisorctl status
supervisorctl restart tela-studio

# 查看 WebUI 实时日志
tail -f -n 100 /root/tela-studio/data/logs/webui.log

# 健康检查与实时显存接口
curl --noproxy '*' -s http://127.0.0.1:8188/api/health
curl --noproxy '*' -s -X POST http://127.0.0.1:8188/api/invoke/engine_status -H 'Content-Type: application/json' -d '{}'

# 检查磁盘与显存占用
df -h / /dev/shm
nvidia-smi

# 手动刷新 Ceph 公共模型软链
bash /root/tela-studio/scripts/link_public_models.sh
```

### 6.3 保存润云镜像前清理与版本升级

- **保存镜像前瘦身**（确保 20 GiB 系统盘留足可用空间且不带调试脏数据）：
  ```bash
  curl --noproxy '*' -fsS -X POST http://127.0.0.1:8188/api/invoke/engine_stop -H 'Content-Type: application/json' -d '{}' || true
  rm -rf /root/tela-studio/data/live_preview/* \
         /root/tela-studio/data/uploads/* \
         /root/tela-studio/data/cache/prompts/* \
         /dev/shm/tela-spill/* /dev/shm/tela-build /tmp/_runyun_run.sh
  sync && df -h / && nvidia-smi
  ```
- **后续迭代升级 WebUI**：将新版 `dist/` + `src-tauri/` 传至 `/dev/shm/tela-build` 内存盘编译（零占用系统盘），停止服务后覆盖 `/root/tela-studio/bin/tela-studio-web` 与 `/root/tela-studio/web/`，执行 `supervisorctl start tela-studio` 并清空 `/dev/shm/tela-build` 即可。
