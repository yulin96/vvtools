---
name: VVTools
description: 现代悬浮工作台风格的跨平台桌面媒体批处理工具（macOS / Windows / Linux）
colors:
  primary: '#5b4be0'
  primary-dark: '#6c5ce7'
  accent-lime: '#c8f05d'
  shell: '#ebedf4'
  workspace: '#ffffff'
  surface: '#f6f7fb'
  sidebar: '#ebedf4'
  sidebar-active: '#ffffff'
  foreground: '#151722'
  muted: '#eef0f6'
  muted-foreground: '#61677d'
  sidebar-muted: '#5a6076'
  border: '#e2e5ef'
  dark-shell: '#0c0d12'
  dark-workspace: '#14161f'
  dark-surface: '#1a1d28'
  dark-elevated: '#232736'
  dark-foreground: '#f0f2f8'
  dark-border: 'rgba(255, 255, 255, 0.09)'
  mac-window-close: '#ff5f57'
  mac-window-minimize: '#febc2e'
  mac-window-maximize: '#28c840'
  windows-window-close-hover: '#c42b1c'
  windows-window-close-active: '#b02416'
typography:
  display:
    fontFamily: "-apple-system, BlinkMacSystemFont, 'SF Pro Text', 'Segoe UI Variable Text', 'Segoe UI', 'PingFang SC', 'Microsoft YaHei UI', 'Microsoft YaHei', system-ui, sans-serif"
    fontSize: '16px'
    fontWeight: 600
    lineHeight: 1.5
  headline:
    fontFamily: "-apple-system, BlinkMacSystemFont, 'SF Pro Text', 'Segoe UI Variable Text', 'Segoe UI', 'PingFang SC', 'Microsoft YaHei UI', 'Microsoft YaHei', system-ui, sans-serif"
    fontSize: '15px'
    fontWeight: 600
    lineHeight: 1.4
  body:
    fontFamily: "-apple-system, BlinkMacSystemFont, 'SF Pro Text', 'Segoe UI Variable Text', 'Segoe UI', 'PingFang SC', 'Microsoft YaHei UI', 'Microsoft YaHei', system-ui, sans-serif"
    fontSize: '13px'
    fontWeight: 400
    lineHeight: 1.5
  label:
    fontFamily: "-apple-system, BlinkMacSystemFont, 'SF Pro Text', 'Segoe UI Variable Text', 'Segoe UI', 'PingFang SC', 'Microsoft YaHei UI', 'Microsoft YaHei', system-ui, sans-serif"
    fontSize: '12px'
    fontWeight: 600
    lineHeight: 1.35
  title:
    fontFamily: "-apple-system, BlinkMacSystemFont, 'SF Pro Text', 'Segoe UI Variable Text', 'Segoe UI', 'PingFang SC', 'Microsoft YaHei UI', 'Microsoft YaHei', system-ui, sans-serif"
    fontSize: '14px'
    fontWeight: 600
    lineHeight: 1.4
  caption:
    fontFamily: "-apple-system, BlinkMacSystemFont, 'SF Pro Text', 'Segoe UI Variable Text', 'Segoe UI', 'PingFang SC', 'Microsoft YaHei UI', 'Microsoft YaHei', system-ui, sans-serif"
    fontSize: '11.5px'
    fontWeight: 500
    lineHeight: 1.4
  micro:
    fontFamily: "-apple-system, BlinkMacSystemFont, 'SF Pro Text', 'Segoe UI Variable Text', 'Segoe UI', 'PingFang SC', 'Microsoft YaHei UI', 'Microsoft YaHei', system-ui, sans-serif"
    fontSize: '10.5px'
    fontWeight: 400
    lineHeight: 1.4
  mono:
    fontFamily: 'ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace'
    fontSize: '11.5px'
    fontWeight: 400
    lineHeight: 1.4
rounded:
  xxs: '6px'
  xs: '7px'
  sm: '8px'
  control: '9px'
  soft: '10px'
  medium: '12px'
  surface: '14px'
  feature: '16px'
  pill: '999px'
spacing:
  xs: '4px'
  sm: '8px'
  md: '16px'
  lg: '20px'
  xl: '24px'
components:
  button-primary:
    backgroundColor: '{colors.primary}'
    textColor: '#ffffff'
    rounded: '{rounded.control}'
    height: '34px / 36px'
    padding: '0 12px'
  surface-panel:
    backgroundColor: '{colors.surface}'
    textColor: '{colors.foreground}'
    rounded: '{rounded.medium}'
    padding: '12px 16px'
  input:
    backgroundColor: '{colors.workspace}'
    textColor: '{colors.foreground}'
    rounded: '{rounded.control}'
    height: '34px / 36px'
    padding: '0 10px'
---

# Design System: VVTools

## Overview

**Creative North Star: “The Floating Media Desk”**

VVTools 是一张精密、安静且具有空间景深的现代桌面媒体工作台。应用外壳采用低饱和冷灰基底（浅色瓷灰 / 深色曜石黑），左侧轻量导航栏直接落于外壳之上，当前导航以悬浮胶囊卡片浮起；右侧主内容区作为独立的圆角悬浮工作台卡片呈现。工作区顶部以微凹控制面板承载高频参数与操作，「更多设置」使用半透明毛玻璃悬浮检视浮层，让任务表与拖放画布始终拥有开阔、稳定的焦点。

主题提供跟随系统、浅色和深色三种模式，并通过 `<meta name="color-scheme" content="light dark">` 与 `:root` 同步原生系统 UI（滚动条、选区、表单）。深色模式以多层石墨灰阶与顶部微弱内高光建立清晰景深，而非浅色简单反相。

**Key Characteristics:**

- 低饱和外壳基底 + 圆角悬浮主工作台（Floating Workspace Stage）
- 凹槽滑轨 + 悬浮滑块的分段控件与悬浮导航选中态
- 半透明毛玻璃「更多设置」悬浮浮层与聚焦弹窗
- 双端一致设计语言叠加 macOS 交通灯安全区 / Windows 贴边窗口控制

## Colors

系统采用冷润中性灰阶加收敛的紫靛主色；语义状态拥有独立背景、边框与文字色，不借用品牌色表达成功、警告或失败。

### Primary

- **Refined Iris-Violet** (`#5b4be0` / dark `#6c5ce7`)：主按钮、焦点环、活动开关与处理进度；白字小号文本在双主题均满足 WCAG 2.1 AA（≥ 4.9:1 / 5.7:1）。
- **Live Lime** (`#c8f05d`)：保留为特殊活动信号色，不用于静态导航或正文。

### Neutral & Layers

- **Porcelain Shell** (`#ebedf4`) / **Obsidian Shell** (`#0c0d12`)：最底层桌面外壳与侧栏基底。
- **Floating Stage** (`#ffffff`) / **Graphite Stage** (`#14161f`)：右侧主悬浮工作台。
- **Control Deck / Recessed Well** (`#f6f7fb` / `#1a1d28`)：顶部参数控制面板、表头与设置分组表面。
- **Elevated Control** (`#ffffff` / `#232736`)：输入框、分段滑块、悬浮浮层与弹窗表面。
- **Ink & Secondary** (`#151722`, `#61677d` / `#f0f2f8`, `#8f96ad`)：所有正文与辅助文案满足 AA 对比度。

### Native Window Chrome

- macOS 保留系统原生红/黄/绿交通灯，左侧栏顶部预留 40px 安全拖拽区，折叠宽 78px 以平衡交通灯居中。
- Windows 无边框模式在非最大化时绘制 1px 窗口内描边，顶栏高 44px 与左侧品牌栏齐平，右上角 46px 宽原生比例窗口控制（最小化 / 最大化还原 / 关闭 `#c42b1c` 悬停）贴合窗口顶右边缘，满足 Fitts 定律。

## Typography

采用系统原生跨平台无衬线字体栈（macOS SF Pro + PingFang SC，Windows Segoe UI Variable + Microsoft YaHei UI），所有数量、体积、百分比、分辨率与时间戳强制启用 `tabular-nums` 等宽数字；文件路径与错误日志使用等宽字体并保持可选中复制。

## Layout & Elevation

- **外壳与悬浮工作台**：左侧导航展开宽 214px、折叠宽 68px（macOS 78px）；右侧顶部栏高 48px（Windows 44px），承载页面图标徽章、页面名称、覆盖模式警示胶囊及任务状态胶囊；下方 `.app-stage` 以 10px 外边距、14px 圆角、细边框与定向软阴影浮于外壳之上。
- **顶部控制面板与容器响应**：`.video-config-panel` 使用 `12px` 圆角和微凹表面，内部使用 `@container config-panel` 响应自身宽度（< 1080px 自动隐藏配置摘要避免残缺截断，< 840px 切换两列参数），在 1040×680 最小窗口与折叠侧栏下依旧保持单行高效布局。
- **悬浮检视浮层与弹窗**：「更多设置」通过 Portal 脱离文档流，宽 412px、14px 圆角、`backdrop-filter: blur(20px) saturate(160%)` 与多层次悬浮投影，展开收起不挤动文件列表，支持外部点击与 Esc 关闭；模态弹窗配合背景柔化遮罩呈现。
- **任务表与拖放画布**：空状态采用虚线边界与居中柔和光晕的拖放画布；有任务时直接呈现带粘性半透明表头的 12px 圆角虚拟滚动列表，不套叠外层卡片；批量重命名表优化列宽至 920px 基准，在 1280px 默认窗口无横向滚动条即可查看全部列。

## Controls & Motion

- 顶部工具栏内所有控件（分段切换、下拉选择、次按钮、「更多设置」、输出位置与主按钮）统一 `34px` 高度，基线对齐。
- 原生 `<select>` 统一隐藏系统默认箭头并绘制主题自适应矢量箭头，保证 macOS WKWebView 与 Windows WebView2 视觉一致。
- 交互动效收敛在 `140–320ms`，使用平滑缓出曲线，完整遵循 `prefers-reduced-motion: reduce`。

## Do's and Don'ts

- **Do** 保持壳层 → 悬浮工作台 → 控制面板 → 悬浮控件的清晰空间景深。
- **Do** 用颜色、图标与明确动词共同表达任务与系统状态。
- **Don't** 使用大面积霓虹渐变、无意义装饰指标卡片或嵌套多边框。
- **Don't** 用作者 CSS 破坏原生悬浮滚动条体验或阻断日志/路径文本复制。
