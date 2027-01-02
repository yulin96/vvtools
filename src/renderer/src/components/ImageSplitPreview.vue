<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { Maximize2, Minimize2 } from '@lucide/vue'
import type { ImageOptions } from '../../../shared/types'
import { splitGuides } from '../lib/image-split'
import { fileName } from '../lib/utils'
import AppTooltip from './ui/AppTooltip.vue'
import Button from './ui/Button.vue'

const props = defineProps<{ path: string; options: ImageOptions }>()
const expanded = defineModel<boolean>('expanded', { required: true })
const image = ref<{ url: string; width: number; height: number }>()
const error = ref('')
let loading = Promise.resolve()

watch(
  () => props.path,
  (path, _, onCleanup) => {
    image.value = undefined
    error.value = ''
    let stale = false
    let url = ''
    onCleanup(() => {
      stale = true
      if (url) URL.revokeObjectURL(url)
    })
    // Decode at most one source at a time. Skip intermediate selections while it loads.
    loading = loading.then(async () => {
      if (stale) return
      try {
        const { width, height, png } = await window.api.previewImageInput(path)
        if (stale) return
        url = URL.createObjectURL(png)
        image.value = { width, height, url }
      } catch (e) {
        if (!stale) error.value = e instanceof Error ? e.message : String(e)
      }
    })
  },
  { immediate: true }
)

const guides = computed(() => {
  if (!image.value) return
  const { width, height } = image.value
  const { vertical, horizontal, error } = splitGuides(props.options, width, height)
  return {
    error,
    path:
      vertical.map((x) => `M${x} 0V${height}`).join('') +
      horizontal.map((y) => `M0 ${y}H${width}`).join('')
  }
})
</script>

<template>
  <section class="flex min-h-0 min-w-0 flex-col" aria-label="分割预览">
    <div class="flex h-8 shrink-0 items-center gap-2 text-xs">
      <span class="min-w-0 flex-1 truncate font-medium" :title="path">{{ fileName(path) }}</span>
      <span v-if="guides?.error" class="text-destructive">{{ guides.error }}</span>
      <span v-else-if="image" class="text-muted-foreground"
        >{{ image.width }} × {{ image.height }}</span
      >
      <AppTooltip :label="expanded ? '还原预览' : '放大预览'" side="bottom">
        <Button
          variant="ghost"
          size="icon"
          :aria-label="expanded ? '还原预览' : '放大预览'"
          @click="expanded = !expanded"
        >
          <Minimize2 v-if="expanded" class="size-4" />
          <Maximize2 v-else class="size-4" />
        </Button>
      </AppTooltip>
    </div>
    <div
      class="relative min-h-0 flex-1 overflow-hidden rounded-xl border border-border bg-[var(--surface-subtle)]"
    >
      <p
        v-if="error"
        role="alert"
        class="grid h-full place-items-center p-4 text-xs text-muted-foreground"
      >
        {{ error }}
      </p>
      <svg
        v-else-if="image"
        class="absolute inset-0 size-full"
        :viewBox="`0 0 ${image.width} ${image.height}`"
        role="img"
        :aria-label="`${fileName(path)} 分割预览`"
      >
        <image
          :href="image.url"
          :width="image.width"
          :height="image.height"
          preserveAspectRatio="none"
          @error="error = '无法显示图片预览'"
        />
        <g v-if="guides?.path" fill="none">
          <path
            :d="guides.path"
            stroke="black"
            stroke-opacity=".65"
            stroke-width="3"
            vector-effect="non-scaling-stroke"
          />
          <path
            :d="guides.path"
            stroke="white"
            stroke-width="1.25"
            vector-effect="non-scaling-stroke"
          />
        </g>
      </svg>
      <span v-else class="sr-only" role="status">正在加载预览</span>
    </div>
  </section>
</template>
