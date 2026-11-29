import { useMemo, useRef, type ReactNode } from 'react'
import type { Item } from '@/api/contract'
import { plugins, type BoardExtension } from './registry'

const NOTHING: ReadonlySet<string> = new Set()

export interface Board {
  extensions: BoardExtension[]
  hidden: ReadonlySet<string>
  draggable: (it: Item) => boolean
  row: (it: Item, open: (it: Item) => void) => ReactNode | null
}

function useSteady(list: BoardExtension[]): BoardExtension[] {
  const kept = useRef(list)
  if (kept.current.length !== list.length || kept.current.some((x, i) => x !== list[i])) kept.current = list
  return kept.current
}

export function useBoard(items: Item[], application: string | null): Board {
  const hooks = useRef(plugins().boards).current
  const extensions = useSteady(hooks.map((hook) => hook(items, application)))
  return useMemo(() => {
    const hiddenSets = extensions.map((ext) => ext.hidden).filter((set): set is ReadonlySet<string> => !!set && set.size > 0)
    const hidden = hiddenSets.length === 0 ? NOTHING : new Set(hiddenSets.flatMap((set) => [...set]))
    return {
      extensions,
      hidden,
      draggable: (it) => extensions.some((ext) => ext.draggable?.(it) ?? false),
      row: (it, open) => {
        for (const ext of extensions) {
          const found = ext.row?.(it, open)
          if (found) return found
        }
        return null
      },
    }
  }, [extensions])
}
