/// <reference types="vite/client" />
import chinese8105 from '../../src-tauri/resources/font-subset/chinese-8105.txt?raw'

// 《通用规范汉字表》按字级排列，必须按 Unicode 码点截取。
const characters = [...chinese8105]

function unicodeRange(start: number, end: number): string {
  return Array.from({ length: end - start + 1 }, (_, index) =>
    String.fromCodePoint(start + index)
  ).join('')
}

export const FONT_SUBSET_LATIN_BASIC =
  unicodeRange(0x20, 0x7e) + unicodeRange(0x2800, 0x28ff) + unicodeRange(0x2580, 0x259f)

export const FONT_SUBSET_CHINESE_PUNCTUATION =
  '，。！？；：、…—·“”‘’（）【】《》〈〉〔〕［］｛｝￥～'

export const FONT_SUBSET_CHINESE_PRESETS = {
  '3500': characters.slice(0, 3500).join(''),
  '6500': characters.slice(0, 6500).join(''),
  '8105': chinese8105
} as const

export function uniqueCharacters(...values: Array<string | undefined>): string {
  return [...new Set(values.flatMap((value) => [...(value ?? '')]))].join('')
}
