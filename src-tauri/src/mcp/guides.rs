//! TELA Studio 内置 MCP 导演指南、MiniMax H3 满血版提示词规范与预置 Prompt 模板。

use serde_json::{json, Value};

pub const MCP_SERVER_NAME: &str = "TELA Studio";
pub const MCP_SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const MCP_SUPPORTED_PROTOCOLS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];
pub const MCP_DEFAULT_PROTOCOL: &str = "2025-06-18";

pub const MCP_INSTRUCTIONS: &str = "\
TELA Studio 全功能 MCP 服务端（支持本地桌面端与云端 WebUI 同端口 /mcp，基于 sfumato-ai/tela 裸机 CUDA 推理引擎）。
核心能力覆盖全客户端五大领域：
1. 系统、模型、配置与存储维护：观测 GPU / 显存 / 引擎运行态与全部已装模型能力（MiniMax-H3 Ref2VA/FL2VA、FastH3-OmniRef 8步、AnyFlow 2.0 4步、π-H3 1.5 DWD 4/2步、Viggle Remake Swap/Edit、ControlNet-Union v2、H3 Latent 3D 2x 潜空间超分、TaoMate-RefVSR 引导潜空间精修、CodecOPSD、Ideogram 4.6 多图编辑 / H3-Image 16MP、RelayVSR 2x/4x、SeedVR2 3B/7B、Video VAE FP16），读写显存/量化/解码精度配置，启停与释放显存，排查磁盘占用并清理缓存。
2. 快速创作工作坊：无需新建工程即可直接执行快速生视频（最长支持 30 秒单镜，>15 秒自动滑窗长镜；支持文生/首尾帧/全能参考、FastH3/AnyFlow2/π-H3 极速引擎、潜空间 3D 精修与 CodecOPSD 压缩令牌）、快速静帧生图与修图（H3-Image 最高 16MP / Ideogram 4.6 精准中英文文字与多参考图编辑 + 背景锁定）、独立 2x/4x 视频与静帧图片超清放大（含 TaoMate-RefVSR 提示词引导潜空间超分），并可一键转为导演台项目。
3. 全客户端生成历史与资源库：检索所有来源（快速创作、导演分镜、工作坊、超清、导出、MCP）的历史记录与完整生成参数，检索全量媒体资产库并支持视觉抽帧审片与 FFmpeg 智能切镜检测。
4. 导演台全链路编排：新建/复制/修改/删除工程、导出与导入 .mmxpack.zip 工程包（tela_director_export_pack / tela_director_import_pack）、管理剧组共享资产池与源视频时间轴（set_source_video）、制作与删除 RefMod 角色固定卡（tela_create_refmod / tela_delete_refmod，自动保存封面缩略图）、编排分镜轨道（支持首尾非破坏性裁剪 trimStartSec/trimEndSec、分镜局部参考 refs/refVideos/refAudios、Viggle Remake Swap/Edit + 关键帧定锚、ControlNet 结构控制与作用区间、无损配音 dubMode、参考图分辨率 refImageSize、局部蒙版与人脸修复、30 秒滑窗长镜）、管理 Take 版本、编排多轨音频、零成本静态预检、单镜/批量渲染、2x/4x 超分与支持 AI 超清算法的多轨混音导出。
5. 云端防超时异步任务：所有耗时 GPU/FFmpeg 工具均支持传入 `async: true` 立即返回 `taskId`，配合 `tela_get_task_status` 轮询进度与结果，彻底避免云端 HTTPS 反代 504 网关超时；所有 GPU 任务服务端自动串行互斥，不会互相抢占或中断。

导演分镜核心准则（编写分镜前务必先读取资源 `tela://director/prompt-guide` 与 `tela://director/guide`；如需英文官方结构化模式可另读 `tela://director/prompt-guide-ref2va-en` 与 `tela://director/prompt-guide-base-en`）：
- 用真正影视导演思维替代流水账：明确拍摄机位/视角、景别阶梯（禁连三镜平视中景）、5 秒黄金双子镜切点、单子镜单一运镜与声画卡点；中文对白统一用 `<d>[中文] 台词。</d>` + 全局固定说话人 `(S1)`/`(S2)`（5 秒 ≤ 26 字，说完交代闭嘴收尾；画外音旁白必须写明「画外音旁白，画面中人物嘴唇全程闭合」）；屏幕可见文字用英文双引号 `\"...\"` 原样包裹；常规对白镜写 `无配乐`。
- commonPrompt 仅放全片 100% 通用的影像美学、焦段景深、剪辑纪律与声画基准，严禁放入具体角色/场景名或未计划全局生效的资产引用（未引用的全局资产不会传入，全局 + 当前分镜合并计数受单镜 9 图 / 3 视频 / 3 音频上限约束）。
- 单镜提示词直接写 `@别名`（如 `@女主`）或 `<Picture N>`，服务端自动归一化并在渲染时紧凑重排槽位；同场景连续续拍设 `continuityFromPrev: true`（重叠帧自动对齐 H3 `5+17k` 网格 5/22/39/56 且走 `:tail:no-audio` 视觉续拍）。
- 远程 HTTP MCP 客户端上传本地文件请使用同端口 `POST /api/upload`（`multipart/form-data`，携带相同 `Authorization: Bearer <mcp_token>`），将返回的 `paths[0]` 作为 `localPath` 传入资产导入或快捷创作工具。
- 编排完成后先调用 `tela_director_validate_project` 确认 0 错误 0 警告，再提交渲染，出片后务必调用 `tela_inspect_media` 抽帧审片。";

pub const DIRECTOR_GUIDE_MARKDOWN: &str = r#"# TELA Studio 视频导演台 AI 编排实操手册

## 1. 标准五步导演作业流
1. **环境探测与盘点识图（禁止盲写）**：
   - 调用 `tela_get_system_status` 查看 GPU 型号、显存、TELA 引擎状态、全部已装模型能力与工程列表。
   - 若已有工程，先调用 `tela_director_get_project` 查看画幅、公共资产池、源视频时间轴与分镜，并**必做视觉确认**：调用 `tela_inspect_media` 亲眼查看已有角色/场景原图画风、服装与光线，确保后续分镜与新素材 100% 契合。
2. **阅读导演规范并做筹备**：
   - 默认推荐阅读 `tela://director/prompt-guide`（中文导演五段式全套指南 + 词典 + 范例 + 交付自检清单）。
   - 若用户明确要求 MiniMax H3 官方英文严格结构化格式，另读 `tela://director/prompt-guide-ref2va-en`（`r2v`/`rv2v` 英文六段式）或 `tela://director/prompt-guide-base-en`（`t2v`/`i2v`/`fl2v`/`l2v` 英文首行对齐 + 三段式），且此时将工程 `commonPrompt` 留空。
   - 动笔前先拍板 4 件事：① 纯净 `commonPrompt`；② 全片固定**角色声线表** `(S1)/(S2)`；③ 单镜时长与 5 秒双子镜节奏；④ 全片景别与情绪波形（避免连续三镜正面平视中景）。
3. **补齐配套视觉资产并强制质检**：
   - 缺角色/场景/道具图时，调用 `tela_generate_workshop_image`（或 `tela_quick_run_image`）：
     - 通用电影写实/动漫角色与环境 → `model="h3_image"`（支持最高 16MP 与原生二次采样精修 `secondPass: true`）
     - 含精准中文/英文招牌、公文、法院传票、海报文字或多图融合修图 → **`model="ideogram"`**（Ideogram 4.6，`snapback: true` 锁定未改背景）
   - 传 `addToSharedAlias` 一步注册入项目公共资产池；画幅应与工程比例一致（如 9:16 竖屏短剧生成 9:16 或 3:4 竖版资产）。
   - **强制质检**：每张生成图必须调用 `tela_inspect_media` 亲眼检查人脸、手部、文字与构图是否穿帮，不合格立即重抽或修图，合格后再编排轨道。
   - 本地/远程素材导入用 `tela_director_manage_assets(action="add", localPath/mediaUrl/relPath, alias="...")`；视频重绘/Remake/配音先用 `action="set_source_video"` 载入源视频；角色固定卡用 `tela_create_refmod` / `tela_delete_refmod`。
4. **编排轨道与高级模型**：
   - 用 `tela_director_update_project` 设置画幅比例、预设档位（`turbo_draft` 极速样片最稳无闪 / `spectral_fast` / `standard` / `master_vsr`）、极速加速引擎（`auto`/`anyflow2`/`pih3_4step`/`pih3_2step`/`fasth3`）、潜空间超分（`none`/`h3_3d`）、像素超分（`none`/`relayvsr`/`relayvsr-x4`/`seedvr2`/`seedvr2-7b`）与纯净 `commonPrompt`。
   - 用 `tela_director_arrange_shots` 执行 `replace_all` / `add` / `update` / `batch_update` / `reorder` / `remove`。修订已有分镜提示词优先用 `batch_update` 保留历史 Take 版本。
   - 单镜时长支持 `0.5–30` 秒（>15 秒自动开启滑窗长镜恒定显存）；支持首尾非破坏性裁剪 `trimStartSec` / `trimEndSec`、`remakeEnabled`/`remakeMode`/`remakePins`、`controlRelPath`/`controlStrength`/`controlStart`/`controlEnd`、`dubMode`、`refImageSize`、`sourceStartSec`/`sourceEndSec`、`maskRelPath`/`facefix` 等全部高级字段。
5. **预检、异步试拍、抽帧审片与超清导出**：
   - 渲染前务必调用 `tela_director_validate_project` 执行零成本静态预检，确认 **`0` 错误、`0` 警告**。
   - 云端耗时任务（`tela_director_render_shot` / `tela_quick_run_video` / `tela_director_upscale_take` / `tela_quick_upscale_video` / `tela_director_export_movie`）强烈建议传 `async: true` 获取 `taskId`，通过 `tela_get_task_status` 观测 `progress.completedShots / totalShots` 与结果，避免反代 504 超时。
   - 推荐先试拍 1–2 镜，调用 `tela_inspect_media(relPath=..., gridFrames=4)` 抽帧拼图审片（检查机位切镜、人物一致性、口型与穿帮），确认无误后再批量渲染，最后调用 `tela_director_export_movie`（支持传 `upscaler` 联动 RelayVSR/SeedVR2 超清放大并无损保留多轨混音）导出完整 MP4 成片。

## 2. 资产引用与 TELA 引擎硬约束协议
- 单镜提示词可直接写 **`@别名`**（如 `@豆包`、`@客厅`）或 **`<Picture 1>` / `<Video 1>` / `<Audio 1>`**，服务端自动归一化并仅向 TELA 传入本镜实际引用的素材，自动紧凑重排编号（单镜上限：9 图 / 3 视频 / 3 音频）。
- **段间续拍（`continuityFromPrev`）**：同场景连续动作设 `continuityFromPrev: true`，跨场景硬切/跳切设 `false`；编译器会自动将 `continuityOverlap` 对齐到 MiniMax H3 视频 VAE 的 `5+17k` 网格（`5 / 22 / 39 / 56` 帧，默认 `22`）并附带 `:tail:no-audio`，保证画面无缝衔接且不复播上镜残留人声。
- **模型互斥铁律**：ControlNet 仅支持 INT8/BF16 且 ≤15 秒单镜；`dubMode` 与 `remakeEnabled` 互斥；像素超分（RelayVSR/SeedVR2）与潜空间 3D 超分（`h3_3d`）不可同时生效；`--extend` 不可与 `--dub` / `--mask` / `--latent-upscaler` 同时开启。
"#;

pub const H3_PROMPT_GUIDE_MARKDOWN: &str = r#"# MiniMax H3 影视导演级分镜提示词规范（TELA Studio 满血版）

> **核心思维切换（彻底杜绝“技术+表演说明书”式流水账）**：
> - ❌ **坏提示词**：一段 5 秒从头拍到尾的笼统中景，只写“他在沙发上微笑说话，镜头慢推”，没有机位来源、没有景别阶梯、没有段内切镜节奏，看起来像固定机位录话剧。
> - ✅ **导演级提示词**：MiniMax H3（Qwen3-VL-32B 原生中英双语编码器）原生支持 **24 FPS + 32 kHz 立体声音画同出**，且**原生擅长在单个 4–15 秒片段内执行带时间戳的多子镜切镜**（如 `[子镜1 · 0.0-2.8秒]` → `[子镜2 · 2.8-5.0秒]`）。写每一镜前都必须先问：**摄影机架在哪里？景别怎么递进？哪一秒硬切近景/反打/特写最能打中情绪与笑点？**

> **双模式选择**：
> - **默认推荐（本文）**：**中文导演五段式**（用户直接可读易改，MiniMax H3 原生中文理解极强）。
> - **可选高级（英文官方严格格式）**：若需完全贴合 MiniMax 官方英文训练分布，请另读资源 `tela://director/prompt-guide-ref2va-en`（`r2v`/`rv2v` 英文六段式）或 `tela://director/prompt-guide-base-en`（`t2v`/`i2v`/`fl2v`/`l2v` 首行对齐 + 英文三段式），且使用英文模式时**工程 `commonPrompt` 务必留空**。

---

## 一、导演筹备四项铁律（动笔前先定板）

1. **全局导演总控（`commonPrompt`）与单镜提示词严格分工**：
   - TELA 编译器会把 `commonPrompt + 空行 + shot.prompt` 拼接后送入 MiniMax H3。
   - **✅ 应该放入 `commonPrompt`（仅全片 100% 通用，建议 3 行 150–260 字）**：
     - `【全局影像美学】`：全片电影画风、主体与环境光影融合方式、焦段与自然浅景深、色彩基调。
     - `【全局导演与剪辑纪律】`：剪辑节奏、段内切镜利落、轴线清晰稳定、单子镜单一克制运镜、前景层次与反应切原则。
     - `【全局表演与声画基准】`：24帧流畅动态 + 32kHz 清晰立体声、微表情与动作起收完整、中文对白口型精准同步与自然闭嘴收尾、全程无水印无外挂字幕。
   - **❌ 严禁放入 `commonPrompt` 的内容**：
     - 任何具体角色名、性别、动物名或服装词（否则单人镜会凭空召唤未出场角色）。
     - 任何具体房间/场景/特定天气词（否则跨场切换时会被强行染脏）。
     - 除非确认每一镜都出场，否则不要把角色/场景 `@别名` 或 `<Picture N>` 塞进全局前置。

   **全局提示词标准示例**：
   ```text
   【全局影像美学】现代都市轻喜剧电影质感，主体与写实环境光影自然融合，35mm至50mm电影定焦自然浅景深，色彩干净明快，材质与光影细节真实细腻。
   【全局导演与剪辑纪律】严格执行影视视听剪辑节奏，段内切镜干脆利落、轴线清晰稳定；每个子镜只采用一种克制顺滑的镜头运动，善用前景层次、景别落差与反应切放大情绪反差。
   【全局表演与声画基准】24帧流畅动态搭配32kHz清晰立体声，出镜主体微表情细腻、动作起势与收尾完整；中文对白口型与原生人声严丝合缝，说完台词自然闭嘴收尾；画面纯净无多余水印和外挂字幕。
   ```

2. **全局角色声线表（Speaker Registry）**：
   - 为每个开口角色分配全片唯一固定编号 `(S1)`、`(S2)`、`(S3)` 及稳定音色描述（如 `S1：清亮自然的青年男声`；`S2：低沉磁性的播音腔男低音`）；不说话的角色不编号。

3. **单镜时长、黄金子镜密度与中文语速红线**：
   - MiniMax H3 按 `17k + 5` 帧对齐（24fps 下 `5.0s → 124帧 ≈ 5.17s`；单镜支持 `0.5–30s`，>15s 自动滑窗长镜）。
   - **5 秒黄金密度 = 2 个子镜**（如 `0.0-2.5秒` + `2.5-5.0秒` 或 `0.0-3.2秒` + `3.2-5.0秒`）；仅当刻意营造“强凝视压迫感 / 一镜到底沉浸感”时才用单子镜并写明导演意图。
   - **中文对白语速**：每 5 秒台词严格控制在 **14–26 字**（超过 26 字请拆成两镜或适度拉长至 6–8 秒），留出起势、换气、反应切与自然闭嘴收尾。

4. **全片景别与情绪波形**：
   - **禁止连续三镜都是“正面平视中景”**！交替组合：建场全景 → 过肩正反打（OTS）→ 贴地低机位仰拍 → 高位俯拍 → 移焦特写 → 反应切 → 急推（Crash Zoom）→ 静默留白。

---

## 二、中文单镜五段式模板（直接写 `@别名` 自动归一化）

每一镜固定拆为 **5 个清晰导演区块**：

| 区块 | 写什么 | 导演避坑要点 |
| :--- | :--- | :--- |
| `【主体与空间绑定】` | 本镜实际出场的 `@别名` + 核心外观锚点 + 保留程度 | **只列本镜真正入画的资产**，单人镜不混入无关角色；局部换装/加道具时明确写“完全保留五官与原服装，额外佩戴……” |
| `【导演机位与视觉策略】` | 1 句话点明本镜**镜头语言意图**（机位变化 + 情绪/包袱打法） | 先定导演打法，再写时间线，彻底杜绝流水账 |
| `【时间线分镜与表演】` | 按秒拆成 `[子镜1 · 0.0-X秒]`、`[子镜2 · X-5.0秒]`，写清 **机位位置 + 角度 + 景别 + 单一运镜 + 前景/中景/后景纵深 + 动作起收 + `(Sx)` 与 `<d>[中文] ...</d>`** | 单子镜只做 **1 种** 明确运镜，绝不在 2 秒内叠多种冲突运镜 |
| `【环境音效与声画节点】` | 按时间点将环境底噪与关键物理拟音精准卡在切镜/动作瞬间 | **绝不在此段重复台词文本** |
| `【背景配乐】` | 画外配乐（器乐、速度、节奏与进出拍）；常规对白镜写 `无配乐` | 多镜短片切忌每 5 秒乱换 BGM 造成成片割裂 |

---

## 三、导演必守四条硬红线（MiniMax H3 实测避坑）

1. **画外音旁白闭嘴铁律**：若是画外旁白（说话人不在画面里开口），必须明确写出 **`画外音旁白，画面中人物嘴唇全程闭合`**，否则模型会让画面里的主角张嘴对旁白口型！
2. **屏幕/道具可见文字双引号规则**：招牌、法院传票、锦旗、手机屏幕等需要清晰显示的文字，务必用**英文双引号 `"..."`** 原样包裹（如 `白色纸质公文顶部印着红色大字 "法院传票"`），不加多余装饰符号。
3. **正向具象视觉描述（`CFG = 1.0` 无负向分支）**：极速蒸馏与 CFG=1.0 模式下没有负向提示词生效通道，**绝不要堆砌“不要变形、不要多手指”或空洞夸赞词**，全部改为具体可拍摄的正面视觉描述（光线方向、材质质感、肢体动作、视线落点）。
4. **原生对白标点与收尾**：对白严格写作 `(S1) ...：<d>[中文] 台词内容。</d>`，句末用常规标点 `。` / `？` / `！`，去除表情符号与花哨装饰符，并在 `</d>` 后紧跟动作或闭嘴状态（如“说完冷漠抿嘴”“说完微笑闭唇”）。

---

## 四、导演常用中文机位、景别、运镜与切镜词典

- **机位与视角**：正面平视 / 斜前方45° / 侧面水平对峙 / 过肩镜头（OTS）/ 贴地低机位微仰 / 斜上方45°高位俯拍 / 贴近桌面侧低机位 / 人物主观视角（POV）
- **景别阶梯**：大远景（建奇观）→ 全景（环境与全身调度）→ 中景（双人关系/肢体互动）→ 中近景（对白主力）→ 近景（微表情与情绪反转）→ 大特写（眼神抽搐/手部动作/关键道具）
- **运镜动词（单子镜选 1 个）**：固定机位 / 小幅度慢速前推 / 缓缓拉远 / 水平轨道平移 / 轻微跟随 / 焦点移焦（Rack Focus，前景拉向后景）/ 大幅度快速急推（Crash Zoom）+ 轻微震颤 / 中速弧形环绕
- **段内切镜手法**：干脆硬切 / 踩动作切（Action Cut）/ 精准反应切（Reaction Cut）/ 轴线内同向切入（Axial Cut-In）/ 踩鼓点切（Beat Cut）/ 高潮断音硬切（Smash Cut to Silence）

---

## 五、高密度导演实战范例

### 范例 1 · 移焦反差切（单人开场镜：`@豆包` + `@凌乱客厅`，5 秒 2 子镜）

```text
【主体与空间绑定】
- @豆包：3D风格化少女，长卷棕发，右眼旁白色小蝴蝶发饰，米白色露肩粗针织毛衣与银色十字架项链（完全保留五官、发型与服装）。
- @凌乱客厅：清晨暖阳透过白纱帘洒入的极简现代客厅，浅色橡木地板、米色布艺沙发、放着打开的笔记本电脑、手机与冰美式的木茶几、粉色瑜伽垫（完全保留场景与陈设）。

【导演机位与视觉策略】
以温暖日剧早安滤镜的舒缓推镜建立伪优雅氛围，3.2秒处突然硬切低机位移焦特写，用手机震动与眼皮抽搐的反差一秒立住社畜强装镇定的人设。

【时间线分镜与表演】
[子镜1 · 0.0-3.2秒] 机位架在 @凌乱客厅 茶几斜前方45度平视拍中景，右下前景虚化带出笔记本与咖啡杯，温暖晨光从右侧白纱帘洒入。镜头以小幅度慢速沿水平轨道向前推进。@豆包 (S1) 端坐在米色沙发上双手捧着冰美式，嘴角挂着标准客服微笑但眼神空洞无光，用甜美克制的少女音开口：<d>[中文] 早安世界，今天也是情绪稳定的一天呢。</d> 说完抿嘴保持僵硬微笑。
[子镜2 · 3.2-5.0秒] 3.2秒处干脆硬切至贴近茶几台面的侧低机位近景特写，固定机位。前景虚焦里的智能手机突然亮屏剧烈震动，焦点迅速从手机移焦拉至后景 @豆包 的眉眼，她嘴角笑容纹丝不动，右眼皮却不受控地猛然抽搐了一下。

【环境音效与声画节点】
0.0-3.2秒为宁静清晨公寓底噪、窗外隐约鸟鸣与塑料杯内冰块轻碰微响；3.2秒硬切瞬间手机连续炸响三声尖锐消息提示音，并在木茶几上发出刺耳嗡嗡震动声。

【背景配乐】
无配乐
```

### 范例 2 · 过肩正反打切（双人跨场反转镜：`@狗医生` + `@豆包`，5 秒 2 子镜）

```text
【主体与空间绑定】
- @狗医生：身穿深灰色西装、白衬衫与红领带、架着细框金丝圆眼镜的写实异瞳哈士奇心理医生，两只毛茸茸纯白狗爪端正放在深木诊桌的摊开病历本上，桌旁摆着暖黄复古黄铜台灯和枸杞养生茶杯，背景为木墙板复古心理诊室（完全保留医生造型、纯白狗爪、桌面陈设与诊室环境）。
- @豆包：3D风格化少女，长卷棕发，右眼旁白色小蝴蝶发饰，米白色露肩粗针织毛衣与银色十字架项链（完全保留外貌与服装）。

【导演机位与视觉策略】
以突如其来的场景跳切打破现实进入复古诊室，先用病人过肩视角（OTS）建立荒诞医患空间，2.2秒处硬切医生微仰正面近景拍桌宣判，拉满冷幽默权威感。

【时间线分镜与表演】
[子镜1 · 0.0-2.2秒] 硬切进入暖琥珀色台灯光影笼罩的木墙板复古心理诊室，机位设在 @豆包 右肩后方拍过肩中景，固定机位。左前景略虚带出像漏气抱枕般瘫在棕色皮椅里两眼放空的 @豆包 侧影，对面深木诊桌后 @狗医生 正襟危坐，台灯与枸杞茶杯清晰入画。
[子镜2 · 2.2-5.0秒] 2.2秒处干脆硬切至诊桌正面微仰近景，镜头以小幅度慢速向前推进聚焦 @狗医生 (S2)。他抬起一只毛茸茸的白色狗爪郑重拍在摊开的病历本上，透过金丝圆眼镜严肃凝视前方，用冷静专业的低沉男低音宣判：<d>[中文] 确诊了，重度周一综合征，建议你现在就提辞职。</d> 说完稳稳放下狗爪合嘴定格。

【环境音效与声画节点】
0.0-2.2秒安静复古木质诊室底噪伴随老式挂钟沉稳规律的滴答声；2.2秒切近景同时响起毛茸茸狗爪轻拍病历本的闷响与纸页翻动沙沙声。

【背景配乐】
无配乐
```

---

## 六、交付前 15 秒导演自检清单

- [ ] **全局隔离**：`commonPrompt` 仅含画风/焦段/剪辑纪律/声画基准，不含具体角色、动物、房间、道具词或无关 `<Picture N>`
- [ ] **导演调度完整**：每镜均交代**拍摄机位、角度、景别、段内切镜秒点（或一镜到底意图）与单一运镜**，无连续三镜正面平视中景
- [ ] **引用 100% 精准**：每镜只绑定本镜真正入画的 `@别名`，单人镜不混入未出场资产
- [ ] **对白与旁白规范**：统一 `<d>[中文] ...</d>` + 固定 `(S1)/(S2)`，5 秒 ≤ 26 字，说完有闭嘴收尾；画外旁白已明确写明「人物嘴唇全程闭合」
- [ ] **画面文字与正向描写**：可见文字用 `"..."` 包裹；全篇正向具象描述，无空洞夸赞词与负向堆砌
- [ ] **零成本预检通过**：已运行 `tela_director_validate_project` 确认 `0` 错误、`0` 警告
"#;

pub const H3_REF2VA_EN_GUIDE_MARKDOWN: &str = r#"# MiniMax H3 全能参考模式官方英文规范（Ref2VA · `r2v` / `rv2v`）

适用模式：TELA Studio 导演台的 **`r2v`（参考主体生视频）** 与 **`rv2v`（参考素材改视频）**。
单镜硬上限：**最多 9 张图、3 段视频、3 段音频**（音视频单段 2–15s，总参考时长 ≤ 15s）。

> **与 TELA Studio 的黄金配合**：
> 1. 使用本英文六段式格式时，工程 `commonPrompt` **务必留空**（防止破坏第 1 行 `subject_definitions:` 结构，也避免全局文字污染单人镜）。
> 2. 在 `subject_definitions:` 中直接写 `@别名`（如 `@主角阿明`）或 `<Picture N>` 均可；TELA 后端编译单镜时会自动按本镜实际引用的资产筛选并紧凑重排为连续的 `<Picture 1>`、`<Picture 2>`...，同时完整保留 `<Subject N>` 标签！

---

## 1. 官方六段式结构（严格按顺序，全英文正文；仅 `<d>` 台词与 `"..."` 画面文字保留原语言）

| 顺序 | 字段名 | 核心职责 |
| :---: | :--- | :--- |
| 1 | `subject_definitions:` | 定义复用内容单元 `<Subject N>`（映射自 `@别名`/`<Picture N>`/`<Video N>`）及独立音频 `<Audio N>` |
| 2 | `summary:` | 以方括号任务前缀开头，1 短段概括本镜主体与参考关系 |
| 3 | `retention_analysis:` | 逐条声明每个参考项的保留方式（固定英文枚举标记，**本段不写 `(S1)`**） |
| 4 | `detailed_description:` | 先 1–2 句定风格光影，再接 `[Shot 1]` / `[Shot 2] At MM:SS.mmm,` 详写构图、动作、运镜、声音与 `<d>` 对白 |
| 5 | `overall_soundscape:` | 1–4 句英文环境音与物理拟音（绝不重复台词） |
| 6 | `non_diegetic_music:` | 1–3 句英文画外配乐（器乐/速度/节奏/动态），无配乐写 `N/A` |

---

## 2. 固定标签与关系枚举

- **`subject_definitions:`**：
  - `<Subject N>`：抽象可复用的视觉主体（人、动物、场景、服装、道具、风格），在定义中指明来源 `@别名` / `<Picture N>` 与关键外观特征。
  - `<Picture N>`（单列）：仅当该图直接作为某镜的具体首帧/关键帧/尾帧构图锚点时单独列行。
  - `<Video N>`：整段源视频编辑、续写或节奏结构参考（`rv2v` 中源视频自动为 `<Video 1>`）。
  - `<Audio N>`：独立音频/音色参考，如绑定说话人则复用全局 ID：`<Audio 1> is the voice-timbre reference for <Subject 1> (S1).`
- **`summary:` 方括号任务前缀**（多关系用 ` + ` 连接）：
  `[reference generation]` / `[keyframe completion]` / `[video editing]` / `[video continuation]` / `[audio reuse]` / `[audio reference]`
- **`retention_analysis:` 固定英文关系标记**：
  - 视觉项：`fully_preserved` / `partially_preserved` / `attribute_transfer` / `weak_reference`
  - 音频项：`fully_copy` / `partially_copy` / `reference` / `weak_reference`
- **`detailed_description:` 对白与旁白规范**：
  - 在场说话：`<Subject 1> (S1) says in a bright, calm young female voice, <d>[Chinese] 你可记得十年前在河边救过一只乌龟？</d> She closes her lips.`
  - 画外旁白：`<Subject 1> (S1) says in an off-screen voiceover, <d>[Chinese] 十年前，我在河边救起一只快淹死的乌龟。</d> while his lips remain completely closed.`
  - 跨切续说：`<scenetrans>`；结尾截断：`<cutoff>`；屏幕可见文字用英文双引号 `"法院传票"` 原样保留。

---

## 3. 完整英文六段式示例

```text
subject_definitions:
<Subject 1> is the stylized 3D young woman in @豆包, with long wavy brown hair, two small white butterfly hairpins near her right eye, a cream off-shoulder chunky knit sweater, and a silver cross necklace.
<Subject 2> is the sunlit minimalist living room in @凌乱客厅, featuring light oak flooring, sheer white curtains with warm morning sunlight, a beige fabric sofa, a low wooden coffee table with a laptop, a smartphone, and an iced Americano cup.

summary:
[reference generation] Inside <Subject 2>, <Subject 1> greets the morning with a polite hollow smile until sudden phone notifications make her eyelid twitch.

retention_analysis:
<Subject 1> (appears in [Shot 1], [Shot 2]): fully_preserved - her face, wavy brown hair, butterfly hairpins, cream knit sweater, and silver cross necklace are retained.
<Subject 2> (appears in [Shot 1], [Shot 2]): fully_preserved - the sunlit oak floor, beige sofa, wooden coffee table, laptop, smartphone, and iced Americano cup are retained.

detailed_description:
The target video uses a crisp modern urban comedy film look with warm morning sunlight and natural shallow depth of field.
[Shot 1] A 45-degree front-angle medium shot frames <Subject 2> with the laptop and coffee cup softly blurred in the lower-right foreground. The camera pushes in with small amplitude at slow speed as <Subject 1> (S1) sits upright on the beige sofa holding the iced Americano with a polite customer-service smile and blank eyes, speaking in a sweet, flatly calm young female voice, <d>[Chinese] 早安世界，今天也是情绪稳定的一天呢。</d> She closes her lips while holding the frozen smile.
[Shot 2] At 00:03.200, the shot cuts cleanly to a low table-level close-up on a static camera. The smartphone in the soft foreground suddenly lights up and buzzes sharply; the focus racks quickly back to <Subject 1>'s eyes as her right eyelid twitches involuntarily while her smile stays frozen.

overall_soundscape:
Quiet morning apartment room tone with faint distant birdsong and gentle ice clinks inside the cup, followed at 00:03.200 by three sharp smartphone chimes and a loud vibration buzz against wood.

non_diegetic_music:
N/A
```
"#;

pub const H3_BASE_EN_GUIDE_MARKDOWN: &str = r#"# MiniMax H3 基础与关键帧模式官方英文规范（T2VA / I2VA / FL2VA / L2VA）

适用模式：`t2v`（文生视频）、`i2v`（首帧图生视频）、`fl2v`（首尾帧过渡）、`l2v`（尾帧收敛）。
所有结构正文使用**英文**编写，仅 `<d>` 内的台词/歌词和屏幕可见文字 `"..."` 保留原语言（使用本模式时请清空工程 `commonPrompt`）。

---

## 1. 首行关键帧对齐指令（仅 I2VA / FL2VA / L2VA 需要；后空一行）

- **T2VA（`t2v`）**：无首行指令，直接从 `integrated_multimodal_description:` 开始。
- **I2VA（`i2v` 首帧）**：
  ```text
  For the target video, at 0.00 seconds into the target video, <Picture 1> (from [Shot 1]) is fully referenced.
  ```
- **FL2VA（`fl2v` 首尾帧，N 为末镜序号，S.SS 为精确时长如 `5.17`）**：
  ```text
  How the reference pictures align with the target video — Picture 1 (from Shot 1) aligns with the 0.00-second mark of the target video; Picture 2 (from Shot N) aligns with the S.SS-second mark of the target video.
  ```
- **L2VA（尾帧收敛）**：
  ```text
  How the reference pictures align with the target video — <Picture 1> (from [Shot N]) aligns with the S.SS-second mark of the target video.
  ```

## 2. 三大核心字段（严格按顺序）

```text
integrated_multimodal_description: [Shot 1] ...
[Shot 2] At 00:03.200, the camera cuts to ...

overall_soundscape: ...

non_diegetic_music: ...
```

- **`integrated_multimodal_description`**：`[Shot 1]` 开头写风格与初始构图（不加时间戳）；后续切镜用 `[Shot N] At MM:SS.mmm, ...`。
- **`overall_soundscape`**：1–4 句连贯英文总结环境音、物理拟音与非语言人声（严禁重复台词），绝对静音才写 `N/A`。
- **`non_diegetic_music`**：1–3 句英文写画外配乐的乐器、速度、节奏与音量动态变化，无配乐写 `N/A`。

## 3. 官方运镜三维度词典（Motion Type + Amplitude + Speed）

每镜尽量仅用 **1 个主运镜**：
- **推拉/变焦**：`pushes in` / `pulls out` / `zooms in` / `zooms out`
- **横移/摇镜**：`pans left` / `pans right` / `trucks left` / `trucks right`
- **俯仰/升降**：`tilts up` / `tilts down` / `pedestals up` / `pedestals down`
- **环绕/固定/跟拍**：`arcs around` / `tracks` / `holds a static shot` / `shakes slightly` / `rolls clockwise`
- **幅度与速度（可选）**：`with small amplitude` / `with large amplitude`；`at slow speed` / `at fast speed`

## 4. 对白、画外旁白与特殊标签

- **在场对白**：`The young man with a deep, cold male voice (S2) says: <d>[Chinese] 不，我是那半根淀粉肠。</d> He closes his lips firmly.`
- **画外旁白**：`The young man (S1) says in an off-screen voiceover: <d>[Chinese] 十年前，我在河边救起一只快淹死的乌龟。</d> while his lips remain completely closed.`
- **跨切续说 / 结尾截断**：`<scenetrans>` / `<cutoff>`；**屏幕可见文字**：`"法院传票"`。
"#;

pub fn list_mcp_resources() -> Value {
    json!({
        "resources": [
            {
                "uri": "tela://system/status",
                "name": "本机 GPU、TELA 引擎与模型资产实时概况",
                "description": "当前显卡型号、显存余量、TELA 推理引擎状态、已安装模型清单与工程数量",
                "mimeType": "application/json"
            },
            {
                "uri": "tela://models/packs",
                "name": "模型中心套餐安装状态与存储占用",
                "description": "所有核心视频/加速 LoRA/超清放大/静帧解码器套餐的安装进度、推荐方案与磁盘占用",
                "mimeType": "application/json"
            },
            {
                "uri": "tela://history/recent",
                "name": "最近生成历史记录（全来源聚合）",
                "description": "最近 30 条涵盖快速创作、导演分镜、工作坊、超清与导出成片的生成记录摘要",
                "mimeType": "application/json"
            },
            {
                "uri": "tela://director/projects",
                "name": "导演台工程列表",
                "description": "本机所有 TELA Studio 视频导演台工程摘要",
                "mimeType": "application/json"
            },
            {
                "uri": "tela://director/guide",
                "name": "TELA Studio 视频导演台 AI 编排实操手册",
                "description": "五步导演作业流、公共资产 @别名/<Picture N> 协议、工作坊生图质检、分镜编排、预检与审片工作流",
                "mimeType": "text/markdown"
            },
            {
                "uri": "tela://director/prompt-guide",
                "name": "MiniMax H3 影视导演级分镜提示词规范（中文满血版）",
                "description": "全局/单镜安全分工、中文导演五段式、机位/景别/切镜词典、旁白闭嘴与可见文字红线、双实战范例与15秒自检清单",
                "mimeType": "text/markdown"
            },
            {
                "uri": "tela://director/prompt-guide-ref2va-en",
                "name": "MiniMax H3 全能参考模式官方英文六段式规范（Ref2VA）",
                "description": "r2v/rv2v 官方英文六段式（subject_definitions / summary / retention_analysis / detailed_description / soundscape / music）与固定枚举",
                "mimeType": "text/markdown"
            },
            {
                "uri": "tela://director/prompt-guide-base-en",
                "name": "MiniMax H3 基础与关键帧模式官方英文规范（T2VA/I2VA/FL2VA/L2VA）",
                "description": "t2v/i2v/fl2v/l2v 官方英文首行关键帧对齐、三段式字段、三维度运镜词典与 <scenetrans>/<cutoff> 规范",
                "mimeType": "text/markdown"
            }
        ]
    })
}

pub fn list_mcp_resource_templates() -> Value {
    json!({
        "resourceTemplates": [
            {
                "uriTemplate": "tela://director/projects/{projectId}",
                "name": "指定导演台工程完整轨道详情",
                "description": "按工程 ID 读取完整画布、管线、公共资产池、分镜轨道、多轨音频与 Take 版本",
                "mimeType": "application/json"
            },
            {
                "uriTemplate": "tela://history/{recordId}",
                "name": "单条生成历史完整详情",
                "description": "按记录 ID 查看提交时间、生成耗时、完整提示词、模型与全部生成参数",
                "mimeType": "application/json"
            }
        ]
    })
}

pub fn list_mcp_prompts() -> Value {
    json!({
        "prompts": [
            {
                "name": "tela_short_drama_director",
                "description": "TELA Studio 多镜短片全流程导演模板：识图 -> 筹备声线与景别表 -> 补资产质检 -> 中文导演五段式编排 -> 零成本预检 -> 试拍审片。",
                "arguments": [
                    { "name": "theme", "description": "短片主题、故事梗概或视觉要求（必填）", "required": true },
                    { "name": "durationSec", "description": "目标总时长秒数，默认 30", "required": false },
                    { "name": "projectId", "description": "可选：已有导演台工程 ID；省略则新建工程", "required": false },
                    { "name": "style", "description": "可选：视觉风格偏好（如电影写实/都市轻喜剧/赛博霓虹）", "required": false }
                ]
            },
            {
                "name": "tela_h3_prompt_rewrite",
                "description": "将口语创意改写为符合 MiniMax H3 满血版规范的中文导演五段式（或官方英文结构化）分镜提示词。",
                "arguments": [
                    { "name": "idea", "description": "原始画面、动作与台词构想（必填）", "required": true },
                    { "name": "mode", "description": "目标模式：r2v / t2v / i2v / fl2v / v2v，默认 r2v", "required": false },
                    { "name": "durationSec", "description": "目标分镜时长（秒），默认 5", "required": false },
                    { "name": "assets", "description": "可选：可用资产说明（如 @女主, @咖啡馆）", "required": false }
                ]
            },
            {
                "name": "tela_shot_qc_review",
                "description": "对已渲染分镜调用 tela_inspect_media 抽帧审片，并输出导演级返工优化建议。",
                "arguments": [
                    { "name": "projectId", "description": "目标导演台工程 ID（必填）", "required": true },
                    { "name": "shotId", "description": "可选：仅审指定分镜 ID；省略则审全部已出片分镜", "required": false }
                ]
            }
        ]
    })
}

pub fn get_mcp_prompt(name: &str, args: &Value) -> Result<Value, String> {
    let get_str = |k: &str| {
        args.get(k)
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string()
    };
    match name.trim() {
        "tela_short_drama_director" => {
            let theme = get_str("theme");
            if theme.is_empty() {
                return Err("参数 theme 不能为空".to_string());
            }
            let dur = {
                let s = get_str("durationSec");
                if s.is_empty() { "30".to_string() } else { s }
            };
            let style = {
                let s = get_str("style");
                if s.is_empty() { "电影写实质感".to_string() } else { s }
            };
            let pid = get_str("projectId");
            let target = if pid.is_empty() {
                "新建一个导演台工程并编排".to_string()
            } else {
                format!("在已有工程 `{pid}` 中编排")
            };
            let text = format!(
                "请作为 TELA Studio 资深影视导演，{target}一部总时长约 {dur} 秒、风格为「{style}」的多镜短片，核心主题：{theme}。\n\n\
                请严格按以下 5 步执行：\n\
                1. 先读取资源 `tela://director/prompt-guide`（如需英文官方格式再读 `tela://director/prompt-guide-ref2va-en`）与 `tela://director/guide`；调用 `tela_get_system_status` 确认模型就绪。\n\
                2. 若已有工程，先调用 `tela_director_get_project` 并使用 `tela_inspect_media` 亲眼确认现有公共资产原图画风与外貌。\n\
                3. 筹备全局 `commonPrompt`（严禁写具体角色/场景名）、固定全片角色声线表 `(S1)/(S2)` 与全片景别波形（禁连三镜平视中景）；如缺角色/场景/带文字道具图，用 `tela_generate_workshop_image`（写实/动漫用 `h3_image`，含精准中英文文字用 `ideogram`）生成并逐张 `tela_inspect_media` 质检后注册入共享资产池。\n\
                4. 用 `tela_director_update_project` 写入纯净 `commonPrompt`，再用 `tela_director_arrange_shots` 按中文导演五段式编排分镜轨道（每 5 秒推荐 2 子镜、单子镜单一运镜、中文台词 ≤26 字配 `<d>[中文] ...</d>` + 闭嘴收尾、画外旁白注明「人物嘴唇全程闭合」、可见文字用英文双引号 `\"...\"`、同场景连续设 `continuityFromPrev: true`、跨场景硬切设 `false`）。\n\
                5. 完成 15 秒导演自检清单后调用 `tela_director_validate_project` 确认 0 错误 0 警告，再汇报用户或按指示异步提交渲染并抽帧审片。"
            );
            Ok(json!({
                "description": "多镜短片全流程导演编排指令",
                "messages": [{ "role": "user", "content": { "type": "text", "text": text } }]
            }))
        }
        "tela_h3_prompt_rewrite" => {
            let idea = get_str("idea");
            if idea.is_empty() {
                return Err("参数 idea 不能为空".to_string());
            }
            let mode = {
                let s = get_str("mode");
                if s.is_empty() { "r2v".to_string() } else { s }
            };
            let dur = {
                let s = get_str("durationSec");
                if s.is_empty() { "5".to_string() } else { s }
            };
            let assets = get_str("assets");
            let asset_line = if assets.is_empty() {
                String::new()
            } else {
                format!("\n可用参考资产：{assets}")
            };
            let text = format!(
                "请先读取 `tela://director/prompt-guide`（若需英文官方结构化模式则另读 `tela://director/prompt-guide-ref2va-en` 或 `tela://director/prompt-guide-base-en`），将以下创意改写为 `{mode}` 模式的 MiniMax H3 导演级分镜提示词（时长 {dur} 秒）：\n\
                原始构想：{idea}{asset_line}\n\n\
                要求：严格输出【主体与空间绑定】【导演机位与视觉策略】【时间线分镜与表演】【环境音效与声画节点】【背景配乐】五段，明确拍摄机位/视角/景别阶梯/单子镜单一运镜/精确秒级子镜切点与声画卡点；对白用 `(S1)/(S2)` + `<d>[中文] ...</d>` 并写清闭嘴收尾，画外旁白须注明「人物嘴唇全程闭合」，可见文字用英文双引号 `\"...\"`。"
            );
            Ok(json!({
                "description": "MiniMax H3 导演级分镜提示词改写指令",
                "messages": [{ "role": "user", "content": { "type": "text", "text": text } }]
            }))
        }
        "tela_shot_qc_review" => {
            let pid = get_str("projectId");
            if pid.is_empty() {
                return Err("参数 projectId 不能为空".to_string());
            }
            let sid = get_str("shotId");
            let scope = if sid.is_empty() {
                "全部已渲染分镜".to_string()
            } else {
                format!("分镜 `{sid}`")
            };
            let text = format!(
                "请对导演台工程 `{pid}` 的{scope}执行视觉与轨道质检：\n\
                1. 调用 `tela_director_get_project` 与 `tela_director_validate_project` 检查轨道、引用与预检告警。\n\
                2. 对已出片分镜的 `activeTake.relPath` 调用 `tela_inspect_media(gridFrames=4)` 抽取关键帧审片，检查机位切镜、人物一致性、口型开合、文字清晰度与画面穿帮。\n\
                3. 输出逐镜结论与符合 `tela://director/prompt-guide` 的返工优化提示词建议。"
            );
            Ok(json!({
                "description": "导演台分镜抽帧审片与返工诊断指令",
                "messages": [{ "role": "user", "content": { "type": "text", "text": text } }]
            }))
        }
        other => Err(format!("未知 MCP Prompt 模板: {other}")),
    }
}
