<script setup lang="ts">
import { TooltipContent, TooltipPortal, TooltipRoot, TooltipTrigger } from 'reka-ui'

defineProps<{
  label: string
  side?: 'top' | 'right' | 'bottom' | 'left'
  disabled?: boolean
}>()
</script>

<template>
  <slot v-if="disabled || !label" />
  <TooltipRoot v-else>
    <TooltipTrigger as-child>
      <slot />
    </TooltipTrigger>
    <TooltipPortal>
      <TooltipContent
        class="app-tooltip-content"
        :side="side || 'top'"
        :side-offset="6"
        :collision-padding="10"
      >
        {{ label }}
      </TooltipContent>
    </TooltipPortal>
  </TooltipRoot>
</template>
