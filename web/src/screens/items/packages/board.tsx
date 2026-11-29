import { useEffect, useMemo, useState } from 'react'
import { api } from '@/api'
import type { GroupingWorkflow, Grouping, Item } from '@/api/contract'
import { errorText, getState, setItems } from '@/api/store'
import { report } from '../parts'
import { TRAY } from './PackageTray'

export interface PackageBoard {
  bundles: boolean
  hidden: Set<string>
  draft: string[] | null
  members: (it: Item) => Item[]
  accepting: boolean
  move: (target: Item, id: string, from: string | null) => void
  open: () => void
  close: () => void
  add: (id: string) => void
  remove: (id: string) => void
  build: (title: string, model: string) => Promise<string | null>
}

const grouping = (it: Item) => !!it.groups || (it.links?.length ?? 0) > 0

function send(item: Item, action: string, payload: unknown) {
  return api().input(item.id, item.current ?? '', { action, payload })
}

function ready(id: string, left = 200): Promise<Item> {
  const found = getState().items.find((it) => it.id === id)
  if (found?.joinable && found.current) return Promise.resolve(found)
  if (left <= 0) return Promise.reject(new Error('timeout'))
  return new Promise((resolve) => setTimeout(resolve, 300)).then(() => ready(id, left - 1))
}

const NONE: GroupingWorkflow = { workflow: null, commands: null }

function useGroupingWorkflow(application: string | null): GroupingWorkflow {
  const [workflow, setWorkflow] = useState<GroupingWorkflow>(NONE)
  useEffect(() => {
    let live = true
    api()
      .groupingWorkflow(application)
      .then((found) => live && setWorkflow(found))
      .catch(() => live && setWorkflow(NONE))
    return () => {
      live = false
    }
  }, [application])
  return workflow
}

interface Bundle {
  workflow: string
  commands: Grouping
  application: string | null
}

async function create({ workflow, commands, application }: Bundle, title: string, model: string, ids: string[]): Promise<void> {
  const it = await api().createItem({ application, workflow, text: title, issue: null, model, effort: 'medium', fast: false, attachments: [] })
  setItems((all) => (all.some((x) => x.id === it.id) ? all : [it, ...all]))
  const live = await ready(it.id)
  await send(live, (live.groups ?? commands).link, { items: ids })
}

function command(it: Item, key: keyof Grouping, fallback: Grouping | null): string | null {
  return it.groups?.[key] ?? fallback?.[key] ?? null
}

export function membersOf(it: Item, items: Item[]): Item[] {
  return (it.links ?? []).map((id) => items.find((one) => one.id === id)).filter((one): one is Item => !!one)
}

export function movable(it: Item, accepting: boolean): boolean {
  return accepting && !grouping(it) && it.group === 'delivered' && !it.archivedAt
}

export function usePackageBoard(items: Item[], application: string | null = null): PackageBoard {
  const [draft, setDraft] = useState<string[] | null>(null)
  const declared = useGroupingWorkflow(application)
  return useMemo(() => {
    const { workflow, commands } = declared
    const groups = items.filter((it) => grouping(it) && !it.archivedAt)
    const linked = new Set(groups.flatMap((it) => it.links ?? []))
    const loose = (it: Item) => !grouping(it) && !linked.has(it.id) && it.group === 'delivered' && !it.archivedAt
    return {
      bundles: workflow !== null,
      hidden: new Set([...linked, ...(draft ?? [])]),
      draft,
      accepting: !!draft || groups.some((it) => it.joinable),
      members: (it) => membersOf(it, items),
      move: (target, id, from) => {
        if (from === TRAY) setDraft((d) => d && d.filter((x) => x !== id))
        const source = from && from !== TRAY ? items.find((it) => it.id === from) : undefined
        const unlink = source && source.id !== target.id ? command(source, 'unlink', commands) : null
        const link = command(target, 'link', commands)
        const leave = source && unlink ? send(source, unlink, { item: id }) : Promise.resolve()
        void leave.then(() => (link ? send(target, link, { item: id }) : undefined)).catch(report)
      },
      open: () => setDraft((d) => d ?? []),
      close: () => setDraft(null),
      add: (id) => {
        const it = items.find((one) => one.id === id)
        if (it && loose(it)) setDraft((d) => (d && !d.includes(id) ? [...d, id] : d))
      },
      remove: (id) => setDraft((d) => d && d.filter((x) => x !== id)),
      build: (title, model) => {
        const ids = draft ?? []
        if (workflow === null || commands === null) return Promise.resolve(null)
        return create({ workflow, commands, application }, title, model, ids)
          .then(() => {
            setDraft(null)
            return null
          })
          .catch((e: unknown) => errorText(e))
      },
    }
  }, [items, draft, declared, application])
}

export { grouping }
