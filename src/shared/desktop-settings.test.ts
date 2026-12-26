import { describe, expect, it } from 'vitest'
import { DEFAULT_DESKTOP_SETTINGS } from './desktop-settings'

describe('desktop setting snapshots', () => {
  it('provides the default actions without enabling system right-click automatically', () => {
    const first = DEFAULT_DESKTOP_SETTINGS
    expect(first).toMatchObject({
      contextMenuEnabled: false,
      notifyOnComplete: true,
      revealOnComplete: false
    })
    expect(
      first.actions.map(({ id, outputMode, outputSuffix, outputConflictPolicy, options }) => ({
        id,
        outputMode,
        outputSuffix,
        outputConflictPolicy,
        format: options.format,
        quality: options.quality,
        width: options.width,
        resizeMode: options.resizeMode
      }))
    ).toEqual([
      {
        id: 'image-share',
        outputMode: 'source',
        outputSuffix: '_share',
        outputConflictPolicy: 'rename',
        format: 'jpeg',
        quality: 80,
        width: 300,
        resizeMode: 'width'
      },
      {
        id: 'image-web',
        outputMode: 'source',
        outputSuffix: '_web',
        outputConflictPolicy: 'rename',
        format: 'webp',
        quality: 90,
        width: 1920,
        resizeMode: 'source'
      }
    ])
  })
})
