# SCUT 课次转写台（SCUT-Transcript-Desk）

基于 **Tauri v2 + Rust + React** 打造的华南理工大学百步梯学堂课程语音转写桌面工具，采用 Apple macOS（HIG）风格设计，编译产物为 **~6 MB 纯绿色便携单文件 `.exe`**，无需安装 Node.js 或任何第三方运行时。

## 主要特性

- **内嵌官方登录闭环**：内置 WebView2 登录窗直连百步梯学堂与华工统一身份认证，完整兼容学号密码、企业微信/微信扫码与验证码；**不保存账号密码**，支持会话过期静默续期尝试、认证完成后自动关闭登录窗并续跑任务，以及一键彻底切换/退出账号。
- **并发扫描与课程库二级目录**：Rust 异步并发扫描课表与语音转写，左侧课程二级目录直观展示各科 `已导出 / 总数` 进度；精准区分 **`已导出` / `待导出` / `暂无转写` / `文件缺失`** 四态，支持一键增量同步、勾选批量补导与单节重试。
- **仿 Apple Notes 讲义阅读器**：一级课程栏 + 二级课次文档栏 + 专注阅读模式，内置**智能去重整理视图**（折叠 ASR 流中同时间戳的重叠半句）、正文关键词高亮检索、一键复制去时间戳纯文本（方便直接整理笔记或交给 AI 总结）、导出 Markdown 以及在资源管理器中定位文件。
- **Apple macOS 浅/深双主题**：支持跟随系统、浅色与深色三种外观，原生 Windows 标题栏明暗同步联动，侧边栏支持折叠为极简图标栏（`Ctrl+B` / `Ctrl+\`）并持久化记忆。
- **智能双模式存储**：
  - **独立单文件模式（默认）**：直接双击单个 `SCUT-Transcript-Desk.exe` 运行，配置、登录态缓存与清单存放在 `%LOCALAPPDATA%\SCUT-Transcript-Desk\`，不弄乱桌面；默认导出至 `文档\SCUT课次转写`，可在界面随时更改。
  - **绿色便携模式**：在 `.exe` 同级目录放置 `config.json`（可参考 [config.example.json](config.example.json)）或新建空文件 `portable.flag`，所有配置、登录缓存与导出清单均读写同级目录，方便 U 盘或整文件夹迁移。

## 快速开始

1. 前往本仓库右侧 **[Releases](https://github.com/Tianyvli/SCUT-Transcript-Desk/releases)** 下载最新版 `SCUT-Transcript-Desk.exe`（Windows 10 / 11，系统自带 WebView2 即可直接运行）。
2. 双击运行后点击左下角 **“登录百步梯学堂”**（或直接点击 **“一键增量同步”** 自动拉起登录窗）。
3. 导出文件默认按 `课程名/YYYY-MM-DD_课程名_sub-课次ID.txt` 归档（UTF-8 with BOM 编码，兼容 Windows 记事本），并基于内容 SHA-256 哈希自动跳过未变化课次。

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

- 本工具仅在本地调用百步梯学堂已有的课表与语音转写查询接口，**不下载视频、不上传本地数据、不保存或明文记录账号密码**。
- 所有登录 Cookie 仅存于本机 WebView2 隔离缓存目录，退出登录或切换账号时会彻底清理浏览器会话数据。
