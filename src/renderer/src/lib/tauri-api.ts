import { invoke } from '@tauri-apps/api/core'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { getCurrentWindow } from '@tauri-apps/api/window'
import type {
  DesktopNavigation,
  TaskProgressUpdate,
  TaskStateUpdate,
  UpdateState,
  VVToolsApi
} from '../../../shared/types'

function detectPlatformFromNavigator(): VVToolsApi['platform'] {
  const ua = typeof navigator !== 'undefined' ? navigator.userAgent.toLowerCase() : ''
  if (ua.includes('mac')) return 'darwin'
  if (ua.includes('linux')) return 'linux'
  return 'win32'
}

export function isTauriRuntime(): boolean {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window
}

function subscribeTauriEvent<T>(eventName: string, callback: (payload: T) => void): () => void {
  if (!isTauriRuntime()) return () => undefined
  let disposed = false
  let unlisten: UnlistenFn | null = null
  void listen<T>(eventName, (event) => {
    if (!disposed) callback(event.payload)
  })
    .then((fn) => {
      if (disposed) fn()
      else unlisten = fn
    })
    .catch((error) => console.error(`订阅 Tauri 事件 ${eventName} 失败`, error))
  return () => {
    disposed = true
    unlisten?.()
    unlisten = null
  }
}

export function createTauriApi(platform: VVToolsApi['platform']): VVToolsApi {
  return {
    platform,
    selectFiles: (kind) => invoke('select_files', { kind }),
    selectFontForInspection: () => invoke('select_font_for_inspection'),
    selectTextFile: () => invoke('select_text_file'),
    selectRenameFiles: () => invoke('select_rename_files'),
    getDroppedFilePath: (file) => (file as File & { path?: string }).path ?? '',
    selectOutputDirectory: (current) =>
      invoke('select_output_directory', { current: current ?? null }),
    selectImageDirectory: () => invoke('select_image_directory'),
    expandImageInputs: (paths) => invoke('expand_image_inputs', { paths }),
    pasteImage: () => invoke('paste_image'),
    copyImage: (taskId) => invoke('copy_image', { taskId }),
    previewImage: (taskId, original) => invoke('preview_image', { taskId, original }),
    previewImageInput: async (path) => {
      const buffer = await invoke<ArrayBuffer>('preview_image_input', { path })
      const header = new DataView(buffer, 0, 8)
      return {
        width: header.getUint32(0, true),
        height: header.getUint32(4, true),
        png: new Blob([new Uint8Array(buffer, 8)], { type: 'image/png' })
      }
    },
    inspectImageInput: (path) => invoke('inspect_image_input', { path }),
    getFontFormatSupport: (path) => invoke('get_font_format_support', { path }),
    inspectFont: (path) => invoke('inspect_font', { path }),
    saveEditedFont: (path, edits) => invoke('save_edited_font', { path, edits }),
    inspectRenameFiles: (paths) => invoke('inspect_rename_files', { paths }),
    inspectRenamePlan: (items) => invoke('inspect_rename_plan', { items }),
    renameFiles: (items) => invoke('rename_files', { items }),
    openOutputDirectory: () => invoke('open_output_directory'),
    createTasks: (request) => invoke('create_tasks', { request }),
    inspectTasks: (request) => invoke('inspect_tasks', { request }),
    getTasks: () => invoke('get_tasks'),
    cancelTask: (taskId) => invoke('cancel_task', { taskId }),
    retryTask: (taskId) => invoke('retry_task', { taskId }),
    openTaskOutput: (taskId) => invoke('open_task_output', { taskId }),
    getSettings: () => invoke('get_settings'),
    getSettingsRecoveryNotice: () => invoke('get_settings_recovery_notice'),
    updateSettings: (settings) => invoke('update_settings', { settings }),
    getCapabilities: () => invoke('get_capabilities'),
    getVersion: () => invoke('get_version'),
    getReleaseNotes: () => invoke('get_release_notes'),
    setWindowTheme: (theme) => invoke('set_window_theme', { theme }),
    setAppIconTheme: (theme) => invoke('set_app_icon_theme', { theme }),
    getUpdateState: () => invoke('get_update_state'),
    checkForUpdates: () => invoke('check_for_updates'),
    downloadUpdate: () => invoke('download_update'),
    installUpdate: () => invoke('install_update'),
    openReleasePage: () => invoke('open_release_page'),
    openSourcePage: () => invoke('open_source_page'),
    getDesktopIntegration: () => invoke('get_desktop_integration'),
    repairDesktopIntegration: () => invoke('repair_desktop_integration'),
    openDesktopSystemSettings: () => invoke('open_desktop_system_settings'),
    getDesktopNavigation: () => invoke('get_desktop_navigation'),
    acknowledgeDesktopNavigation: (id) => invoke('acknowledge_desktop_navigation', { id }),
    onDesktopNavigation: (callback) =>
      subscribeTauriEvent<DesktopNavigation>('desktop:navigation', callback),
    onTasksChanged: (callback) => subscribeTauriEvent<TaskStateUpdate>('tasks:changed', callback),
    onTaskProgressChanged: (callback) =>
      subscribeTauriEvent<TaskProgressUpdate>('tasks:progress-changed', callback),
    onUpdateChanged: (callback) => subscribeTauriEvent<UpdateState>('updates:changed', callback)
  }
}

export async function installTauriApi(): Promise<VVToolsApi> {
  let platform = detectPlatformFromNavigator()
  if (isTauriRuntime()) {
    try {
      const detected = await invoke<VVToolsApi['platform']>('get_platform')
      if (detected === 'darwin' || detected === 'win32' || detected === 'linux') {
        platform = detected
      }
    } catch {
      // Keep navigator fallback.
    }
  }
  const api = createTauriApi(platform)
  if (typeof window !== 'undefined') {
    window.api = api
  }
  return api
}

export async function minimizeMainWindow(): Promise<void> {
  if (!isTauriRuntime()) return
  await getCurrentWindow().minimize()
}

export async function toggleMaximizeMainWindow(): Promise<boolean> {
  if (!isTauriRuntime()) return false
  const win = getCurrentWindow()
  await win.toggleMaximize()
  return win.isMaximized()
}

export async function isMainWindowMaximized(): Promise<boolean> {
  if (!isTauriRuntime()) return false
  return getCurrentWindow().isMaximized()
}

export async function closeMainWindow(): Promise<void> {
  if (!isTauriRuntime()) return
  await getCurrentWindow().close()
}

export function onMainWindowResized(callback: () => void): () => void {
  if (!isTauriRuntime()) return () => undefined
  let disposed = false
  let unlisten: UnlistenFn | null = null
  void getCurrentWindow()
    .onResized(() => {
      if (!disposed) callback()
    })
    .then((fn) => {
      if (disposed) fn()
      else unlisten = fn
    })
    .catch(() => undefined)
  return () => {
    disposed = true
    unlisten?.()
    unlisten = null
  }
}
