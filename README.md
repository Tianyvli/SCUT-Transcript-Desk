# SCUT 课次转写台（SCUT-Transcript-Desk）

基于 **Tauri v2 + Rust + React** 打造的华南理工大学百步梯学堂课程转写与课堂 PPT 归档桌面工具，采用 Apple macOS（HIG）风格设计，编译产物为 **~6.7 MB 纯绿色便携单文件 `.exe`**，无需安装 Node.js 或任何第三方运行时。

## 主要特性

- **内嵌官方登录闭环**：内置 WebView2 登录窗直连百步梯学堂与华工统一身份认证，完整兼容学号密码、企业微信/微信扫码与验证码；**不保存账号密码**，支持会话过期静默续期尝试、认证完成后自动关闭登录窗并续跑任务，以及一键彻底切换/退出账号。
- **并发扫描与课程库二级目录**：Rust 异步并发扫描课表与语音转写，左侧课程二级目录直观展示各科 `已导出 / 总数`、AI 转写数与 PPT 导出数；精准区分 **`已导出` / `AI 已转写` / `待导出` / `暂无转写` / `文件缺失`** 状态，支持一键增量同步、勾选批量补导与单节重试。
- **双引擎 AI 语音转写（支持多课并行）**：
  - 支持 **本机离线 `whisper.cpp`（Vulkan GPU 加速 / CPU 回退）** 与 **OpenAI 兼容云端 API** 双引擎，并在“设置”页内置 `ffmpeg`、`whisper-cli` 与模型（推荐 BELLE 中文带标点 Large-V3 Q8_0）一键下载管理。
  - **单路下载 + 多路并行识别流水线**：严格限制同时最多仅 1 路 `ffmpeg` 拉取回放音频（带 `OPEN_PLAY_AUTH` 单调签名、停滞看门狗与断点续传），同时支持 `1–4` 路并行识别（12–16 GB 显存显卡实测 3 路并行提速约 2×），内置 50 ms 逐秒 RMS 静音预检自动跳过节假日空教室。
  - 既可为平台“暂无转写”课次补全 AI 讲义，也可对已有官方转写的课次发起高精度 AI 重转（自动受保护，随时可点“重拉官方”一键恢复）；另支持**导入本地课堂音视频文件**转写。
- **课堂 PPT 一键保存为无损 PDF**：
  - **双通道获取**：优先拉取百步梯官方翻页抓拍接口（单节通常 2–5 秒）；平台无抓拍时默认跳过并明确提示，同时在课次行提供手动 **`抽帧 PPT`** 兜底按钮（调用 `ffmpeg` 从高画质回放流按画面变化抽帧）。
  - **智能去重与无损排版**：32×18 灰度感知指纹默认执行**连续相邻去重**（保留末帧完整画面与最早翻页时间），设置页可选开启**严格全局去重**；纯 Rust 生成原比例满页 PDF，基线 JPEG 无损直通嵌入（`/DCTDecode`），写入 UTF-16BE 中文 `[HH:MM:SS]` 侧边栏时间戳书签，独立保存至 `exports/<课程名>/ppt/`。
  - **整课无损合并 PDF**：直接从已导出单节 PDF 无损抽取原始图像与书签重组，秒级生成带**两级分章书签（课次 → 页时间戳）**的整课 PPT 合集，无需重复联网。
- **仿 Apple Notes 讲义阅读器 & 整课合并 MD**：一级课程栏 + 二级课次文档栏 + 专注阅读模式，内置**智能去重整理视图**、关键词高亮检索、一键复制去时间戳纯文本、单节导出与**整门课合并导出 Markdown**。
- **Apple macOS 浅/深双主题与智能双模式存储**：
  - 支持跟随系统 / 浅色 / 深色主题与原生标题栏明暗联动，侧边栏支持折叠（`Ctrl+B` / `Ctrl+\`）并持久化记忆。
  - **独立单文件模式（默认）**：双击单个 `SCUT-Transcript-Desk.exe` 即可运行，配置与缓存存于 `%LOCALAPPDATA%\SCUT-Transcript-Desk\`。
  - **绿色便携模式**：在 `.exe` 同级目录放置 `config.json`（可参考 [config.example.json](config.example.json)）或空文件 `portable.flag`，所有配置、模型工具、登录缓存与导出结果均保存在同级目录内。

## 快速开始

1. 前往本仓库右侧 **[Releases](https://github.com/Tianyvli/SCUT-Transcript-Desk/releases)** 下载最新版 `SCUT-Transcript-Desk.exe`（Windows 10 / 11，系统自带 WebView2 即可直接运行）。
2. 双击运行后点击左下角 **“登录百步梯学堂”**（或直接点击 **“一键增量同步”** 自动拉起登录窗）。
3. 导出归档结构：
   - 语音转写：`exports/<课程名>/YYYY-MM-DD_<课程名>_sub-<课次ID>.txt`（UTF-8 with BOM 编码，基于内容 SHA-256 自动跳过未变化课次）
   - 课堂 PPT：`exports/<课程名>/ppt/YYYY-MM-DD_<课程名>_sub-<课次ID>.pdf`

## 本地开发与编译

环境要求：Node.js 20+、Rust 工具链、Visual Studio C++ Build Tools（Windows）。

```powershell
# 安装前端依赖
npm install

# 启动开发模式
npm run tauri:dev

# 运行 Rust 单元测试
cargo test --manifest-path src-tauri/Cargo.toml

# 编译绿色便携单文件 exe（产物位于 src-tauri/target/release/SCUT-Transcript-Desk.exe）
npm run tauri:build
```

## 隐私与说明

- 本工具仅在本地调用百步梯学堂官方课表、转写与 PPT 抓拍接口，**不保存或明文记录账号密码**；仅在用户主动点击「AI 语音转写」或「抽帧 PPT」时临时拉取对应课次媒体流，并在识别/抽帧完成后立即清理临时目录。
- 所有登录 Cookie 仅存于本机 WebView2 隔离缓存目录，退出登录或切换账号时会彻底清理浏览器会话数据。
- 若启用云端 ASR API，音频切片仅发送至用户自行配置的兼容 OpenAI 接口服务商，本机 `config.json` 与 `state/` 已在 `.gitignore` 中默认排除。
