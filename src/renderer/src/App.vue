<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, provide, ref, watch } from 'vue'
import {
  AlertCircle,
  Copy,
  Download,
  Minus,
  PanelLeftClose,
  PanelLeftOpen,
  Settings,
  Square,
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
import type { DesktopNavigation } from '../../shared/types'
import appIcon from '../../../resources/logo.png'
import Button from './components/ui/Button.vue'
import Modal from './components/ui/Modal.vue'
import SourceOverwriteWarning from './components/SourceOverwriteWarning.vue'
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
  minimizeMainWindow,
  onMainWindowResized,
  toggleMaximizeMainWindow
} from './lib/tauri-api'
import { installTauriDragDropBridge, setGlobalDropRouter } from './lib/workspace-drop'

const store = useAppStore()
const route = useRoute()
const router = useRouter()
let unsubscribeDesktop: (() => void) | null = null
let unsubscribeDragDrop: (() => void) | null = null
let unsubscribeResized: (() => void) | null = null
let desktopNavigationSerial: Promise<void> = Promise.resolve()
const handledDesktopNavigationIds = new Set<string>()
const windowMaximized = ref(false)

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
const releaseNotesOpen = ref(false)
const workspaceNavigation = [
  { to: '/image', label: '图片处理', icon: ImageWorkspaceIcon },
  { to: '/video', label: '视频处理', icon: VideoWorkspaceIcon },
  { to: '/sprite', label: '视频雪碧图', icon: SpriteWorkspaceIcon },
  { to: '/audio', label: '音频处理', icon: AudioWorkspaceIcon },
  { to: '/pdf', label: 'PDF 处理', icon: PdfWorkspaceIcon },
  { to: '/font', label: '字体处理', icon: FontWorkspaceIcon }
]
const utilityNavigation = [
  { to: '/rename', label: '批量重命名', icon: RenameWorkspaceIcon },
  { to: '/settings', label: '设置', icon: Settings }
]
const currentPage = computed(
  () =>
    [...workspaceNavigation, ...utilityNavigation].find((item) => item.to === route.path) ??
    workspaceNavigation[0]
)
const taskStatusLabel = computed(() =>
  store.activeCount > 0 ? `${store.activeCount} 个任务未完成` : '暂无处理任务'
)

watch(
  [themeMode, isDark],
  ([mode, dark]) => {
    document.documentElement.dataset.theme = dark ? 'dark' : 'light'
    document.documentElement.style.colorScheme = dark ? 'dark' : 'light'
    localStorage.setItem('vvtools-theme', mode)
    if (isWindows) void window.api.setWindowTheme(dark ? 'dark' : 'light')
    void window.api.setAppIconTheme(dark ? 'dark' : 'light').catch(store.reportError)
  },
  { immediate: true }
)

watch(sidebarCollapsed, (collapsed) => {
  localStorage.setItem('vvtools-sidebar-collapsed', String(collapsed))
})

function handleSystemThemeChange(event: MediaQueryListEvent): void {
  systemIsDark.value = event.matches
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
  <div
    class="app-shell"
    :class="{
      'app-shell-mac': isMac,
      'app-shell-windows': isWindows,
      'app-shell-maximized': windowMaximized
    }"
  >
    <aside
      class="app-sidebar"
      :class="{ 'app-sidebar-collapsed': sidebarCollapsed }"
      data-tauri-drag-region
    >
      <div class="sidebar-brand" data-tauri-drag-region>
        <div class="brand-mark">
          <img :src="appIcon" alt="" class="size-6" />
        </div>
        <div class="sidebar-label brand-copy">
          <p class="brand-name">VVTools</p>
        </div>
        <button
          class="app-titlebar-button"
          type="button"
          :aria-label="sidebarCollapsed ? '展开侧边栏' : '折叠侧边栏'"
          :title="sidebarCollapsed ? '展开侧边栏' : '折叠侧边栏'"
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
      </div>

      <nav class="sidebar-nav" aria-label="主导航">
        <button
          v-for="item in workspaceNavigation"
          :key="item.to"
          type="button"
          class="sidebar-link"
          :class="{ 'sidebar-link-active': route.path === item.to }"
          :aria-current="route.path === item.to ? 'page' : undefined"
          :aria-label="item.label"
          :title="sidebarCollapsed ? item.label : undefined"
          @click="router.push(item.to)"
        >
          <span class="sidebar-link-icon">
            <component :is="item.icon" class="size-4" />
          </span>
          <span class="sidebar-label">{{ item.label }}</span>
        </button>
      </nav>

      <div class="sidebar-footer">
        <nav class="sidebar-nav sidebar-utility-nav" aria-label="工具与设置">
          <button
            v-for="item in utilityNavigation"
            :key="item.to"
            type="button"
            class="sidebar-link"
            :class="{ 'sidebar-link-active': route.path === item.to }"
            :aria-current="route.path === item.to ? 'page' : undefined"
            :aria-label="item.label"
            :title="sidebarCollapsed ? item.label : undefined"
            @click="router.push(item.to)"
          >
            <span class="sidebar-link-icon">
              <component :is="item.icon" class="size-4" />
            </span>
            <span class="sidebar-label">{{ item.label }}</span>
          </button>
        </nav>
        <div class="sidebar-version-slot">
          <button
            v-if="store.appVersion && !sidebarCollapsed"
            class="sidebar-version"
            type="button"
            :class="{
              'has-update': ['available', 'downloading', 'downloaded'].includes(
                store.updateState.status
              )
            }"
            :title="
              ['available', 'downloading', 'downloaded'].includes(store.updateState.status)
                ? '发现新版本 · 查看更新日志'
                : '查看更新日志'
            "
            @click="releaseNotesOpen = true"
          >
            <span>VVTools</span>
            <span class="sidebar-version-tag">v{{ store.appVersion }}</span>
            <span
              v-if="['available', 'downloading', 'downloaded'].includes(store.updateState.status)"
              class="sidebar-version-dot"
              aria-hidden="true"
            />
          </button>
        </div>
      </div>
    </aside>

    <main class="app-main">
      <header class="app-titlebar" data-tauri-drag-region>
        <div class="app-titlebar-context">
          <span class="app-titlebar-icon" aria-hidden="true">
            <component :is="currentPage.icon" class="size-4" />
          </span>
          <h1 class="app-titlebar-page">{{ currentPage.label }}</h1>
        </div>
        <SourceOverwriteWarning v-if="workspaceNavigation.some((item) => item.to === route.path)" />
        <span
          class="app-titlebar-task-status"
          :class="{ 'app-titlebar-task-status-active': store.activeCount > 0 }"
          role="status"
        >
          <span class="app-titlebar-task-dot" aria-hidden="true"></span>
          {{ taskStatusLabel }}
        </span>
        <div v-if="isWindows" class="app-window-controls" aria-label="窗口控制">
          <button
            type="button"
            class="app-window-control"
            aria-label="最小化"
            title="最小化"
            @click="minimizeMainWindow"
          >
            <Minus class="size-3.5" />
          </button>
          <button
            type="button"
            class="app-window-control"
            :aria-label="windowMaximized ? '还原窗口' : '最大化'"
            :title="windowMaximized ? '还原窗口' : '最大化'"
            @click="handleToggleMaximize"
          >
            <Copy v-if="windowMaximized" class="size-3" />
            <Square v-else class="size-3" />
          </button>
          <button
            type="button"
            class="app-window-control app-window-control-close"
            aria-label="关闭"
            title="关闭"
            @click="closeMainWindow"
          >
            <X class="size-3.5" />
          </button>
        </div>
      </header>
      <div class="app-stage">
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
      </div>
    </main>

    <Modal
      :open="releaseNotesOpen"
      title="更新日志"
      :description="`VVTools v${store.appVersion}`"
      @update:open="releaseNotesOpen = $event"
    >
      <div
        class="mt-5 whitespace-pre-wrap rounded-xl border border-border bg-muted/35 p-4 text-sm leading-6 text-foreground"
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
        class="mt-5 whitespace-pre-wrap rounded-xl border border-border bg-muted/35 p-4 text-sm leading-6 text-foreground"
      >
        {{ store.updateState.releaseNotes }}
      </div>
      <p
        v-if="store.updateDialog === 'failed' && store.updateState.message"
        class="mt-5 whitespace-pre-wrap rounded-xl border border-border bg-muted/35 p-4 text-sm leading-6 text-foreground"
      >
        {{ store.updateState.message }}
      </p>
      <p
        v-if="store.updateDialog === 'downloaded' && store.activeCount > 0"
        class="mt-5 rounded-xl border border-amber-500/35 bg-amber-500/10 p-3 text-sm text-foreground"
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
</template>
