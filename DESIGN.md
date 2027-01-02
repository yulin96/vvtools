---
name: VVTools
description: 参考 Precision Floating Desk 语言的跨平台桌面媒体批处理工作台（macOS Vibrancy / Windows 11 Mica）
colors:
  primary: '#5548d9'
  primary-dark: '#6c60ec'
  signal-dark: '#887ef8'
  accent-lime: '#c8f05d'
  canvas: '#edf0f5'
  workspace: '#ffffff'
  surface: '#f5f7fa'
  foreground: '#121926'
  muted: '#eef2f7'
  muted-foreground: '#607086'
  border: '#e2e8f0'
  dark-canvas: '#0c1017'
  dark-workspace: '#131a25'
  dark-surface: '#182130'
  dark-elevated: '#1d2738'
  dark-foreground: '#edf2f8'
  dark-border: '#243043'
  mac-window-close: '#ff5f57'
  mac-window-minimize: '#febc2e'
  mac-window-maximize: '#28c840'
  windows-window-close-hover: '#e81123'
  windows-window-close-active: '#c50f1f'
typography:
  display:
    fontFamily: "'Inter', -apple-system, BlinkMacSystemFont, 'SF Pro Text', 'Segoe UI Variable Text', 'Segoe UI', 'PingFang SC', 'Microsoft YaHei UI', sans-serif"
    fontSize: '15px'
    fontWeight: 600
    lineHeight: 1.45
  headline:
    fontFamily: "'Inter', -apple-system, BlinkMacSystemFont, 'SF Pro Text', 'Segoe UI Variable Text', 'Segoe UI', 'PingFang SC', 'Microsoft YaHei UI', sans-serif"
    fontSize: '13.5px'
    fontWeight: 650
    lineHeight: 1.4
  body:
    fontFamily: "'Inter', -apple-system, BlinkMacSystemFont, 'SF Pro Text', 'Segoe UI Variable Text', 'Segoe UI', 'PingFang SC', 'Microsoft YaHei UI', sans-serif"
    fontSize: '13px'
    fontWeight: 450
    lineHeight: 1.45
  label:
    fontFamily: "'Inter', -apple-system, BlinkMacSystemFont, 'SF Pro Text', 'Segoe UI Variable Text', 'Segoe UI', 'PingFang SC', 'Microsoft YaHei UI', sans-serif"
    fontSize: '12px'
    fontWeight: 600
    lineHeight: 1.35
  caption:
    fontFamily: "'Inter', -apple-system, BlinkMacSystemFont, 'SF Pro Text', 'Segoe UI Variable Text', 'Segoe UI', 'PingFang SC', 'Microsoft YaHei UI', sans-serif"
    fontSize: '11.5px'
    fontWeight: 500
    lineHeight: 1.4
  micro:
    fontFamily: "'Inter', -apple-system, BlinkMacSystemFont, 'SF Pro Text', 'Segoe UI Variable Text', 'Segoe UI', 'PingFang SC', 'Microsoft YaHei UI', sans-serif"
    fontSize: '10.5px'
    fontWeight: 400
    lineHeight: 1.4
  mono:
    fontFamily: "'SF Mono', 'JetBrains Mono', 'Cascadia Code', ui-monospace, 'SFMono-Regular', Consolas, monospace"
    fontSize: '11.5px'
    fontWeight: 400
    lineHeight: 1.4
rounded:
  xs: '5px'
  sm: '6px'
  nav: '7px'
  md: '8px'
  lg: '10px'
  sheet: '12px'
  pill: '999px'
spacing:
  xs: '4px'
  sm: '8px'
  md: '14px'
  lg: '20px'
  xl: '28px'
components:
  button-primary:
    backgroundColor: '{colors.primary}'
    textColor: '#ffffff'
    rounded: '{rounded.md}'
    height: '32px / 34px'
    padding: '0 12px'
  button-secondary:
    backgroundColor: '{colors.workspace}'
    textColor: '{colors.foreground}'
    rounded: '{rounded.md}'
    height: '32px / 34px'
    padding: '0 12px'
  floating-sheet:
    backgroundColor: '{colors.workspace}'
    textColor: '{colors.foreground}'
    rounded: '{rounded.sheet}'
---

# Design System: VVTools

## Overview

**Creative North Star: “Precision Floating Desk”**

VVTools 面向桌面端媒体批处理工作流，在 macOS 与 Windows 上提供统一、克制且具备原生通透空间感的界面体验。底层窗口启用原生透明材质（macOS `UnderWindowBackground` Vibrancy / Windows 11 `Mica`），承载一体化 52px 顶栏、透底可折叠左侧导航与单层 `12px` 圆角悬浮主工作台；右侧任务进度抽屉、`⌘K` 命令面板、「更多设置」检视浮层、主题切换气泡与轻提示统一采用通透磨砂悬浮层（`backdrop-filter: blur(24px) saturate(170%)`）。

## Colors

中性体系采用冷钢蓝灰（Cool Steel Slate），主强调色采用冷调靛紫（Cool Indigo-Violet），严格控制强调色占比：

- **Cool Indigo-Violet**：浅色 `#5548d9` / 深色 `#6c60ec`（深色图标与进度信号 `#887ef8`），双主题均满足 WCAG 2.1 AA。
- **Canvas**：浅色 `#edf0f5`（原生材质态 `rgba(237, 240, 245, 0.72)`）/ 深色 `#0c1017`（原生材质态 `rgba(12, 16, 23, 0.74)`）。
- **Floating Sheet**：浅色 `#ffffff` / 深色 `#131a25`，单层悬浮于外壳之上，内部不再套叠灰底卡片框。
- **Floating Frosted Surfaces**：浅色 `rgba(255, 255, 255, 0.94)` / 深色 `rgba(21, 29, 42, 0.88)`，配顶部微高光内描边与双层柔和阴影。

## Native Window Chrome

- **macOS**：`transparent(true)` + `TitleBarStyle::Overlay` + `traffic_light_position(16, 28)` + `Effect::UnderWindowBackground`（随窗口失焦自动退灰），52px 顶栏左侧预留 86px 与原生交通灯精准垂直居中齐平（中心 `26pt`）。
- **Windows**：`decorations(false)` + `transparent(true)` + `Effect::Mica`，非最大化时绘制 1px 窗口内描边，右上角 46px 宽 Fluent 窗口控制贴合顶右边缘（0px 间隙），关闭悬停 `#e81123` / 按下 `#c50f1f`。

## Layout & Floating Panels

- **52px 一体化顶栏**：左侧承载品牌、版本胶囊、侧栏折叠按钮、页面名称与覆盖模式提示；右侧承载 `⌘K` 快捷命令入口、可点击的全局「任务进度」抽屉按钮（含实时计数徽章）与外观主题快切气泡。
- **透底导航栏**：展开 196px / 折叠 58px，直接落于原生材质外壳上，当前项使用克制半透明靛紫高亮，折叠后通过 `AppTooltip` 即时提示名称。
- **单层纯净工作台**：顶部参数控制区与底部任务表/空状态直接平铺于 12px 悬浮主画布内，仅以 1px 细分隔线分层；空状态无常驻大虚线框，仅在拖入文件时亮起柔和虚线框与光标点阵；参数区通过 `@container config-panel` 响应自身宽度。
- **磨砂悬浮层体系**：右侧 `420px` 全局任务进度面板（`TaskDrawer`）、`⌘K / Ctrl+K` 命令面板（`CommandPalette`）、「更多设置」锚定浮层、模态弹窗与右上角操作成功 Toast 统一采用磨砂玻璃材质、键盘 Esc 关闭与 `prefers-reduced-motion` 适配。
