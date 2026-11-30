import { expect, test } from 'bun:test'
import { surface, type AgentMachine, type InstallEffect, type ProviderMachine, type UninstallEffect } from '../../content/sdk/machine'

function removed(ctx: AgentMachine, effects: (InstallEffect | UninstallEffect)[]): string[] {
  const named = effects.flatMap((effect) => ('uninstall' in effect ? [effect.uninstall.name] : []))
  for (const name of named) ctx.install.remove({ name })
  return named
}

function freed(ctx: ProviderMachine): string[] {
  return ctx.process.list().filter((found) => !found.busy && ctx.process.stop({ key: found.key, unusedMs: 0 })).map((found) => found.key)
}

test('the machine types of the SDK fit an agent plugin and a provider', () => {
  const install = { remove: () => null } as unknown as AgentMachine['install']
  const process = {
    list: () => [
      { key: 'a', state: 'running', busy: true, unusedMs: 0, port: 1 },
      { key: 'b', state: 'running', busy: false, unusedMs: 9, port: null },
    ],
    stop: () => true,
  } as unknown as ProviderMachine['process']
  expect(removed({ install, process: {} as AgentMachine['process'] }, [{ uninstall: { name: 'x' } }, { install: { name: 'y', what: 'y' } }])).toEqual(['x'])
  expect(freed({ install, process })).toEqual(['b'])
  expect(Object.keys(surface.providerProcess).every((name) => name in surface.agentProcess)).toBe(true)
})
