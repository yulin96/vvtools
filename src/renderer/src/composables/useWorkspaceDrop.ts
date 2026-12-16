import { onBeforeUnmount, onMounted, ref, type Ref } from 'vue'
import { takeRoutedDrop, type MediaWorkspacePath } from '../lib/media-drop'
import { registerNativeDropListener } from '../lib/workspace-drop'

type ReceivePaths = (paths: string[]) => void | Promise<void>

export function useWorkspaceDrop(
  receivePaths: ReceivePaths,
  routedDrop?: { path: MediaWorkspacePath; receivePaths: ReceivePaths }
): Ref<boolean> {
  const dragging = ref(false)
  let unregisterNative: (() => void) | null = null

  function receiveRoutedFiles(): void {
    if (!routedDrop) return
    const paths = takeRoutedDrop(routedDrop.path)
    if (paths.length) void routedDrop.receivePaths(paths)
  }

  function hasFiles(event: DragEvent): boolean {
    return [...(event.dataTransfer?.types ?? [])].includes('Files')
  }

  function handleDragOver(event: DragEvent): void {
    if (!hasFiles(event)) return
    event.preventDefault()
    if (event.dataTransfer) event.dataTransfer.dropEffect = 'copy'
    dragging.value = true
  }

  function handleDragLeave(event: DragEvent): void {
    if (!event.relatedTarget) dragging.value = false
  }

  function handleDrop(event: DragEvent): void {
    if (!hasFiles(event)) return
    event.preventDefault()
    dragging.value = false
    const paths = [...(event.dataTransfer?.files ?? [])]
      .map((file) => window.api.getDroppedFilePath(file))
      .filter(Boolean)
    if (paths.length) void receivePaths(paths)
  }

  onMounted(() => {
    window.addEventListener('dragover', handleDragOver, true)
    window.addEventListener('dragleave', handleDragLeave, true)
    window.addEventListener('drop', handleDrop, true)
    window.addEventListener('vvtools:routed-files', receiveRoutedFiles)
    unregisterNative = registerNativeDropListener({
      onDragState: (next) => {
        dragging.value = next
      },
      onDrop: (paths) => {
        if (paths.length) void receivePaths(paths)
      }
    })
    receiveRoutedFiles()
  })

  onBeforeUnmount(() => {
    window.removeEventListener('dragover', handleDragOver, true)
    window.removeEventListener('dragleave', handleDragLeave, true)
    window.removeEventListener('drop', handleDrop, true)
    window.removeEventListener('vvtools:routed-files', receiveRoutedFiles)
    unregisterNative?.()
    unregisterNative = null
  })

  return dragging
}
