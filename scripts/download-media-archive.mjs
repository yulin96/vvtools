import { createHash, randomUUID } from 'node:crypto'
import {
  createReadStream,
  createWriteStream,
  existsSync,
  mkdirSync,
  renameSync,
  rmSync
} from 'node:fs'
import { basename, join } from 'node:path'
import { pipeline } from 'node:stream/promises'
import { setTimeout as delay } from 'node:timers/promises'

async function sha256(path) {
  const hash = createHash('sha256')
  for await (const chunk of createReadStream(path)) hash.update(chunk)
  return hash.digest('hex')
}

export async function downloadArchive(source, label, cacheDirectory) {
  mkdirSync(cacheDirectory, { recursive: true })
  const cachePath = join(
    cacheDirectory,
    `${source.sha256}-${basename(new URL(source.url).pathname)}`
  )
  if (existsSync(cachePath) && (await sha256(cachePath)) === source.sha256) return cachePath

  const urls = [source.url, source.fallbackUrl].filter(Boolean)
  const partial = `${cachePath}.${randomUUID()}.part`
  for (let attempt = 0; attempt < 3; attempt++) {
    const url = urls[attempt % urls.length]
    if (attempt > 0) await delay(1000 * 2 ** (attempt - 1))
    console.log(`Downloading ${label} from ${new URL(url).host} (${attempt + 1}/3)...`)
    try {
      const response = await fetch(url, { signal: AbortSignal.timeout(300_000) })
      if (!response.ok || !response.body) {
        await response.body?.cancel()
        throw new Error(`HTTP ${response.status} ${response.statusText}`)
      }
      await pipeline(response.body, createWriteStream(partial))
      const actualHash = await sha256(partial)
      if (actualHash !== source.sha256) {
        throw new Error(`下载校验失败：预期 ${source.sha256}，实际 ${actualHash}`)
      }
      renameSync(partial, cachePath)
      return cachePath
    } catch (error) {
      const message = `下载 ${label} 失败（${url}）：${error.message}`
      if (attempt === 2) throw new Error(message, { cause: error })
      console.warn(message)
    } finally {
      rmSync(partial, { force: true })
    }
  }
}
