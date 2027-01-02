<script setup lang="ts">
import { computed, ref, onMounted, onBeforeUnmount, watch } from 'vue'
import {
  Check,
  Copy,
  Columns2,
  ClipboardPaste,
  FolderPlus,
  PanelRightClose,
  PanelRightOpen,
  Play,
  Plus,
  FolderInput
} from '@lucide/vue'
import ImageComparison from '../components/ImageComparison.vue'
import ImageSplitFields from '../components/ImageSplitFields.vue'
import ImageSplitPreview from '../components/ImageSplitPreview.vue'
import { splitPreview } from '../lib/image-split'
import Modal from '../components/ui/Modal.vue'
import { ImageWorkspaceIcon } from '../lib/workspace-icons'
import type {
  CreateTasksRequest,
  ImageCompressionMode,
  ImageFormat,
  ImageInputFile,
  ImageOptions,
  MediaTask,
  ImageResizeMode
} from '../../../shared/types'
import {
  DEFAULT_IMAGE_OPTIONS,
  DEFAULT_IMAGE_PRESETS,
  getImagePresetOptions
} from '../../../shared/constants'
import { useAppStore } from '../stores/app'
import { fileName } from '../lib/utils'
import Button from '../components/ui/Button.vue'
import CurrentBatchTable from '../components/CurrentBatchTable.vue'
import OutputLocationControls from '../components/OutputLocationControls.vue'
import OutputSuffixField from '../components/OutputSuffixField.vue'
import SegmentedControl from '../components/ui/SegmentedControl.vue'
import DropFollowEffect from '../components/ui/DropFollowEffect.vue'
import AppTooltip from '../components/ui/AppTooltip.vue'
import AdvancedSettingsPanel from '../components/ui/AdvancedSettingsPanel.vue'
import ToggleSwitch from '../components/ui/ToggleSwitch.vue'
import { useWorkspaceDrop } from '../composables/useWorkspaceDrop'
import { useStartShortcut } from '../composables/useStartShortcut'
import { useTaskSubmission } from '../composables/useTaskSubmission'
import { settledBatchSourceItems } from '../lib/batch-sources'

const store = useAppStore()
const windowPlatform = window.api.platform
const pastedInputs = store.pastedImagePaths
const pendingInputs = computed<ImageInputFile[]>({
  get: () => store.pendingImageInputs,
  set: (value) => (store.pendingImageInputs = value)
})
const { starting, submit } = useTaskSubmission('image', pendingInputs, (input) => input.path)
const compressionModeOptions = [
  { value: 'quality', label: '按画质' },
  { value: 'targetSize', label: '按文件大小' }
]
const resizeModeOptions = [
  { value: 'source', label: '原尺寸', title: '保持原始尺寸', ariaLabel: '保持原始尺寸' },
  { value: 'longEdge', label: '限制长边', title: '只缩小超过上限的图片' },
  { value: 'width', label: '宽度', title: '指定宽度', ariaLabel: '指定宽度' },
  { value: 'height', label: '高度', title: '指定高度', ariaLabel: '指定高度' },
  { value: 'percentage', label: '缩放', title: '按比例缩放', ariaLabel: '按比例缩放' }
]
const imageFormatOptions = [
  { value: 'original', label: '原格式' },
  { value: 'jpeg', label: 'JPEG' },
  { value: 'png', label: 'PNG' },
  { value: 'webp', label: 'WebP' },
  { value: 'avif', label: 'AVIF' }
]
const metadataModeOptions = [
  {
    value: 'colorProfile',
    label: '仅保留色彩配置',
    title: '仅保留色彩配置',
    ariaLabel: '仅保留色彩配置'
  },
  {
    value: 'strip',
    label: '全部移除',
    title: '移除所有元数据，文件可能更小',
    ariaLabel: '移除所有元数据，文件可能更小'
  },
  {
    value: 'all',
    label: '全部保留',
    title: '尽量保留所有元数据',
    ariaLabel: '尽量保留所有元数据'
  }
]
const saved = computed(() => store.settings?.imagePresets ?? [])
const presets = computed(() => [...saved.value, ...DEFAULT_IMAGE_PRESETS])
const editing = ref(false)
const editId = ref('')
const presetName = ref('')
const busy = ref(false)
const presetError = ref('')
const preview = ref<MediaTask>()
const copied = ref('')
let copyTimer: ReturnType<typeof setTimeout> | undefined

function editPreset(id: string): void {
  const preset = saved.value.find((p) => p.id === id)
  editId.value = preset?.id ?? ''
  presetName.value = preset?.name ?? ''
  presetError.value = ''
  editing.value = true
}

async function savePreset(remove = false): Promise<void> {
  if (!(await store.settingsReady()) || !store.settings || busy.value) return
  const name = presetName.value.trim()
  if (
    !remove &&
    (!name ||
      name === '自定义' ||
      presets.value.some((p) => p.name === name && p.id !== editId.value))
  ) {
    presetError.value = '请填写不重复的预设名称'
    return
  }
  const next = saved.value.filter((p) => p.id !== editId.value)
  if (!remove)
    next.unshift({
      id: editId.value || 'user-' + crypto.randomUUID(),
      name,
      options: { ...store.settings.image.lastOptions }
    })
  busy.value = true
  try {
    store.settings = await window.api.updateSettings({
      imagePresets: JSON.parse(JSON.stringify(next))
    })
    editing.value = false
    store.notify(remove ? '已删除预设' : editId.value ? `已更新预设「${name}」` : `已创建预设「${name}」`)
  } catch (error) {
    presetError.value = String(error)
  } finally {
    busy.value = false
  }
}

async function pasteImage(): Promise<void> {
  if (pendingInputs.value.length >= 500) return reportError('单次最多添加 500 张图片')
  try {
    const path = await window.api.pasteImage()
    pastedInputs.add(path)
    stageInputs([{ path, relativeDirectory: '' }])
  } catch (error) {
    reportError(error)
  }
}
function handlePaste(event: KeyboardEvent | ClipboardEvent): void {
  if (
    event.defaultPrevented ||
    editing.value ||
    preview.value ||
    document.querySelector('[role="dialog"]')
  )
    return
  if (
    event.target instanceof HTMLElement &&
    (event.target.isContentEditable || event.target.closest('input, textarea, select'))
  )
    return
  if (
    event instanceof KeyboardEvent &&
    (!(event.ctrlKey || event.metaKey) ||
      event.altKey ||
      event.shiftKey ||
      event.repeat ||
      event.key.toLowerCase() !== 'v')
  )
    return
  event.preventDefault()
  void pasteImage()
}
onMounted(() => {
  window.addEventListener('keydown', handlePaste)
  window.addEventListener('paste', handlePaste)
})
onBeforeUnmount(() => {
  window.removeEventListener('keydown', handlePaste)
  window.removeEventListener('paste', handlePaste)
  clearTimeout(copyTimer)
})

async function copyImage(id: string): Promise<void> {
  try {
    await window.api.copyImage(id)
    copied.value = id
    store.notify('已复制成品图片到剪贴板')
    clearTimeout(copyTimer)
    copyTimer = setTimeout(() => {
      copied.value = ''
    }, 1800)
  } catch (error) {
    reportError(error)
  }
}
const imageTasks = computed(() => store.currentBatchTasks.image)
const splitting = computed(() => store.settings?.image.lastOptions.splitEnabled)
const showSplitPreview = ref(true)
const previewExpanded = ref(false)
const selectedPath = ref('')
const previewPath = computed(() => {
  if (!splitting.value || !showSplitPreview.value) return ''
  const selected = selectedPath.value
  if (
    pendingInputs.value.some((input) => input.path === selected) ||
    imageTasks.value.some((task) => task.sourcePath === selected)
  )
    return selected
  return pendingInputs.value[0]?.path ?? imageTasks.value[0]?.sourcePath ?? ''
})
watch(previewPath, (path) => {
  if (path) selectedPath.value = path
  else previewExpanded.value = false
})

const splitDraft = ref<Partial<ImageOptions>>({})
const splitOptions = computed(() => ({ ...store.settings!.image.lastOptions, ...splitDraft.value }))
async function updateSplit(patch: Partial<ImageOptions>): Promise<void> {
  splitDraft.value = patch
  const draft = splitDraft.value
  await store.updateSettings({ image: { lastOptions: patch } })
  if (splitDraft.value === draft) splitDraft.value = {}
}
const imageStartItems = computed(() => {
  if (pendingInputs.value.length > 0) {
    return pendingInputs.value.map((input) => ({
      path: input.path,
      relativeDirectory: input.relativeDirectory,
      batchItemId: input.path
    }))
  }
  return settledBatchSourceItems(imageTasks.value)
})
const pendingTableItems = computed(() =>
  pendingInputs.value.map((input) => ({
    path: input.path,
    label: inputLabel(input),
    sourceSize: input.sourceSize,
    spec: input.width && input.height ? `${input.width} × ${input.height}` : undefined,
    detail:
      splitting.value && input.width && input.height
        ? splitPreview(splitOptions.value, input.width, input.height)
        : undefined,
    metadataLoading: input.metadataStatus === 'loading',
    metadataError: input.metadataError
  }))
)
const metadataQueue: string[] = []
const queuedMetadataPaths = new Set<string>()
let metadataWorkerCount = 0
const metadataConcurrency = 4
const formatLabel = computed(() => {
  const format = store.settings?.image.lastOptions.format
  return format === 'original' ? '保持原格式' : (format?.toUpperCase() ?? '')
})
const compressionLabel = computed(() => {
  const image = store.settings?.image.lastOptions
  if (!image) return ''
  return image.compressionMode === 'quality'
    ? `画质 ${image.quality}`
    : `不超过 ${image.targetSizeKb} KB`
})
const resizeLabel = computed(() => {
  const image = store.settings?.image.lastOptions
  if (!image || image.resizeMode === 'source') return '原始尺寸'
  if (image.resizeMode === 'longEdge') return `长边 ≤ ${image.width}px`
  if (image.resizeMode === 'width') return `宽 ${image.width}px`
  if (image.resizeMode === 'height') return `高 ${image.height}px`
  return `${image.percentage}%`
})
const activePresetId = computed(() => {
  if (!store.settings) return 'custom'
  return (
    presets.value.find((preset) =>
      imageOptionsEqual(preset.options, store.settings!.image.lastOptions)
    )?.id ?? 'custom'
  )
})
const activePresetName = computed(
  () => presets.value.find((preset) => preset.id === activePresetId.value)?.name ?? '自定义'
)

function imageOptionsEqual(left: Partial<ImageOptions>, right: ImageOptions): boolean {
  return (Object.keys(left) as (keyof ImageOptions)[]).every((key) => right[key] === left[key])
}

function resizeValueLabel(mode: ImageResizeMode): string {
  if (mode === 'longEdge') return '长边上限'
  if (mode === 'width') return '目标宽度'
  if (mode === 'height') return '目标高度'
  if (mode === 'percentage') return '缩放比例'
  return '目标尺寸'
}

function applyPreset(value: string | number): void {
  if (!store.settings) return
  const id = String(value)
  const options =
    id === 'custom'
      ? getImagePresetOptions(DEFAULT_IMAGE_OPTIONS)
      : presets.value.find((preset) => preset.id === id)?.options
  if (options) {
    splitDraft.value = {}
    void store.updateSettings({
      image: {
        lastOptions: options
      }
    })
  }
}

function updateImage(patch: Partial<ImageOptions>): void {
  if (!store.settings) return
  void store.updateSettings({
    image: {
      lastOptions: patch
    }
  })
}

function inputLabel(input: ImageInputFile): string {
  return input.relativeDirectory
    ? `${input.relativeDirectory}/${fileName(input.path)}`
    : fileName(input.path)
}

function stageInputs(inputs: ImageInputFile[]): void {
  if (inputs.length === 0) return
  const combined = new Map(pendingInputs.value.map((input) => [input.path, input]))
  const pathsToInspect: string[] = []
  for (const input of inputs) {
    const existing = combined.get(input.path)
    if (existing) continue
    combined.set(input.path, { ...input, metadataStatus: 'loading' })
    pathsToInspect.push(input.path)
  }
  if (combined.size > 500) {
    store.errorMessage = '单次最多添加 500 张图片'
    return
  }
  if (pathsToInspect.length && pendingInputs.value.length === 0) store.prepareCurrentBatch('image')
  pendingInputs.value = [...combined.values()]
  queueImageMetadata(pathsToInspect)
}

function queueImageMetadata(paths: string[]): void {
  for (const path of paths) {
    if (queuedMetadataPaths.has(path)) continue
    queuedMetadataPaths.add(path)
    metadataQueue.push(path)
  }
  while (metadataWorkerCount < metadataConcurrency && metadataQueue.length > 0) {
    metadataWorkerCount += 1
    void runMetadataWorker()
  }
}

async function runMetadataWorker(): Promise<void> {
  try {
    while (metadataQueue.length > 0) {
      const path = metadataQueue.shift()
      if (!path) continue
      try {
        const metadata = await window.api.inspectImageInput(path)
        const input = pendingInputs.value.find((item) => item.path === path)
        if (input)
          Object.assign(input, metadata, { metadataStatus: 'ready', metadataError: undefined })
      } catch (error) {
        const message = error instanceof Error ? error.message : String(error)
        const input = pendingInputs.value.find((item) => item.path === path)
        if (input) Object.assign(input, { metadataStatus: 'error', metadataError: message })
      } finally {
        queuedMetadataPaths.delete(path)
      }
    }
  } finally {
    metadataWorkerCount -= 1
    if (metadataQueue.length > 0) queueImageMetadata([])
  }
}

function reportError(error: unknown): void {
  store.errorMessage = error instanceof Error ? error.message : String(error)
}

async function chooseFiles(): Promise<void> {
  try {
    const paths = await window.api.selectFiles('image')
    stageInputs(paths.map((path) => ({ path, relativeDirectory: '' })))
  } catch (error) {
    reportError(error)
  }
}

async function chooseDirectory(): Promise<void> {
  try {
    const inputs = await window.api.selectImageDirectory()
    if (inputs.length === 0) return
    stageInputs(inputs)
  } catch (error) {
    reportError(error)
  }
}

async function startProcessing(): Promise<void> {
  if (!(await store.settingsReady())) return
  if (!store.settings || imageStartItems.value.length === 0 || starting.value) return
  const settings = store.settings
  const startItems = imageStartItems.value
  const request: CreateTasksRequest = {
    kind: 'image',
    sources: startItems.map(({ path, relativeDirectory }) => ({
      path,
      relativeDirectory
    })),
    batchItemIds: startItems.map((item) => item.batchItemId),
    outputMode: settings.common.outputMode,
    outputDirectory: settings.common.outputDirectory,
    outputSuffix: settings.image.outputSuffix,
    outputNameTemplate: settings.common.outputNameTemplate,
    outputConflictPolicy: settings.common.outputConflictPolicy,
    presetName: activePresetName.value,
    options: { ...settings.image.lastOptions }
  }
  await submit(request)
}

function removePending(path: string): void {
  pendingInputs.value = pendingInputs.value.filter((input) => input.path !== path)
}

async function receiveDroppedPaths(paths: string[]): Promise<void> {
  try {
    const inputs = await window.api.expandImageInputs(paths)
    if (inputs.length === 0 && paths.length > 0) {
      store.errorMessage = '没有可导入的图片文件'
      return
    }
    stageInputs(inputs)
  } catch (error) {
    reportError(error)
  }
}

const dragging = useWorkspaceDrop(receiveDroppedPaths, {
  path: '/image',
  receivePaths: (paths) => {
    if (paths.length > 0) {
      void window.api.expandImageInputs(paths).then(stageInputs).catch(reportError)
    }
  }
})
useStartShortcut(startProcessing)
</script>

<template>
  <div class="video-drop-workspace" :class="{ 'video-drop-workspace-active': dragging }">
    <DropFollowEffect :active="dragging" />
    <section v-if="store.settings" class="video-config-panel" aria-label="图片处理设置">
      <div class="video-config-heading">
        <div class="config-heading-main image-operation-heading">
          <SegmentedControl
            class="w-36"
            hide-label
            label="图片处理方式"
            :model-value="splitting ? 'split' : 'convert'"
            :options="[
              { value: 'convert', label: '压缩转换' },
              { value: 'split', label: '图片分割' }
            ]"
            @update:model-value="updateImage({ splitEnabled: $event === 'split' })"
          />
          <label class="compact-field w-28">
            <select
              aria-label="图片处理方案"
              :value="activePresetId"
              @change="applyPreset(($event.target as HTMLSelectElement).value)"
            >
              <option value="custom">自定义</option>
              <option v-for="preset in presets" :key="preset.id" :value="preset.id">
                {{ preset.name }}
              </option>
            </select>
          </label>
          <Button size="sm" variant="secondary" @click="editPreset(activePresetId)"
            >保存预设</Button
          >
          <AdvancedSettingsPanel label="图片更多设置">
            <div class="advanced-settings-groups">
              <fieldset class="config-group advanced-settings-list">
                <legend>文件与命名</legend>
                <div class="config-group-fields">
                  <ToggleSwitch
                    label="文件夹层级"
                    :model-value="store.settings.image.lastOptions.preserveStructure"
                    enabled-text="保留原文件夹"
                    disabled-text="全部放在一起"
                    @update:model-value="updateImage({ preserveStructure: $event })"
                  />
                  <OutputSuffixField kind="image" />
                </div>
              </fieldset>
              <fieldset class="config-group advanced-settings-list">
                <legend>画面与元数据</legend>
                <div class="config-group-fields">
                  <ToggleSwitch
                    v-if="!splitting && store.settings.image.lastOptions.resizeMode !== 'longEdge'"
                    label="小图是否放大"
                    :model-value="store.settings.image.lastOptions.allowEnlargement"
                    enabled-text="放大到目标尺寸"
                    disabled-text="保持原尺寸"
                    @update:model-value="updateImage({ allowEnlargement: $event })"
                  />
                  <SegmentedControl
                    label="元数据"
                    :model-value="store.settings.image.lastOptions.metadataMode"
                    :options="metadataModeOptions"
                    @update:model-value="
                      updateImage({ metadataMode: $event as ImageOptions['metadataMode'] })
                    "
                  />
                </div>
              </fieldset>
            </div>
          </AdvancedSettingsPanel>
          <span v-if="!splitting" class="config-summary truncate text-xs text-muted-foreground">
            {{ formatLabel }} · {{ compressionLabel }} · {{ resizeLabel }}
          </span>
        </div>
        <div class="video-config-actions">
          <OutputLocationControls />
          <div class="start-processing-actions">
            <Button
              size="sm"
              :disabled="imageStartItems.length === 0 || starting"
              @click="startProcessing"
            >
              <Play class="size-4" />
              {{
                starting
                  ? '正在准备…'
                  : `${splitting ? '开始分割' : '开始处理'}${imageStartItems.length ? ` (${imageStartItems.length})` : ''}`
              }}
            </Button>
          </div>
        </div>
      </div>
      <div class="image-config-primary">
        <ImageSplitFields
          v-if="splitting"
          :options="store.settings.image.lastOptions"
          @preview="splitDraft = $event"
          @update="updateSplit"
        />
        <fieldset v-if="!splitting" class="config-group">
          <legend class="sr-only">压缩</legend>
          <div class="config-group-fields config-group-fields-switch-input">
            <SegmentedControl
              label="压缩目标"
              :model-value="store.settings.image.lastOptions.compressionMode"
              :options="compressionModeOptions"
              @update:model-value="updateImage({ compressionMode: $event as ImageCompressionMode })"
            />
            <label class="compact-field">
              <span>{{
                store.settings.image.lastOptions.compressionMode === 'quality' ? '画质' : '大小上限'
              }}</span>
              <div class="number-field">
                <input
                  v-if="store.settings.image.lastOptions.compressionMode === 'quality'"
                  :value="store.settings.image.lastOptions.quality"
                  type="number"
                  min="1"
                  max="100"
                  @change="
                    updateImage({ quality: Number(($event.target as HTMLInputElement).value) })
                  "
                />
                <input
                  v-else
                  :value="store.settings.image.lastOptions.targetSizeKb"
                  type="number"
                  min="1"
                  max="100000"
                  @change="
                    updateImage({ targetSizeKb: Number(($event.target as HTMLInputElement).value) })
                  "
                />
                <span>{{
                  store.settings.image.lastOptions.compressionMode === 'quality' ? '/ 100' : 'KB'
                }}</span>
              </div>
            </label>
          </div>
        </fieldset>

        <fieldset v-if="!splitting" class="config-group">
          <legend class="sr-only">尺寸</legend>
          <div class="config-group-fields config-group-fields-switch-input">
            <label class="compact-field">
              <span>图片尺寸</span>
              <select
                :value="store.settings.image.lastOptions.resizeMode"
                @change="
                  updateImage({
                    resizeMode: ($event.target as HTMLSelectElement).value as ImageResizeMode
                  })
                "
              >
                <option v-for="mode in resizeModeOptions" :key="mode.value" :value="mode.value">
                  {{ mode.label }}
                </option>
              </select>
            </label>
            <label
              class="compact-field"
              :class="{ 'opacity-45': store.settings.image.lastOptions.resizeMode === 'source' }"
            >
              <span>{{ resizeValueLabel(store.settings.image.lastOptions.resizeMode) }}</span>
              <div class="number-field">
                <input
                  v-if="['width', 'longEdge'].includes(store.settings.image.lastOptions.resizeMode)"
                  :value="store.settings.image.lastOptions.width"
                  type="number"
                  min="1"
                  max="32768"
                  @change="
                    updateImage({ width: Number(($event.target as HTMLInputElement).value) })
                  "
                />
                <input
                  v-else-if="store.settings.image.lastOptions.resizeMode === 'height'"
                  :value="store.settings.image.lastOptions.height"
                  type="number"
                  min="1"
                  max="32768"
                  @change="
                    updateImage({ height: Number(($event.target as HTMLInputElement).value) })
                  "
                />
                <input
                  v-else-if="store.settings.image.lastOptions.resizeMode === 'percentage'"
                  :value="store.settings.image.lastOptions.percentage"
                  type="number"
                  min="1"
                  max="1000"
                  @change="
                    updateImage({ percentage: Number(($event.target as HTMLInputElement).value) })
                  "
                />
                <input v-else value="无需设置" disabled />
                <span
                  v-if="
                    ['width', 'height', 'longEdge'].includes(
                      store.settings.image.lastOptions.resizeMode
                    )
                  "
                  >px</span
                >
                <span v-else-if="store.settings.image.lastOptions.resizeMode === 'percentage'"
                  >%</span
                >
              </div>
            </label>
          </div>
        </fieldset>

        <fieldset class="config-group">
          <legend class="sr-only">输出</legend>
          <div class="config-group-fields config-group-fields-single">
            <SegmentedControl
              label="输出格式"
              :model-value="store.settings.image.lastOptions.format"
              :options="imageFormatOptions"
              @update:model-value="updateImage({ format: $event as ImageFormat })"
            />
          </div>
        </fieldset>
      </div>
      <p
        v-if="
          store.settings.common.outputMode === 'source' &&
          imageStartItems.some((item) => pastedInputs.has(item.path))
        "
        class="truncate pb-3 text-xs text-muted-foreground"
      >
        粘贴图片将保存到 {{ store.settings.common.outputDirectory }}
      </p>
      <p
        v-if="
          store.settings.image.lastOptions.format === 'original' &&
          imageStartItems.some((item) => /\.hei[cf]$/i.test(item.path))
        "
        class="pb-3 text-xs text-muted-foreground"
      >
        HEIC 和 HEIF 图片将保存为 JPEG。
      </p>
    </section>

    <Modal
      :open="editing"
      title="保存图片预设"
      description="保存当前图片参数，不改变输出位置和文件命名。"
      @update:open="editing = $event"
    >
      <form class="mt-5 grid gap-4" @submit.prevent="savePreset()">
        <label v-if="saved.length" class="compact-field"
          ><span>保存方式</span>
          <select :value="editId" @change="editPreset(($event.target as HTMLSelectElement).value)">
            <option value="">新建预设</option>
            <option v-for="p in saved" :key="p.id" :value="p.id">更新「{{ p.name }}」</option>
          </select>
        </label>
        <label class="compact-field"
          ><span>预设名称</span>
          <input v-model="presetName" required maxlength="40" placeholder="例如 文档配图" />
        </label>
        <p v-if="presetError" role="alert" class="text-xs text-destructive">{{ presetError }}</p>
        <div class="flex justify-end gap-2">
          <Button
            v-if="editId"
            variant="ghost"
            class="mr-auto text-destructive"
            :disabled="busy"
            @click="savePreset(true)"
            >删除预设</Button
          >
          <Button variant="secondary" @click="editing = false">取消</Button>
          <Button type="submit" :disabled="busy || !presetName.trim()">{{
            editId ? '更新预设' : '创建预设'
          }}</Button>
        </div>
      </form>
    </Modal>
    <ImageComparison v-if="preview" :task="preview" @close="preview = undefined" />
    <div class="video-workspace-content workspace-scroll-content">
      <CurrentBatchTable
        v-if="pendingInputs.length || imageTasks.length"
        kind="image"
        :pending-items="pendingTableItems"
        :tasks="imageTasks"
        :preview-path="previewPath"
        :preview-expanded="previewExpanded"
        @select-preview="selectedPath = $event"
        @preview-image="preview = $event"
        @remove-pending="removePending"
      >
        <template v-if="previewPath" #preview>
          <ImageSplitPreview
            v-model:expanded="previewExpanded"
            :path="previewPath"
            :options="splitOptions"
          />
        </template>
        <template #result-actions="{ task }">
          <AppTooltip label="对比原图与成品">
            <Button
              variant="ghost"
              size="icon"
              aria-label="对比原图与成品"
              @click="preview = task"
            >
              <Columns2 class="size-4" />
            </Button>
          </AppTooltip>
          <AppTooltip :label="copied === task.id ? '已复制' : '复制图片'">
            <Button
              variant="ghost"
              size="icon"
              aria-label="复制图片"
              @click="copyImage(task.id)"
            >
              <Check v-if="copied === task.id" class="size-4 semantic-success" /><Copy
                v-else
                class="size-4"
              />
            </Button>
          </AppTooltip>
        </template>
        <template #actions>
          <div class="flex items-center gap-1">
            <AppTooltip
              v-if="splitting"
              :label="showSplitPreview ? '隐藏分割预览' : '显示分割预览'"
              side="bottom"
            >
              <Button
                variant="ghost"
                size="icon"
                :aria-label="showSplitPreview ? '隐藏分割预览' : '显示分割预览'"
                :aria-pressed="showSplitPreview"
                @click="showSplitPreview = !showSplitPreview"
              >
                <PanelRightClose v-if="showSplitPreview" class="size-4" />
                <PanelRightOpen v-else class="size-4" />
              </Button>
            </AppTooltip>
            <AppTooltip
              :label="`粘贴图片 (${windowPlatform === 'darwin' ? '⌘V' : 'Ctrl+V'})`"
              side="bottom"
            >
              <Button
                variant="ghost"
                size="icon"
                aria-label="粘贴图片"
                @click="pasteImage"
                ><ClipboardPaste class="size-4"
              /></Button>
            </AppTooltip>
            <Button variant="secondary" size="sm" @click="chooseFiles">
              <Plus class="size-3.5" />添加图片
            </Button>
            <Button variant="secondary" size="sm" @click="chooseDirectory">
              <FolderPlus class="size-3.5" />添加文件夹
            </Button>
            <Button
              v-if="pendingInputs.length"
              variant="ghost"
              size="sm"
              @click="pendingInputs = []"
            >
              清空待处理
            </Button>
          </div>
        </template>
      </CurrentBatchTable>

      <div v-else class="video-drop-prompt" :class="{ 'video-drop-prompt-active': dragging }">
        <div class="video-drop-icon">
          <FolderInput v-if="dragging" class="size-8" />
          <ImageWorkspaceIcon v-else class="size-8" />
        </div>
        <p class="text-lg font-semibold">
          {{ dragging ? '松开即可添加图片或文件夹' : '拖入图片或文件夹' }}
        </p>
        <p class="mt-1 text-sm text-muted-foreground">
          支持 JPG、PNG、WebP、HEIC、HEIF 和 AVIF。也可按
          {{ windowPlatform === 'darwin' ? '⌘V' : 'Ctrl+V' }} 粘贴图片。
        </p>
        <div class="mt-5 flex items-center gap-2">
          <Button @click="chooseFiles">选择图片文件</Button>
          <Button variant="secondary" @click="pasteImage">粘贴图片</Button>
          <Button variant="secondary" @click="chooseDirectory">选择文件夹</Button>
        </div>
      </div>
    </div>
  </div>
</template>
