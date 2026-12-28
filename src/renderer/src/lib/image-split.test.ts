import { expect, it } from 'vitest'
import { DEFAULT_IMAGE_OPTIONS } from '../../../shared/constants'
import { splitPreview } from './image-split'

const grid = { ...DEFAULT_IMAGE_OPTIONS, splitEnabled: true }

it('previews equal and fixed-size splits including partial edges', () => {
  expect(splitPreview(grid, 800, 700)).toBe('3 列 3 行，共 9 张')
  const pixels = { ...grid, splitByPixels: true }
  expect(splitPreview(pixels, 1025, 1024)).toBe('3 列 2 行，共 6 张')
  expect(splitPreview({ ...pixels, splitDirection: 'rows' }, 1025, 1024)).toBe('1 列 2 行，共 2 张')
  expect(splitPreview({ ...pixels, splitDirection: 'columns' }, 1025, 1024)).toBe(
    '3 列 1 行，共 3 张'
  )
})

it('flags splits that would be rejected before export', () => {
  expect(splitPreview(grid, 2, 4)).toBe('行列数超出尺寸')
  expect(splitPreview({ ...grid, splitColumns: 2000 }, 2000, 4)).toBe('超过 4096 张上限')
})
