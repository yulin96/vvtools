<script setup lang="ts">
import { computed } from 'vue'
import { cva, type VariantProps } from 'class-variance-authority'
import { cn } from '../../lib/utils'

const buttonVariants = cva(
  'ui-button inline-flex h-[34px] items-center justify-center gap-1.5 rounded-[8px] px-3 text-[12.5px] font-semibold focus-visible:outline-none disabled:pointer-events-none disabled:opacity-45',
  {
    variants: {
      variant: {
        default: 'ui-button-primary bg-primary text-primary-foreground',
        secondary: 'ui-button-secondary border border-border text-foreground',
        ghost: 'text-muted-foreground hover:bg-muted hover:text-foreground',
        danger: 'bg-destructive text-white hover:bg-destructive/90'
      },
      size: {
        default: 'h-[34px] px-3.5',
        sm: 'h-8 px-2.5 text-xs',
        icon: 'size-8 p-0'
      }
    },
    defaultVariants: { variant: 'default', size: 'default' }
  }
)

type ButtonVariants = VariantProps<typeof buttonVariants>
const props = defineProps<{
  variant?: ButtonVariants['variant']
  size?: ButtonVariants['size']
  class?: string
  type?: 'button' | 'submit'
  disabled?: boolean
  title?: string
}>()

const classes = computed(() =>
  cn(buttonVariants({ variant: props.variant, size: props.size }), props.class)
)
</script>

<template>
  <button :type="type || 'button'" :class="classes" :disabled="disabled" :title="title">
    <slot />
  </button>
</template>
