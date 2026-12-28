import { expect, it } from 'vitest'
import { DEFAULT_IMAGE_OPTIONS } from '../../../shared/constants'
import { splitGuides, splitPreview } from './image-split'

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

it('draws the same interior boundaries as the 7 × 5 PNG export test', () => {
  const options = { ...grid, splitRows: 2, splitWidth: 3, splitHeight: 3 }
  expect(splitGuides(options, 7, 5)).toEqual({ vertical: [2, 4], horizontal: [2], error: '' })
  expect(splitGuides({ ...options, splitByPixels: true }, 7, 5)).toEqual({
    vertical: [3, 6],
    horizontal: [3],
    error: ''
  })
})

it('keeps guides inside the image and suppresses invalid or inactive axes', () => {
  const pixels = { ...grid, splitByPixels: true }
  expect(splitGuides({ ...pixels, splitDirection: 'rows' }, 1080, 1024)).toEqual({
    vertical: [],
    horizontal: [512],
    error: ''
  })
  expect(splitGuides({ ...grid, splitDirection: 'columns' }, 4001, 1)).toEqual({
    vertical: [1333, 2667],
    horizontal: [],
    error: ''
  })
  expect(splitGuides(pixels, 200, 200)).toEqual({ vertical: [], horizontal: [], error: '' })
  expect(splitGuides(grid, 1, 1).vertical).toEqual([])
  expect(splitGuides({ ...pixels, splitWidth: 1 }, 10000, 200).vertical).toEqual([])
})
