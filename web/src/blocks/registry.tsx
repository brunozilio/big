import type { ComponentType } from 'react'
import type { Block, BlockType, StepBlock } from '@/api/contract'
import { ChatView } from '@/chat/ChatView'
import { PlanSplit } from '@/chat/PlanSplit'
import { Icon } from '@/ui/icon'
import { useT } from '@/i18n'
import { pluginBlock, type DeclaredBlock } from '@/plugins/registry'
import { CodeBlock } from '@/ui/display'
import { ActionsBlock, CallsBlock, FormBlock, LogsBlock, MarkdownBlock } from './simple'

type Of<T extends BlockType> = Extract<Block, { type: T }>

function ChatBlock({ block }: { block: Of<'chat'> }) {
  if (!block.title) return <PlanSplit sessionId={block.session} composer={block.composer} />
  return (
    <div className="overflow-hidden rounded-card bg-bg shadow-card">
      <div className="flex h-11 items-center gap-2.5 border-b px-4 text-base font-medium text-fg"><Icon name="chat" size={16} className="text-muted" />{block.title}</div>
      <div className="h-[440px]"><ChatView sessionId={block.session} composer={block.composer} /></div>
    </div>
  )
}

export const registry: { [K in BlockType]: ComponentType<{ block: Of<K> }> } = {
  chat: ChatBlock,
  markdown: MarkdownBlock,
  logs: LogsBlock,
  calls: CallsBlock,
  form: FormBlock,
  actions: ActionsBlock,
}

function Declared({ block }: { block: DeclaredBlock }) {
  const t = useT()
  const { type, waiting: _waiting, ...fields } = block
  return (
    <div className="space-y-2">
      <p className="text-base text-muted">{t('blocks.unknown', { type })}</p>
      {Object.keys(fields).length > 0 && <CodeBlock language="json" code={JSON.stringify(fields, null, 2)} />}
    </div>
  )
}

export function BlockView({ block }: { block: StepBlock | DeclaredBlock }) {
  const View = (registry as Record<string, ComponentType<{ block: Block }> | undefined>)[block.type]
  if (View) return <View block={block as Block} />
  const Plugin = pluginBlock(block.type)
  if (Plugin) return <Plugin block={block as DeclaredBlock} />
  return <Declared block={block as DeclaredBlock} />
}

export function coreBlock(block: StepBlock | undefined): Block | null {
  return block && Object.hasOwn(registry, block.type) ? (block as Block) : null
}

export function chatOf(block: StepBlock | undefined): Of<'chat'> | null {
  const known = coreBlock(block)
  return known?.type === 'chat' ? known : null
}

export const fillsPanel = (blocks: StepBlock[]) => blocks.length === 1 && !chatOf(blocks[0])?.title && chatOf(blocks[0]) !== null
