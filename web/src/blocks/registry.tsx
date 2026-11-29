import type { ComponentType } from 'react'
import type { Block, BlockType } from '@/api/contract'
import { ChatView } from '@/chat/ChatView'
import { PlanSplit } from '@/chat/PlanSplit'
import { Icon } from '@/ui/icon'
import { useT } from '@/i18n'
import { pluginBlock, type DeclaredBlock } from '@/plugins/registry'
import { CodeBlock } from '@/ui/display'
import { CasesBlock } from './cases'
import { ChangeBlock, MergeBlock } from './change'
import { FindingsBlock } from './findings'
import { IssueBlock } from './issue'
import { PipelineBlock } from './pipeline'
import { QualityBlock } from './quality'
import { ReviewBlock } from './review'
import { ActionsBlock, CallsBlock, FormBlock, LogsBlock, MarkdownBlock } from './simple'
import { StagesBlock } from './stages'
import { TasksBlock } from './tasks'
import { shaped, type Shaped, type ShapedOf } from './shaped'

type Of<T extends BlockType> = ShapedOf<T>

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
  issue: IssueBlock,
  change: ChangeBlock,
  review: ReviewBlock,
  pipeline: PipelineBlock,
  merge: MergeBlock,
  markdown: MarkdownBlock,
  cases: CasesBlock,
  logs: LogsBlock,
  calls: CallsBlock,
  form: FormBlock,
  actions: ActionsBlock,
  findings: FindingsBlock,
  quality: QualityBlock,
  stages: StagesBlock,
  tasks: TasksBlock,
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

export function BlockView({ block }: { block: Block | DeclaredBlock }) {
  const View = (registry as Record<string, ComponentType<{ block: Shaped }> | undefined>)[block.type]
  if (View) return <View block={shaped(block as Block)} />
  const Plugin = pluginBlock(block.type)
  if (Plugin) return <Plugin block={block as DeclaredBlock} />
  return <Declared block={block as DeclaredBlock} />
}

export const fillsPanel = (blocks: Block[]) => blocks.length === 1 && blocks[0].type === 'chat' && !blocks[0].title
