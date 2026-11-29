import { useEffect, useMemo, useState } from 'react'
import { api } from '@/api'
import type { Item } from '@/api/contract'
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

function useGroupingWorkflow(): string | null {
  const [workflow, setWorkflow] = useState<string | null>(null)
  useEffect(() => {
    let live = true
    api()
      .groupingWorkflow()
      .then((found) => live && setWorkflow(found.workflow))
      .catch(() => live && setWorkflow(null))
    return () => {
      live = false
    }
  }, [])
  return workflow
}

async function create(workflow: string, title: string, model: string, ids: string[]): Promise<void> {
  const it = await api().createItem({ workflow, text: title, issue: null, model, effort: 'medium', fast: false, attachments: [] })
  setItems((all) => (all.some((x) => x.id === it.id) ? all : [it, ...all]))
  const live = await ready(it.id)
  await send(live, 'link', { items: ids })
}

export function membersOf(it: Item, items: Item[]): Item[] {
  return (it.links ?? []).map((id) => items.find((one) => one.id === id)).filter((one): one is Item => !!one)
}

export function movable(it: Item, accepting: boolean): boolean {
  return accepting && !grouping(it) && it.group === 'delivered' && !it.archivedAt
}

export function usePackageBoard(items: Item[]): PackageBoard {
  const [draft, setDraft] = useState<string[] | null>(null)
  const workflow = useGroupingWorkflow()
  return useMemo(() => {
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
        const leave = source && source.id !== target.id ? send(source, 'unlink', { item: id }) : Promise.resolve()
        void leave.then(() => send(target, 'link', { item: id })).catch(report)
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
        if (workflow === null) return Promise.resolve(null)
        return create(workflow, title, model, ids)
          .then(() => {
            setDraft(null)
            return null
          })
          .catch((e: unknown) => errorText(e))
      },
    }
  }, [items, draft, workflow])
}

export { grouping }
