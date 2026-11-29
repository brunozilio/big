import * as React from 'react'
import { api } from '@/api'
import type { Api, Item } from '@/api/contract'
import { errorText, getState, setItems, useStore } from '@/api/store'
import { SendError, useSend } from '@/blocks/shared'
import { stageStep } from '@/blocks/stageStep'
import { currentLanguage, useLanguage, useT } from '@/i18n'
import { titleOf } from '@/i18n/server'
import { DRAG_TYPE, grouping, membersOf } from '@/screens/items/grouping'
import { IssueKey, LiveDot, Node, OriginCell, report, stop } from '@/screens/items/parts'
import { Button, IconButton } from '@/ui/button'
import { cn } from '@/ui/cn'
import { Icon } from '@/ui/icon'
import { AnimatePresence, Collapse, motion, tween } from '@/ui/motion'
import { Tooltip } from '@/ui/overlay'
import { toast } from '@/ui/toast'
import { addBlock, addBoard, type BlockPlugin, type BoardHook } from './registry'

export type PluginApi = Pick<Api, 'items' | 'createItem' | 'input' | 'step' | 'groupingWorkflow'>

const pluginApi: PluginApi = {
  items: () => api().items(),
  createItem: (input) => api().createItem(input),
  input: (item, step, input) => api().input(item, step, input),
  step: (item, step, attempt) => api().step(item, step, attempt),
  groupingWorkflow: (application) => api().groupingWorkflow(application),
}

function useTitle(): (it: Item) => string {
  const t = useT()
  return (it) => titleOf(t, it)
}

export const host = Object.freeze({
  version: 1,
  React,
  motion: Object.freeze({ motion, AnimatePresence, Collapse, tween }),
  ui: Object.freeze({ Button, IconButton, Icon, Tooltip, cn, toast, IssueKey, LiveDot, Node, OriginCell, stop, stageStep, SendError }),
  language: currentLanguage,
  useLanguage,
  useTitle,
  useItems: () => useStore((s) => s.items),
  items: Object.freeze({ get: () => getState().items, set: setItems, DRAG_TYPE, grouping, membersOf }),
  useSend,
  errorText,
  report,
  api: pluginApi,
  block: (type: string, view: BlockPlugin) => addBlock(type, view),
  board: (hook: BoardHook) => addBoard(hook),
})

export type UiHost = typeof host
