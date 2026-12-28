<script setup lang="ts">
import { computed } from 'vue'
import type { ImageOptions } from '../../../shared/types'
import SegmentedControl from './ui/SegmentedControl.vue'

const props = defineProps<{ options: ImageOptions }>()
const emit = defineEmits<{
  update: [patch: Partial<ImageOptions>]
  preview: [patch: Partial<ImageOptions>]
}>()
const fields = computed(() => {
  const { splitDirection, splitByPixels } = props.options
  return [
    {
      key: splitByPixels ? 'splitWidth' : 'splitColumns',
      label: splitByPixels ? '切片宽度（px）' : '列数',
      visible: splitDirection !== 'rows'
    },
    {
      key: splitByPixels ? 'splitHeight' : 'splitRows',
      label: splitByPixels ? '切片高度（px）' : '行数',
      visible: splitDirection !== 'columns'
    }
  ] as const
})

function updateNumber(event: Event, key: (typeof fields.value)[number]['key']): void {
  const input = event.target as HTMLInputElement
  if (event.type === 'input') {
    // Returning to the initial value can skip change entirely on blur.
    const changed = input.validity.valid && input.valueAsNumber !== props.options[key]
    emit('preview', changed ? { [key]: input.valueAsNumber } : {})
    return
  }
  if (!input.reportValidity()) {
    // Keep invalid form fields invalid so native validation blocks submission.
    if (!input.form) input.value = String(props.options[key])
    return
  }
  emit('update', { [key]: input.valueAsNumber })
}
</script>

<template>
  <fieldset class="config-group">
    <legend class="sr-only">图片分割</legend>
    <div class="config-group-fields config-group-fields-switch-input">
      <SegmentedControl
        label="分割方向"
        :model-value="options.splitDirection"
        :options="[
          { value: 'columns', label: '左右' },
          { value: 'rows', label: '上下' },
          { value: 'grid', label: '网格' }
        ]"
        @update:model-value="
          emit('update', { splitDirection: $event as ImageOptions['splitDirection'] })
        "
      />
      <label class="compact-field">
        <span>分割方式</span>
        <select
          :title="
            options.splitByPixels
              ? '边缘不足指定尺寸的部分按实际大小保留'
              : '各块对应边长最多相差 1 像素'
          "
          :value="options.splitByPixels ? 'pixels' : 'equal'"
          @change="
            emit('update', {
              splitByPixels: ($event.target as HTMLSelectElement).value === 'pixels'
            })
          "
        >
          <option value="equal">等分</option>
          <option value="pixels">固定像素</option>
        </select>
      </label>
    </div>
  </fieldset>
  <fieldset class="config-group">
    <legend class="sr-only">切片尺寸</legend>
    <div class="config-group-fields">
      <template v-for="field in fields" :key="field.key">
        <label v-if="field.visible" class="compact-field">
          <span>{{ field.label }}</span>
          <input
            :value="options[field.key]"
            type="number"
            required
            min="1"
            :max="options.splitByPixels ? 100000000 : 4096"
            @input="updateNumber($event, field.key)"
            @change="updateNumber($event, field.key)"
          />
        </label>
      </template>
    </div>
  </fieldset>
</template>
