import { DEFAULT_IMAGE_OPTIONS, DEFAULT_IMAGE_PRESETS } from './constants'
import type { DesktopSettings } from './types'

export const DEFAULT_DESKTOP_SETTINGS: DesktopSettings = {
  contextMenuEnabled: false,
  notifyOnComplete: true,
  revealOnComplete: false,
  actions: [
    {
      id: 'image-share',
      name: '压缩为分享图',
      enabled: true,
      options: { ...DEFAULT_IMAGE_OPTIONS, ...DEFAULT_IMAGE_PRESETS[1].options },
      outputMode: 'source',
      outputDirectory: '',
      outputSuffix: '_share',
      outputConflictPolicy: 'rename'
    },
    {
      id: 'image-web',
      name: '转换为网站图片',
      enabled: true,
      options: { ...DEFAULT_IMAGE_OPTIONS, ...DEFAULT_IMAGE_PRESETS[0].options },
      outputMode: 'source',
      outputDirectory: '',
      outputSuffix: '_web',
      outputConflictPolicy: 'rename'
    }
  ]
}
