import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'
import {
  FONT_SUBSET_CHINESE_PRESETS,
  FONT_SUBSET_LATIN_BASIC,
  uniqueCharacters
} from '../src/shared/font-subset-presets'

describe('font subset presets', () => {
  it('contains the three official Chinese character ranges without duplicates', () => {
    expect([...FONT_SUBSET_CHINESE_PRESETS['3500']]).toHaveLength(3500)
    expect([...FONT_SUBSET_CHINESE_PRESETS['6500']]).toHaveLength(6500)
    expect([...FONT_SUBSET_CHINESE_PRESETS['8105']]).toHaveLength(8105)
    expect(new Set(FONT_SUBSET_CHINESE_PRESETS['8105']).size).toBe(8105)
    expect(FONT_SUBSET_CHINESE_PRESETS['6500']).toContain(FONT_SUBSET_CHINESE_PRESETS['3500'])
    expect(FONT_SUBSET_CHINESE_PRESETS['8105']).toContain(FONT_SUBSET_CHINESE_PRESETS['6500'])
  })

  it.each(['3500', '6500', '8105'] as const)('matches the native %s preset', (size) => {
    const file = new URL(`../src-tauri/resources/font-subset/chinese-${size}.txt`, import.meta.url)
    expect(FONT_SUBSET_CHINESE_PRESETS[size]).toBe(readFileSync(file, 'utf8'))
  })

  it('includes every Anime.js scramble text named character preset', () => {
    const expectedCharacters = [
      ...Array.from({ length: 95 }, (_, index) => String.fromCodePoint(0x20 + index)),
      ...Array.from({ length: 256 }, (_, index) => String.fromCodePoint(0x2800 + index)),
      ...Array.from({ length: 32 }, (_, index) => String.fromCodePoint(0x2580 + index))
    ]

    expect([...FONT_SUBSET_LATIN_BASIC]).toHaveLength(383)
    expect(new Set(FONT_SUBSET_LATIN_BASIC).size).toBe(383)
    expect(
      expectedCharacters.every((character) => FONT_SUBSET_LATIN_BASIC.includes(character))
    ).toBe(true)
    expect(FONT_SUBSET_LATIN_BASIC).toContain('░▒▓')
  })

  it('deduplicates unicode characters preserving order', () => {
    expect(uniqueCharacters('测试测试', 'A品A')).toBe('测试A品')
  })
})
