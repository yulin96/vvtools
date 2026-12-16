import { getCurrentWebview } from '@tauri-apps/api/webview'
import type { UnlistenFn } from '@tauri-apps/api/event'
import { isTauriRuntime } from './tauri-api'

export interface NativeDropCallbacks {
  onDragState: (dragging: boolean) => void
  onDrop: (paths: string[]) => void
}

const nativeDropListeners = new Set<NativeDropCallbacks>()
let activeRouteDropHandler: ((paths: string[]) => boolean) | null = null

export function setGlobalDropRouter(handler: ((paths: string[]) => boolean) | null): void {
  activeRouteDropHandler = handler
}

export function registerNativeDropListener(callbacks: NativeDropCallbacks): () => void {
  nativeDropListeners.add(callbacks)
  return () => {
    nativeDropListeners.delete(callbacks)
  }
}

export function dispatchNativeDrop(paths: string[]): void {
  for (const listener of nativeDropListeners) listener.onDragState(false)
  if (paths.length === 0) return
  if (activeRouteDropHandler?.(paths)) return
  for (const listener of nativeDropListeners) listener.onDrop(paths)
}

export function dispatchNativeDragState(dragging: boolean): void {
  for (const listener of nativeDropListeners) listener.onDragState(dragging)
}

export function installTauriDragDropBridge(): () => void {
  if (!isTauriRuntime()) return () => undefined
  let disposed = false
  let unlisten: UnlistenFn | null = null
  void getCurrentWebview()
    .onDragDropEvent((event) => {
      if (disposed) return
      const payload = event.payload
      if (payload.type === 'enter' || payload.type === 'over') {
        dispatchNativeDragState(true)
      } else if (payload.type === 'leave') {
        dispatchNativeDragState(false)
      } else if (payload.type === 'drop') {
        dispatchNativeDrop(payload.paths)
      }
    })
    .then((fn) => {
      if (disposed) fn()
      else unlisten = fn
    })
    .catch((error) => console.error('注册原生拖拽事件失败', error))

  return () => {
    disposed = true
    unlisten?.()
    unlisten = null
  }
}
