<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, provide, ref, watch } from 'vue'
import { TooltipProvider } from 'reka-ui'
import {
  AlertCircle,
  Check,
  CircleCheck,
  Copy,
  Download,
  ListTodo,
  Minus,
  Monitor,
  Moon,
  PanelLeftClose,
  PanelLeftOpen,
  Search,
  Settings,
  Square,
  Sun,
  X
} from '@lucide/vue'
import {
  ImageWorkspaceIcon,
  VideoWorkspaceIcon,
  SpriteWorkspaceIcon,
  AudioWorkspaceIcon,
  PdfWorkspaceIcon,
  FontWorkspaceIcon,
  RenameWorkspaceIcon
} from './lib/workspace-icons'
import { useRoute, useRouter } from 'vue-router'
import { useAppStore } from './stores/app'
import { TASK_KINDS, type DesktopNavigation, type TaskKind } from '../../shared/types'
import appIcon from '../../../resources/logo.png'
import AppTooltip from './components/ui/AppTooltip.vue'
import Button from './components/ui/Button.vue'
import CommandPalette from './components/CommandPalette.vue'
import Modal from './components/ui/Modal.vue'
import SourceOverwriteWarning from './components/SourceOverwriteWarning.vue'
import TaskDrawer from './components/TaskDrawer.vue'
import { themeModeKey, type ThemeMode } from './lib/theme'
import {
  detectMediaWorkspacePath,
  queueRoutedDrop,
  workspaceAcceptsDrop,
  type MediaWorkspacePath
} from './lib/media-drop'
import {
  closeMainWindow,
  isMainWindowMaximized,
  isTauriRuntime,
  minimizeMainWindow,
  onMainWindowResized,
  toggleMaximizeMainWindow
} from './lib/tauri-api'
import { installTauriDragDropBridge, setGlobalDropRouter } from './lib/workspace-drop'
import { dispatchStartProcessing } from './composables/useStartShortcut'

const store = useAppStore()
const route = useRoute()
const router = useRouter()
let unsubscribeDesktop: (() => void) | null = null
let unsubscribeDragDrop: (() => void) | null = null
let unsubscribeResized: (() => void) | null = null
let desktopNavigationSerial: Promise<void> = Promise.resolve()
const handledDesktopNavigationIds = new Set<string>()
const windowMaximized = ref(false)
const taskDrawerOpen = ref(false)
const commandPaletteOpen = ref(false)
const themeMenuOpen = ref(false)
const themeMenuRoot = ref<HTMLElement | null>(null)

async function receiveDesktopNavigation(request: DesktopNavigation): Promise<void> {
  if (!store.settings) return
  if (handledDesktopNavigationIds.has(request.id)) return
  handledDesktopNavigationIds.add(request.id)
  if (request.path !== '/settings' && request.paths?.length && !request.preserveBatch)
    queueRoutedDrop(request.path, request.paths)
  await router.push({
    path: request.path,
    ...(request.path === '/settings' && request.section ? { hash: '#' + request.section } : {})
  })
  if (request.path === '/settings' && request.section) {
    await nextTick()
    document.getElementById(request.section)?.scrollIntoView({ block: 'start' })
  }
  if (request.preserveBatch || !request.paths?.length) store.stageDesktopFiles(request)
  else if (request.notice) store.reportError(request.notice)
  await window.api.acknowledgeDesktopNavigation(request.id)
}

const colorSchemeQuery = window.matchMedia('(prefers-color-scheme: dark)')
const storedTheme = localStorage.getItem('vvtools-theme')
const themeMode = ref<ThemeMode>(
  storedTheme === 'light' || storedTheme === 'dark' || storedTheme === 'system'
    ? storedTheme
    : 'system'
)
provide(themeModeKey, themeMode)
const systemIsDark = ref(colorSchemeQuery.matches)
const isDark = computed(() =>
  themeMode.value === 'system' ? systemIsDark.value : themeMode.value === 'dark'
)
const sidebarCollapsed = ref(localStorage.getItem('vvtools-sidebar-collapsed') === 'true')
const isMac = window.api.platform === 'darwin'
const isWindows = window.api.platform === 'win32'
const shortcutMod = isMac ? '⌘' : 'Ctrl+'
const commandShortcut = isMac ? '⌘K' : 'Ctrl K'
const releaseNotesOpen = ref(false)
const workspaceNavigation: Array<{
  to: string
  kind: TaskKind
  label: string
  icon: typeof ImageWorkspaceIcon
}> = [
  { to: '/image', kind: 'image', label: '图片处理', icon: ImageWorkspaceIcon },
  { to: '/video', kind: 'video', label: '视频处理', icon: VideoWorkspaceIcon },
  { to: '/sprite', kind: 'sprite', label: '视频雪碧图', icon: SpriteWorkspaceIcon },
  { to: '/audio', kind: 'audio', label: '音频处理', icon: AudioWorkspaceIcon },
  { to: '/pdf', kind: 'pdf', label: 'PDF 处理', icon: PdfWorkspaceIcon },
  { to: '/font', kind: 'font', label: '字体处理', icon: FontWorkspaceIcon }
]
const shortcutNavPaths = [
  '/image',
  '/video',
  '/sprite',
  '/audio',
  '/pdf',
  '/font',
  '/rename'
] as const
const kindDisplayLabel: Record<TaskKind, string> = {
  image: '图片处理',
  video: '视频处理',
  sprite: '视频雪碧图',
  audio: '音频处理',
  pdf: 'PDF 处理',
  font: '字体处理'
}
const utilityNavigation = [
  { to: '/rename', label: '批量重命名', icon: RenameWorkspaceIcon },
  { to: '/settings', label: '设置', icon: Settings }
]
const workspaceStatusByKind = computed(() => {
  const result = {} as Record<TaskKind, { active: number; failed: number }>
  for (const kind of TASK_KINDS) {
    const list = store.currentBatchTasks[kind]
    let active = 0
    let failed = 0
    for (const task of list) {
      if (task.status === 'pending' || task.status === 'processing') active += 1
      else if (task.status === 'failed') failed += 1
    }
    result[kind] = { active, failed }
  }
  return result
})
const themeItems: Array<{ value: ThemeMode; label: string; icon: typeof Monitor }> = [
  { value: 'system', label: '跟随系统', icon: Monitor },
  { value: 'light', label: '浅色模式', icon: Sun },
  { value: 'dark', label: '深色模式', icon: Moon }
]
const currentThemeIcon = computed(() => {
  if (themeMode.value === 'light') return Sun
  if (themeMode.value === 'dark') return Moon
  return Monitor
})
const currentPage = computed(
  () =>
    [...workspaceNavigation, ...utilityNavigation].find((item) => item.to === route.path) ??
    workspaceNavigation[0]
)
const hasUpdateBadge = computed(() =>
  ['available', 'downloading', 'downloaded'].includes(store.updateState.status)
)

watch(
  [themeMode, isDark],
  ([mode, dark]) => {
    document.documentElement.dataset.theme = dark ? 'dark' : 'light'
    document.documentElement.style.colorScheme = dark ? 'dark' : 'light'
    localStorage.setItem('vvtools-theme', mode)
    if (isMac || isWindows) void window.api.setWindowTheme(dark ? 'dark' : 'light')
    void window.api.setAppIconTheme(dark ? 'dark' : 'light').catch(store.reportError)
  },
  { immediate: true }
)

watch(sidebarCollapsed, (collapsed) => {
  localStorage.setItem('vvtools-sidebar-collapsed', String(collapsed))
})

const previousActiveByKind = Object.fromEntries(
  TASK_KINDS.map((kind) => [kind, 0])
) as Record<TaskKind, number>

watch(
  workspaceStatusByKind,
  (nextStatus) => {
    for (const kind of TASK_KINDS) {
      const prevActive = previousActiveByKind[kind]
      const currentActive = nextStatus[kind].active
      previousActiveByKind[kind] = currentActive
      if (prevActive > 0 && currentActive === 0) {
        const settled = store.currentBatchTasks[kind]
        if (!settled.length) continue
        const completed = settled.filter((task) => task.status === 'completed').length
        const failed = settled.filter((task) => task.status === 'failed').length
        const cancelled = settled.filter((task) => task.status === 'cancelled').length
        const label = kindDisplayLabel[kind]
        let message = `${label}已完成 ${completed} 项`
        if (failed > 0 && completed > 0) {
          message = `${label}已结束：${completed} 项完成，${failed} 项失败`
        } else if (failed > 0) {
          message = `${label}失败 ${failed} 项`
        } else if (cancelled > 0 && completed === 0) {
          message = `${label}已取消`
        }
        const targetPath = `/${kind}`
        store.notify(
          message,
          route.path !== targetPath ? { label: '查看', to: targetPath } : undefined
        )
      }
    }
  },
  { deep: true }
)

function runToastAction(): void {
  const target = store.toastAction?.to
  store.dismissToast()
  if (target) void router.push(target)
}

function handleSystemThemeChange(event: MediaQueryListEvent): void {
  systemIsDark.value = event.matches
}

function selectTheme(mode: ThemeMode): void {
  themeMode.value = mode
  themeMenuOpen.value = false
}

function handleDocumentPointerDown(event: PointerEvent): void {
  const target = event.target as Node | null
  if (themeMenuOpen.value && target && !themeMenuRoot.value?.contains(target)) {
    themeMenuOpen.value = false
  }
}

function handleGlobalKeydown(event: KeyboardEvent): void {
  if (event.isComposing) return
  if (event.key === 'Escape' && themeMenuOpen.value) {
    themeMenuOpen.value = false
    return
  }
  const hasMod = (isMac ? event.metaKey : event.ctrlKey) && !event.altKey && !event.shiftKey
  if (!hasMod) return

  const key = event.key.toLowerCase()
  if (key === 'k') {
    event.preventDefault()
    commandPaletteOpen.value = !commandPaletteOpen.value
    return
  }

  if (commandPaletteOpen.value || releaseNotesOpen.value || document.querySelector('[role="dialog"]')) {
    return
  }

  if (key >= '1' && key <= '7') {
    const target = shortcutNavPaths[Number(key) - 1]
    if (target) {
      event.preventDefault()
      void router.push(target)
    }
    return
  }

  if (key === ',') {
    event.preventDefault()
    void router.push('/settings')
    return
  }

  if (event.key === '\\') {
    event.preventDefault()
    sidebarCollapsed.value = !sidebarCollapsed.value
    return
  }

  if (key === 'j') {
    event.preventDefault()
    taskDrawerOpen.value = !taskDrawerOpen.value
    return
  }

  if (event.key === 'Enter') {
    event.preventDefault()
    dispatchStartProcessing()
  }
}

function hasDroppedFiles(event: DragEvent): boolean {
  return [...(event.dataTransfer?.types || [])].includes('Files')
}

function handleWorkspaceDragOver(event: DragEvent): void {
  if (!hasDroppedFiles(event)) return
  event.preventDefault()
  if (event.dataTransfer) event.dataTransfer.dropEffect = 'copy'
}

function routeDroppedPaths(paths: string[]): boolean {
  if (
    route.path === '/pdf' &&
    store.settings?.pdf.lastOptions.operation === 'images' &&
    workspaceAcceptsDrop('/image', paths)
  )
    return false
  if (workspaceAcceptsDrop(route.path as MediaWorkspacePath, paths)) return false
  const targetPath = detectMediaWorkspacePath(paths)
  if (!targetPath || targetPath === route.path) return false
  queueRoutedDrop(targetPath, paths)
  void router.push(targetPath)
  return true
}

function handleWorkspaceDrop(event: DragEvent): void {
  if (!hasDroppedFiles(event)) return
  const paths = [...(event.dataTransfer?.files || [])]
    .map((file) => window.api.getDroppedFilePath(file))
    .filter(Boolean)
  if (!paths.length || !routeDroppedPaths(paths)) return

  event.preventDefault()
  event.stopImmediatePropagation()
}

async function handleToggleMaximize(): Promise<void> {
  windowMaximized.value = await toggleMaximizeMainWindow()
}

window.addEventListener('dragover', handleWorkspaceDragOver, true)
window.addEventListener('drop', handleWorkspaceDrop, true)

onMounted(async () => {
  document.documentElement.dataset.nativeBackdrop =
    isTauriRuntime() && (isMac || isWindows) ? 'true' : 'false'
  document.addEventListener('pointerdown', handleDocumentPointerDown)
  window.addEventListener('keydown', handleGlobalKeydown)
  colorSchemeQuery.addEventListener('change', handleSystemThemeChange)
  setGlobalDropRouter(routeDroppedPaths)
  unsubscribeDragDrop = installTauriDragDropBridge()
  if (isWindows) {
    windowMaximized.value = await isMainWindowMaximized()
    unsubscribeResized = onMainWindowResized(() => {
      void isMainWindowMaximized().then((value) => {
        windowMaximized.value = value
      })
    })
  }
  const initialized = store.initialize()
  unsubscribeDesktop = window.api.onDesktopNavigation((request) => {
    desktopNavigationSerial = desktopNavigationSerial
      .then(async () => {
        await initialized
        await receiveDesktopNavigation(request)
      })
      .catch(store.reportError)
  })
  await initialized
  try {
    const request = await window.api.getDesktopNavigation()
    if (request)
      desktopNavigationSerial = desktopNavigationSerial
        .then(() => receiveDesktopNavigation(request))
        .catch(store.reportError)
  } catch (error) {
    store.reportError(error)
  }
})

onBeforeUnmount(() => {
  document.removeEventListener('pointerdown', handleDocumentPointerDown)
  window.removeEventListener('keydown', handleGlobalKeydown)
  window.removeEventListener('dragover', handleWorkspaceDragOver, true)
  window.removeEventListener('drop', handleWorkspaceDrop, true)
  colorSchemeQuery.removeEventListener('change', handleSystemThemeChange)
  setGlobalDropRouter(null)
  unsubscribeDragDrop?.()
  unsubscribeResized?.()
  unsubscribeDesktop?.()
  store.dispose()
})
</script>

<template>
  <TooltipProvider :delay-duration="220">
    <div
      class="app-shell"
      :class="{
        'app-shell-mac': isMac,
        'app-shell-windows': isWindows,
        'app-shell-maximized': windowMaximized
      }"
    >
      <div v-if="store.activeCount > 0" class="loading-bar" aria-hidden="true" />

      <Transition name="toast">
        <div v-if="store.toastMessage" class="success-toast" role="status" aria-live="polite">
          <CircleCheck class="size-4 shrink-0" aria-hidden="true" />
          <span>{{ store.toastMessage }}</span>
          <button
            v-if="store.toastAction"
            type="button"
            class="success-toast-action"
            @click="runToastAction"
          >
            {{ store.toastAction.label }}
          </button>
          <button
            type="button"
            class="success-toast-close"
            aria-label="关闭提示"
            @click="store.dismissToast()"
          >
            <X class="size-3.5" />
          </button>
        </div>
      </Transition>

      <header class="app-topbar" data-tauri-drag-region>
        <div class="topbar-brand" data-tauri-drag-region>
          <div class="topbar-mark" data-tauri-drag-region>
            <img :src="appIcon" alt="" draggable="false" data-tauri-drag-region />
          </div>
          <strong class="topbar-brand-name" data-tauri-drag-region>VVTools</strong>
          <AppTooltip
            v-if="store.appVersion"
            :label="hasUpdateBadge ? '发现新版本 · 查看更新日志' : '查看更新日志'"
            side="bottom"
          >
            <button
              type="button"
              class="topbar-version"
              :class="{ 'has-update': hasUpdateBadge }"
              @click="releaseNotesOpen = true"
            >
              v{{ store.appVersion }}
              <span v-if="hasUpdateBadge" class="topbar-version-dot" aria-hidden="true" />
            </button>
          </AppTooltip>
          <AppTooltip
            :label="`${sidebarCollapsed ? '展开侧边栏' : '折叠侧边栏'} (${shortcutMod}\\)`"
            side="bottom"
          >
            <button
              class="topbar-icon-btn"
              type="button"
              :aria-label="sidebarCollapsed ? '展开侧边栏' : '折叠侧边栏'"
              @click="sidebarCollapsed = !sidebarCollapsed"
            >
              <span
                class="t-icon-swap size-4"
                :data-state="sidebarCollapsed ? 'b' : 'a'"
                aria-hidden="true"
              >
                <PanelLeftClose class="t-icon size-4" data-icon="a" />
                <PanelLeftOpen class="t-icon size-4" data-icon="b" />
              </span>
            </button>
          </AppTooltip>
          <span class="topbar-divider" aria-hidden="true" />
          <h1 class="topbar-page-title">{{ currentPage.label }}</h1>
        </div>

        <SourceOverwriteWarning v-if="workspaceNavigation.some((item) => item.to === route.path)" />

        <div class="topbar-actions">
          <AppTooltip :label="`快速命令 (${commandShortcut})`" side="bottom">
            <button
              type="button"
              class="command-trigger"
              aria-label="打开快速命令面板"
              @click="commandPaletteOpen = true"
            >
              <Search class="size-3.5" aria-hidden="true" />
              <kbd>{{ commandShortcut }}</kbd>
            </button>
          </AppTooltip>

          <AppTooltip :label="`任务进度 (${shortcutMod}J)`" side="bottom">
            <button
              type="button"
              class="topbar-task-trigger"
              :class="{ 'is-active': taskDrawerOpen }"
              :aria-expanded="taskDrawerOpen"
              @click="taskDrawerOpen = !taskDrawerOpen"
            >
              <ListTodo class="size-4" aria-hidden="true" />
              <span>任务进度</span>
              <span v-if="store.activeCount > 0" class="topbar-task-badge">{{
                store.activeCount
              }}</span>
            </button>
          </AppTooltip>

          <div ref="themeMenuRoot" class="theme-menu-anchor">
            <AppTooltip label="外观主题" side="bottom" :disabled="themeMenuOpen">
              <button
                type="button"
                class="topbar-icon-btn"
                aria-label="切换外观主题"
                :aria-expanded="themeMenuOpen"
                @click="themeMenuOpen = !themeMenuOpen"
              >
                <component :is="currentThemeIcon" class="size-4" aria-hidden="true" />
              </button>
            </AppTooltip>
            <Transition name="context-menu">
              <div v-if="themeMenuOpen" class="theme-popover" role="menu" aria-label="外观主题">
                <button
                  v-for="item in themeItems"
                  :key="item.value"
                  type="button"
                  role="menuitemradio"
                  class="theme-popover-item"
                  :class="{ 'is-selected': themeMode === item.value }"
                  :aria-checked="themeMode === item.value"
                  @click="selectTheme(item.value)"
                >
                  <component :is="item.icon" class="size-3.5" aria-hidden="true" />
                  <span class="flex-1">{{ item.label }}</span>
                  <Check v-if="themeMode === item.value" class="size-3.5" aria-hidden="true" />
                </button>
              </div>
            </Transition>
          </div>
        </div>

        <div v-if="isWindows" class="app-window-controls" aria-label="窗口控制">
          <button
            type="button"
            class="app-window-control"
            aria-label="最小化"
            @click="minimizeMainWindow"
          >
            <Minus class="size-3.5" />
          </button>
          <button
            type="button"
            class="app-window-control"
            :aria-label="windowMaximized ? '还原窗口' : '最大化'"
            @click="handleToggleMaximize"
          >
            <Copy v-if="windowMaximized" class="size-3" />
            <Square v-else class="size-3" />
          </button>
          <button
            type="button"
            class="app-window-control app-window-control-close"
            aria-label="关闭"
            @click="closeMainWindow"
          >
            <X class="size-3.5" />
          </button>
        </div>
      </header>

      <div class="app-body">
        <aside
          class="app-sidebar"
          :class="{ 'app-sidebar-collapsed': sidebarCollapsed }"
          data-tauri-drag-region
        >
          <nav class="sidebar-nav" aria-label="主导航">
            <AppTooltip
              v-for="item in workspaceNavigation"
              :key="item.to"
              :label="item.label"
              side="right"
              :disabled="!sidebarCollapsed"
            >
              <button
                type="button"
                class="sidebar-link"
                :class="{ 'sidebar-link-active': route.path === item.to }"
                :aria-current="route.path === item.to ? 'page' : undefined"
                :aria-label="item.label"
                @click="router.push(item.to)"
              >
                <span class="sidebar-link-icon">
                  <component :is="item.icon" class="size-4" />
                  <span
                    v-if="sidebarCollapsed && workspaceStatusByKind[item.kind].active > 0"
                    class="sidebar-collapsed-dot sidebar-status-dot-active"
                    aria-hidden="true"
                  />
                  <span
                    v-else-if="sidebarCollapsed && workspaceStatusByKind[item.kind].failed > 0"
                    class="sidebar-collapsed-dot sidebar-status-dot-failed"
                    aria-hidden="true"
                  />
                </span>
                <span class="sidebar-label">{{ item.label }}</span>
                <span
                  v-if="workspaceStatusByKind[item.kind].active > 0"
                  class="sidebar-status-badge"
                  :aria-label="`${workspaceStatusByKind[item.kind].active} 个进行中`"
                >
                  <span class="sidebar-status-dot sidebar-status-dot-active" aria-hidden="true" />
                  {{ workspaceStatusByKind[item.kind].active }}
                </span>
                <span
                  v-else-if="workspaceStatusByKind[item.kind].failed > 0"
                  class="sidebar-status-inline-dot sidebar-status-dot sidebar-status-dot-failed"
                  :aria-label="`${workspaceStatusByKind[item.kind].failed} 个失败`"
                />
              </button>
            </AppTooltip>
          </nav>

          <div class="sidebar-footer">
            <nav class="sidebar-nav" aria-label="工具与设置">
              <AppTooltip
                v-for="item in utilityNavigation"
                :key="item.to"
                :label="item.label"
                side="right"
                :disabled="!sidebarCollapsed"
              >
                <button
                  type="button"
                  class="sidebar-link"
                  :class="{ 'sidebar-link-active': route.path === item.to }"
                  :aria-current="route.path === item.to ? 'page' : undefined"
                  :aria-label="item.label"
                  @click="router.push(item.to)"
                >
                  <span class="sidebar-link-icon">
                    <component :is="item.icon" class="size-4" />
                  </span>
                  <span class="sidebar-label">{{ item.label }}</span>
                </button>
              </AppTooltip>
            </nav>
          </div>
        </aside>

        <main class="app-stage">
          <div class="app-workspace">
            <Transition name="alert-slide">
              <div v-if="store.errorMessage" role="alert" class="app-alert">
                <AlertCircle class="app-alert-icon size-4 shrink-0" aria-hidden="true" />
                <span>{{ store.errorMessage }}</span>
                <button
                  class="app-alert-close"
                  aria-label="关闭错误提示"
                  @click="store.errorMessage = ''"
                >
                  <X class="size-4" />
                </button>
              </div>
            </Transition>
            <RouterView v-slot="{ Component, route: viewRoute }">
              <Transition name="page-swap">
                <div :key="viewRoute.path" class="route-view">
                  <component :is="Component" />
                </div>
              </Transition>
            </RouterView>
          </div>
        </main>
      </div>

      <Transition name="task-drawer">
        <TaskDrawer v-if="taskDrawerOpen" @close="taskDrawerOpen = false" />
      </Transition>

      <Transition name="modal-fade">
        <CommandPalette
          v-if="commandPaletteOpen"
          :theme-mode="themeMode"
          :sidebar-collapsed="sidebarCollapsed"
          @close="commandPaletteOpen = false"
          @update:theme-mode="themeMode = $event"
          @toggle-sidebar="sidebarCollapsed = !sidebarCollapsed"
          @toggle-tasks="taskDrawerOpen = !taskDrawerOpen"
        />
      </Transition>

      <Modal
        :open="releaseNotesOpen"
        title="更新日志"
        :description="`VVTools v${store.appVersion}`"
        @update:open="releaseNotesOpen = $event"
      >
        <div
          class="mt-5 whitespace-pre-wrap rounded-lg border border-border bg-[var(--surface-subtle)] p-4 text-[13px] leading-6 text-foreground"
          :class="{ 'text-muted-foreground': !store.currentReleaseNotes }"
        >
          {{ store.currentReleaseNotes || '暂无更新日志' }}
        </div>
      </Modal>

      <Modal
        :open="store.updateDialog !== null"
        :title="
          store.updateDialog === 'downloaded'
            ? '更新已准备好'
            : store.updateDialog === 'failed'
              ? '自动更新失败'
              : '发现新版本'
        "
        :description="
          store.updateDialog === 'downloaded'
            ? '程序将关闭并安装新版本，是否立即重启？'
            : store.updateDialog === 'failed'
              ? '自动更新未能完成，可前往 GitHub 手动下载。'
              : store.updateState.manualInstall
                ? `新版本 ${store.updateState.version ?? ''} 已发布。将在浏览器中打开安装包，下载后替换应用程序中的 VVTools。`
                : `新版本 ${store.updateState.version ?? ''} 已发布，是否现在下载？`
        "
        @update:open="!$event && (store.updateDialog = null)"
      >
        <div
          v-if="store.updateDialog === 'available' && store.updateState.releaseNotes"
          class="mt-5 whitespace-pre-wrap rounded-lg border border-border bg-[var(--surface-subtle)] p-4 text-[13px] leading-6 text-foreground"
        >
          {{ store.updateState.releaseNotes }}
        </div>
        <p
          v-if="store.updateDialog === 'failed' && store.updateState.message"
          class="mt-5 whitespace-pre-wrap rounded-lg border border-border bg-[var(--surface-subtle)] p-4 text-[13px] leading-6 text-foreground"
        >
          {{ store.updateState.message }}
        </p>
        <p
          v-if="store.updateDialog === 'downloaded' && store.activeCount > 0"
          class="mt-5 rounded-lg border border-amber-500/35 bg-amber-500/10 p-3 text-sm text-foreground"
        >
          还有 {{ store.activeCount }} 个任务未完成，立即重启会取消这些任务。
        </p>
        <div class="mt-6 flex justify-end gap-2">
          <Button variant="secondary" @click="store.updateDialog = null">稍后</Button>
          <Button @click="store.confirmUpdateAction">
            <Download v-if="store.updateDialog === 'available'" class="size-4" />
            {{
              store.updateDialog === 'downloaded'
                ? '重启安装'
                : store.updateDialog === 'failed'
                  ? '手动下载'
                  : store.updateButtonLabel
            }}
          </Button>
        </div>
      </Modal>
    </div>
  </TooltipProvider>
</template>
