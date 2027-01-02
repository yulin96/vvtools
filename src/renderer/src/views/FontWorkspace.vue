<script setup lang="ts">
import { fileExtension, workspaceAcceptsFile } from '../lib/media-drop'
import { computed, reactive, ref, watch } from 'vue'
import { Play, Plus, FolderInput } from '@lucide/vue'
import { FontWorkspaceIcon } from '../lib/workspace-icons'
import type {
  CreateTasksRequest,
  FontConversionSubsetPreset,
  FontFormat,
  FontFormatSupport,
  FontOperation,
  FontOptions,
  FontSubsetChineseLevel,
  FontSubsetMode
} from '../../../shared/types'
import {
  FONT_SUBSET_CHINESE_PRESETS,
  FONT_SUBSET_CHINESE_PUNCTUATION,
  FONT_SUBSET_LATIN_BASIC,
  uniqueCharacters
} from '../../../shared/font-subset-presets'
import { useAppStore, type PendingFontItem } from '../stores/app'
import { fileName } from '../lib/utils'
import AdvancedSettingsPanel from '../components/ui/AdvancedSettingsPanel.vue'
import Button from '../components/ui/Button.vue'
import CurrentBatchTable from '../components/CurrentBatchTable.vue'
import DropFollowEffect from '../components/ui/DropFollowEffect.vue'
import FontInspector from '../components/FontInspector.vue'
import OutputLocationControls from '../components/OutputLocationControls.vue'
import OutputSuffixField from '../components/OutputSuffixField.vue'
import SegmentedControl from '../components/ui/SegmentedControl.vue'
import { useWorkspaceDrop } from '../composables/useWorkspaceDrop'
import { useStartShortcut } from '../composables/useStartShortcut'
import { useTaskSubmission } from '../composables/useTaskSubmission'
import { settledBatchSourceItems } from '../lib/batch-sources'

type FontWorkspaceMode = FontOperation | 'quickConvert'
type FontWorkspaceSection = 'process' | 'inspect'

const store = useAppStore()
const workspaceSection = ref<FontWorkspaceSection>('process')
const workspaceSectionOptions = [
  { value: 'process', label: '转换与压缩' },
  { value: 'inspect', label: '字体检查' }
]
const fontInspector = ref<InstanceType<typeof FontInspector> | null>(null)
const subsetTextarea = ref<HTMLTextAreaElement | null>(null)
const subsetValidationMessage = ref('')
const subsetTextDraft = ref('')
const subsetTextFileDraft = ref('')
const subsetExtraTextDraft = ref('')
const pendingItems = computed<PendingFontItem[]>({
  get: () => store.pendingFontItems,
  set: (value) => (store.pendingFontItems = value)
})
const { starting, submit } = useTaskSubmission(
  'font',
  pendingItems,
  (item) => item.id,
  'handledBatchItemIds'
)
const fontTasks = computed(() => store.currentBatchTasks.font)
const pendingTableItems = computed(() =>
  pendingItems.value.map((item) => ({
    id: item.id,
    path: item.path,
    spec: effectiveFormat(item.path, item.outputFormat)?.toUpperCase(),
    metadataError: formatIssue(item.path),
    compression:
      operation.value === 'convert' ? subsetPresetLabel(item.subsetPreset ?? 'none') : '—'
  }))
)
const mode = ref<FontOperation>('convert')
const modeOptions = [
  { value: 'convert', label: '字体转换' },
  { value: 'quickConvert', label: '快速转换' },
  { value: 'splitCollection', label: '字体拆分' },
  { value: 'variableStatic', label: '转静态字体' },
  { value: 'subset', label: '字体压缩' }
] satisfies Array<{ value: FontWorkspaceMode; label: string }>
const variableModeOptions = [
  { value: 'named', label: '命名实例' },
  { value: 'default', label: '默认实例' }
]
const subsetModeOptions = [
  { value: 'latin', label: '西文基础' },
  { value: 'chinese', label: '中文 + 西文' },
  { value: 'custom', label: '自定义' }
]
const subsetChineseLevelOptions = [
  { value: '3500', label: '常用 3500' },
  { value: '6500', label: '通用 6500' },
  { value: '8105', label: '完整 8105' }
]
const conversionSubsetOptions = [
  { value: 'none', label: '不压缩' },
  { value: 'latin', label: '西文基础' },
  { value: '3500', label: '中文 3500' },
  { value: '6500', label: '中文 6500' },
  { value: '8105', label: '中文 8105' }
] satisfies Array<{ value: FontConversionSubsetPreset; label: string }>
const quickConversionFormats: Partial<Record<FontFormat, FontFormat[]>> = {
  ttf: ['ttf', 'woff', 'woff2'],
  otf: ['otf', 'woff', 'woff2'],
  woff: ['woff', 'woff2']
}
const quickConvert = ref(false)

const operation = computed(() => store.settings?.font.lastOptions.operation ?? mode.value)
const sourcePaths = computed(() => [
  ...new Set(
    pendingItems.value.length
      ? pendingItems.value.map((item) => item.path)
      : settledBatchSourceItems(fontTasks.value).map((item) => item.path)
  )
])
const support = reactive(new Map<string, FontFormatSupport | string>())
watch(
  sourcePaths,
  async (paths, _, onCleanup) => {
    let stale = false
    onCleanup(() => {
      stale = true
    })
    const current = new Set(paths)
    for (const path of support.keys()) if (!current.has(path)) support.delete(path)
    for (const path of paths) {
      if (support.has(path)) continue
      let result: FontFormatSupport | string
      try {
        result = await window.api.getFontFormatSupport(path)
      } catch (error) {
        result = error instanceof Error ? error.message : '无法读取字体文件'
      }
      if (stale) return
      support.set(path, result)
    }
  },
  { immediate: true }
)

function formatIssue(path: string): string | undefined {
  const info = support.get(path)
  if (typeof info === 'string') return info
  if (info?.collection && operation.value !== 'splitCollection') return '请切换到字体拆分'
  return undefined
}

function formatsFor(path: string): FontFormat[] {
  const info = support.get(path)
  return info && typeof info !== 'string' && !formatIssue(path) ? info.formats : []
}

function effectiveFormat(path: string, desired: FontFormat): FontFormat | undefined {
  const formats = formatsFor(path)
  if (formats.includes(desired)) return desired
  if (!formats.length) return undefined
  return quickConvert.value && (desired === 'ttf' || desired === 'otf') ? formats[0] : 'woff2'
}

const commonFormats = computed(() => {
  if (sourcePaths.value.some((path) => !support.has(path))) return []
  const lists = sourcePaths.value.map(formatsFor).filter((formats) => formats.length)
  const formats: FontFormat[] = lists[0] ?? (sourcePaths.value.length ? [] : ['woff', 'woff2'])
  return formats
    .filter((format) => lists.every((list) => list.includes(format)))
    .map((value) => ({ value, label: value.toUpperCase() }))
})
const defaultFormat = computed(() => {
  const preferred = store.settings?.font.lastOptions.outputFormat
  return commonFormats.value.find((item) => item.value === preferred)?.value ?? 'woff2'
})

const requestedItems = computed<PendingFontItem[]>(() => {
  if (pendingItems.value.length > 0) return pendingItems.value
  const batchSources = settledBatchSourceItems(fontTasks.value)
  const paths = batchSources.map((item) => item.path)
  if (quickConvert.value) {
    return paths.flatMap((path) =>
      (quickConversionFormats[pathExtension(path) as FontFormat] ?? []).map((outputFormat) => {
        const existing = fontTasks.value.find(
          (task) =>
            task.sourcePath === path &&
            (task.options as FontOptions).outputFormat === effectiveFormat(path, outputFormat)
        )
        return {
          id: existing?.batchInputId ?? existing?.batchItemId ?? `${path}:${outputFormat}`,
          path,
          outputFormat,
          subsetPreset: '8105' as const
        }
      })
    )
  }
  return batchSources.map((source) => {
    return {
      id: source.batchItemId,
      path: source.path,
      outputFormat: store.settings?.font.lastOptions.outputFormat ?? 'woff2',
      subsetPreset: 'none' as const
    }
  })
})
const fontStartItems = computed(() => {
  if (sourcePaths.value.some((path) => !support.has(path))) return []
  return requestedItems.value.flatMap((item) => {
    const outputFormat = effectiveFormat(item.path, item.outputFormat)
    return outputFormat ? [{ ...item, outputFormat }] : []
  })
})
const selectedMode = computed<FontWorkspaceMode>(() =>
  quickConvert.value ? 'quickConvert' : operation.value
)
watch(
  () => store.settings?.font.lastOptions.subsetText,
  (value) => (subsetTextDraft.value = value ?? ''),
  { immediate: true }
)
watch(
  () => store.settings?.font.lastOptions.subsetTextFile,
  (value) => (subsetTextFileDraft.value = value ?? ''),
  { immediate: true }
)
watch(
  () => store.settings?.font.lastOptions.subsetExtraText,
  (value) => (subsetExtraTextDraft.value = value ?? ''),
  { immediate: true }
)
const subsetMode = computed(
  () => store.settings?.font.lastOptions.subsetMode ?? ('chinese' as FontSubsetMode)
)
const subsetChineseLevel = computed(
  () => store.settings?.font.lastOptions.subsetChineseLevel ?? ('3500' as FontSubsetChineseLevel)
)
const subsetPresetText = computed(() => {
  if (subsetMode.value === 'latin') {
    return uniqueCharacters(FONT_SUBSET_LATIN_BASIC, subsetExtraTextDraft.value)
  }
  if (subsetMode.value === 'chinese') {
    return uniqueCharacters(
      FONT_SUBSET_LATIN_BASIC,
      FONT_SUBSET_CHINESE_PUNCTUATION,
      FONT_SUBSET_CHINESE_PRESETS[subsetChineseLevel.value],
      subsetExtraTextDraft.value
    )
  }
  return uniqueCharacters(
    store.settings?.font.lastOptions.subsetIncludeLatin ? FONT_SUBSET_LATIN_BASIC : '',
    subsetTextDraft.value
  )
})
const subsetScopeDescription = computed(() => {
  if (subsetMode.value === 'latin') {
    return `英文大小写、数字、常用符号、盲文与方块字符 · 所选范围包含 ${[...subsetPresetText.value].length} 个字符`
  }
  if (subsetMode.value === 'chinese') {
    return `规范汉字 ${subsetChineseLevel.value} + 西文与常用标点 · 所选范围包含 ${[...subsetPresetText.value].length} 个字符`
  }
  if (subsetTextFileDraft.value) {
    return `使用 ${fileName(subsetTextFileDraft.value)}${store.settings?.font.lastOptions.subsetIncludeLatin ? '，同时保留西文基础' : ''}`
  }
  return subsetTextDraft.value
    ? `所选范围包含 ${[...subsetPresetText.value].length} 个字符`
    : '输入实际会使用的文字，或选择 TXT 文本文件'
})
const emptyStateCopy = computed(() => {
  if (quickConvert.value) {
    return {
      title: '拖入字体并快速生成网页格式',
      description: 'TTF/OTF 自动生成原格式、WOFF 和 WOFF2，WOFF 自动生成 WOFF 和 WOFF2。'
    }
  }
  if (operation.value === 'splitCollection') {
    return {
      title: '拖入需要拆分的字体集合',
      description: '将 TTC 或 OTC 集合中的每个字体分别输出为独立文件。'
    }
  }
  if (operation.value === 'variableStatic') {
    return {
      title: '拖入需要静态化的可变字体',
      description: '按命名实例或默认实例，将可变字体导出为普通静态字体。'
    }
  }
  if (operation.value === 'subset') {
    return {
      title: '拖入需要压缩的字体',
      description: '使用预设字符范围，或按输入文本与 TXT 文件生成字体子集。'
    }
  }
  return {
    title: '拖入需要转换格式的字体',
    description: '按字体轮廓导出 TTF 或 OTF，也可生成 WOFF 和 WOFF2。'
  }
})

function updateFont(patch: Partial<FontOptions>): void {
  if (!store.settings) return
  if (
    patch.operation !== undefined ||
    patch.subsetMode !== undefined ||
    (typeof patch.subsetText === 'string' && patch.subsetText.trim()) ||
    (typeof patch.subsetTextFile === 'string' && patch.subsetTextFile.trim())
  ) {
    subsetValidationMessage.value = ''
  }
  if (patch.outputFormat) {
    const outputFormat = patch.outputFormat
    pendingItems.value = pendingItems.value.map((item) => ({ ...item, outputFormat }))
  }
  void store.updateSettings({
    font: { lastOptions: patch }
  })
}

function setMode(value: FontWorkspaceMode): void {
  if (value === 'quickConvert') {
    quickConvert.value = true
    mode.value = 'convert'
    updateFont({ operation: 'convert' })
    return
  }
  quickConvert.value = false
  mode.value = value
  updateFont({ operation: value })
}

function pathExtension(path: string): string {
  return fileExtension(path).slice(1)
}

function stageFiles(paths: string[]): void {
  const supported = paths.filter((path) => workspaceAcceptsFile('/font', path))
  if (supported.length === 0 && paths.length > 0) {
    store.errorMessage = '没有可导入的字体文件'
    return
  }
  const quickIgnoredCount = quickConvert.value
    ? supported.filter((path) => !quickConversionFormats[pathExtension(path) as FontFormat]).length
    : 0
  const stagedItems: PendingFontItem[] = quickConvert.value
    ? supported.flatMap((path) => {
        const formats = quickConversionFormats[pathExtension(path) as FontFormat]
        return (formats ?? []).map((outputFormat) => ({
          id: crypto.randomUUID(),
          path,
          outputFormat,
          subsetPreset: '8105' as const
        }))
      })
    : supported.map((path) => ({
        id: crypto.randomUUID(),
        path,
        outputFormat: store.settings?.font.lastOptions.outputFormat ?? 'woff2',
        subsetPreset: 'none' as const
      }))
  if (stagedItems.length === 0 && paths.length > 0) {
    store.errorMessage = '快速转换仅支持 TTF、OTF 和 WOFF 字体'
    return
  }
  if (pendingItems.value.length + stagedItems.length > 500) {
    store.errorMessage = '单次最多添加 500 个字体转换任务'
    return
  }
  if (stagedItems.length && pendingItems.value.length === 0) store.prepareCurrentBatch('font')
  pendingItems.value = [...pendingItems.value, ...stagedItems]
  if (quickIgnoredCount > 0) {
    store.errorMessage = '快速转换已忽略 WOFF2、TTC 或 OTC 文件'
  }
}

function updatePendingFormat(id: string, outputFormat: FontFormat): void {
  pendingItems.value = pendingItems.value.map((item) =>
    item.id === id ? { ...item, outputFormat } : item
  )
}

function updatePendingSubset(id: string, subsetPreset: FontConversionSubsetPreset): void {
  pendingItems.value = pendingItems.value.map((item) =>
    item.id === id ? { ...item, subsetPreset } : item
  )
}

function subsetPresetLabel(value: FontConversionSubsetPreset): string {
  return conversionSubsetOptions.find((option) => option.value === value)?.label ?? '不压缩'
}

function removePending(id: string): void {
  pendingItems.value = pendingItems.value.filter((item) => item.id !== id)
}

async function chooseFiles(): Promise<void> {
  try {
    stageFiles(await window.api.selectFiles('font'))
  } catch (error) {
    store.errorMessage = error instanceof Error ? error.message : String(error)
  }
}

async function chooseTextFile(): Promise<void> {
  try {
    const path = await window.api.selectTextFile()
    if (path) {
      subsetTextDraft.value = ''
      subsetTextFileDraft.value = path
      subsetValidationMessage.value = ''
      updateFont({ subsetMode: 'custom', subsetTextFile: path, subsetText: '' })
    }
  } catch (error) {
    store.errorMessage = error instanceof Error ? error.message : String(error)
  }
}

function updateSubsetTextDraft(value: string): void {
  subsetTextDraft.value = value
  if (value) subsetTextFileDraft.value = ''
  subsetValidationMessage.value = ''
}

function saveSubsetText(): void {
  updateFont({ subsetText: subsetTextDraft.value, subsetTextFile: '' })
}

function updateSubsetExtraTextDraft(value: string): void {
  subsetExtraTextDraft.value = value
}

function saveSubsetExtraText(): void {
  updateFont({ subsetExtraText: subsetExtraTextDraft.value })
}

function clearTextFile(): void {
  subsetTextFileDraft.value = ''
  updateFont({ subsetTextFile: '' })
}

function withVariable(template: string, variable: '{index}' | '{instance}'): string {
  return template.includes(variable)
    ? template
    : `${template}-${variable === '{index}' ? 'font-{index}' : '{instance}'}`
}

async function startProcessing(): Promise<void> {
  if (!store.settings || fontStartItems.value.length === 0 || starting.value) return
  const settings = store.settings
  // Include unreadable inputs in preflight so their paths stay protected and their rows keep their order.
  const startItems = requestedItems.value.map((item) => ({
    ...item,
    outputFormat: effectiveFormat(item.path, item.outputFormat) ?? item.outputFormat
  }))
  const selectedOperation = operation.value
  const subsetText = subsetTextDraft.value
  const subsetTextFile = subsetText.trim() ? '' : subsetTextFileDraft.value
  const options = {
    ...settings.font.lastOptions,
    operation: selectedOperation,
    subsetExtraText: subsetExtraTextDraft.value,
    subsetText,
    subsetTextFile
  }
  if (
    selectedOperation === 'subset' &&
    options.subsetMode === 'custom' &&
    !subsetText.trim() &&
    !subsetTextFile.trim()
  ) {
    subsetValidationMessage.value = '请输入需要保留的字符，或选择 TXT 文本文件'
    store.errorMessage = ''
    subsetTextarea.value?.focus()
    return
  }
  subsetValidationMessage.value = ''
  const request: CreateTasksRequest = {
    kind: 'font',
    sources: startItems.map(({ path, outputFormat, subsetPreset }) => ({
      path,
      outputFormat,
      subsetPreset: selectedOperation === 'convert' ? subsetPreset : undefined
    })),
    batchItemIds: startItems.map((item) => item.id),
    outputMode: settings.common.outputMode,
    outputDirectory: settings.common.outputDirectory,
    outputSuffix: settings.font.outputSuffix,
    outputNameTemplate:
      selectedOperation === 'splitCollection'
        ? withVariable(settings.common.outputNameTemplate, '{index}')
        : selectedOperation === 'variableStatic'
          ? withVariable(settings.common.outputNameTemplate, '{instance}')
          : settings.common.outputNameTemplate,
    outputConflictPolicy: settings.common.outputConflictPolicy,
    presetName: modeOptions.find((item) => item.value === selectedMode.value)?.label ?? '字体处理',
    options
  }
  await submit(request)
}

const dragging = useWorkspaceDrop(
  (paths) => {
    if (workspaceSection.value === 'inspect') void fontInspector.value?.openDroppedFiles(paths)
    else stageFiles(paths)
  },
  { path: '/font', receivePaths: stageFiles }
)
useStartShortcut(() => {
  if (workspaceSection.value === 'process') void startProcessing()
})
</script>

<template>
  <div class="video-drop-workspace" :class="{ 'video-drop-workspace-active': dragging }">
    <DropFollowEffect :active="dragging" />
    <section class="font-workspace-section-switcher" aria-label="字体工作区">
      <SegmentedControl
        label="字体工作区"
        :model-value="workspaceSection"
        :options="workspaceSectionOptions"
        hide-label
        @update:model-value="workspaceSection = $event as FontWorkspaceSection"
      />
    </section>
    <section
      v-if="store.settings"
      v-show="workspaceSection === 'process'"
      class="video-config-panel"
      aria-label="字体处理设置"
    >
      <div class="video-config-heading">
        <div class="config-heading-main">
          <SegmentedControl
            class="font-operation-segments"
            label="字体处理方式"
            :model-value="selectedMode"
            :options="modeOptions"
            hide-label
            @update:model-value="setMode($event as FontWorkspaceMode)"
          />
          <AdvancedSettingsPanel label="字体更多设置">
            <div class="advanced-settings-groups">
              <fieldset class="config-group advanced-settings-list">
                <legend>输出命名</legend>
                <div class="config-group-fields">
                  <OutputSuffixField kind="font" />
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
              :disabled="fontStartItems.length === 0 || starting"
              @click="startProcessing"
            >
              <Play class="size-4" />
              {{
                starting
                  ? '正在准备…'
                  : `开始处理${fontStartItems.length ? ` (${fontStartItems.length})` : ''}`
              }}
            </Button>
          </div>
        </div>
      </div>
      <div class="config-switch-region">
        <Transition name="config-swap">
          <div
            :key="selectedMode"
            class="image-config-primary font-config-primary"
            :class="{ 'font-config-primary-subset': operation === 'subset' }"
          >
            <fieldset v-if="operation === 'subset'" class="config-group">
              <legend class="sr-only">字体子集文本</legend>
              <div class="font-subset-config">
                <SegmentedControl
                  class="font-subset-mode-control"
                  label="字符范围"
                  :model-value="subsetMode"
                  :options="subsetModeOptions"
                  @update:model-value="updateFont({ subsetMode: $event as FontSubsetMode })"
                />
                <SegmentedControl
                  v-if="subsetMode === 'chinese'"
                  class="font-subset-level-control"
                  label="中文范围"
                  :model-value="subsetChineseLevel"
                  :options="subsetChineseLevelOptions"
                  @update:model-value="
                    updateFont({ subsetChineseLevel: $event as FontSubsetChineseLevel })
                  "
                />
                <p class="font-subset-summary">
                  {{ subsetScopeDescription }}。仅保留所选范围内的字符。
                </p>
                <label v-if="subsetMode !== 'custom'" class="font-subset-extra-field">
                  <span>补充字符（可选）</span>
                  <input
                    :value="subsetExtraTextDraft"
                    placeholder="品牌名、生僻字或特殊符号"
                    @input="updateSubsetExtraTextDraft(($event.target as HTMLInputElement).value)"
                    @change="saveSubsetExtraText"
                  />
                </label>
                <div v-else class="font-subset-custom-fields">
                  <label class="font-subset-textarea">
                    <span>自定义字符</span>
                    <textarea
                      ref="subsetTextarea"
                      :value="subsetTextDraft"
                      rows="2"
                      placeholder="输入实际会使用的文字，或选择 TXT 文本文件"
                      :aria-invalid="Boolean(subsetValidationMessage)"
                      :aria-describedby="subsetValidationMessage ? 'font-subset-error' : undefined"
                      @input="updateSubsetTextDraft(($event.target as HTMLTextAreaElement).value)"
                      @change="saveSubsetText"
                    />
                  </label>
                  <p
                    v-if="subsetValidationMessage"
                    id="font-subset-error"
                    class="font-subset-error"
                    role="alert"
                  >
                    {{ subsetValidationMessage }}
                  </p>
                  <div class="font-subset-file-picker">
                    <Button variant="secondary" size="sm" @click="chooseTextFile">
                      {{ subsetTextFileDraft ? '更换 TXT 文件' : '选择 TXT 文件' }}
                    </Button>
                    <span v-if="subsetTextFileDraft" class="truncate text-xs text-muted-foreground">
                      {{ fileName(subsetTextFileDraft) }}
                    </span>
                    <Button
                      v-if="subsetTextFileDraft"
                      variant="ghost"
                      size="sm"
                      @click="clearTextFile"
                    >
                      清除
                    </Button>
                  </div>
                  <label class="font-subset-latin-checkbox">
                    <input
                      type="checkbox"
                      :checked="store.settings.font.lastOptions.subsetIncludeLatin"
                      @change="
                        updateFont({
                          subsetIncludeLatin: ($event.target as HTMLInputElement).checked
                        })
                      "
                    />
                    <span>同时保留西文基础</span>
                  </label>
                </div>
              </div>
            </fieldset>
            <fieldset class="config-group">
              <legend class="sr-only">{{ quickConvert ? '快速转换规则' : '输出格式' }}</legend>
              <div class="config-group-fields">
                <SegmentedControl
                  v-if="!quickConvert && commonFormats.length"
                  label="输出格式"
                  :model-value="defaultFormat"
                  :options="commonFormats"
                  @update:model-value="updateFont({ outputFormat: $event as FontFormat })"
                />
                <span v-else-if="!quickConvert" class="text-muted-foreground" role="status">{{
                  sourcePaths.some((path) => !support.has(path))
                    ? '正在识别字体…'
                    : formatIssue(sourcePaths[0]) || '没有兼容的输出格式'
                }}</span>
                <div v-else class="font-quick-convert-summary" aria-label="快速转换规则">
                  <span> <strong>TTF</strong> → TTF、WOFF、WOFF2</span>
                  <span> <strong>OTF</strong> → OTF、WOFF、WOFF2</span>
                  <span> <strong>WOFF</strong> → WOFF、WOFF2</span>
                  <span class="text-muted-foreground">
                    仅保留中文 8105、西文与常用标点，移除范围外的字符。
                  </span>
                </div>
                <SegmentedControl
                  v-if="operation === 'variableStatic'"
                  label="实例"
                  :model-value="store.settings.font.lastOptions.variableInstanceMode"
                  :options="variableModeOptions"
                  @update:model-value="
                    updateFont({ variableInstanceMode: $event as 'named' | 'default' })
                  "
                />
              </div>
            </fieldset>
          </div>
        </Transition>
      </div>
    </section>
    <div
      v-show="workspaceSection === 'process'"
      class="video-workspace-content workspace-scroll-content"
    >
      <CurrentBatchTable
        v-if="pendingItems.length || fontTasks.length"
        kind="font"
        :pending-items="pendingTableItems"
        :tasks="fontTasks"
        @remove-pending="removePending"
      >
        <template #pending-spec="{ item }">
          <select
            v-if="formatsFor(item.path).length"
            class="pending-font-format-select"
            :value="(item.spec || 'WOFF2').toLowerCase()"
            :aria-label="`${item.label || item.path} 的转换类型（当前 ${item.spec}）`"
            @change="
              updatePendingFormat(
                item.id || item.path,
                ($event.target as HTMLSelectElement).value as FontFormat
              )
            "
          >
            <option v-for="format in formatsFor(item.path)" :key="format" :value="format">
              {{ format.toUpperCase() }}
            </option>
          </select>
          <span v-else>{{ item.metadataError || '正在识别字体…' }}</span>
        </template>
        <template #pending-font-compression="{ item }">
          <select
            v-if="operation === 'convert'"
            class="pending-font-compression-select"
            :value="pendingItems.find((pending) => pending.id === item.id)?.subsetPreset ?? 'none'"
            :aria-label="`${item.label || item.path} 的压缩范围`"
            @change="
              updatePendingSubset(
                item.id || item.path,
                ($event.target as HTMLSelectElement).value as FontConversionSubsetPreset
              )
            "
          >
            <option
              v-for="option in conversionSubsetOptions"
              :key="option.value"
              :value="option.value"
            >
              {{ option.label }}
            </option>
          </select>
          <span v-else>—</span>
        </template>
        <template #actions>
          <div class="flex items-center gap-1">
            <Button variant="secondary" size="sm" @click="chooseFiles">
              <Plus class="size-3.5" />添加字体
            </Button>
            <Button v-if="pendingItems.length" variant="ghost" size="sm" @click="pendingItems = []">
              清空待处理
            </Button>
          </div>
        </template>
      </CurrentBatchTable>

      <div v-else class="video-drop-prompt" :class="{ 'video-drop-prompt-active': dragging }">
        <div class="video-drop-icon">
          <FolderInput v-if="dragging" class="size-8" />
          <FontWorkspaceIcon v-else class="size-8" />
        </div>
        <p class="text-lg font-semibold">
          {{ dragging ? '松开即可添加字体' : emptyStateCopy.title }}
        </p>
        <p class="mt-1 text-sm text-muted-foreground">{{ emptyStateCopy.description }}</p>
        <Button class="mt-5" @click="chooseFiles">选择字体文件</Button>
      </div>
    </div>

    <FontInspector v-show="workspaceSection === 'inspect'" ref="fontInspector" />
  </div>
</template>
