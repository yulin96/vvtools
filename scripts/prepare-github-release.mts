import { copyFile, mkdir, readFile, readdir, writeFile } from 'node:fs/promises'
import { join, resolve } from 'node:path'
import { pathToFileURL } from 'node:url'

const PLATFORM_TARGETS: Record<string, { tauriTarget: string; updaterExt: string }> = {
  'mac-arm64': { tauriTarget: 'darwin-aarch64', updaterExt: '.app.tar.gz' },
  'mac-x64': { tauriTarget: 'darwin-x86_64', updaterExt: '.app.tar.gz' },
  'win-x64': { tauriTarget: 'windows-x86_64', updaterExt: '-setup.exe' },
  'linux-x64': { tauriTarget: 'linux-x86_64', updaterExt: '.AppImage' }
}

const RELEASE_BASE_URL = 'https://github.com/yulin96/vvtools/releases/download'

export async function prepareGithubReleaseAssets(
  source: string,
  output: string,
  version: string,
  releaseNotes = ''
): Promise<void> {
  await mkdir(output, { recursive: true })
  const assets = new Map<string, string>()
  const platforms: Record<string, { signature: string; url: string }> = {}

  for (const [platform, spec] of Object.entries(PLATFORM_TARGETS)) {
    const directory = join(source, platform)
    const entries = (await readdir(directory, { withFileTypes: true })).filter((entry) =>
      entry.isFile()
    )
    if (entries.length === 0) {
      throw new Error(`Missing release assets for ${platform}`)
    }
    const fileNames = new Set(entries.map((entry) => entry.name))

    for (const entry of entries) {
      let targetName = entry.name
      if (platform === 'mac-arm64' && entry.name.endsWith('.dmg')) {
        targetName = `vvtools-${version}-arm64.dmg`
      } else if (platform === 'mac-x64' && entry.name.endsWith('.dmg')) {
        targetName = `vvtools-${version}-x64.dmg`
      }
      if (assets.has(targetName)) {
        throw new Error(`Duplicate release asset: ${targetName}`)
      }
      assets.set(targetName, join(directory, entry.name))

      if (entry.name.endsWith(spec.updaterExt) && fileNames.has(`${entry.name}.sig`)) {
        const signature = (await readFile(join(directory, `${entry.name}.sig`), 'utf8')).trim()
        if (signature) {
          platforms[spec.tauriTarget] = {
            signature,
            url: `${RELEASE_BASE_URL}/v${version}/${targetName}`
          }
        }
      }
    }
  }

  for (const [name, sourcePath] of assets) {
    await copyFile(sourcePath, join(output, name))
  }

  for (const arch of ['arm64', 'x64'] as const) {
    const versionedDmg = `vvtools-${version}-${arch}.dmg`
    if (!assets.has(versionedDmg)) {
      throw new Error(`Missing macOS DMG package: ${versionedDmg}`)
    }
    await copyFile(join(output, versionedDmg), join(output, `vvtools-latest-${arch}.dmg`))
  }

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
  await prepareGithubReleaseAssets(resolve('release-assets'), resolve('github-assets'), version, notes)
}
