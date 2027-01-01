/// <reference types="bun" />
import { describe, expect, it } from 'bun:test'

const LEVELS = ['atoms', 'molecules', 'organisms', 'templates', 'pages']

describe('atomic design levels', () => {
  it('every component imports only from its own level or below', async () => {
    const found: string[] = []
    for (const [rank, level] of LEVELS.entries()) {
      for await (const file of new Bun.Glob('*.tsx').scan(`${import.meta.dir}/${level}`)) {
        found.push(file)
        const source = await Bun.file(`${import.meta.dir}/${level}/${file}`).text()
        for (const [, target = ''] of source.matchAll(/from '\.\.\/(\w+)\//g)) {
          expect({ file: `${level}/${file}`, imports: target, allowed: LEVELS.indexOf(target) <= rank }).toMatchObject({ allowed: true })
        }
      }
    }
    expect(found.length).toBeGreaterThan(20)
  })

  it('no component sits outside a level', async () => {
    const stray = await Array.fromAsync(new Bun.Glob('*.tsx').scan(import.meta.dir))
    expect(stray.toSorted()).toEqual(['App.tsx', 'main.tsx'])
  })
})
