<script setup lang="ts">
import { computed } from 'vue'
import { useRoute } from 'vue-router'
import { FolderInput } from '@lucide/vue'

defineProps<{
  active: boolean
}>()

interface DropCopy {
  title: string
  detail: string
}

const dropCopyByPath: Record<string, DropCopy> = {
  '/image': {
    title: '松开以添加图片或文件夹',
    detail: '支持 JPG、PNG、WebP、HEIC、HEIF 和 AVIF'
  },
  '/video': {
    title: '松开以添加视频或文件夹',
    detail: '支持常见视频格式与文件夹批量导入'
  },
  '/sprite': {
    title: '松开以添加视频或文件夹',
    detail: '导入后将按当前参数生成视频雪碧图'
  },
  '/audio': {
    title: '松开以添加音频或文件夹',
    detail: '支持常见音频格式与文件夹批量导入'
  },
  '/pdf': {
    title: '松开以添加 PDF 或文件夹',
    detail: '支持单个或多个 PDF 文档批量导入'
  },
  '/font': {
    title: '松开以添加字体或文件夹',
    detail: '支持 TTF、OTF、WOFF、WOFF2 字体文件'
  },
  '/rename': {
    title: '松开以添加待重命名文件',
    detail: '仅加入预览列表，确认前不会修改磁盘文件'
  }
}

const defaultCopy: DropCopy = {
  title: '松开以添加文件或文件夹',
  detail: '文件将加入当前工作区待处理列表'
}

const route = useRoute()
const copy = computed(() => dropCopyByPath[route.path] ?? defaultCopy)
</script>

<template>
  <Transition name="drop-overlay">
    <div v-if="active" class="drop-overlay" aria-hidden="true">
      <div class="drop-overlay-card">
        <div class="drop-overlay-icon">
          <FolderInput class="size-6" />
        </div>
        <strong class="drop-overlay-title">{{ copy.title }}</strong>
        <p class="drop-overlay-detail">{{ copy.detail }}</p>
      </div>
    </div>
  </Transition>
</template>
