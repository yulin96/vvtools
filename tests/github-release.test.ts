import { mkdtemp, mkdir, readFile, writeFile, rm, readdir } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, describe, expect, it } from 'vitest'
import { prepareGithubReleaseAssets } from '../scripts/prepare-github-release.mts'

const roots: string[] = []
const version = '0.1.0'

afterEach(async () => {
  for (const root of roots.splice(0)) await rm(root, { recursive: true, force: true })
})

async function fixture(): Promise<{ root: string; source: string; output: string }> {
  const root = await mkdtemp(join(tmpdir(), 'vvtools-github-release-'))
  roots.push(root)
  const source = join(root, 'release-assets')
  const output = join(root, 'github-assets')

  await mkdir(join(source, 'mac-arm64'), { recursive: true })
  await writeFile(join(source, 'mac-arm64', 'VVTools_0.1.0_aarch64.dmg'), 'arm-dmg')
  await writeFile(join(source, 'mac-arm64', 'VVTools_aarch64.app.tar.gz'), 'arm-tar')
  await writeFile(join(source, 'mac-arm64', 'VVTools_aarch64.app.tar.gz.sig'), 'arm-sig')

  await mkdir(join(source, 'mac-x64'), { recursive: true })
  await writeFile(join(source, 'mac-x64', 'VVTools_0.1.0_x64.dmg'), 'x64-dmg')
  await writeFile(join(source, 'mac-x64', 'VVTools_x64.app.tar.gz'), 'x64-tar')
  await writeFile(join(source, 'mac-x64', 'VVTools_x64.app.tar.gz.sig'), 'x64-sig')

  await mkdir(join(source, 'win-x64'), { recursive: true })
  await writeFile(join(source, 'win-x64', 'VVTools_0.1.0_x64-setup.exe'), 'win-exe')
  await writeFile(join(source, 'win-x64', 'VVTools_0.1.0_x64-setup.exe.sig'), 'win-sig')

  await mkdir(join(source, 'linux-x64'), { recursive: true })
  await writeFile(join(source, 'linux-x64', 'VVTools_0.1.0_amd64.AppImage'), 'linux-appimage')
  await writeFile(join(source, 'linux-x64', 'VVTools_0.1.0_amd64.AppImage.sig'), 'linux-sig')
  await writeFile(join(source, 'linux-x64', 'VVTools_0.1.0_amd64.deb'), 'linux-deb')

  return { root, source, output }
}

describe('Tauri GitHub release asset preparation', () => {
  it('normalizes macOS DMG names, creates latest aliases, and generates Tauri latest.json', async () => {
    const { source, output } = await fixture()
    await prepareGithubReleaseAssets(source, output, version, '- Migrated to Tauri v2')

    const files = (await readdir(output)).sort()
    expect(files).toContain(`vvtools-${version}-arm64.dmg`)
    expect(files).toContain(`vvtools-${version}-x64.dmg`)
    expect(files).toContain('vvtools-latest-arm64.dmg')
    expect(files).toContain('vvtools-latest-x64.dmg')
    expect(files).toContain('latest.json')

    const manifest = JSON.parse(await readFile(join(output, 'latest.json'), 'utf8'))
    expect(manifest.version).toBe(`v${version}`)
    expect(manifest.notes).toBe('- Migrated to Tauri v2')
    expect(manifest.platforms['windows-x86_64']).toEqual({
      signature: 'win-sig',
      url: `https://github.com/yulin96/vvtools/releases/download/v${version}/VVTools_0.1.0_x64-setup.exe`
    })
    expect(manifest.platforms['linux-x86_64']).toEqual({
      signature: 'linux-sig',
      url: `https://github.com/yulin96/vvtools/releases/download/v${version}/VVTools_0.1.0_amd64.AppImage`
    })
    expect(manifest.platforms['darwin-aarch64'].signature).toBe('arm-sig')
    expect(manifest.platforms['darwin-x86_64'].signature).toBe('x64-sig')
  })

  it('rejects missing platform packages', async () => {
    const { source, output } = await fixture()
    await rm(join(source, 'mac-x64', 'VVTools_0.1.0_x64.dmg'))
    await expect(prepareGithubReleaseAssets(source, output, version)).rejects.toThrow(
      'Missing macOS DMG package'
    )
  })
})
