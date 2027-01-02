<script setup lang="ts">
import { computed, ref } from 'vue'
import {
  ArrowRight,
  GripVertical,
  Ban,
  Check,
  CheckCircle2,
  Circle,
  CircleEllipsis,
  Clock3,
  Copy,
  FolderOpen,
  RefreshCcw,
  TriangleAlert,
  X,
  XCircle
} from '@lucide/vue'
import type {
  FontOptions,
  MediaTask,
  PdfOptions,
  SpriteOptions,
  TaskKind,
  TaskStatus
} from '../../../shared/types'
import { useAppStore } from '../stores/app'
import { batchSpaceSavings } from '../lib/batch-sources'
import { taskProgressText, taskProgressValue } from '../lib/task-progress'
import { BATCH_ROW_HEIGHT } from '../lib/virtual-rows'
import { useVirtualRows } from '../composables/useVirtualRows'
import { fileName, formatBytes } from '../lib/utils'
import AppTooltip from './ui/AppTooltip.vue'
import Badge from './ui/Badge.vue'
import Button from './ui/Button.vue'
import Modal from './ui/Modal.vue'
import Progress from './ui/Progress.vue'

export interface PendingBatchItem {
  id?: string
  path: string
  label?: string
  detail?: string
  spec?: string
  compression?: string
  sourceSize?: number
  metadataLoading?: boolean
  metadataError?: string
}

interface BatchRow {
  key: string
  pending?: PendingBatchItem
  task?: MediaTask
}

const props = defineProps<{
  kind: TaskKind
  pendingItems: PendingBatchItem[]
  tasks: MediaTask[]
  previewPath?: string
  previewExpanded?: boolean
  sortable?: boolean
}>()

const emit = defineEmits<{
  movePending: [from: string, to: string]
  previewImage: [task: MediaTask]
  selectPreview: [path: string]
  removePending: [idOrPath: string]
}>()

const store = useAppStore()
const selectedFailure = ref<MediaTask | null>(null)

const statusMeta: Record<
  TaskStatus,
  {
    label: string
    tone: 'neutral' | 'info' | 'success' | 'danger' | 'warning'
    icon: typeof Clock3
  }
> = {
  pending: { label: '排队中', tone: 'neutral', icon: Clock3 },
  processing: { label: '处理中', tone: 'info', icon: CircleEllipsis },
  completed: { label: '已完成', tone: 'success', icon: CheckCircle2 },
  skipped: { label: '已跳过', tone: 'warning', icon: TriangleAlert },
  failed: { label: '失败', tone: 'danger', icon: TriangleAlert },
  cancelled: { label: '已取消', tone: 'warning', icon: Ban }
}

function previewRow(row: BatchRow): void {
  const { task, pending } = row
  const path = task?.sourcePath ?? pending?.path
  if (props.previewPath && path) {
    emit('selectPreview', path)
    return
  }
  if (task?.kind !== 'image' || task.status !== 'completed') return
  if (task.outputPaths?.length) {
    void store.openTaskOutput(task.id)
    return
  }
  emit('previewImage', task)
}

const dragKey = ref('')
const targetKey = ref('')
function startMove(event: PointerEvent, key: string): void {
  if (event.button !== 0) return
  dragKey.value = key
  ;(event.currentTarget as HTMLElement).setPointerCapture(event.pointerId)
}
function trackMove(event: PointerEvent): void {
  if (!dragKey.value) return
  const row = document
    .elementFromPoint(event.clientX, event.clientY)
    ?.closest<HTMLElement>('[data-pending-key]')
  targetKey.value = row?.dataset.pendingKey ?? ''
}
function finishMove(commit: boolean): void {
  if (commit && dragKey.value && targetKey.value)
    emit('movePending', dragKey.value, targetKey.value)
  dragKey.value = ''
  targetKey.value = ''
}
function stepMove(key: string, offset: number): void {
  const item = props.pendingItems[props.pendingItems.findIndex((p) => p.path === key) + offset]
  if (item) emit('movePending', key, item.path)
}

const displayTasks = computed(() =>
  props.tasks.flatMap((task) =>
    task.combinedSources?.length
      ? task.combinedSources.map((path) => ({
          ...task,
          sourcePath: path,
          batchItemId: path,
          batchInputId: path
        }))
      : [task]
  )
)
const rows = computed<BatchRow[]>(() => {
  const result: BatchRow[] = props.pendingItems.map((pending) => ({
    key: pending.id ?? pending.path,
    pending
  }))
  const indexes = new Map(result.map((row, index) => [row.key, index]))
  for (const task of displayTasks.value) {
    const key = task.batchItemId ?? task.id
    const index = indexes.get(key)
    if (index === undefined) {
      indexes.set(key, result.length)
      result.push({ key, task })
    } else {
      result[index] = { ...result[index], task }
    }
  }
  const order = new Map(store.batchInputOrder[props.kind].map((id, index) => [id, index]))
  for (const task of displayTasks.value) {
    const id = task.batchInputId ?? task.batchItemId ?? task.id
    if (!order.has(id)) order.set(id, order.size)
  }
  const position = (row: BatchRow): number =>
    order.get(row.task?.batchInputId ?? row.key) ?? Infinity
  return result.sort((left, right) => position(left) - position(right))
})
const totalCount = computed(() => rows.value.length)
const viewport = ref<HTMLDivElement>()
const { range, onScroll } = useVirtualRows(totalCount, viewport)
const visibleRows = computed(() => rows.value.slice(range.value.start, range.value.end))
const pendingCount = computed(() => rows.value.filter((row) => !row.task).length)
const activeTasks = computed(() =>
  props.tasks.filter((task) => task.status === 'pending' || task.status === 'processing')
)
const failedTasks = computed(() => props.tasks.filter((task) => task.status === 'failed'))
const activeCount = computed(
  () => displayTasks.value.filter((task) => ['pending', 'processing'].includes(task.status)).length
)
const completedCount = computed(
  () => displayTasks.value.filter((task) => task.status === 'completed').length
)
const skippedCount = computed(
  () => displayTasks.value.filter((task) => task.status === 'skipped').length
)
const failedCount = computed(
  () => displayTasks.value.filter((task) => task.status === 'failed').length
)
const cancelledCount = computed(
  () => displayTasks.value.filter((task) => task.status === 'cancelled').length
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

function rowSizeDelta(task: MediaTask): { label: string; tone: 'saved' | 'grown' | 'neutral' } | null {
  if (
    task.status !== 'completed' ||
    !task.sourceSize ||
    task.sourceSize <= 0 ||
    task.outputSize === undefined
  ) {
    return null
  }
  const pct = Math.round(((task.outputSize - task.sourceSize) / task.sourceSize) * 100)
  if (pct < 0) return { label: `${pct}%`, tone: 'saved' }
  if (pct > 0) return { label: `+${pct}%`, tone: 'grown' }
  return { label: '0%', tone: 'neutral' }
}

async function copyFailureDetails(): Promise<void> {
  const task = selectedFailure.value
  if (!task?.failure) return
  const lines = [
    `错误：${task.failure.message}${task.failure.exitCode !== undefined ? `（退出码 ${task.failure.exitCode}）` : ''}`,
    `源文件：${task.sourcePath}`
  ]
  if (task.failure.stderrTail) {
    lines.push('', '错误日志：', task.failure.stderrTail)
  }
  try {
    await navigator.clipboard.writeText(lines.join('\n'))
    store.notify('已复制错误详情')
  } catch (error) {
    store.reportError(error)
  }
}
const batchSavings = computed(() => batchSpaceSavings(props.tasks, window.api.platform))
const kindLabel = computed(
  () =>
    ({ image: '图片', video: '视频', sprite: '雪碧图', audio: '音频', pdf: 'PDF', font: '字体' })[
      props.kind
    ]
)
const summary = computed(() => {
  const parts: string[] = []
  if (pendingCount.value) parts.push(`${pendingCount.value} 个待开始`)
  if (activeCount.value) parts.push(`${activeCount.value} 个处理中或排队中`)
  if (completedCount.value) parts.push(`${completedCount.value} 个已完成`)
  if (skippedCount.value) parts.push(`${skippedCount.value} 个已跳过`)
  if (failedCount.value) parts.push(`${failedCount.value} 个失败`)
  if (cancelledCount.value) parts.push(`${cancelledCount.value} 个已取消`)
  return parts.join(' · ') || '当前批次暂无任务'
})

function extension(path: string): string {
  return path.split('.').pop()?.toUpperCase() || '—'
}

function taskSpec(task: MediaTask): string {
  if (task.combinedSources?.length) return '合并为 PDF'
  if (task.kind === 'pdf' && (task.options as PdfOptions).operation === 'split')
    return `${task.pageNumbers?.length} 页`
  if (task.kind === 'sprite') {
    const options = task.options as SpriteOptions
    return `${task.outputPaths?.length ?? 1} 张 · ${options.imageFormat.toUpperCase()} · ${options.frameWidth}px`
  }
  if (task.kind === 'font') {
    const format = (task.options as FontOptions).outputFormat.toUpperCase()
    if (task.fontIndex !== undefined) return `${format} · 集合字体 ${task.fontIndex + 1}`
    if (task.fontInstance) return `${format} · ${task.fontInstance.name}`
    return format
  }
  if (task.kind === 'pdf' && (task.options as PdfOptions).operation === 'toImage') {
    const format = (task.options as PdfOptions).imageFormat.toUpperCase()
    if (task.pageNumbers?.length) return `${task.pageNumbers.length} 页 · ${format}`
  }
  if (task.pageNumber !== undefined) return `第 ${task.pageNumber} 页`
  if (task.sourceWidth && task.sourceHeight) return `${task.sourceWidth} × ${task.sourceHeight}`
  return extension(task.sourcePath)
}

function taskLabel(task: MediaTask): string {
  return task.relativeDirectory
    ? `${task.relativeDirectory}/${fileName(task.sourcePath)}`
    : fileName(task.sourcePath)
}

function taskFontCompression(task: MediaTask): string {
  if (task.kind !== 'font') return '—'
  const options = task.options as FontOptions
  if (options.operation !== 'subset') return '不压缩'
  if (options.subsetMode === 'latin') return '西文基础'
  if (options.subsetMode === 'chinese') return `中文 ${options.subsetChineseLevel}`
  return '自定义'
}
</script>

<template>
  <section
    class="batch-task-panel"
    :class="{ 'batch-with-preview': previewPath, 'batch-preview-expanded': previewExpanded }"
    aria-labelledby="current-batch-title"
  >
    <header class="batch-task-header">
      <div class="min-w-0">
        <div class="flex items-center gap-2">
          <h2 id="current-batch-title">当前{{ kindLabel }}任务</h2>
          <span class="pending-count">{{ totalCount }}</span>
        </div>
        <p>{{ summary }}</p>
      </div>
      <div v-if="batchSavings && !previewPath" class="batch-savings-summary">
        <span
          >转换前 <strong>{{ formatBytes(batchSavings.sourceSize) }}</strong></span
        >
        <ArrowRight class="size-3.5" />
        <span
          >转换后 <strong>{{ formatBytes(batchSavings.outputSize) }}</strong></span
        >
        <span
          class="batch-savings-total"
          :class="batchSavings.difference >= 0 ? 'semantic-success' : 'semantic-warning'"
        >
          {{
            batchSavings.difference >= 0
              ? `节省 ${formatBytes(batchSavings.difference)}`
              : `增加 ${formatBytes(Math.abs(batchSavings.difference))}`
          }}
          · {{ Math.round(batchSavings.percentage) }}%
        </span>
      </div>
      <div class="batch-task-actions">
        <Button v-if="failedTasks.length > 0" variant="secondary" size="sm" @click="retryAllFailed">
          <RefreshCcw class="size-3.5" />
          重试失败 ({{ failedTasks.length }})
        </Button>
        <Button v-if="activeTasks.length > 0" variant="ghost" size="sm" @click="cancelAllActive">
          <XCircle class="size-3.5" />
          全部取消
        </Button>
        <slot name="actions" />
      </div>
    </header>

    <div
      ref="viewport"
      class="batch-task-table-wrap"
      :style="{ '--batch-row-height': `${BATCH_ROW_HEIGHT}px` }"
      tabindex="0"
      role="region"
      aria-label="当前任务列表"
      @scroll.passive="onScroll"
    >
      <table
        class="batch-task-table batch-task-table-virtual"
        :class="{
          'batch-task-table-font': kind === 'font',
          'batch-task-table-image': kind === 'image',
          'batch-task-table-compact': ['image', 'pdf', 'video'].includes(kind)
        }"
        :aria-rowcount="totalCount + 1"
      >
        <thead>
          <tr>
            <th class="batch-col-name">名称</th>
            <th class="batch-col-size">转换前 → 转换后</th>
            <th class="batch-col-spec">{{ kind === 'font' ? '输出格式' : '规格' }}</th>
            <th v-if="kind === 'font'" class="batch-col-font-compression">压缩</th>
            <th class="batch-col-progress">进度</th>
            <th class="batch-col-status">状态</th>
            <th class="batch-col-actions"><span class="sr-only">操作</span></th>
          </tr>
        </thead>
        <tbody>
          <tr v-if="range.before" aria-hidden="true" class="batch-task-spacer">
            <td :colspan="kind === 'font' ? 7 : 6" :style="{ height: `${range.before}px` }" />
          </tr>
          <tr
            v-for="(row, index) in visibleRows"
            :key="row.key"
            :aria-rowindex="range.start + index + 2"
            :data-pending-key="row.pending && !row.task ? row.key : undefined"
            :tabindex="previewPath ? 0 : undefined"
            :aria-selected="
              previewPath ? previewPath === (row.task?.sourcePath ?? row.pending?.path) : undefined
            "
            :class="{
              'cursor-pointer':
                previewPath || (row.task?.kind === 'image' && row.task.status === 'completed'),
              'bg-muted': targetKey === row.key,
              'batch-task-row-skipped': row.task?.status === 'skipped'
            }"
            @click="previewRow(row)"
            @keydown.enter.self="previewRow(row)"
          >
            <td class="batch-col-name">
              <div class="batch-file-cell">
                <AppTooltip
                  v-if="sortable && row.pending && !row.task"
                  label="拖动排序或使用上下方向键"
                >
                  <button
                    class="touch-none cursor-grab text-muted-foreground active:cursor-grabbing"
                    :aria-label="'移动 ' + fileName(row.pending.path)"
                    @pointerdown.prevent="startMove($event, row.key)"
                    @pointermove="trackMove"
                    @pointerup="finishMove(true)"
                    @lostpointercapture="finishMove(false)"
                    @keydown.up.prevent="stepMove(row.key, -1)"
                    @keydown.down.prevent="stepMove(row.key, 1)"
                  >
                    <GripVertical class="size-4" />
                  </button>
                </AppTooltip>
                <component
                  :is="
                    row.task?.status === 'completed'
                      ? Check
                      : row.task
                        ? statusMeta[row.task.status].icon
                        : Circle
                  "
                  v-else
                  class="batch-status-icon"
                  :class="{
                    'text-muted-foreground': !row.task,
                    'semantic-success': row.task?.status === 'completed',
                    'text-signal-strong': row.task?.status === 'processing',
                    'semantic-warning': row.task?.status === 'skipped',
                    'semantic-danger': row.task?.status === 'failed'
                  }"
                />
                <div class="min-w-0">
                  <p
                    class="truncate font-medium"
                    :title="row.task?.sourcePath ?? row.pending?.path"
                  >
                    {{
                      row.task
                        ? taskLabel(row.task)
                        : row.pending?.label || fileName(row.pending?.path ?? '')
                    }}
                  </p>
                  <p
                    class="batch-file-path truncate"
                    :title="row.task?.sourcePath ?? row.pending?.path"
                  >
                    <template v-if="row.task?.kind === 'image' && row.task.outputPaths?.length">
                      {{ row.task.outputPaths.length }} 张 {{ extension(row.task.outputPaths[0]) }}
                    </template>
                    <template v-else>{{
                      row.pending?.detail ?? row.task?.sourcePath ?? row.pending?.path
                    }}</template>
                  </p>
                </div>
              </div>
            </td>
            <td class="batch-col-size" :class="{ 'text-muted-foreground': !row.task }">
              <span
                v-if="
                  row.task?.combinedSources && row.task.sourcePath !== row.task.combinedSources[0]
                "
                class="text-muted-foreground"
                >同一文件</span
              >
              <div v-else-if="row.task" class="batch-size-cell">
                <span
                  :class="{
                    'line-through text-muted-foreground':
                      row.task.status === 'completed' && row.task.outputSize !== undefined
                  }"
                >
                  {{ formatBytes(row.task.sourceSize) }}
                </span>
                <template v-if="row.task.outputSize !== undefined">
                  <ArrowRight class="size-3 shrink-0 text-muted-foreground" aria-hidden="true" />
                  <span>{{ formatBytes(row.task.outputSize) }}</span>
                  <span
                    v-if="rowSizeDelta(row.task)"
                    class="batch-size-delta"
                    :class="`batch-size-delta-${rowSizeDelta(row.task)!.tone}`"
                  >
                    {{ rowSizeDelta(row.task)!.label }}
                  </span>
                </template>
              </div>
              <div
                v-else-if="row.pending"
                class="batch-size-cell"
                :title="row.pending.metadataError"
              >
                <span>
                  {{
                    row.pending.metadataLoading ? '读取中…' : formatBytes(row.pending.sourceSize)
                  }}
                </span>
                <ArrowRight class="size-3.5" />
                <span>—</span>
              </div>
            </td>
            <td class="batch-col-spec" :title="row.task ? taskSpec(row.task) : row.pending?.spec">
              <template v-if="row.task">{{ taskSpec(row.task) }}</template>
              <slot v-else-if="row.pending" name="pending-spec" :item="row.pending">
                {{
                  row.pending.metadataLoading
                    ? '读取中…'
                    : row.pending.spec || extension(row.pending.path)
                }}
              </slot>
            </td>
            <td v-if="kind === 'font'" class="batch-col-font-compression">
              <template v-if="row.task">{{ taskFontCompression(row.task) }}</template>
              <slot v-else-if="row.pending" name="pending-font-compression" :item="row.pending">
                {{ row.pending.compression || '—' }}
              </slot>
            </td>
            <td class="batch-col-progress">
              <div v-if="row.task" class="batch-progress-cell">
                <Progress :value="taskProgressValue(row.task)" />
                <span>{{ taskProgressText(row.task) }}</span>
              </div>
              <span v-else class="batch-progress-idle">—</span>
              <p
                v-if="row.task?.failure"
                class="batch-failure-message"
                :title="row.task.failure.message"
              >
                {{ row.task.failure.message }}
              </p>
            </td>
            <td class="batch-col-status">
              <Badge
                v-if="row.task"
                :tone="statusMeta[row.task.status].tone"
                :title="row.task.skippedReason"
              >
                <component :is="statusMeta[row.task.status].icon" class="mr-1 size-3" />
                {{ statusMeta[row.task.status].label }}
              </Badge>
              <Badge v-else tone="neutral"><Clock3 class="mr-1 size-3" />待开始</Badge>
            </td>
            <td class="batch-col-actions" @click.stop>
              <div v-if="row.task" class="flex justify-end gap-1">
                <slot
                  v-if="row.task.status === 'completed' && !row.task.outputPaths?.length"
                  name="result-actions"
                  :task="row.task"
                />
                <AppTooltip
                  v-if="row.task.status === 'pending' || row.task.status === 'processing'"
                  label="取消任务"
                >
                  <Button
                    variant="ghost"
                    size="icon"
                    aria-label="取消任务"
                    @click="store.cancelTask(row.task.id)"
                  >
                    <XCircle class="size-4" />
                  </Button>
                </AppTooltip>
                <AppTooltip v-if="row.task.status === 'failed'" label="查看失败原因">
                  <Button
                    variant="ghost"
                    size="icon"
                    aria-label="查看失败原因"
                    @click="selectedFailure = row.task"
                  >
                    <TriangleAlert class="size-4" />
                  </Button>
                </AppTooltip>
                <AppTooltip v-if="row.task.status === 'failed'" label="重试任务">
                  <Button
                    variant="ghost"
                    size="icon"
                    aria-label="重试任务"
                    @click="store.retryTask(row.task.id)"
                  >
                    <RefreshCcw class="size-4" />
                  </Button>
                </AppTooltip>
                <AppTooltip v-if="row.task.status === 'completed'" label="打开输出位置">
                  <Button
                    variant="ghost"
                    size="icon"
                    aria-label="打开输出位置"
                    @click="store.openTaskOutput(row.task.id)"
                  >
                    <FolderOpen class="size-4" />
                  </Button>
                </AppTooltip>
              </div>
              <AppTooltip v-else-if="row.pending" label="移除">
                <Button
                  variant="ghost"
                  size="icon"
                  :aria-label="`移除 ${row.pending.label || fileName(row.pending.path)}${row.pending.spec ? `（${row.pending.spec}）` : ''}`"
                  @click="$emit('removePending', row.pending.id ?? row.pending.path)"
                >
                  <X class="size-4" />
                </Button>
              </AppTooltip>
            </td>
          </tr>
          <tr v-if="range.after" aria-hidden="true" class="batch-task-spacer">
            <td :colspan="kind === 'font' ? 7 : 6" :style="{ height: `${range.after}px` }" />
          </tr>
        </tbody>
      </table>
    </div>
    <slot name="preview" />
  </section>

  <Modal
    :open="Boolean(selectedFailure)"
    title="任务失败详情"
    @update:open="!$event && (selectedFailure = null)"
  >
    <div v-if="selectedFailure?.failure" class="mt-4 space-y-4 text-sm">
      <div class="failure-detail-banner">
        {{ selectedFailure.failure.message }}
        <span v-if="selectedFailure.failure.exitCode !== undefined">
          （退出码 {{ selectedFailure.failure.exitCode }}）
        </span>
      </div>
      <div>
        <p class="mb-1 text-xs font-medium text-muted-foreground">源文件</p>
        <p class="task-source-path break-all text-xs">{{ selectedFailure.sourcePath }}</p>
      </div>
      <div v-if="selectedFailure.failure.stderrTail">
        <p class="mb-1 text-xs font-medium text-muted-foreground">错误日志</p>
        <pre class="failure-detail-log">{{ selectedFailure.failure.stderrTail }}</pre>
      </div>
      <div class="flex justify-end gap-2 pt-1">
        <Button variant="secondary" size="sm" @click="copyFailureDetails">
          <Copy class="size-3.5" />
          复制错误详情
        </Button>
      </div>
    </div>
  </Modal>
</template>
