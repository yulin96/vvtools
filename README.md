# VVTools

VVTools 是一款面向公开用户的跨平台桌面文件批处理工具，支持视频、图片、音频、PDF、字体处理和批量重命名，以及任务队列、取消与重试、失败日志和输出目录管理。

项目代码公开托管于 [GitHub](https://github.com/yulin96/vvtools)，可从
[Releases](https://github.com/yulin96/vvtools/releases) 下载已发布版本。

## 技术栈

- Tauri v2（Rust） + Vue 3 + TypeScript + Vite
- Tailwind CSS v4 + shadcn-vue 风格组件 + Lucide 图标
- FFmpeg / FFprobe（视频、雪碧图、音频）
- Rust 原生图像处理引擎（`image` / `fast_image_resize` / `oxideav-webp` / `ravif` / `quantette` / `img-parts`）
- Rust 原生 PDF 渲染与写入引擎（`hayro` / `pdf-writer`）+ qpdf（无损压缩、合并与拆分）
- Rust 原生字体引擎（Fontations `read-fonts` / `write-fonts` / `skrifa` / `skeravar` + `oxifont-webfont` / `ttf2woff2`）

## 常用操作

- 图片工作区按 Cmd+V 或 Ctrl+V 添加剪贴板图片，处理完成后可复制图片或滑动对比。选择“原文件旁”时，粘贴图片的成品保存到设置中指定的文件夹，临时原图在退出时清理。若直接覆盖了原图，只能查看成品。
- “限制长边”只缩小大图。HEIC 和 HEIF 选择“原格式”时转为 JPEG，AVIF 保持 AVIF。macOS 优先使用系统解码器，其他平台使用内置 FFmpeg。
- 点击“保存预设”新建、更新或删除图片方案。快捷动作可从预设复制参数，之后两者独立修改。
- PDF 合并和图片合 PDF 可拖动手柄或用上下方向键排序。逐页拆分会生成文件夹。提取或删除页面可填写 `1,3-5`，每个输入文件分别生成一份 PDF。
- 视频选择 GIF、动态 WebP 或无损裁剪后按秒填写时间，结束时间填 0 表示到片尾。动图不含声音。无损裁剪保留原音视频编码，起点受关键帧位置影响。

## 开发

```bash
pnpm install
pnpm stage:media
pnpm dev
```

首次开发或媒体工具版本变化后，运行 `pnpm stage:media` 准备 FFmpeg、FFprobe 和 qpdf。后续启动只需 `pnpm dev`。

## 系统入口与快捷动作

在「设置 → 系统入口与快捷动作」中启用文件右键入口，并管理动作名称、顺序和独立图片参数。快捷处理复用应用任务队列，保留原文件；同名输出可自动改名或跳过。

- 应用菜单提供「文件 → 添加文件 / 快捷处理」、工作区切换和设置入口，支持 Cmd/Ctrl+O 添加文件、Cmd/Ctrl+, 打开设置、Cmd/Ctrl+1–7 切换工作区。macOS 使用屏幕左上角的应用菜单，Windows 可按 Alt 显示窗口菜单；两个平台均不创建托盘或状态栏图标。
- Finder 快速操作安装后，如未出现，可在「键盘 → 键盘快捷键 → 服务」中启用。卸载 macOS 应用前关闭 Finder 快速操作，以移除已安装的工作流。
- Windows 文件右键使用经典菜单，Windows 11 从「显示更多选项」进入；后台快捷任务可发送完成通知，重新打开应用可查看当前批次。
- 文件右键需要安装版；开发模式不注册系统入口。Windows 打包前的 `pnpm stage:desktop` 需要 Visual Studio C++ Build Tools，原生发布工作流会执行这一步。

## 图标维护

运行 `pnpm icons` 从 `build/logo-source.png` 和 `build/logo-source-dark.png` 生成程序的浅色、深色图标，从 `build/logo-mark-source.png` 生成应用内透明图标，也可通过三个位置参数分别指定对应源文件。源文件是至少 1024 × 1024 的正方形图像；程序图标带完整底色，脚本统一处理圆角，并分别添加 macOS 和 Windows 的透明留白，避免重复套底框或重复缩小。内容图标必须有透明背景，导出时裁去外围空白并保留透明通道。

Windows 使用包含 16、20、24、32、40、48、64、96、128、256 px 的 ICO；macOS 使用包含 16–1024 px 普通与 Retina 图像的 ICNS，ICNS 需在 macOS 上生成，运行中的 Dock 使用 1024 px PNG 保留高分辨率。界面侧栏使用独立的 256 px 图标，避免系统图标的外部留白使其显示过小。

侧栏和关于面板统一使用透明图标。运行中的 Dock / 窗口图标使用现有主题设置；选择“跟随系统”时自动切换。安装包、Finder 和桌面快捷方式仍使用固定的浅色程序图标，ICNS / ICO 本身不负责动态主题切换。

## 使用 Homebrew 安装

添加本仓库作为自定义 Tap，然后安装 VVTools：

```bash
brew tap yulin96/vvtools https://github.com/yulin96/vvtools.git
brew install --cask yulin96/vvtools/vvtools
```

Cask 仅支持 Apple Silicon，跟随最新 GitHub Release，并清除已安装
应用的 quarantine 隔离属性。升级时执行：

```bash
brew update
brew upgrade --cask yulin96/vvtools/vvtools
```

也可以直接执行普通的 `brew upgrade`，VVTools 会随其他软件一起升级。

普通卸载会保留本地配置；仅在需要一并清除配置时使用 `--zap`：

```bash
brew uninstall --cask yulin96/vvtools/vvtools
brew uninstall --cask --zap yulin96/vvtools/vvtools
```

## 验证

```bash
pnpm lint
pnpm typecheck
pnpm test
pnpm test:rust
```

## 打包

打包前会准备并校验当前平台固定版本的 FFmpeg 9.0.2、FFprobe 和原生 qpdf 12.4.2；图片、PDF 渲染和字体处理均已内置为原生 Rust 引擎，无需再打包 Node.js、PDFium WASM 或 Pyodide。因此 Windows、macOS 和 Linux 安装包应分别在对应目标平台及架构的构建环境中生成和验证。

```bash
pnpm build
```

正式分发前请阅读 [THIRD_PARTY_NOTICES.md](./THIRD_PARTY_NOTICES.md)，并确认 FFmpeg 静态构建及 libx264 的许可证要求。

## 版本发布与自动更新

向 `main` 推送 `v*` 标签后，[`.github/workflows/release.yml`](./.github/workflows/release.yml)
会分别构建 macOS ARM64、Windows x64 和 Linux x64 安装包，随后创建
GitHub Release。签名发布的 macOS ARM64、Windows NSIS 和 Linux AppImage 支持应用内自动下载、验签并重启安装。
Linux deb 和未配置公钥的版本引导用户手动安装。

首次发布或依赖更新后，可在 Actions 的 Build and Release 中选择 `main` 手动运行一次。
此模式仅执行检查、预热 Rust 依赖及媒体包缓存，不签名、不发布。后续标签可复用
`main` 上的缓存。即使没有预热，标签发布也会正常执行。

日常开发把用户可见的功能、界面、行为、兼容性或缺陷修复写入
[`release-notes.md`](./release-notes.md) 顶部的 `未发布` 章节。发布时执行：

```bash
pnpm release:patch
pnpm release:minor
pnpm release:major
pnpm release 0.1.0
```

该命令要求工作区干净、本地 `main` 与 `origin/main` 一致；它会更新版本号、归档当前更新
日志、运行 typecheck/lint/test、提交、创建带注释的标签，并原子推送分支和标签。Action
只把目标版本的日志写入应用、更新元数据和 GitHub Release，不会发布完整历史。

### GitHub 更新配置

在 GitHub Actions 的 Variables 中设置 `TAURI_UPDATER_PUBLIC_KEY`（公钥文件内容），
在 Secrets 中设置 `TAURI_SIGNING_PRIVATE_KEY`（私钥文件内容）和 `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`（密码）。
密钥由 `pnpm exec tauri signer generate` 生成。请在仓库外分别备份私钥与密码，后续版本沿用同一密钥对。
已安装客户端只信任打包时内置的公钥。

CI 为 macOS ARM64、Windows 和 Linux 注入公钥并生成签名。发布前会校验三个平台的更新包和签名，
通过后生成 `latest.json`。公私钥均未设置时仅发布手动下载包。默认本地配置的公钥留空。
Electron 旧版使用 YAML 更新清单，当前流程未生成该清单，需手动安装首个 Tauri 版本。

macOS 当前使用 Ad-hoc 签名，不等同于 Apple Developer ID 签名和公证；直接下载 DMG 时 Gatekeeper 仍可能提示
风险。Homebrew Cask 安装会自动清除自身安装应用的 quarantine 属性，手动安装可执行：

```bash
sudo xattr -r -d com.apple.quarantine /Applications/VVTools.app
```

正式对外分发前仍建议配置 macOS Developer ID 签名与公证、Windows 代码签名。

Homebrew Cask 使用明确版本、对应版本的 ARM64 DMG 地址和 SHA-256 校验值，普通
`brew upgrade` 即可升级，无需 `--greedy-latest`。每次发布时，Action 会从实际安装包计算
校验值，在 GitHub Release 发布成功后自动将更新后的 `Casks/vvtools.rb` 提交到 `main`，
无需手动修改配方或更新脚本。发布完成后，本地开发前先拉取该自动提交。

发布流程保留 `vvtools-latest-arm64.dmg`，兼容仍使用旧配方的 Apple Silicon 用户。
