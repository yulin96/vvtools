<script setup lang="ts">
import { computed } from 'vue'
import { useRouter } from 'vue-router'
import { TriangleAlert } from '@lucide/vue'
import { useAppStore } from '../stores/app'
import AppTooltip from './ui/AppTooltip.vue'

const store = useAppStore()
const router = useRouter()
const visible = computed(() => store.settings?.common.outputConflictPolicy === 'overwrite')

function openConflictSettings(): void {
  void router.push('/settings')
}
</script>

<template>
  <AppTooltip
    v-if="visible"
    label="同名文件（含原文件）或已识别的输出目录会移入回收站，点击前往设置修改"
    side="bottom"
  >
    <button
      type="button"
      class="source-overwrite-warning"
      role="status"
      aria-live="polite"
      aria-atomic="true"
      aria-label="覆盖模式已开启。点击前往设置修改输出冲突策略"
      @click="openConflictSettings"
    >
      <TriangleAlert class="size-3.5 shrink-0" aria-hidden="true" />
      <span class="truncate">覆盖模式 · 同名文件移入回收站</span>
    </button>
  </AppTooltip>
</template>
