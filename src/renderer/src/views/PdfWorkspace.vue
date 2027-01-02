<script setup lang="ts">
import { workspaceAcceptsFile } from '../lib/media-drop'
import { computed } from 'vue'
import { Play, Plus, FolderInput } from '@lucide/vue'
import { PdfWorkspaceIcon } from '../lib/workspace-icons'
import type {
  CreateTasksRequest,
  PdfCompressionMode,
  PdfOperation,
  PdfImageFormat,
  PdfOptions
} from '../../../shared/types'
import { useAppStore } from '../stores/app'
import AdvancedSettingsPanel from '../components/ui/AdvancedSettingsPanel.vue'
import Button from '../components/ui/Button.vue'
import CurrentBatchTable from '../components/CurrentBatchTable.vue'
import DropFollowEffect from '../components/ui/DropFollowEffect.vue'
import OutputLocationControls from '../components/OutputLocationControls.vue'
import OutputSuffixField from '../components/OutputSuffixField.vue'
import SegmentedControl from '../components/ui/SegmentedControl.vue'
import { useWorkspaceDrop } from '../composables/useWorkspaceDrop'
import { useStartShortcut } from '../composables/useStartShortcut'
import { useTaskSubmission } from '../composables/useTaskSubmission'
import { settledBatchSourceItems } from '../lib/batch-sources'

const store = useAppStore()
const pendingPaths = computed<string[]>({
  get: () => (imageMode.value ? store.pendingPdfImagePaths : store.pendingPdfPaths),
  set: (value) => {
    if (imageMode.value) store.pendingPdfImagePaths = value
    else store.pendingPdfPaths = value
  }
})
const { starting, submit } = useTaskSubmission('pdf', pendingPaths, (path) => path)
const imageMode = computed(() => store.settings?.pdf.lastOptions.operation === 'images')
const pdfTasks = computed(() =>
  store.currentBatchTasks.pdf.filter(
    (task) => ((task.options as PdfOptions).operation === 'images') === imageMode.value
  )
)
const sortable = computed(() => imageMode.value || workspaceMode.value === 'merge')
function movePending(from: string, to: string): void {
  const paths = [...pendingPaths.value]
  const a = paths.indexOf(from)
  const b = paths.indexOf(to)
  if (a < 0 || b < 0 || a === b || starting.value) return
  paths.splice(b, 0, ...paths.splice(a, 1))
  pendingPaths.value = paths
  const pending = new Set(paths)
  store.batchInputOrder.pdf = [
    ...store.batchInputOrder.pdf.filter((id) => !pending.has(id)),
    ...paths
  ]
}
const pdfStartItems = computed(() => {
  if (pendingPaths.value.length > 0) {
    return pendingPaths.value.map((path) => ({ path, batchItemId: path }))
  }
  return settledBatchSourceItems(pdfTasks.value)
})
const pendingTableItems = computed(() => pendingPaths.value.map((path) => ({ path })))
type PdfWorkspaceMode = Exclude<PdfOperation, 'compress'> | PdfCompressionMode

const operationOptions = [
  { value: 'toImage', label: '转图片' },
  { value: 'lossless', label: '无损压缩' },
  { value: 'lossy', label: '有损压缩' },
  { value: 'merge', label: '合并 PDF' },
  { value: 'split', label: '逐页拆分' },
  { value: 'extract', label: '提取页面' },
  { value: 'delete', label: '删除页面' },
  { value: 'images', label: '图片合 PDF' }
]
const imageFormatOptions = [
  { value: 'png', label: 'PNG' },
  { value: 'jpeg', label: 'JPEG' },
  { value: 'webp', label: 'WebP' }
]

const workspaceMode = computed<PdfWorkspaceMode>(() => {
  const options = store.settings?.pdf.lastOptions
  if (!options) return 'toImage'
  if (options.operation !== 'compress') return options.operation
  return options.compressionMode
})
const emptyStateCopy = computed(() => {
  if (imageMode.value)
    return {
      title: '拖入需要合成 PDF 的图片',
      description: '每张图片占一页，拖动列表中的手柄调整顺序。'
    }
  if (workspaceMode.value === 'merge')
    return { title: '拖入需要合并的 PDF', description: '按列表顺序合并，拖动手柄调整顺序。' }
  if (workspaceMode.value === 'split')
    return { title: '拖入需要拆分的 PDF', description: '每页保存为一个独立的 PDF 文件。' }
  if (['extract', 'delete'].includes(workspaceMode.value))
    return { title: '拖入需要编辑的 PDF', description: '填写页码后，所有文件都会按相同规则处理。' }
  if (workspaceMode.value === 'toImage') {
    return {
      title: '拖入需要逐页转图片的 PDF',
      description: '每个页面都会独立导出，可选择 PNG、JPEG 或 WebP。'
    }
  }
  if (workspaceMode.value === 'lossy') {
    return {
      title: '拖入需要缩小体积的 PDF',
      description: '页面将重建为 JPEG 图片，适合图片型 PDF；文字选择和矢量内容不会保留。'
    }
  }
  return {
    title: '拖入需要无损压缩的 PDF',
    description: '重新整理 PDF 内部结构，不降低页面清晰度，也不改变文字和矢量内容。'
  }
})

function updatePdf(patch: Partial<PdfOptions>): void {
  if (!store.settings) return
  void store.updateSettings({
    pdf: { lastOptions: patch }
  })
}

function setWorkspaceMode(value: PdfWorkspaceMode): void {
  if (value !== 'lossless' && value !== 'lossy') {
    updatePdf({ operation: value })
    return
  }
  updatePdf({ operation: 'compress', compressionMode: value })
}

async function stageFiles(paths: string[]): Promise<void> {
  if (
    imageMode.value &&
    paths.length &&
    paths.every((path) => workspaceAcceptsFile('/pdf', path))
  ) {
    await store.updateSettings({ pdf: { lastOptions: { operation: 'toImage' } } })
    if (imageMode.value) return
  }
  const supported = paths.filter((path) =>
    workspaceAcceptsFile(imageMode.value ? '/image' : '/pdf', path)
  )
  if (supported.length !== paths.length && sortable.value && supported.length) {
    store.errorMessage = imageMode.value
      ? '图片合 PDF 只能添加支持的图片，本次未添加文件'
      : '合并 PDF 只能添加 PDF，本次未添加文件'
    return
  }
  if (supported.length === 0 && paths.length > 0) {
    store.errorMessage = imageMode.value ? '没有可导入的图片' : '没有可导入的 PDF 文件'
    return
  }
  const combined = [...new Set([...pendingPaths.value, ...supported])]
  if (combined.length > 500) {
    store.errorMessage = '单次最多添加 500 个文件'
    return
  }
  if (supported.length && pendingPaths.value.length === 0) store.prepareCurrentBatch('pdf')
  pendingPaths.value = combined
}

async function chooseFiles(): Promise<void> {
  try {
    await stageFiles(await window.api.selectFiles(imageMode.value ? 'image' : 'pdf'))
  } catch (error) {
    store.errorMessage = error instanceof Error ? error.message : String(error)
  }
}

function withPageVariable(template: string): string {
  return template.includes('{page}') ? template : `${template}-page-{page}`
}

async function startProcessing(): Promise<void> {
  if (!(await store.settingsReady())) return
  if (!store.settings || pdfStartItems.value.length === 0 || starting.value) return
  const settings = store.settings
  const startItems = pdfStartItems.value
  const options = { ...settings.pdf.lastOptions }
  const label = operationOptions.find((option) => option.value === workspaceMode.value)?.label ?? ''
  const request: CreateTasksRequest = {
    kind: 'pdf',
    sourcePaths: startItems.map((item) => item.path),
    batchItemIds: startItems.map((item) => item.batchItemId),
    outputMode: settings.common.outputMode,
    outputDirectory: settings.common.outputDirectory,
    outputSuffix: settings.pdf.outputSuffix,
    outputNameTemplate: ['toImage', 'split'].includes(options.operation)
      ? withPageVariable(settings.common.outputNameTemplate)
      : settings.common.outputNameTemplate,
    outputConflictPolicy: settings.common.outputConflictPolicy,
    presetName: label.includes('PDF') ? label : 'PDF ' + label,
    options
  }
  await submit(request)
}

const dragging = useWorkspaceDrop(stageFiles, { path: '/pdf', receivePaths: stageFiles })
useStartShortcut(startProcessing)
</script>

<template>
  <div class="video-drop-workspace" :class="{ 'video-drop-workspace-active': dragging }">
    <DropFollowEffect :active="dragging" />
    <section v-if="store.settings" class="video-config-panel" aria-label="PDF 处理设置">
      <div class="video-config-heading">
        <div class="config-heading-main">
          <label class="compact-field pdf-operation-field">
            <select
              aria-label="PDF 处理方式"
              :value="workspaceMode"
              :disabled="starting"
              @change="
                setWorkspaceMode(($event.target as HTMLSelectElement).value as PdfWorkspaceMode)
              "
            >
              <option v-for="option in operationOptions" :key="option.value" :value="option.value">
                {{ option.label }}
              </option>
            </select>
          </label>
          <AdvancedSettingsPanel label="PDF更多设置">
            <div class="advanced-settings-groups">
              <fieldset class="config-group advanced-settings-list">
                <legend>输出命名</legend>
                <div class="config-group-fields">
                  <OutputSuffixField kind="pdf" />
                </div>
              </fieldset>
            </div>
          </AdvancedSettingsPanel>
        </div>
        <div class="video-config-actions">
          <OutputLocationControls />
          <div class="start-processing-actions">
            <Button
              size="sm"
              :disabled="pdfStartItems.length === 0 || starting"
              @click="startProcessing"
            >
              <Play class="size-4" />
              {{
                starting
                  ? '正在准备…'
                  : `开始处理${pdfStartItems.length ? ` (${pdfStartItems.length})` : ''}`
              }}
            </Button>
          </div>
        </div>
      </div>
      <div class="config-switch-region">
        <Transition name="config-swap">
          <div :key="workspaceMode" class="config-mode-content">
            <div
              v-if="workspaceMode === 'toImage'"
              class="image-config-primary workspace-config-fields"
            >
              <SegmentedControl
                label="图片格式"
                :model-value="store.settings.pdf.lastOptions.imageFormat"
                :options="imageFormatOptions"
                @update:model-value="updatePdf({ imageFormat: $event as PdfImageFormat })"
              />
              <label class="compact-field">
                <span>分辨率</span>
                <select
                  :value="store.settings.pdf.lastOptions.dpi"
                  @change="updatePdf({ dpi: Number(($event.target as HTMLSelectElement).value) })"
                >
                  <option :value="72">72 DPI</option>
                  <option :value="96">96 DPI</option>
                  <option :value="144">144 DPI</option>
                  <option :value="200">200 DPI</option>
                  <option :value="300">300 DPI</option>
                  <option :value="600">600 DPI</option>
                </select>
              </label>
              <label
                class="compact-field"
                :class="{ 'opacity-45': store.settings.pdf.lastOptions.imageFormat === 'png' }"
              >
                <span>画质</span>
                <input
                  type="number"
                  min="1"
                  max="100"
                  :value="store.settings.pdf.lastOptions.imageQuality"
                  :disabled="store.settings.pdf.lastOptions.imageFormat === 'png'"
                  @change="
                    updatePdf({ imageQuality: Number(($event.target as HTMLInputElement).value) })
                  "
                />
              </label>
            </div>
            <div
              v-else-if="workspaceMode === 'lossy'"
              class="image-config-primary workspace-config-fields"
            >
              <label class="compact-field">
                <span>页面分辨率</span>
                <select
                  :value="store.settings.pdf.lastOptions.compressionDpi"
                  @change="
                    updatePdf({
                      compressionDpi: Number(($event.target as HTMLSelectElement).value)
                    })
                  "
                >
                  <option :value="96">96 DPI</option>
                  <option :value="144">144 DPI</option>
                  <option :value="200">200 DPI</option>
                  <option :value="300">300 DPI</option>
                </select>
              </label>
              <label class="compact-field">
                <span>画质</span>
                <input
                  type="number"
                  min="1"
                  max="100"
                  :value="store.settings.pdf.lastOptions.compressionQuality"
                  @change="
                    updatePdf({
                      compressionQuality: Number(($event.target as HTMLInputElement).value)
                    })
                  "
                />
              </label>
              <p class="pdf-lossy-note">
                页面将重建为 JPEG 图片，可显著缩小图片型
                PDF，但文字将无法选择，矢量内容也会被栅格化。
              </p>
            </div>
            <div v-else-if="imageMode" class="image-config-primary workspace-config-fields">
              <label class="compact-field"
                ><span>页面分辨率</span>
                <select
                  :value="store.settings.pdf.lastOptions.dpi"
                  @change="updatePdf({ dpi: Number(($event.target as HTMLSelectElement).value) })"
                >
                  <option v-for="dpi in [72, 96, 144, 200, 300, 600]" :key="dpi" :value="dpi">
                    {{ dpi }} DPI
                  </option>
                </select>
              </label>
              <label class="compact-field"
                ><span>JPEG 画质</span>
                <input
                  type="number"
                  min="1"
                  max="100"
                  :value="store.settings.pdf.lastOptions.imageQuality"
                  @change="
                    updatePdf({ imageQuality: Number(($event.target as HTMLInputElement).value) })
                  "
                />
              </label>
              <p class="config-mode-note">每张图片占一页，透明区域填充为白色。</p>
            </div>
            <div
              v-else-if="workspaceMode === 'extract' || workspaceMode === 'delete'"
              class="flex items-center gap-4 pb-5"
            >
              <label class="compact-field"
                ><span>{{ workspaceMode === 'delete' ? '删除页码' : '提取页码' }}</span>
                <input
                  type="text"
                  placeholder="例如 1,3-5"
                  :value="store.settings.pdf.lastOptions.pageRange"
                  @change="
                    updatePdf({ pageRange: ($event.target as HTMLInputElement).value.trim() })
                  "
                />
              </label>
              <p class="text-xs text-muted-foreground">
                {{
                  workspaceMode === 'delete'
                    ? '保留其余页面，至少留一页。'
                    : '按填写顺序导出为一个 PDF。'
                }}
              </p>
            </div>
            <p v-else-if="workspaceMode === 'merge'" class="config-mode-note">
              按列表顺序合并，以第一份文件为基础命名。
            </p>
            <p v-else-if="workspaceMode === 'split'" class="config-mode-note">
              每页单独保存为 PDF，放入同一个文件夹。
            </p>
            <p v-else class="config-mode-note">
              保留页面清晰度、文字和矢量内容，自动整理 PDF 内部结构，无需额外配置。
            </p>
          </div>
        </Transition>
      </div>
    </section>
    <div class="video-workspace-content workspace-scroll-content">
      <CurrentBatchTable
        v-if="pendingPaths.length || pdfTasks.length"
        kind="pdf"
        :pending-items="pendingTableItems"
        :tasks="pdfTasks"
        :sortable="sortable && !starting"
        @move-pending="movePending"
        @remove-pending="pendingPaths = pendingPaths.filter((item) => item !== $event)"
      >
        <template #actions>
          <div class="flex items-center gap-1">
            <Button variant="secondary" size="sm" @click="chooseFiles">
              <Plus class="size-3.5" />添加文件
            </Button>
            <Button v-if="pendingPaths.length" variant="ghost" size="sm" @click="pendingPaths = []">
              清空待处理
            </Button>
          </div>
        </template>
      </CurrentBatchTable>

      <div v-else class="video-drop-prompt" :class="{ 'video-drop-prompt-active': dragging }">
        <div class="video-drop-icon">
          <FolderInput v-if="dragging" class="size-8" />
          <PdfWorkspaceIcon v-else class="size-8" />
        </div>
        <p class="text-lg font-semibold">
          {{
            dragging ? (imageMode ? '松开即可添加图片' : '松开即可添加 PDF') : emptyStateCopy.title
          }}
        </p>
        <p class="mt-1 text-sm text-muted-foreground">{{ emptyStateCopy.description }}</p>
        <Button class="mt-5" @click="chooseFiles">{{
          imageMode ? '选择图片' : '选择 PDF 文件'
        }}</Button>
      </div>
    </div>
  </div>
</template>
