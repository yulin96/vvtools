<script setup lang="ts">
import { computed } from 'vue'
import { FolderCog, FolderOpen } from '@lucide/vue'
import type { OutputMode } from '../../../shared/types'
import { useAppStore } from '../stores/app'
import AppTooltip from './ui/AppTooltip.vue'
import Button from './ui/Button.vue'
import SegmentedControl from './ui/SegmentedControl.vue'

const store = useAppStore()
const outputModeOptions = [
  { value: 'source', label: '原文件旁' },
  { value: 'custom', label: '指定文件夹' }
]

const customDirectoryName = computed(() => {
  const dir = store.settings?.common.outputDirectory?.replace(/[\\/]+$/, '') || ''
  if (!dir) return '选择目录'
  const parts = dir.split(/[\\/]/)
  return parts[parts.length - 1] || dir
})

async function updateOutputMode(value: string | number): Promise<void> {
  if (!store.settings) return
  const outputMode = value as OutputMode
  try {
    if (outputMode === 'source') {
      await store.updateSettings({ common: { outputMode } })
      return
    }

    const path = await window.api.selectOutputDirectory(store.settings.common.outputDirectory)
    if (path) await store.updateSettings({ common: { outputMode, outputDirectory: path } })
  } catch (error) {
    store.errorMessage = error instanceof Error ? error.message : String(error)
  }
}

async function chooseOutput(): Promise<void> {
  if (!store.settings) return
  try {
    const path = await window.api.selectOutputDirectory(store.settings.common.outputDirectory)
    if (path) {
      await store.updateSettings({
        common: { outputMode: 'custom', outputDirectory: path }
      })
    }
  } catch (error) {
    store.errorMessage = error instanceof Error ? error.message : String(error)
  }
}
</script>

<template>
  <div v-if="store.settings" class="header-output-control">
    <SegmentedControl
      class="output-mode-segments"
      label="输出位置"
      hide-label
      :model-value="store.settings.common.outputMode"
      :options="outputModeOptions"
      @update:model-value="updateOutputMode"
    />
    <AppTooltip
      v-if="store.settings.common.outputMode === 'custom'"
      :label="`点击更换输出文件夹：${store.settings.common.outputDirectory || '未设置'}`"
      side="bottom"
    >
      <button
        type="button"
        class="output-dir-pill"
        aria-label="选择输出文件夹"
        @click="chooseOutput"
      >
        <FolderCog class="size-3.5 shrink-0 text-muted-foreground" aria-hidden="true" />
        <span>{{ customDirectoryName }}</span>
      </button>
    </AppTooltip>
    <AppTooltip
      v-if="store.settings.common.outputMode === 'custom'"
      label="打开输出文件夹"
      side="bottom"
    >
      <Button
        variant="secondary"
        size="icon"
        aria-label="打开输出文件夹"
        @click="store.openOutputDirectory()"
      >
        <FolderOpen class="size-4" />
      </Button>
    </AppTooltip>
  </div>
</template>
