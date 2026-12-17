import { createHash } from 'node:crypto'
import { createReadStream } from 'node:fs'
import { mkdir, readFile, writeFile } from 'node:fs/promises'
import { dirname, join, resolve } from 'node:path'
import { pathToFileURL } from 'node:url'

export async function prepareHomebrewCask(
  templatePath: string,
  assetsDirectory: string,
  version: string,
  outputPath: string
): Promise<void> {
  const hash = createHash('sha256')
  for await (const chunk of createReadStream(
    join(assetsDirectory, `vvtools-${version}-arm64.dmg`)
  )) {
    hash.update(chunk)
  }
  const template = await readFile(templatePath, 'utf8')
  const versionBlock = /^ {2}version ".*"\r?\n {2}sha256 "[a-f0-9]{64}"$/m
  if (!versionBlock.test(template)) throw new Error('Homebrew 配方缺少预期的版本与校验值字段')
  const cask = template.replace(
    versionBlock,
    `  version "${version}"\n  sha256 "${hash.digest('hex')}"`
  )
  await mkdir(dirname(outputPath), { recursive: true })
  await writeFile(outputPath, cask)
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  const { version } = JSON.parse(await readFile('package.json', 'utf8'))
  await prepareHomebrewCask(
    resolve('Casks/vvtools.rb'),
    resolve('github-assets'),
    version,
    resolve('.release/vvtools.rb')
  )
}
