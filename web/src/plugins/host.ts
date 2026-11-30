import { Reorder, useDragControls } from 'framer-motion'
import * as React from 'react'
import { useNavigate } from 'react-router-dom'
import { api } from '@/api'
import { ago, now } from '@/api/clock'
import type { Api, Item } from '@/api/contract'
import { errorText, getState, setItems, useLoad, useProviderOf, useStore } from '@/api/store'
import { useBlockHost } from '@/blocks/context'
import { BlockView } from '@/blocks/registry'
import { Commands, CommentItem, Loading, Muted, RichText, SendError, Thread, useSend } from '@/blocks/shared'
import { useViewed } from '@/blocks/viewed'
import { ChatView } from '@/chat/ChatView'
import { currentLanguage, interpolate, plural, useLanguage, useT } from '@/i18n'
import { titleOf } from '@/i18n/server'
import { DRAG_TYPE, grouping, membersOf } from '@/screens/items/grouping'
import { LiveDot, Node, OriginCell, OriginKey, report, stop } from '@/screens/items/parts'
import { useBoundLook } from '@/screens/settings/bindings'
import { Button, IconButton } from '@/ui/button'
import { ChatMarkdown } from '@/ui/chatMarkdown'
import { cn } from '@/ui/cn'
import { Badge, Card, CodeBlock, EmptyState, ListSkeleton, ProgressBar, Spinner } from '@/ui/display'
import { LogoTile, PersonAvatar, personName, ProviderLogo } from '@/ui/domain'
import { Checkbox, Input, SegmentedControl, Select, Textarea } from '@/ui/form'
import { Icon, isIconName } from '@/ui/icon'
import { MarkdownEditor } from '@/ui/markdown'
import { MarkdownPreview } from '@/ui/markdownProse'
import { AnimatePresence, Collapse, motion, tween } from '@/ui/motion'
import { Menu, MenuContent, MenuItem, MenuTrigger, Popover, Tooltip } from '@/ui/overlay'
import { toast } from '@/ui/toast'
import { addBlock, addBoard, addPlanSection, addScreen, type BlockOptions, type BlockPlugin, type BoardHook, type PlanSectionPlugin, type ScreenPlugin } from './registry'

export type PluginApi = Pick<Api, 'items' | 'createItem' | 'input' | 'step' | 'groupingWorkflow'> & {
  call: (connection: string, action: string, args: Record<string, unknown>) => Promise<unknown>
}

const pluginApi: PluginApi = {
  items: () => api().items(),
  createItem: (input) => api().createItem(input),
  input: (item, step, input) => api().input(item, step, input),
  step: (item, step, attempt) => api().step(item, step, attempt),
  groupingWorkflow: (application) => api().groupingWorkflow(application),
  call: (connection, action, args) => api().call(connection, action, args),
}

function useTitle(): (it: Item) => string {
  const t = useT()
  return (it) => titleOf(t, it)
}

export const SCREENS = '/screens'

export const screenPath = (id: string) => `${SCREENS}/${encodeURIComponent(id)}`

const ui = Object.freeze({
  Button, IconButton, Icon, isIconName, Tooltip, Popover, Menu, MenuContent, MenuItem, MenuTrigger, cn, toast,
  Badge, Card, CodeBlock, EmptyState, ListSkeleton, ProgressBar, Spinner,
  LogoTile, PersonAvatar, personName, ProviderLogo,
  Checkbox, Input, SegmentedControl, Select, Textarea, MarkdownEditor, MarkdownPreview,
  OriginKey, LiveDot, Node, OriginCell, stop,
  Commands, CommentItem, Loading, Muted, RichText, SendError, Thread,
  ChatView, ChatMarkdown, BlockView,
})

export const host = Object.freeze({
  version: 2,
  React,
  motion: Object.freeze({ motion, AnimatePresence, Collapse, tween, Reorder, useDragControls }),
  ui,
  language: currentLanguage,
  useLanguage,
  text: Object.freeze({ interpolate, plural }),
  time: Object.freeze({ ago, now }),
  useTitle,
  useItems: () => useStore((s) => s.items),
  useStore,
  useProviderOf,
  useBoundLook,
  useLoad,
  useBlock: useBlockHost,
  useViewed,
  useNavigate,
  screenPath,
  items: Object.freeze({ get: () => getState().items, set: setItems, DRAG_TYPE, grouping, membersOf }),
  useSend,
  errorText,
  report,
  api: pluginApi,
  block: (type: string, view: BlockPlugin, options?: BlockOptions) => addBlock(type, view, options),
  board: (hook: BoardHook) => addBoard(hook),
  screen: (screen: ScreenPlugin) => addScreen(screen),
  planSection: (section: PlanSectionPlugin) => addPlanSection(section),
})

export type UiHost = typeof host
