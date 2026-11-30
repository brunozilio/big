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

export interface BlockOptions {
  fills?: boolean
}

export interface ScreenPlugin {
  id: string
  icon: string
  label: (language: string) => string
  view: ComponentType
}

export interface PlanSection {
  heading: string
  body: string
  items: string[]
}

export interface PlanSectionPlugin {
  id: string
  matches: (heading: string) => boolean
  nested?: boolean
  icon?: string
  label?: (language: string) => string
  view?: ComponentType<{ section: PlanSection }>
}

export interface Registered {
  blocks: Map<string, BlockPlugin>
  fills: Set<string>
  boards: BoardHook[]
  screens: ScreenPlugin[]
  planSections: PlanSectionPlugin[]
  failed: string[]
}

const empty = (): Registered => ({ blocks: new Map(), fills: new Set(), boards: [], screens: [], planSections: [], failed: [] })

let registered: Registered = empty()

export function plugins(): Registered {
  return registered
}

export function resetPlugins() {
  registered = empty()
}

export function addBlock(type: string, view: BlockPlugin, options?: BlockOptions) {
  if (registered.blocks.has(type)) return
  registered.blocks.set(type, view)
  if (options?.fills) registered.fills = new Set([...registered.fills, type])
}

const SCREEN_ID = /^[a-z][a-z0-9-]*$/

export function addScreen(screen: ScreenPlugin) {
  if (!SCREEN_ID.test(screen.id) || registered.screens.some((known) => known.id === screen.id)) return
  registered.screens = [...registered.screens, screen]
}

export function addPlanSection(section: PlanSectionPlugin) {
  if (registered.planSections.some((known) => known.id === section.id)) return
  registered.planSections = [...registered.planSections, section]
}

export function pluginScreen(id: string | undefined): ScreenPlugin | undefined {
  return registered.screens.find((screen) => screen.id === id)
}

export function fillsHeight(type: string): boolean {
  return registered.fills.has(type)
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
