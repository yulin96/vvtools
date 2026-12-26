import { createHash, createPublicKey, verify } from 'node:crypto'
import { createReadStream } from 'node:fs'
import { copyFile, mkdir, readFile, readdir, writeFile } from 'node:fs/promises'
import { join, resolve } from 'node:path'
import { pathToFileURL } from 'node:url'

const PLATFORM_TARGETS: Record<string, { tauriTarget: string; updaterExt: string }> = {
  'mac-arm64': { tauriTarget: 'darwin-aarch64', updaterExt: '.app.tar.gz' },
  'win-x64': { tauriTarget: 'windows-x86_64', updaterExt: '-setup.exe' },
  'linux-x64': { tauriTarget: 'linux-x86_64', updaterExt: '.AppImage' }
}

const RELEASE_BASE_URL = 'https://github.com/yulin96/vvtools/releases/download'

// Tauri wraps minisign's public key and detached signature files in base64.
async function verifyUpdaterAsset(
  file: string,
  signature: string,
  publicKey: string
): Promise<void> {
  const lines = (value: string): string[] => Buffer.from(value, 'base64').toString().split(/\r?\n/)
  const key = Buffer.from(lines(publicKey)[1] ?? '', 'base64')
  const [, encoded, comment, global] = lines(signature)
  const packet = Buffer.from(encoded ?? '', 'base64')
  const prefix = 'trusted comment: '
  if (
    key.length !== 42 ||
    packet.length !== 74 ||
    packet.toString('ascii', 0, 2) !== 'ED' ||
    !key.subarray(2, 10).equals(packet.subarray(2, 10)) ||
    !comment?.startsWith(prefix) ||
    !global
  ) {
    throw new Error(`Invalid updater key or signature: ${file}`)
  }
  const verifier = createPublicKey({
    key: { kty: 'OKP', crv: 'Ed25519', x: key.subarray(10).toString('base64url') },
    format: 'jwk'
  })
  const hash = createHash('blake2b512')
  for await (const chunk of createReadStream(file)) hash.update(chunk)
  const sig = packet.subarray(10)
  const trusted = Buffer.concat([sig, Buffer.from(comment.slice(prefix.length))])
  if (
    !verify(null, hash.digest(), verifier, sig) ||
    !verify(null, trusted, verifier, Buffer.from(global, 'base64'))
  ) {
    throw new Error(`Updater signature verification failed: ${file}`)
  }
}

export async function prepareGithubReleaseAssets(
  source: string,
  output: string,
  version: string,
  releaseNotes = '',
  publicKey = ''
): Promise<void> {
  await mkdir(output, { recursive: true })
  const assets = new Map<string, string>()
  const platforms: Record<string, { signature: string; url: string }> = {}

  for (const [platform, spec] of Object.entries(PLATFORM_TARGETS)) {
    const directory = join(source, platform)
    // GitHub preserves appimage/ and deb/ relative to their common bundle directory.
    const entries = (await readdir(directory, { withFileTypes: true, recursive: true })).filter(
      (entry) => entry.isFile()
    )
    if (entries.length === 0) {
      throw new Error(`Missing release assets for ${platform}`)
    }
    const required = platform === 'mac-arm64' ? [] : [spec.updaterExt]
    if (platform === 'linux-x64') required.push('.deb')
    for (const suffix of required) {
      if (!entries.some((entry) => entry.name.endsWith(suffix))) {
        throw new Error(`Missing release package for ${platform}: ${suffix}`)
      }
    }
    const paths = new Set(entries.map((entry) => join(entry.parentPath, entry.name)))

    for (const entry of entries) {
      let targetName = entry.name
      if (platform === 'mac-arm64' && entry.name.endsWith('.dmg')) {
        targetName = `vvtools-${version}-arm64.dmg`
      }
      if (assets.has(targetName)) {
        throw new Error(`Duplicate release asset: ${targetName}`)
      }
      const file = join(entry.parentPath, entry.name)
      assets.set(targetName, file)

      if (entry.name.endsWith(spec.updaterExt) && paths.has(`${file}.sig`)) {
        const signature = (await readFile(`${file}.sig`, 'utf8')).trim()
        if (signature) {
          if (publicKey) await verifyUpdaterAsset(file, signature, publicKey)
          platforms[spec.tauriTarget] = {
            signature,
            url: `${RELEASE_BASE_URL}/v${version}/${targetName}`
          }
        }
      }
    }
  }

  if (publicKey || Object.keys(platforms).length > 0) {
    for (const target of ['darwin-aarch64', 'windows-x86_64', 'linux-x86_64']) {
      if (!platforms[target]) throw new Error(`Missing signed updater package: ${target}`)
    }
  }

  for (const [name, sourcePath] of assets) {
    await copyFile(sourcePath, join(output, name))
  }

  const versionedDmg = `vvtools-${version}-arm64.dmg`
  if (!assets.has(versionedDmg)) {
    throw new Error(`Missing macOS DMG package: ${versionedDmg}`)
  }
  await copyFile(join(output, versionedDmg), join(output, 'vvtools-latest-arm64.dmg'))

  if (Object.keys(platforms).length > 0) {
    const latestManifest = {
      version: `v${version}`,
      notes: releaseNotes.trim(),
      pub_date: new Date().toISOString(),
      platforms
    }
    await writeFile(join(output, 'latest.json'), `${JSON.stringify(latestManifest, null, 2)}\n`)
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  const { version } = JSON.parse(await readFile('package.json', 'utf8'))
  let notes = ''
  try {
    notes = await readFile(resolve('.release/release-notes.md'), 'utf8')
  } catch {
    // Optional release notes file
  }
  await prepareGithubReleaseAssets(
    resolve('release-assets'),
    resolve('github-assets'),
    version,
    notes,
    process.env.TAURI_UPDATER_PUBLIC_KEY?.trim()
  )
}
