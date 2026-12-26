import { describe, expect, it } from 'vitest'
import { classifyChanges } from '../scripts/ci-changes.mjs'

describe('CI change detection', () => {
  it('fails open when changed files cannot be determined', () => {
    expect(classifyChanges(null)).toEqual({ web: true, rust: true })
    expect(classifyChanges([])).toEqual({ web: true, rust: true })
  })

  it('skips all heavy jobs for docs and editor-only changes', () => {
    expect(
      classifyChanges([
        'README.md',
        'HANDOFF.MD',
        'docs/guide.md',
        '.vscode/tasks.json',
        'build/licenses/qpdf-LICENSE.txt'
      ])
    ).toEqual({
      web: false,
      rust: false
    })
  })

  it('skips rust for frontend, script, and cask-only changes', () => {
    expect(
      classifyChanges(['src/renderer/src/App.vue', 'src/shared/types.ts', 'tests/app-store.test.ts'])
    ).toEqual({
      web: true,
      rust: false
    })
    expect(classifyChanges(['Casks/vvtools.rb', '.github/workflows/release.yml'])).toEqual({
      web: true,
      rust: false
    })
  })

  it('runs both web and rust for src-tauri and build asset changes', () => {
    expect(classifyChanges(['src-tauri/src/services/update_service.rs'])).toEqual({
      web: true,
      rust: true
    })
    expect(classifyChanges(['build/icon.png'])).toEqual({
      web: true,
      rust: true
    })
  })

  it('runs everything when shared manifests or CI workflow change', () => {
    expect(classifyChanges(['.github/workflows/ci.yml'])).toEqual({
      web: true,
      rust: true
    })
    expect(classifyChanges(['package.json'])).toEqual({
      web: true,
      rust: true
    })
  })
})
