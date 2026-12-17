import { createHash } from 'node:crypto'
import { mkdtempSync, readFileSync, readdirSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { downloadArchive } from './download-media-archive.mjs'

vi.mock('node:timers/promises', () => ({ setTimeout: async () => {} }))

const source = {
  url: 'https://primary.example/ffmpeg.zip',
  fallbackUrl: 'https://fallback.example/ffmpeg.zip',
  sha256: createHash('sha256').update('verified').digest('hex')
}
let cache

beforeEach(() => {
  cache = mkdtempSync(join(tmpdir(), 'vvtools-archive-'))
  vi.spyOn(console, 'log').mockImplementation(() => {})
  vi.spyOn(console, 'warn').mockImplementation(() => {})
})

afterEach(() => {
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
  rmSync(cache, { recursive: true, force: true })
})

it('falls back after a 503 and reuses the verified archive', async () => {
  const fetch = vi
    .fn()
    .mockResolvedValueOnce(new Response('unavailable', { status: 503 }))
    .mockResolvedValueOnce(new Response('verified'))
  vi.stubGlobal('fetch', fetch)
  const path = await downloadArchive(source, 'FFmpeg', cache)
  expect(readFileSync(path, 'utf8')).toBe('verified')
  expect(await downloadArchive(source, 'FFmpeg', cache)).toBe(path)
  expect(fetch.mock.calls.map(([url]) => url)).toEqual([source.url, source.fallbackUrl])
})

it('retries a network error without requiring a mirror', async () => {
  const fetch = vi
    .fn()
    .mockRejectedValueOnce(new Error('connection reset'))
    .mockResolvedValueOnce(new Response('verified'))
  vi.stubGlobal('fetch', fetch)
  await downloadArchive({ ...source, fallbackUrl: undefined }, 'qpdf', cache)
  expect(fetch.mock.calls.map(([url]) => url)).toEqual([source.url, source.url])
})

it('rejects corrupt archives from either host and cleans up partial files', async () => {
  const fetch = vi.fn(async () => new Response('corrupt'))
  vi.stubGlobal('fetch', fetch)
  await expect(downloadArchive(source, 'FFmpeg', cache)).rejects.toThrow('下载校验失败')
  expect(fetch).toHaveBeenCalledTimes(3)
  expect(readdirSync(cache)).toEqual([])
})
