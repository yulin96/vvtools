<script setup lang="ts">
import { computed, nextTick, onMounted, ref, watch, type Component } from 'vue'
import { useRouter } from 'vue-router'
import { FocusScope } from 'reka-ui'
import {
  CornerDownLeft,
  FolderOpen,
  ListTodo,
  Monitor,
  Moon,
  PanelLeft,
  RefreshCw,
  Search,
  Settings,
  ShieldAlert,
  Sun
} from '@lucide/vue'
import {
  AudioWorkspaceIcon,
  FontWorkspaceIcon,
  ImageWorkspaceIcon,
  PdfWorkspaceIcon,
  RenameWorkspaceIcon,
  SpriteWorkspaceIcon,
  VideoWorkspaceIcon
} from '../lib/workspace-icons'
import type { ThemeMode } from '../lib/theme'
import { useAppStore } from '../stores/app'

interface CommandEntry {
  id: string
  group: string
  title: string
  subtitle?: string
  icon: Component
  keywords: string
  run: () => void
}

const props = defineProps<{
  themeMode: ThemeMode
  sidebarCollapsed: boolean
}>()

const emit = defineEmits<{
  close: []
  'update:themeMode': [mode: ThemeMode]
  toggleSidebar: []
  toggleTasks: []
}>()

const router = useRouter()
const store = useAppStore()
const isMac = window.api.platform === 'darwin'
const mod = isMac ? '⌘' : 'Ctrl+'

const query = ref('')
const activeIndex = ref(0)
const inputEl = ref<HTMLInputElement | null>(null)
const listEl = ref<HTMLElement | null>(null)

function close(): void {
  emit('close')
}

const allEntries = computed<CommandEntry[]>(() => {
  const entries: CommandEntry[] = [
    {
      id: 'nav:image',
      group: '工作区',
      title: '图片处理',
      subtitle: `${mod}1`,
      icon: ImageWorkspaceIcon,
      keywords: 'image photo compress split webp avif 图片 压缩 分割',
      run: () => {
        close()
        void router.push('/image')
      }
    },
    {
      id: 'nav:video',
      group: '工作区',
      title: '视频处理',
      subtitle: `${mod}2`,
      icon: VideoWorkspaceIcon,
      keywords: 'video mp4 gif webp trim 视频 转码 裁剪',
      run: () => {
        close()
        void router.push('/video')
      }
    },
    {
      id: 'nav:sprite',
      group: '工作区',
      title: '视频雪碧图',
      subtitle: `${mod}3`,
      icon: SpriteWorkspaceIcon,
      keywords: 'sprite sheet 雪碧图 截帧',
      run: () => {
        close()
        void router.push('/sprite')
      }
    },
    {
      id: 'nav:audio',
      group: '工作区',
      title: '音频处理',
      subtitle: `${mod}4`,
      icon: AudioWorkspaceIcon,
      keywords: 'audio mp3 wav flac m4a 音频 提取',
      run: () => {
        close()
        void router.push('/audio')
      }
    },
    {
      id: 'nav:pdf',
      group: '工作区',
      title: 'PDF 处理',
      subtitle: `${mod}5`,
      icon: PdfWorkspaceIcon,
      keywords: 'pdf merge split compress 合并 拆分 压缩',
      run: () => {
        close()
        void router.push('/pdf')
      }
    },
    {
      id: 'nav:font',
      group: '工作区',
      title: '字体处理',
      subtitle: `${mod}6`,
      icon: FontWorkspaceIcon,
      keywords: 'font woff2 ttf otf subset inspector 字体 压缩 检查',
      run: () => {
        close()
        void router.push('/font')
      }
    },
    {
      id: 'nav:rename',
      group: '工作区',
      title: '批量重命名',
      subtitle: `${mod}7`,
      icon: RenameWorkspaceIcon,
      keywords: 'rename batch 批量重命名 改名',
      run: () => {
        close()
        void router.push('/rename')
      }
    },
    {
      id: 'nav:settings',
      group: '工作区',
      title: '设置',
      subtitle: `${mod},`,
      icon: Settings,
      keywords: 'settings preferences 设置 偏好',
      run: () => {
        close()
        void router.push('/settings')
      }
    },
    {
      id: 'action:tasks',
      group: '快捷操作',
      title: '打开任务进度面板',
      subtitle: store.activeCount > 0 ? `${store.activeCount} 个进行中 · ${mod}J` : `${mod}J`,
      icon: ListTodo,
      keywords: 'tasks queue progress 任务 进度 面板',
      run: () => {
        close()
        emit('toggleTasks')
      }
    },
    {
      id: 'action:sidebar',
      group: '快捷操作',
      title: props.sidebarCollapsed ? '展开侧边栏' : '折叠侧边栏',
      subtitle: `${mod}\\`,
      icon: PanelLeft,
      keywords: 'sidebar collapse expand 侧边栏 折叠 展开',
      run: () => {
        close()
        emit('toggleSidebar')
      }
    },
    {
      id: 'action:open-output',
      group: '快捷操作',
      title: '打开默认输出文件夹',
      subtitle: store.settings?.common.outputDirectory,
      icon: FolderOpen,
      keywords: 'output folder directory 打开 输出 文件夹',
      run: () => {
        close()
        void store.openOutputDirectory()
      }
    }
  ]

  if (store.settings) {
    const isOverwrite = store.settings.common.outputConflictPolicy === 'overwrite'
    entries.push({
      id: 'action:conflict-toggle',
      group: '快捷操作',
      title: isOverwrite ? '关闭覆盖旧文件（切回自动编号）' : '开启覆盖旧文件模式',
      subtitle: isOverwrite ? '当前：覆盖旧文件' : '当前：自动编号',
      icon: ShieldAlert,
      keywords: 'overwrite conflict rename 覆盖 同名 冲突',
      run: () => {
        close()
        const next = isOverwrite ? 'rename' : 'overwrite'
        void store.updateSettings({ common: { outputConflictPolicy: next } })
        store.notify(next === 'overwrite' ? '已切换为覆盖旧文件模式' : '已切换为同名自动编号')
      }
    })
  }

  entries.push(
    {
      id: 'action:check-updates',
      group: '快捷操作',
      title: '检查软件更新',
      icon: RefreshCw,
      keywords: 'update version release 更新 检查版本',
      run: () => {
        close()
        void store.requestUpdateAction()
      }
    },
    {
      id: 'theme:system',
      group: '外观主题',
      title: '外观主题：跟随系统',
      subtitle: props.themeMode === 'system' ? '当前' : undefined,
      icon: Monitor,
      keywords: 'theme system auto 主题 跟随系统',
      run: () => {
        emit('update:themeMode', 'system')
        close()
      }
    },
    {
      id: 'theme:light',
      group: '外观主题',
      title: '外观主题：浅色模式',
      subtitle: props.themeMode === 'light' ? '当前' : undefined,
      icon: Sun,
      keywords: 'theme light 主题 浅色 亮色',
      run: () => {
        emit('update:themeMode', 'light')
        close()
      }
    },
    {
      id: 'theme:dark',
      group: '外观主题',
      title: '外观主题：深色模式',
      subtitle: props.themeMode === 'dark' ? '当前' : undefined,
      icon: Moon,
      keywords: 'theme dark 主题 深色 暗色',
      run: () => {
        emit('update:themeMode', 'dark')
        close()
      }
    }
  )

  return entries
})

const filteredEntries = computed(() => {
  const keyword = query.value.trim().toLowerCase()
  if (!keyword) return allEntries.value
  return allEntries.value.filter(
    (item) =>
      item.title.toLowerCase().includes(keyword) ||
      item.subtitle?.toLowerCase().includes(keyword) ||
      item.keywords.toLowerCase().includes(keyword)
  )
})

const groupedEntries = computed(() => {
  const groups: Array<{ label: string; items: Array<CommandEntry & { flatIndex: number }> }> = []
  const byGroup = new Map<string, Array<CommandEntry & { flatIndex: number }>>()
  filteredEntries.value.forEach((item, flatIndex) => {
    let list = byGroup.get(item.group)
    if (!list) {
      list = []
      byGroup.set(item.group, list)
      groups.push({ label: item.group, items: list })
    }
    list.push({ ...item, flatIndex })
  })
  return groups
})

watch(filteredEntries, () => {
  activeIndex.value = 0
})

function moveSelection(delta: number): void {
  const total = filteredEntries.value.length
  if (!total) return
  activeIndex.value = (activeIndex.value + delta + total) % total
  void nextTick(() => {
    const activeEl = listEl.value?.querySelector<HTMLElement>('.command-item.is-active')
    activeEl?.scrollIntoView({ block: 'nearest' })
  })
}

function executeActive(): void {
  filteredEntries.value[activeIndex.value]?.run()
}

onMounted(() => {
  void nextTick(() => inputEl.value?.focus())
})
</script>

<template>
  <div class="command-mask" @mousedown.self="close">
    <FocusScope as-child loop trapped @mount-auto-focus.prevent="inputEl?.focus()">
      <div
        class="command-dialog"
        role="dialog"
        aria-modal="true"
        aria-label="快速命令面板"
        @keydown.escape.prevent.stop="close"
        @keydown.down.prevent="moveSelection(1)"
        @keydown.up.prevent="moveSelection(-1)"
        @keydown.enter.prevent="executeActive"
      >
        <div class="command-search">
          <Search class="size-4 shrink-0" aria-hidden="true" />
          <input
            ref="inputEl"
            v-model="query"
            type="text"
            spellcheck="false"
            placeholder="搜索工作区、外观主题或快捷操作…"
          />
          <kbd class="command-kbd">Esc</kbd>
        </div>

        <div ref="listEl" class="command-list">
          <div v-if="!filteredEntries.length" class="command-empty">未找到匹配项</div>
          <template v-else>
            <div v-for="group in groupedEntries" :key="group.label" class="command-group">
              <div class="command-group-label">{{ group.label }}</div>
              <button
                v-for="item in group.items"
                :key="item.id"
                type="button"
                class="command-item"
                :class="{ 'is-active': item.flatIndex === activeIndex }"
                tabindex="-1"
                @mouseenter="activeIndex = item.flatIndex"
                @click="item.run()"
              >
                <span class="command-item-icon">
                  <component :is="item.icon" class="size-3.5" aria-hidden="true" />
                </span>
                <span class="command-item-title">{{ item.title }}</span>
                <span v-if="item.subtitle" class="command-item-subtitle">{{ item.subtitle }}</span>
                <CornerDownLeft
                  v-if="item.flatIndex === activeIndex"
                  class="command-item-enter size-3.5"
                  aria-hidden="true"
                />
              </button>
            </div>
          </template>
        </div>

        <div class="command-footer">
          <span><kbd class="command-kbd">↑↓</kbd> 选择</span>
          <span><kbd class="command-kbd">↵</kbd> 执行</span>
          <span><kbd class="command-kbd">Esc</kbd> 关闭</span>
        </div>
      </div>
    </FocusScope>
  </div>
</template>
