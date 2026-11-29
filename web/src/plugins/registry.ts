import type { ComponentType, ReactNode } from 'react'
import type { Item } from '@/api/contract'

export type DeclaredBlock = { type: string; waiting?: boolean } & Record<string, unknown>

export type BlockPlugin = ComponentType<{ block: DeclaredBlock }>

export interface BoardExtension {
  action?: ReactNode
  top?: ReactNode
  hidden?: ReadonlySet<string>
  draggable?: (it: Item) => boolean
  row?: (it: Item, open: (it: Item) => void) => ReactNode | null
}

export type BoardHook = (items: Item[], application: string | null) => BoardExtension

export interface Registered {
  blocks: Map<string, BlockPlugin>
  boards: BoardHook[]
  failed: string[]
}

let registered: Registered = { blocks: new Map(), boards: [], failed: [] }

export function plugins(): Registered {
  return registered
}

export function resetPlugins() {
  registered = { blocks: new Map(), boards: [], failed: [] }
}

export function addBlock(type: string, view: BlockPlugin) {
  if (!registered.blocks.has(type)) registered.blocks.set(type, view)
}

export function addBoard(hook: BoardHook) {
  registered.boards = [...registered.boards, hook]
}

export function addFailure(id: string) {
  registered.failed = [...registered.failed, id]
}

export function pluginBlock(type: string): BlockPlugin | undefined {
  return registered.blocks.get(type)
}
