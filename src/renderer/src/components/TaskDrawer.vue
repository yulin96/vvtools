<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import { useRouter } from 'vue-router'
import {
  ArrowUpRight,
  FolderOpen,
  ListTodo,
  RefreshCcw,
  X,
  XCircle
} from '@lucide/vue'
import type { MediaTask, TaskKind, TaskStatus } from '../../../shared/types'
import { useAppStore } from '../stores/app'
import { taskProgressText, taskProgressValue } from '../lib/task-progress'
import { fileName } from '../lib/utils'
import {
  AudioWorkspaceIcon,
  FontWorkspaceIcon,
  ImageWorkspaceIcon,
  PdfWorkspaceIcon,
  SpriteWorkspaceIcon,
  VideoWorkspaceIcon
} from '../lib/workspace-icons'
import AppTooltip from './ui/AppTooltip.vue'
import Badge from './ui/Badge.vue'
import Button from './ui/Button.vue'
import Progress from './ui/Progress.vue'
import SegmentedControl from './ui/SegmentedControl.vue'

const emit = defineEmits<{ close: [] }>()
const store = useAppStore()
const router = useRouter()

const filter = ref<'all' | 'active'>(store.activeCount > 0 ? 'active' : 'all')

const kindMeta: Record<TaskKind, { label: string; path: string; icon: typeof ImageWorkspaceIcon }> = {
  image: { label: '图片', path: '/image', icon: ImageWorkspaceIcon },
  video: { label: '视频', path: '/video', icon: VideoWorkspaceIcon },
  sprite: { label: '雪碧图', path: '/sprite', icon: SpriteWorkspaceIcon },
  audio: { label: '音频', path: '/audio', icon: AudioWorkspaceIcon },
  pdf: { label: 'PDF', path: '/pdf', icon: PdfWorkspaceIcon },
  font: { label: '字体', path: '/font', icon: FontWorkspaceIcon }
}

const statusMeta: Record<
  TaskStatus,
  { label: string; tone: 'neutral' | 'info' | 'success' | 'danger' | 'warning' }
> = {
  pending: { label: '排队中', tone: 'neutral' },
  processing: { label: '处理中', tone: 'info' },
  completed: { label: '已完成', tone: 'success' },
  skipped: { label: '已跳过', tone: 'warning' },
  failed: { label: '失败', tone: 'danger' },
  cancelled: { label: '已取消', tone: 'warning' }
}

const currentTasks = computed<MediaTask[]>(() => {
  const seen = new Set<string>()
  const list: MediaTask[] = []
  for (const tasks of Object.values(store.currentBatchTasks)) {
    for (const task of tasks) {
      if (seen.has(task.id)) continue
      seen.add(task.id)
      list.push(task)
    }
  }
  return list
})

const activeTasks = computed(() =>
  currentTasks.value.filter((task) => task.status === 'pending' || task.status === 'processing')
)

const failedTasks = computed(() =>
  currentTasks.value.filter((task) => task.status === 'failed')
)

const completedCount = computed(
  () => currentTasks.value.filter((task) => task.status === 'completed').length
)

async function retryAllFailed(): Promise<void> {
  const ids = failedTasks.value.map((task) => task.id)
  if (!ids.length) return
  await store.retryTasks(ids)
}

async function cancelAllActive(): Promise<void> {
  const ids = activeTasks.value.map((task) => task.id)
  if (!ids.length) return
  await store.cancelTasks(ids)
}

const visibleTasks = computed(() =>
  filter.value === 'active' ? activeTasks.value : currentTasks.value
)

const overallProgress = computed(() => {
  if (!currentTasks.value.length) return 0
  const sum = currentTasks.value.reduce((acc, task) => acc + (taskProgressValue(task) ?? 0), 0)
  return Math.round(sum / currentTasks.value.length)
})

const filterOptions = computed(() => [
  { value: 'active', label: `进行中 (${activeTasks.value.length})` },
  { value: 'all', label: `当前批次 (${currentTasks.value.length})` }
])

function jumpToWorkspace(kind: TaskKind): void {
  void router.push(kindMeta[kind].path)
  emit('close')
}

function handleKeydown(event: KeyboardEvent): void {
  if (event.key !== 'Escape' || event.isComposing || event.defaultPrevented) return
  if (document.querySelector('[role="dialog"]')) return
  event.preventDefault()
  event.stopImmediatePropagation()
  emit('close')
}

onMounted(() => {
  window.addEventListener('keydown', handleKeydown, true)
})

onBeforeUnmount(() => {
  window.removeEventListener('keydown', handleKeydown, true)
})
</script>

<template>
  <div class="task-drawer-layer">
    <aside class="task-drawer-panel" aria-label="全局任务进度">
      <div class="task-drawer-head">
        <div class="task-drawer-head-row">
          <div class="task-drawer-title">
            <ListTodo class="size-4 text-signal-strong" aria-hidden="true" />
            <span>任务进度</span>
          </div>
          <AppTooltip label="关闭 (Esc)" side="left">
            <button
              type="button"
              class="topbar-icon-btn"
              aria-label="关闭任务面板"
              @click="emit('close')"
            >
              <X class="size-4" />
            </button>
          </AppTooltip>
        </div>

        <SegmentedControl
          label="任务筛选"
          hide-label
          :model-value="filter"
          :options="filterOptions"
          @update:model-value="filter = $event as 'all' | 'active'"
        />

        <div class="task-drawer-summary">
          <span>已完成 {{ completedCount }} / {{ currentTasks.length }}</span>
          <span>总进度 {{ overallProgress }}%</span>
        </div>
        <Progress :value="currentTasks.length ? overallProgress : 0" />
      </div>

      <div class="task-drawer-list">
        <div v-if="!visibleTasks.length" class="task-drawer-empty">
          <ListTodo class="size-6 opacity-45" aria-hidden="true" />
          <span>{{ filter === 'active' ? '当前没有进行中的任务' : '各工作区暂无处理任务' }}</span>
        </div>

        <div v-for="task in visibleTasks" :key="task.id" class="task-drawer-item">
          <div class="task-drawer-item-top">
            <component
              :is="kindMeta[task.kind].icon"
              class="size-3.5 shrink-0 text-muted-foreground"
              aria-hidden="true"
            />
            <span class="task-drawer-item-name" :title="task.sourcePath">
              {{ fileName(task.sourcePath) }}
            </span>
            <Badge :tone="statusMeta[task.status].tone">
              {{ statusMeta[task.status].label }}
            </Badge>
          </div>

          <Progress :value="taskProgressValue(task)" />

          <div class="task-drawer-item-meta">
            <span>{{ kindMeta[task.kind].label }} · {{ taskProgressText(task) }}</span>
            <div class="task-drawer-item-actions">
              <AppTooltip
                v-if="task.status === 'pending' || task.status === 'processing'"
                label="取消任务"
              >
                <button
                  type="button"
                  class="topbar-icon-btn"
                  aria-label="取消任务"
                  @click="store.cancelTask(task.id)"
                >
                  <XCircle class="size-3.5" />
                </button>
              </AppTooltip>
              <AppTooltip v-if="task.status === 'failed'" label="重试任务">
                <button
                  type="button"
                  class="topbar-icon-btn"
                  aria-label="重试任务"
                  @click="store.retryTask(task.id)"
                >
                  <RefreshCcw class="size-3.5" />
                </button>
              </AppTooltip>
              <AppTooltip v-if="task.status === 'completed'" label="打开输出位置">
                <button
                  type="button"
                  class="topbar-icon-btn"
                  aria-label="打开输出位置"
                  @click="store.openTaskOutput(task.id)"
                >
                  <FolderOpen class="size-3.5" />
                </button>
              </AppTooltip>
              <AppTooltip :label="`前往${kindMeta[task.kind].label}工作区`">
                <button
                  type="button"
                  class="topbar-icon-btn"
                  :aria-label="`前往${kindMeta[task.kind].label}工作区`"
                  @click="jumpToWorkspace(task.kind)"
                >
                  <ArrowUpRight class="size-3.5" />
                </button>
              </AppTooltip>
            </div>
          </div>
          <p v-if="task.failure" class="batch-failure-message" :title="task.failure.message">
            {{ task.failure.message }}
          </p>
        </div>
      </div>

      <div v-if="activeTasks.length > 0 || failedTasks.length > 0" class="task-drawer-footer">
        <Button v-if="failedTasks.length > 0" variant="secondary" size="sm" @click="retryAllFailed">
          <RefreshCcw class="size-3.5" />
          重试失败 ({{ failedTasks.length }})
        </Button>
        <Button v-if="activeTasks.length > 0" variant="ghost" size="sm" @click="cancelAllActive">
          <XCircle class="size-3.5" />
          全部取消
        </Button>
      </div>
    </aside>
  </div>
</template>
