/**
 * 品牌、开源仓库与生态产品统一配置
 * 发布开源前只需在此文件替换 `TELA_STUDIO_GITHUB_URL` 即可全局生效。
 */
export const BRAND_CONFIG = {
  appName: 'TELA Studio',
  appVersion: '0.1.0',
  appTagline: '零命令行、零 Python 依赖的本地 AI 视频导演工作台',

  // 预留的开源仓库地址（正式开源后替换为真实 GitHub URL，并将 githubOpenSoon 设为 false）
  githubUrl: 'https://github.com/your-org/tela-studio',
  githubDisplayText: 'github.com/your-org/tela-studio',
  githubOpenSoon: true,

  // 上游裸金属推理引擎
  upstreamTelaUrl: 'https://github.com/sfumato-ai/tela',

  // 同系列生态旗舰产品：像素图图（PixLab）
  pixlab: {
    name: '像素图图 AI 启动器',
    enName: 'PixLab AI Launcher',
    tagline: '一站式 ComfyUI 多环境、模型资产、图库与工作流桌面工作台',
    description:
      '如果你同时使用 ComfyUI 进行图像与视频创作，推荐免费下载像素图图桌面端：支持多环境隔离管理、一键扫描导入秋叶整合包、模型库去重与多环境共享、工作流版本回溯与缺失插件诊断。更支持与 TELA Studio 零复制共用同一份模型目录。',
    websiteUrl: 'https://pixlab.ricktim.cn/',
    websiteDisplay: 'pixlab.ricktim.cn',
    bilibiliUrl: 'https://space.bilibili.com/11954986',
    douyinUrl:
      'https://www.douyin.com/user/MS4wLjABAAAA2WMs3SkgcHWjZrIHupyGIoBOkRfPki91IJZzbYiWa6iTSKu43yOjaxhdDUe_Y13r',
    highlights: [
      {
        title: '多环境自由管理',
        desc: '同时管理多个 ComfyUI 目录，一键扫描导入秋叶整合包，告别环境冲突'
      },
      {
        title: '模型库零复制共享',
        desc: '自动扫描、去重与元信息管理，直接关联给 TELA Studio 省去几十 GB 重复下载'
      },
      {
        title: '工作流版本与诊断',
        desc: '自动备份历史版本、节点差异对比，一键定位缺失插件与模型依赖'
      },
      {
        title: '图库追溯 & 免费跨端',
        desc: '自动解析生成参数与提示词，Windows / macOS 全功能免费使用'
      }
    ]
  }
} as const
