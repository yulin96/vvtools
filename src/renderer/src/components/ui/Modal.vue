<script setup lang="ts">
import {
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogOverlay,
  DialogPortal,
  DialogRoot,
  DialogTitle
} from 'reka-ui'
import { X } from '@lucide/vue'

defineProps<{ open: boolean; title: string; description?: string }>()
defineEmits<{ 'update:open': [value: boolean] }>()
</script>

<template>
  <DialogRoot :open="open" @update:open="$emit('update:open', $event)">
    <DialogPortal>
      <DialogOverlay class="modal-overlay fixed inset-0 z-40" />
      <DialogContent
        class="modal-content fixed left-1/2 top-1/2 z-50 max-h-[82vh] w-[min(580px,calc(100vw-32px))] overflow-auto rounded-[12px] border p-6 focus:outline-none"
      >
        <div class="pr-8">
          <DialogTitle class="text-[15px] font-semibold tracking-[-0.015em] text-foreground">{{
            title
          }}</DialogTitle>
          <DialogDescription
            v-if="description"
            class="mt-1 text-[12.5px] leading-relaxed text-muted-foreground"
            >{{ description }}</DialogDescription
          >
        </div>
        <slot />
        <DialogClose
          class="modal-close absolute right-3.5 top-3.5 inline-flex size-7 items-center justify-center rounded-[7px] text-muted-foreground transition-colors hover:bg-muted hover:text-foreground"
          aria-label="关闭"
        >
          <X class="size-4" />
        </DialogClose>
      </DialogContent>
    </DialogPortal>
  </DialogRoot>
</template>
