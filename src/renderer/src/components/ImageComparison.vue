<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref } from 'vue'
import type { MediaTask } from '../../../shared/types'
import { fileName, formatBytes } from '../lib/utils'
import Modal from './ui/Modal.vue'

const props = defineProps<{ task: MediaTask }>()
defineEmits<{ close: [] }>()
const before = ref('')
const after = ref('')
const split = ref(50)
const error = ref('')
let disposed = false

onMounted(async () => {
  try {
    for (const original of [false, true]) {
      const buffer = await window.api.previewImage(props.task.id, original)
      if (disposed) return
      const url = URL.createObjectURL(new Blob([buffer], { type: 'image/png' }))
      if (original) before.value = url
      else after.value = url
    }
  } catch (e) {
    error.value = e instanceof Error ? e.message : String(e)
  }
})
onBeforeUnmount(() => {
  disposed = true
  if (before.value) URL.revokeObjectURL(before.value)
  if (after.value) URL.revokeObjectURL(after.value)
})
</script>

<template>
  <Modal
    open
    title="图片对比"
    :description="fileName(task.outputPath)"
    @update:open="!$event && $emit('close')"
  >
    <div class="mt-4 flex justify-between text-xs font-medium tabular-nums text-muted-foreground">
      <span>原图 {{ formatBytes(task.sourceSize) }}</span>
      <span>成品 {{ formatBytes(task.outputSize) }}</span>
    </div>
    <div
      class="relative my-3 h-[44vh] overflow-hidden rounded-xl border border-border bg-[var(--surface-subtle)]"
    >
      <img v-if="after" :src="after" alt="成品" class="absolute inset-0 size-full object-contain" />
      <template v-if="before">
        <div
          class="absolute inset-0 bg-[var(--surface-subtle)]"
          :style="{ clipPath: 'inset(0 ' + (100 - split) + '% 0 0)' }"
        >
          <img :src="before" alt="原图" class="size-full object-contain" />
        </div>
        <div
          class="absolute inset-y-0 w-[1.5px] bg-primary shadow-[0_0_0_1px_rgb(255_255_255_/_60%)]"
          :style="{ left: split + '%' }"
        />
      </template>
    </div>
    <input
      v-if="before"
      v-model.number="split"
      class="w-full cursor-ew-resize accent-primary"
      aria-label="原图显示比例"
      type="range"
      min="0"
      max="100"
    />
    <p v-else class="text-sm text-muted-foreground">{{ error || '正在加载图片…' }}</p>
  </Modal>
</template>
