import { expect, test } from 'bun:test'
import { readFileSync } from 'node:fs'
import { join, sep } from 'node:path'

const WEB = join(import.meta.dir, '..')

test('the published build reads only files of its own folder', () => {
  const { scripts } = JSON.parse(readFileSync(join(WEB, 'package.json'), 'utf8')) as { scripts: { build: string } }
  const project = /tsc -p (\S+)/.exec(scripts.build)?.[1] ?? ''
  const { include } = JSON.parse(readFileSync(join(WEB, project), 'utf8')) as { include: string[] }
  expect(include).toEqual(['src', 'vite.config.ts'])
  const listed = Bun.spawnSync([join(WEB, 'node_modules/.bin/tsc'), '--listFilesOnly', '-p', project], { cwd: WEB })
  const files = listed.stdout.toString().split('\n').filter(Boolean)
  expect(files.length).toBeGreaterThan(100)
  expect(files.filter((file) => !file.startsWith(WEB + sep))).toEqual([])
}, 60_000)
