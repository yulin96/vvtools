import { computed, ref } from 'vue'
import { defineStore } from 'pinia'
import { TASK_KINDS } from '../../../shared/types'
import type {
  AppSettings,
  AppSettingsPatch,
  CreateTasksRequest,
  DesktopNavigation,
  FontConversionSubsetPreset,
  FontFormat,
  FontOptions,
  ImageInputFile,
  MediaInspection,
  MediaTask,
  RenameFileInfo,
  RuntimeCapabilities,
  TaskKind,
  TaskProgressUpdate,
  TaskStateUpdate,
  UpdateState
} from '../../../shared/types'

export interface TaskSubmissionResult {
  handledPaths: string[]
  handledBatchItemIds: string[]
}

export interface PendingFontItem {
  id: string
  path: string
  outputFormat: FontFormat
  subsetPreset?: FontConversionSubsetPreset
}

export interface ToastAction {
  label: string
  to?: string
}

function serializable<T>(value: T): T {
  return JSON.parse(JSON.stringify(value)) as T
}

function friendlyErrorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error)
}

function submissionNotice(
  skippedCount: number,
  rejected: Pick<MediaInspection, 'error'>[]
): string {
  const parts: string[] = []
  if (skippedCount > 0) {
    parts.push(`${skippedCount} 个文件因输出已存在而未开始，已保留在待处理列表`)
  }
  if (rejected.length === 1) parts.push(rejected[0].error?.trim() || '1 个文件无法处理')
  else if (rejected.length > 1) {
    const reasons = new Map<string, number>()
    for (const item of rejected) {
      const reason = item.error?.trim() || '未提供具体原因'
      reasons.set(reason, (reasons.get(reason) ?? 0) + 1)
    }
    const details = Array.from(reasons, ([reason, count]) =>
      reasons.size === 1 ? reason : `${reason}（${count} 个文件）`
    )
    parts.push(`${rejected.length} 个文件无法处理：${details.join('；')}`)
  }
  return parts.join('；') || '没有可处理的文件'
}

export function reconcileCurrentBatchTaskIds(
  currentIds: string[],
  previousTasks: MediaTask[],
  nextTasks: MediaTask[],
  kind: TaskKind
): string[] {
  const previousById = new Map(previousTasks.map((task) => [task.id, task]))
  const nextById = new Map(nextTasks.map((task) => [task.id, task]))
  const nextByBatchItemId = new Map<string, string[]>()
  for (const task of nextTasks) {
    if (task.kind !== kind || !task.batchItemId) continue
    nextByBatchItemId.set(task.batchItemId, [
      ...(nextByBatchItemId.get(task.batchItemId) ?? []),
      task.id
    ])
  }
  return [
    ...new Set(
      currentIds.flatMap((id) => {
        if (nextById.get(id)?.kind === kind) return [id]
        const batchItemId = previousById.get(id)?.batchItemId
        return batchItemId ? (nextByBatchItemId.get(batchItemId) ?? []) : []
      })
    )
  ]
}

export const useAppStore = defineStore('app', () => {
  const tasks = ref<MediaTask[]>([])
  const settings = ref<AppSettings | null>(null)
  const capabilities = ref<RuntimeCapabilities | null>(null)
  const appVersion = ref('')
  const currentReleaseNotes = ref('')
  const updateState = ref<UpdateState>({ status: 'idle' })
  const updateDialog = ref<'available' | 'downloaded' | 'failed' | null>(null)
  const errorMessage = ref('')
  const toastMessage = ref('')
  const toastAction = ref<ToastAction | null>(null)
  let toastTimer: ReturnType<typeof setTimeout> | undefined
  const pendingImageInputs = ref<ImageInputFile[]>([])
  const pastedImagePaths = ref(new Set<string>())
  const pendingVideoPaths = ref<string[]>([])
  const pendingSpritePaths = ref<string[]>([])
  const pendingAudioPaths = ref<string[]>([])
  const pendingPdfPaths = ref<string[]>([])
  const pendingPdfImagePaths = ref<string[]>([])
  const pendingFontItems = ref<PendingFontItem[]>([])
  const pendingRenameFiles = ref<RenameFileInfo[]>([])
  const renaming = ref(false)
  const renameInspections = ref(0)
  const currentBatchTaskIds = ref(
    Object.fromEntries(TASK_KINDS.map((kind) => [kind, [] as string[]])) as Record<
      TaskKind,
      string[]
    >
  )
  const submitting = ref<Record<TaskKind, boolean>>({
    image: false,
    audio: false,
    video: false,
    sprite: false,
    pdf: false,
    font: false
  })
  const batchInputOrder = ref(
    Object.fromEntries(TASK_KINDS.map((kind) => [kind, [] as string[]])) as Record<
      TaskKind,
      string[]
    >
  )
  let unsubscribe: (() => void) | null = null
  let unsubscribeProgress: (() => void) | null = null
  let unsubscribeUpdates: (() => void) | null = null
  let taskSequence = 0
  let promptedAvailableVersion = ''
  let promptedDownloadedVersion = ''
  let promptedFailedVersion = ''

  const activeCount = computed(
    () => tasks.value.filter((task) => ['pending', 'processing'].includes(task.status)).length
  )
  const tasksById = computed(() => new Map(tasks.value.map((task) => [task.id, task])))
  const currentBatchTasks = computed<Record<TaskKind, MediaTask[]>>(() => {
    return Object.fromEntries(
      TASK_KINDS.map((kind) => [
        kind,
        currentBatchTaskIds.value[kind].flatMap((id) => {
          const task = tasksById.value.get(id)
          return task ? [task] : []
        })
      ])
    ) as Record<TaskKind, MediaTask[]>
  })
  const updateDescription = computed(() => {
    if (updateState.value.status === 'checking') return '正在检查新版本…'
    if (updateState.value.status === 'available') {
      return `发现新版本 ${updateState.value.version ?? ''}`
    }
    if (updateState.value.status === 'downloading') {
      return `正在下载新版本：${updateState.value.percent ?? 0}%`
    }
    if (updateState.value.status === 'downloaded') {
      return `新版本 ${updateState.value.version ?? ''} 已下载，重启后安装`
    }
    if (updateState.value.status === 'error') {
      if (updateState.value.version) return '自动更新失败，可前往 GitHub 手动下载'
      return updateState.value.message
        ? `检查更新失败：${updateState.value.message}`
        : '检查更新失败，请稍后重试'
    }
    if (updateState.value.status === 'unsupported') return '开发模式下不检查更新'
    if (updateState.value.status === 'not-available') return '当前已是最新版本'
    return `当前版本：${appVersion.value || '…'}`
  })
  const updateButtonLabel = computed(() => {
    if (updateState.value.status === 'checking') return '检查中'
    if (updateState.value.status === 'available')
      return updateState.value.manualInstall ? '下载安装包' : '下载更新'
    if (updateState.value.status === 'downloading') return `${updateState.value.percent ?? 0}%`
    if (updateState.value.status === 'downloaded') return '重启安装'
    if (updateState.value.status === 'error' && updateState.value.version) return '手动下载'
    return '检查更新'
  })

  function appendCurrentBatchTasks(nextTasks: MediaTask[]): void {
    for (const kind of TASK_KINDS) {
      const incoming = nextTasks.filter((task) => task.kind === kind)
      if (!incoming.length) continue
      const ids = new Set(currentBatchTaskIds.value[kind])
      const retries = new Map<string, string>()
      for (const task of incoming) {
        if (task.retryOf && ids.has(task.retryOf)) retries.set(task.retryOf, task.id)
        ids.add(task.id)
      }
      // Follow a retry chain backwards so its latest attempt keeps the original position.
      for (const [previous, retry] of [...retries].reverse()) {
        retries.set(previous, retries.get(retry) ?? retry)
      }
      currentBatchTaskIds.value[kind] = [...new Set([...ids].map((id) => retries.get(id) ?? id))]
    }
  }

  function prepareCurrentBatch(kind: TaskKind): void {
    const currentTasks = currentBatchTasks.value[kind]
    if (
      currentTasks.length > 0 &&
      currentTasks.every((task) => !['pending', 'processing'].includes(task.status))
    ) {
      currentBatchTaskIds.value[kind] = []
      batchInputOrder.value[kind] = []
    }
  }

  function applyTasksSnapshot(nextTasks: MediaTask[]): void {
    const previousTasks = tasks.value
    const previousById = tasksById.value
    for (const kind of TASK_KINDS) {
      const nextIds = reconcileCurrentBatchTaskIds(
        currentBatchTaskIds.value[kind],
        previousTasks,
        nextTasks,
        kind
      )
      const currentIds = currentBatchTaskIds.value[kind]
      if (
        nextIds.length !== currentIds.length ||
        nextIds.some((id, index) => id !== currentIds[index])
      ) {
        currentBatchTaskIds.value[kind] = nextIds
      }
    }
    tasks.value = nextTasks.map((task) => {
      const previous = previousById.get(task.id)
      if (!previous) return task
      updateExistingTask(previous, task)
      return previous
    })
  }

  function updateExistingTask(previous: MediaTask, next: MediaTask): void {
    if (previous === next) return
    for (const key of Object.keys(previous)) {
      if (!(key in next)) delete (previous as unknown as Record<string, unknown>)[key]
    }
    Object.assign(previous, next)
  }

  function applyTaskUpdate(update: TaskStateUpdate | TaskProgressUpdate): void {
    if (update.sequence <= taskSequence) return
    taskSequence = update.sequence
    if ('tasks' in update) {
      if (!update.removedTaskIds) {
        applyTasksSnapshot(update.tasks)
        appendCurrentBatchTasks(
          update.tasks.filter(
            (task) =>
              task.desktopRequestId || task.status === 'pending' || task.status === 'processing'
          )
        )
        return
      }
      const existing = tasksById.value
      if (
        !update.removedTaskIds.some((id) => existing.has(id)) &&
        update.tasks.every((task) => existing.has(task.id))
      ) {
        for (const task of update.tasks) updateExistingTask(existing.get(task.id)!, task)
        return
      }
      const removed = new Set(update.removedTaskIds)
      const replacements = new Map(update.tasks.map((task) => [task.id, task]))
      const knownIds = new Set(tasks.value.map((task) => task.id))
      const desktopTasks = update.tasks.filter(
        (task) => task.desktopRequestId && !knownIds.has(task.id)
      )
      const newDesktopBatch = desktopTasks.filter(
        (task) =>
          !tasks.value.some(
            (previous) =>
              previous.desktopRequestId === task.desktopRequestId &&
              previous.batchItemId === task.batchItemId
          )
      )
      for (const kind of new Set(newDesktopBatch.map((task) => task.kind)))
        prepareCurrentBatch(kind)
      applyTasksSnapshot([
        ...tasks.value
          .filter((task) => !removed.has(task.id))
          .map((task) => replacements.get(task.id) ?? task),
        ...update.tasks.filter((task) => !knownIds.has(task.id))
      ])
      appendCurrentBatchTasks(desktopTasks)
    } else {
      const task = tasksById.value.get(update.id)
      if (task) task.progress = update.progress
    }
  }

  function appendUnknownTasks(nextTasks: MediaTask[]): void {
    const knownIds = new Set(tasks.value.map((task) => task.id))
    tasks.value.push(...nextTasks.filter((task) => !knownIds.has(task.id)))
  }

  async function initialize(): Promise<void> {
    let initializing = true
    const pendingUpdates: Array<TaskStateUpdate | TaskProgressUpdate> = []
    const receiveUpdate = (update: TaskStateUpdate | TaskProgressUpdate): void => {
      if (initializing) pendingUpdates.push(update)
      else applyTaskUpdate(update)
    }
    try {
      unsubscribe?.()
      unsubscribe = window.api.onTasksChanged(receiveUpdate)
      unsubscribeProgress?.()
      unsubscribeProgress = window.api.onTaskProgressChanged(receiveUpdate)
      const [snapshot, initialSettings, version, releaseNotes, recoveryNotice] = await Promise.all([
        window.api.getTasks(),
        window.api.getSettings(),
        window.api.getVersion(),
        window.api.getReleaseNotes(),
        window.api.getSettingsRecoveryNotice()
      ])
      taskSequence = snapshot.sequence
      tasks.value = snapshot.tasks
      for (const kind of TASK_KINDS) currentBatchTaskIds.value[kind] = []
      appendCurrentBatchTasks(
        snapshot.tasks.filter(
          (task) =>
            task.desktopRequestId || task.status === 'pending' || task.status === 'processing'
        )
      )
      for (const update of pendingUpdates) applyTaskUpdate(update)
      appendCurrentBatchTasks(
        tasks.value.filter((task) => task.status === 'pending' || task.status === 'processing')
      )
      pendingUpdates.length = 0
      initializing = false
      settings.value = initialSettings
      appVersion.value = version
      currentReleaseNotes.value = releaseNotes
      if (recoveryNotice) errorMessage.value = recoveryNotice
      unsubscribeUpdates?.()
      unsubscribeUpdates = window.api.onUpdateChanged(handleUpdateState)
      handleUpdateState(await window.api.getUpdateState())
      void refreshCapabilities()
    } catch (error) {
      dispose()
      reportError(error)
    } finally {
      initializing = false
      pendingUpdates.length = 0
    }
  }

  async function refreshCapabilities(): Promise<void> {
    try {
      capabilities.value = await window.api.getCapabilities()
    } catch (error) {
      reportError(error)
    }
  }

  function restageUnsubmitted(
    request: CreateTasksRequest,
    previous: MediaTask[],
    handled: Set<number>
  ): void {
    // A settled batch has no pending entries to preserve when the queue replaces it.
    if (!previous.length || request.continueBatchTaskId) return
    const oldIds = new Set(previous.map((task) => task.id))
    const kind = request.kind
    currentBatchTaskIds.value[kind] = currentBatchTaskIds.value[kind].filter(
      (id) => !oldIds.has(id)
    )
    if (request.kind === 'font') {
      const known = new Set(pendingFontItems.value.map((item) => item.id))
      const remaining = request.sources.flatMap((source, index) => {
        const id = request.batchItemIds?.[index] ?? `${source.path}:${index}`
        return handled.has(index) || known.has(id) ? [] : [{ ...source, id }]
      })
      pendingFontItems.value.unshift(...remaining)
    } else if (request.kind === 'image') {
      // Quick actions use request IDs, while staged images use their path as the row key.
      const pendingKeys = new Map(
        request.sources.flatMap((item, index) => {
          const id = request.batchItemIds?.[index]
          return id && !handled.has(index) ? [[id, item.path] as const] : []
        })
      )
      batchInputOrder.value.image = batchInputOrder.value.image.map(
        (id) => pendingKeys.get(id) ?? id
      )
      const known = new Set(pendingImageInputs.value.map((item) => item.path))
      pendingImageInputs.value.unshift(
        ...request.sources.filter((input, index) => !handled.has(index) && !known.has(input.path))
      )
    } else {
      const target = {
        video: pendingVideoPaths,
        sprite: pendingSpritePaths,
        audio: pendingAudioPaths,
        pdf:
          request.kind === 'pdf' && request.options.operation === 'images'
            ? pendingPdfImagePaths
            : pendingPdfPaths
      }[request.kind]
      const remaining = request.sourcePaths.filter((_, index) => !handled.has(index))
      target.value = [...new Set([...remaining, ...target.value])]
    }
  }

  async function submitTasks(request: CreateTasksRequest): Promise<TaskSubmissionResult | null> {
    try {
      const inspectedRequest = serializable(request)
      const current = currentBatchTasks.value[request.kind]
      const previous = current.some(
        (task) => task.status === 'pending' || task.status === 'processing'
      )
        ? []
        : current
      const order = batchInputOrder.value[request.kind]
      batchInputOrder.value[request.kind] = [
        ...new Set([
          ...order,
          ...current.map((task) => task.batchInputId ?? task.batchItemId ?? task.id),
          ...(request.batchItemIds ?? [])
        ])
      ]
      const inspections = await window.api.inspectTasks(inspectedRequest)
      const processable = inspections.filter((item) => item.valid)
      const skipped = inspections.filter((item) => item.skipped)
      const rejected = inspections.filter((item) => !item.valid && !item.skipped)
      if (processable.length === 0) {
        restageUnsubmitted(inspectedRequest, previous, new Set())
        errorMessage.value = submissionNotice(skipped.length, rejected)
        return { handledPaths: [], handledBatchItemIds: [] }
      }

      const inputMetadata = [
        ...new Map(
          processable.map((item) => [
            item.sourcePath,
            {
              path: item.sourcePath,
              width: item.outputWidth ?? item.width,
              height: item.outputHeight ?? item.height,
              inputWidth: item.width,
              inputHeight: item.height,
              frameCount: item.frameCount,
              sourceFrameCount: item.sourceFrameCount,
              maxRasterPixels: item.maxRasterPixels,
              sheetCount: item.sheetCount,
              pageCount: item.pageCount,
              fontCount: item.fontCount,
              fontInstances: item.fontInstances?.length ? item.fontInstances : undefined
            }
          ])
        ).values()
      ]
      const submission: CreateTasksRequest =
        inspectedRequest.kind === 'image'
          ? {
              ...inspectedRequest,
              sources: inspectedRequest.sources.filter((_, index) => inspections[index]?.valid),
              batchItemIds: inspectedRequest.batchItemIds?.filter(
                (_, index) => inspections[index]?.valid
              ),
              inputMetadata
            }
          : inspectedRequest.kind === 'font'
            ? {
                ...inspectedRequest,
                sources: inspectedRequest.sources.filter((_, index) => inspections[index]?.valid),
                batchItemIds: inspectedRequest.batchItemIds?.filter(
                  (_, index) => inspections[index]?.valid
                ),
                inputMetadata
              }
            : {
                ...inspectedRequest,
                sourcePaths: inspectedRequest.sourcePaths.filter(
                  (_, index) => inspections[index]?.valid
                ),
                batchItemIds: inspectedRequest.batchItemIds?.filter(
                  (_, index) => inspections[index]?.valid
                ),
                inputMetadata
              }

      if (rejected.length || skipped.length) {
        submission.excludedSourcePaths = inspections
          .filter((item) => !item.valid)
          .map((item) => item.sourcePath)
      }
      const createdTasks = await window.api.createTasks(serializable(submission))
      const createdByPath = new Map<string, MediaTask[]>()
      for (const task of createdTasks) {
        for (const path of task.combinedSources ?? [task.sourcePath]) {
          const group = createdByPath.get(path)
          if (group) group.push(task)
          else createdByPath.set(path, [task])
        }
      }
      const handledInputs = inspections.flatMap((inspection, index) => {
        if (!inspection.valid) return []
        const batchInputId = inspectedRequest.batchItemIds?.[index]
        const handled = createdByPath.get(inspection.sourcePath)?.some((task) => {
          if (task.combinedSources?.length) return true
          if (batchInputId !== undefined) {
            return (task.batchInputId ?? task.batchItemId) === batchInputId
          }
          return (
            inspectedRequest.kind !== 'font' ||
            (task.options as FontOptions).outputFormat ===
              inspectedRequest.sources[index].outputFormat
          )
        })
        return handled ? [{ inspection, batchInputId, index }] : []
      })
      const handledPaths = handledInputs.map(({ inspection }) => inspection.sourcePath)
      const handledBatchItemIds = handledInputs.flatMap(({ batchInputId }) =>
        batchInputId === undefined ? [] : [batchInputId]
      )
      restageUnsubmitted(
        inspectedRequest,
        previous,
        new Set(handledInputs.map((item) => item.index))
      )
      appendUnknownTasks(createdTasks)
      appendCurrentBatchTasks(createdTasks)
      const skippedCount = skipped.length + (processable.length - handledInputs.length)
      if (skippedCount > 0 || rejected.length > 0) {
        errorMessage.value = submissionNotice(skippedCount, rejected)
      }
      return { handledPaths, handledBatchItemIds }
    } catch (error) {
      reportError(error)
      return null
    }
  }

  // A field's change event on blur can still be saving when Start is clicked.
  const pendingSettings = new Set<Promise<AppSettings>>()
  async function updateSettings(input: AppSettingsPatch): Promise<void> {
    let saving: Promise<AppSettings> | undefined
    try {
      saving = window.api.updateSettings(serializable(input))
      pendingSettings.add(saving)
      settings.value = await saving
    } catch (error) {
      reportError(error)
    } finally {
      if (saving) pendingSettings.delete(saving)
    }
  }

  async function settingsReady(): Promise<boolean> {
    const results = await Promise.allSettled(pendingSettings)
    return results.every((result) => result.status === 'fulfilled')
  }

  async function cancelTask(id: string): Promise<void> {
    try {
      await window.api.cancelTask(id)
    } catch (error) {
      reportError(error)
    }
  }

  async function cancelTasks(ids: string[]): Promise<void> {
    const uniqueIds = [...new Set(ids)]
    if (!uniqueIds.length) return
    await Promise.allSettled(uniqueIds.map((id) => cancelTask(id)))
  }

  async function retryTask(id: string): Promise<void> {
    try {
      const task = await window.api.retryTask(id)
      if (task) {
        appendUnknownTasks([task])
        const currentIds = currentBatchTaskIds.value[task.kind]
        currentBatchTaskIds.value[task.kind] = currentIds.includes(task.id)
          ? currentIds
          : currentIds.includes(id)
            ? currentIds.map((taskId) => (taskId === id ? task.id : taskId))
            : [...currentIds, task.id]
      }
    } catch (error) {
      reportError(error)
    }
  }

  async function retryTasks(ids: string[]): Promise<void> {
    const uniqueIds = [...new Set(ids)]
    if (!uniqueIds.length) return
    for (const id of uniqueIds) {
      await retryTask(id)
    }
  }

  async function openTaskOutput(id: string): Promise<void> {
    try {
      await window.api.openTaskOutput(id)
    } catch (error) {
      reportError(error)
    }
  }

  async function openOutputDirectory(): Promise<void> {
    try {
      await window.api.openOutputDirectory()
    } catch (error) {
      reportError(error)
    }
  }

  function handleUpdateState(state: UpdateState): void {
    updateState.value = state
    if (state.status === 'available' && state.version !== promptedAvailableVersion) {
      promptedAvailableVersion = state.version || 'latest'
      updateDialog.value = 'available'
    }
    if (state.status === 'downloaded' && state.version !== promptedDownloadedVersion) {
      promptedDownloadedVersion = state.version || 'latest'
      updateDialog.value = 'downloaded'
    }
    if (state.status === 'error' && state.version && state.version !== promptedFailedVersion) {
      promptedFailedVersion = state.version
      updateDialog.value = 'failed'
    }
  }

  async function requestUpdateAction(): Promise<void> {
    if (updateState.value.status === 'available') {
      updateDialog.value = 'available'
      return
    }
    if (updateState.value.status === 'downloaded') {
      updateDialog.value = 'downloaded'
      return
    }
    if (updateState.value.status === 'error' && updateState.value.version) {
      updateDialog.value = 'failed'
      return
    }
    if (updateState.value.status === 'checking' || updateState.value.status === 'downloading')
      return
    try {
      handleUpdateState(await window.api.checkForUpdates())
    } catch (error) {
      updateState.value = {
        status: 'error',
        manualInstall: updateState.value.manualInstall,
        message: error instanceof Error ? error.message : String(error)
      }
    }
  }

  async function confirmUpdateAction(): Promise<void> {
    const action = updateDialog.value
    updateDialog.value = null
    try {
      if (action === 'available') {
        await window.api.downloadUpdate()
      } else if (action === 'downloaded') {
        await window.api.installUpdate()
      } else if (action === 'failed') {
        await window.api.openReleasePage()
      }
    } catch (error) {
      reportError(error)
    }
  }

  function dispose(): void {
    clearTimeout(toastTimer)
    toastTimer = undefined
    unsubscribe?.()
    unsubscribe = null
    unsubscribeProgress?.()
    unsubscribeProgress = null
    unsubscribeUpdates?.()
    unsubscribeUpdates = null
  }

  function notify(message: string, action?: ToastAction): void {
    toastMessage.value = message
    toastAction.value = action ?? null
    clearTimeout(toastTimer)
    toastTimer = setTimeout(
      () => {
        toastMessage.value = ''
        toastAction.value = null
      },
      action ? 4200 : 2600
    )
  }

  function dismissToast(): void {
    clearTimeout(toastTimer)
    toastTimer = undefined
    toastMessage.value = ''
    toastAction.value = null
  }

  function reportError(error: unknown): void {
    errorMessage.value = friendlyErrorMessage(error)
  }

  function stageDesktopFiles(navigation: DesktopNavigation): void {
    if (navigation.path === '/settings' || !settings.value) return
    const kind = navigation.path.slice(1) as TaskKind
    const paths = [...new Set(navigation.paths ?? [])]
    if (paths.length && !navigation.preserveBatch) prepareCurrentBatch(kind)
    if (kind === 'image') {
      const known = new Set(pendingImageInputs.value.map((input) => input.path))
      pendingImageInputs.value.push(
        ...paths.filter((path) => !known.has(path)).map((path) => ({ path, relativeDirectory: '' }))
      )
    } else if (kind === 'font') {
      const known = new Set(pendingFontItems.value.map((input) => input.path))
      pendingFontItems.value.push(
        ...paths
          .filter((path) => !known.has(path))
          .map((path, index) => ({
            id: navigation.id + ':' + index,
            path,
            outputFormat: settings.value!.font.lastOptions.outputFormat
          }))
      )
    } else {
      const targets = { video: pendingVideoPaths, audio: pendingAudioPaths, pdf: pendingPdfPaths }
      const target = targets[kind as keyof typeof targets]
      if (target) target.value = [...new Set([...target.value, ...paths])]
    }
    if (navigation.notice) reportError(navigation.notice)
  }

  return {
    tasks,
    settings,
    capabilities,
    appVersion,
    currentReleaseNotes,
    updateState,
    updateDialog,
    updateDescription,
    updateButtonLabel,
    errorMessage,
    toastMessage,
    toastAction,
    notify,
    dismissToast,
    pendingImageInputs,
    pastedImagePaths,
    pendingVideoPaths,
    pendingSpritePaths,
    pendingAudioPaths,
    pendingPdfPaths,
    pendingPdfImagePaths,
    pendingFontItems,
    pendingRenameFiles,
    renaming,
    renameInspections,
    currentBatchTasks,
    submitting,
    batchInputOrder,
    stageDesktopFiles,
    reportError,
    prepareCurrentBatch,
    activeCount,
    initialize,
    refreshCapabilities,
    submitTasks,
    updateSettings,
    settingsReady,
    cancelTask,
    cancelTasks,
    retryTask,
    retryTasks,
    openTaskOutput,
    openOutputDirectory,
    requestUpdateAction,
    confirmUpdateAction,
    dispose
  }
})
