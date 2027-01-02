import { onBeforeUnmount, onMounted } from 'vue'

export const START_PROCESSING_EVENT = 'vvtools:start-processing'

export function dispatchStartProcessing(): void {
  window.dispatchEvent(new CustomEvent(START_PROCESSING_EVENT))
}

export function useStartShortcut(handler: () => void | Promise<void>): void {
  function onStart(): void {
    void handler()
  }

  onMounted(() => {
    window.addEventListener(START_PROCESSING_EVENT, onStart)
  })

  onBeforeUnmount(() => {
    window.removeEventListener(START_PROCESSING_EVENT, onStart)
  })
}
