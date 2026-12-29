# TELA Studio x RICK · AI 音视频导演工作台（润云 RTX 5090 / 4090 满血适配版）

由 **Rick · 多元像素** 团队打造。基于 `sfumato-ai/tela` 纯 **C++20 / CUDA** 原生推理引擎，专为**润云（SmoothCloud）** GPU 平台与 Ceph 公共模型池深度适配。镜像通过公共池零占用软链 + 精准补齐，开机即自带 **27 个高配旗舰模型（总逻辑体积 ~191.7 GB）**、最新版可视化 WebUI 工作台、**多镜头 AI 视频导演台** 与 **44 项 MCP 远程自动化工具**——**零 Python、零节点连线、不用到处找模型、开机即用**。

![TELA Studio 快捷创作台 — 双旗舰高清图片创作](https://cdn.jsdelivr.net/gh/SmartRick/TelaStudio@main/docs/screenshots/quick-image.png)

---

## 核心亮点

- **纯 C++20 / CUDA 原生高速推理（原生适配 RTX 5090 Blackwell）**：彻底告别 Python 环境冲突与复杂节点连线，`supervisord` 托管开机自启、空闲自动释放显存；在润云 **RTX 5090（32G）** 上热启静帧生图仅需 **3.8–4.3 秒**，2x 视频超清仅 **10.8 秒**，原生声画视频约 **27–50 秒**，大显存流畅零换页。
- **27 个高配旗舰模型开箱即用（~191.7 GB，省下 176 GB 系统盘）**：深度结合润云 14 TB Ceph 公共资产池零空间复用，并精准补齐 Ideogram 4.6、SeedVR2 3B、TaoMate-RefVSR 与实时预览解码器，覆盖视频生成、双旗舰生图、角色替换、ControlNet 控图与**全系 5 大超清放大器**，开机免下载直接出片。
- **重磅内置「多镜头 AI 视频导演台」**：面向短剧、漫剧与创意短片的一站式制作工作台。支持剧组角色 / 场景 / 音色 / 角色卡资产池与 `@` 原子引用、剧本一键拆镜、单镜最长 **30 秒滑窗长镜**、时间轴组件拖拽与双向无损裁剪、多轨声波混音、多版本 Take 抽卡对比与导出自选 AI 超清成片。
- **三大「快捷创作台」全能直出**：无需建工程，打开即可快速完成 **视频创作**（3–30 秒原生立体声音画）、**图片创作**（H3-Image 最高 16MP + Ideogram 4.6 多图编辑与中文排版 + 二次采样细节精修）与 **超清放大**（视频 & 静态图全覆盖 + 批量放大 + 卷帘/并排同步对比）。
- **内置 44 项标准 MCP 工具 + 旗舰导演规范（同端口 `/mcp`）**：无需额外开放端口，在「系统设置 → MCP 服务」一键开启并复制配置，即可让 Claude、Cursor、Codex 等 AI 助手直连润云实例，自动完成剧本策划、资产生成、分镜校验、批量渲染与成片导出。
- **云端 WebUI 深度打磨**：支持真实 `nvidia-smi` 实时显存与 4 态服务监控、长任务异步队列防反代超时、刷新页面自动恢复渲染进度、4K/8K 超清流式预览与原片无损下载、历史全参数一键复现、以及浅白 / 暗黑双影棚主题。

---

## 多镜头 AI 视频导演台

专为连续剧情短片、竖屏搞笑短剧、漫剧与分镜创作打造，告别单次盲抽与手动剪辑拼接：

![TELA Studio 多镜头 AI 视频导演台](https://cdn.jsdelivr.net/gh/SmartRick/TelaStudio@main/docs/screenshots/director-studio.png)

- **剧组公共资产池 + `@` 原子引用**：集中管理全片角色图、场景图、参考音色、参考视频与 RefMod 角色固定卡；支持从「生成历史」一键导入素材，在全局风格或分镜提示词中输入 `@` 即可插入原子引用芯片，跨镜头稳定锁定人物五官、服装、音色与画风一致。
- **三大创作模式自由混搭**：同一工程内每个分镜可独立切换 **首尾帧**（文生 / 图生 / 首尾帧过渡）、**全能参考**（多图 / 视频 / 音色参考与原生对白）或 **视频重绘**（Viggle Remake Swap 人物替换、无损重配音、蒙版局部重绘、ControlNet-Union v2 结构控图），并支持顺延续拍与截取尾帧接力。
- **单镜最长 30 秒滑窗长镜**：突破常规 5–10 秒限制，支持 **3–30 秒** 自由调节时长；超过 15 秒自动切换滑窗长镜无缝续帧并保留原生立体声。
- **专业时间轴与故事板双视图**：支持剧本一键批量拆镜、单镜/整片队列渲染与批量超清、轨道片段整卡拖拽与首尾双向裁剪、剪映风多轨音频波形与缓入缓出音量调节、卷帘/并排对比视图，以及一键合并导出（可选 AI 超清）完整 MP4 或 `.mmxpack.zip` 工程包。

![TELA Studio 项目工作空间与工程模板](https://cdn.jsdelivr.net/gh/SmartRick/TelaStudio@main/docs/screenshots/home-projects.png)

---

## 快捷创作台三大核心能力

### 1. 视频创作（3–30 秒 · 原生音画同步）
- **首尾帧 & 文生视频**：MiniMax-H3 FL2VA INT8 满血模型 + LightX2V 8 步加速，支持纯文生、单图生与首尾帧精准转场，最长 30 秒原生立体声直出。
- **全能参考视频**：MiniMax-H3 Ref2VA INT8 满血模型 + Pika Flex 6 步极速加速，支持同时挂载多张角色/场景图、参考视频与音频，配合 `@` 芯片精准控制剧情与对话。
- **视频人物替换、控图与潜空间精修**：内置 **Viggle Remake Swap（5090 原生 NVFP4）** 人物替换、**ControlNet-Union v2**（深度/姿态/线稿区间控制）、**RefMod 角色固定卡**、无损重配音以及 **H3 Latent 3D 潜空间 2x 精修**。

### 2. 图片创作（双旗舰模型 · 最高 16MP）
- **MiniMax H3-Image（INT8 满血 & 5090 原生 NVFP4 双版）**：支持 **1K / 2K / 4K / 8MP / 16MP** 超高画幅文生图与参考图编辑，支持原生 **1.5x 潜空间放大** 与二次采样精修。
- **Ideogram 4.6 dev（INT8）**：擅长精准中英文文字排版、商业海报设计与多图融合编辑（支持同时参考最多 **4 张图**），支持二次采样细节强化。

### 3. 超清放大（视频 & 静态图全覆盖 · 支持批量）
- **静态图超清**：支持 **RelayVSR 2x / 4x**（极速锐利）与 **SeedVR2 3B / 7B Sharp**（自然皮肤纹理与旗舰级细节重建）。
- **视频超清放大**：全系 5 大超分模型就绪——**RelayVSR 2x / 4x**、**SeedVR2 3B / 7B Sharp** 与 **TaoMate-RefVSR**（提示词引导潜空间 2x 视频超分），支持顶部批量处理与卷帘/并排同步放大对比审片。

---

## 已就绪高配模型清单（27 个 · 总逻辑体积 ~191.7 GB）

所有模型均已完成格式兼容校验与真机实测（已自动过滤不兼容的 ComfyUI CUTLASS NVFP4 格式），可在「模型中心」直观查看 13 套就绪状态：

![TELA Studio 模型中心就绪状态](https://cdn.jsdelivr.net/gh/SmartRick/TelaStudio@main/docs/screenshots/model-center.png)

| 模型类别 | 已预置 / 零占用挂载高配模型 | 核心用途 |
| :--- | :--- | :--- |
| **视频核心主模型** | MiniMax-H3 Ref2VA (INT8) · MiniMax-H3 FL2VA (INT8) | 全能参考视频、首尾帧/文生视频、3–30 秒原生立体声直出 |
| **视频编辑与控图** | Viggle Remake Swap (5090 原生 NVFP4) · ControlNet-Union v2 (INT8) | 视频人物替换、深度/姿态/线稿结构精准控制 |
| **旗舰图像模型** | MiniMax H3-Image 16MP (INT8 & 原生 NVFP4) · Ideogram 4.6 dev (INT8) | 最高 16MP 超清剧照、多图融合修图与精准中文文字排版 |
| **文本编码与编解码** | Qwen3-VL 32B / 8B (INT8) · Video VAE (INT8 & FP16) · Audio VAE · Ostris 2D VAE · Flux2 VAE · TAEH3 | 中英文多模态理解、高精音视频编解码与实时采样预览 |
| **极速蒸馏加速** | Pika Flex Ref2VA (6 步) · LightX2V FL2V Turbo (8 步) | 提速 3–4 倍秒级出片、长镜滑窗稳定推理 |
| **全系 5 大超清放大器** | RelayVSR 2x / 4x · SeedVR2 3B / 7B Sharp · H3 Latent 3D 2x · TaoMate-RefVSR 2x | 视频与静态图 2x/4x 像素超清及潜空间引导超分 |

---

## 支持 AI Agent 远程直连（44 项 MCP 工具 + 8 份导演规范）

镜像已将标准 **MCP Streamable HTTP** 端点直接挂载至 WebUI 同源 `/mcp` 路径，无需另开端口：

![TELA Studio 系统设置与 MCP 远程服务配置](https://cdn.jsdelivr.net/gh/SmartRick/TelaStudio@main/docs/screenshots/settings-mcp.png)

- 进入 WebUI 左侧 **「系统设置 → MCP 服务」**，开启开关并一键复制预填好润云公网地址与 Bearer Token 的客户端配置 JSON，粘贴到 Claude Desktop、Cursor、Codex 等 AI 工具即可直连。
- 完整开放 **44 项工具** 与 **8 份影视级导演提示词规范资源**，覆盖系统体检、快捷生图/生视频/超清放大、历史检索、RefMod 角色卡，以及导演台建工程、传素材、排分镜、零成本预检、批量渲染与导出全链路。

---

## 快速上手

1. **打开工作台**：实例启动后，`supervisord` 会自动拉起 TELA Studio，在润云控制台直接打开 **`8188` 端口（WebUI / 原 ComfyUI 入口）** 即可进入界面：
   - 快速单图 / 单视频出片或批量超清，点击左侧 **「快捷创作」**；
   - 制作连续多镜头短片或 9:16 竖屏短剧，在首页选择 **角色多镜 / 首尾帧转场 / 竖屏短剧** 模板进入 **「导演台」**。
2. **配套运维工具**：同时保留润云自带的 **JupyterLab（8888 端口）** 与 **FileBrowser**，工程目录位于 `/root/tela-studio/projects`，输出成片位于 `/root/tela-studio/outputs`，随时可批量下载管理。
3. **素材上传与下载**：支持点击或直接拖拽本地图片/视频/音频上传，也可从「生成历史」一键复用参数或送入导演台/超清放大；成片支持在线秒拖播放与一键下载无损 MP4。
4. **推荐配置**：首推 **RTX 5090（32G 显存，原生畅享 Blackwell NVFP4 与全块常驻零换页）**，同样完整兼容 **RTX 4090（24G 显存）**。

---

## 注意事项

1. **首次冷启读盘耗时**：本镜像通过软链复用润云 14 TB Ceph 公共模型库，首次切换或加载 20 GB 级模型时会从公共存储读入显存（首镜约 40–70 秒），热缓存后出图仅需约 **4 秒**、出片提速显著，属正常现象；引擎空闲 5 分钟会自动释放显存。
2. **20 GiB 系统盘空间管理**：镜像已通过公共库零占用软链省下 ~176 GB 空间，并将 `TELA_SPILL_DIR` 隔离至 48 GiB `/dev/shm` 内存盘保护系统盘。日常大批量出片时建议定期下载并清理不需要的历史素材；如需在「模型中心」继续增装其他模型（如 AnyFlow 2.0 / π-H3 1.5 / FastH3 等），建议扩容系统盘或挂载独立数据盘。**请勿删除或改动 `/opt/ComfyUI/models` 只读公共模型挂载目录。**
3. **公网访问密码保护（可选）**：如需给公网 WebUI 增加访问密码，可在 `/root/tela-studio/start-webui.sh` 中添加 `export TELA_WEB_PASSWORD="你的密码"` 后执行 `supervisorctl restart tela-studio` 生效（不影响 `/mcp` 的独立 Token 鉴权）。

---

## 相关链接

- **TELA Studio 开源仓库（含 Windows 绿色便携版）**：[https://github.com/SmartRick/TelaStudio](https://github.com/SmartRick/TelaStudio)
- **像素图图桌面客户端（Win / Mac 免费下载）**：[https://pixlab.ricktim.cn/](https://pixlab.ricktim.cn/)
- **多元像素 · Rick 团队官网**：[https://ai.ricktim.cn/](https://ai.ricktim.cn/)
