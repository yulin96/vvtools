import { execFileSync } from 'node:child_process'
import { mkdtemp, mkdir, readFile, writeFile, rm, readdir, rename } from 'node:fs/promises'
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
  await writeFile(join(source, 'mac-arm64', 'VVTools.app.tar.gz'), 'arm-updater')
  await writeFile(join(source, 'mac-arm64', 'VVTools.app.tar.gz.sig'), 'arm-sig')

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
  it('flattens the bundle directories preserved by GitHub Actions', async () => {
    const { source, output } = await fixture()
    const mac = join(source, 'mac-arm64')
    const macFiles = await readdir(mac)
    await mkdir(join(mac, 'dmg'))
    await mkdir(join(mac, 'macos'))
    for (const file of macFiles) {
      const folder = file.endsWith('.dmg') ? 'dmg' : 'macos'
      await rename(join(mac, file), join(mac, folder, file))
    }

    const linux = join(source, 'linux-x64')
    const files = await readdir(linux)
    await mkdir(join(linux, 'appimage'))
    await mkdir(join(linux, 'deb'))
    for (const file of files) {
      const folder = file.endsWith('.deb') ? 'deb' : 'appimage'
      await rename(join(linux, file), join(linux, folder, file))
    }

    await prepareGithubReleaseAssets(source, output, version)
    expect(await readdir(output)).toEqual(
      expect.arrayContaining([...files, 'VVTools.app.tar.gz', 'VVTools.app.tar.gz.sig'])
    )
    const manifest = JSON.parse(await readFile(join(output, 'latest.json'), 'utf8'))
    expect(manifest.platforms['darwin-aarch64']).toEqual({
      signature: 'arm-sig',
      url: `https://github.com/yulin96/vvtools/releases/download/v${version}/VVTools.app.tar.gz`
    })
    expect(manifest.platforms['linux-x86_64']).toEqual({
      signature: 'linux-sig',
      url: `https://github.com/yulin96/vvtools/releases/download/v${version}/VVTools_0.1.0_amd64.AppImage`
    })
  })

  it('normalizes macOS DMG names, creates latest aliases, and generates Tauri latest.json', async () => {
    const { source, output } = await fixture()
    await prepareGithubReleaseAssets(source, output, version, '- Migrated to Tauri v2')

    const files = (await readdir(output)).sort()
    expect(files).toContain(`vvtools-${version}-arm64.dmg`)
    expect(files).not.toContain(`vvtools-${version}-x64.dmg`)
    expect(files).toContain('vvtools-latest-arm64.dmg')
    expect(files).not.toContain('vvtools-latest-x64.dmg')
    expect(files).toContain('latest.json')

    const manifest = JSON.parse(await readFile(join(output, 'latest.json'), 'utf8'))
    expect(manifest.version).toBe(`v${version}`)
    expect(manifest.notes).toBe('- Migrated to Tauri v2')
    expect(manifest.platforms['darwin-aarch64']).toEqual({
      signature: 'arm-sig',
      url: `https://github.com/yulin96/vvtools/releases/download/v${version}/VVTools.app.tar.gz`
    })
    expect(manifest.platforms['windows-x86_64']).toEqual({
      signature: 'win-sig',
      url: `https://github.com/yulin96/vvtools/releases/download/v${version}/VVTools_0.1.0_x64-setup.exe`
    })
    expect(manifest.platforms['linux-x86_64']).toEqual({
      signature: 'linux-sig',
      url: `https://github.com/yulin96/vvtools/releases/download/v${version}/VVTools_0.1.0_amd64.AppImage`
    })
    expect(Object.keys(manifest.platforms)).toHaveLength(3)
  })

  it('requires all three signatures or none for manual releases', async () => {
    const { source, output } = await fixture()
    await rm(join(source, 'mac-arm64', 'VVTools.app.tar.gz.sig'))
    await expect(prepareGithubReleaseAssets(source, output, version)).rejects.toThrow(
      'darwin-aarch64'
    )
    await rm(join(source, 'win-x64', 'VVTools_0.1.0_x64-setup.exe.sig'))
    await expect(prepareGithubReleaseAssets(source, output, version)).rejects.toThrow(
      'darwin-aarch64'
    )
    await rm(join(source, 'linux-x64', 'VVTools_0.1.0_amd64.AppImage.sig'))
    await expect(
      prepareGithubReleaseAssets(source, output, version, '', 'configured')
    ).rejects.toThrow('darwin-aarch64')
    await prepareGithubReleaseAssets(source, output, version)
    expect(await readdir(output)).not.toContain('latest.json')
  })

  it('verifies actual Tauri signatures and rejects changed packages', async () => {
    const { root, source, output } = await fixture()
    const key = join(root, 'test.key')
    const signer = (...args: string[]): void => {
      execFileSync(process.execPath, ['node_modules/@tauri-apps/cli/tauri.js', 'signer', ...args], {
        stdio: 'ignore'
      })
    }
    signer('generate', '--ci', '-p', 'test', '-w', key)
    const pub = (await readFile(key + '.pub', 'utf8')).trim()
    const mac = join(source, 'mac-arm64', 'VVTools.app.tar.gz')
    const win = join(source, 'win-x64', 'VVTools_0.1.0_x64-setup.exe')
    const linux = join(source, 'linux-x64', 'VVTools_0.1.0_amd64.AppImage')
    for (const file of [mac, win, linux]) signer('sign', '-f', key, '-p', 'test', file)
    await prepareGithubReleaseAssets(source, output, version, '', pub)
    await writeFile(win, 'changed')
    await expect(prepareGithubReleaseAssets(source, output, version, '', pub)).rejects.toThrow(
      'verification failed'
    )
  }, 30000)

  it.each([
    ['win-x64', 'VVTools_0.1.0_x64-setup.exe'],
    ['linux-x64', 'VVTools_0.1.0_amd64.AppImage'],
    ['linux-x64', 'VVTools_0.1.0_amd64.deb']
  ])('rejects incomplete unsigned %s releases missing %s', async (platform, file) => {
    const { source, output } = await fixture()
    await rm(join(source, 'mac-arm64', 'VVTools.app.tar.gz.sig'))
    await rm(join(source, 'win-x64', 'VVTools_0.1.0_x64-setup.exe.sig'))
    await rm(join(source, 'linux-x64', 'VVTools_0.1.0_amd64.AppImage.sig'))
    await rm(join(source, platform, file))
    if (platform === 'win-x64') await writeFile(join(source, platform, 'notes.txt'), 'no installer')
    await expect(prepareGithubReleaseAssets(source, output, version)).rejects.toThrow(platform)
  })

  it('rejects missing platform packages', async () => {
    const { source, output } = await fixture()
    await rm(join(source, 'mac-arm64', 'VVTools_0.1.0_aarch64.dmg'))
    await rm(join(source, 'mac-arm64', 'VVTools.app.tar.gz'))
    await rm(join(source, 'mac-arm64', 'VVTools.app.tar.gz.sig'))
    await expect(prepareGithubReleaseAssets(source, output, version)).rejects.toThrow(
      'Missing release assets for mac-arm64'
    )
    await writeFile(join(source, 'mac-arm64', 'notes.txt'), 'no DMG')
    await expect(prepareGithubReleaseAssets(source, output, version)).rejects.toThrow(
      'Missing signed updater package: darwin-aarch64'
    )
    await rm(join(source, 'win-x64', 'VVTools_0.1.0_x64-setup.exe.sig'))
    await rm(join(source, 'linux-x64', 'VVTools_0.1.0_amd64.AppImage.sig'))
    await expect(prepareGithubReleaseAssets(source, output, version)).rejects.toThrow(
      'Missing macOS DMG package'
    )
  })
})
