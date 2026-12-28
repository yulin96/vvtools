import type { ImageOptions } from '../../../shared/types'

export function splitSummary(options: ImageOptions): string {
  const { splitDirection, splitByPixels } = options
  const width = splitByPixels ? `宽 ${options.splitWidth} px` : `${options.splitColumns} 列`
  const height = splitByPixels ? `高 ${options.splitHeight} px` : `${options.splitRows} 行`
  if (splitDirection === 'rows') return `上下分割，${height}`
  if (splitDirection === 'columns') return `左右分割，${width}`
  return `网格分割，${width} ${height}`
}

function splitLayout(options: ImageOptions, width: number, height: number) {
  const cols =
    options.splitDirection === 'rows'
      ? 1
      : options.splitByPixels
        ? Math.ceil(width / options.splitWidth)
        : options.splitColumns
  const rows =
    options.splitDirection === 'columns'
      ? 1
      : options.splitByPixels
        ? Math.ceil(height / options.splitHeight)
        : options.splitRows
  const error =
    cols > width || rows > height ? '行列数超出尺寸' : cols * rows > 4096 ? '超过 4096 张上限' : ''
  return { cols, rows, error }
}

export function splitPreview(options: ImageOptions, width: number, height: number): string {
  const { cols, rows, error } = splitLayout(options, width, height)
  if (error) return error
  return `${cols} 列 ${rows} 行，共 ${cols * rows} 张`
}

export function splitGuides(options: ImageOptions, width: number, height: number) {
  const { cols, rows, error } = splitLayout(options, width, height)
  // Match image_split::Axis::boundary in source pixels, before scaling for display.
  function boundaries(count: number, length: number, step: number): number[] {
    if (error) return []
    return Array.from({ length: count - 1 }, (_, i) =>
      options.splitByPixels ? (i + 1) * step : Math.floor(((i + 1) * length) / count)
    )
  }
  return {
    vertical: boundaries(cols, width, options.splitWidth),
    horizontal: boundaries(rows, height, options.splitHeight),
    error
  }
}
