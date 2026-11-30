import type { DirectoryArea, DirectoryHeld } from './settingsContract'

type Areas = readonly DirectoryArea[]

function containers(areas: Areas, id: string): string[] {
  const parent = areas.find((area) => area.id === id)?.parent
  const groups = areas.filter((area) => area.areas.includes(id)).map((area) => area.id)
  return [...(parent ? [parent] : []), ...groups]
}

export function above(areas: Areas, id: string): string[] {
  const found: string[] = []
  const queue = containers(areas, id)
  while (queue.length > 0) {
    const next = queue.shift() as string
    if (next === id || found.includes(next)) continue
    found.push(next)
    queue.push(...containers(areas, next))
  }
  return found
}

export function wouldLoop(areas: Areas, inner: string, outer: string): boolean {
  return inner === outer || above(areas, outer).includes(inner)
}

export function heldBy(areas: Areas, person: string): DirectoryHeld[] {
  const held: DirectoryHeld[] = areas.filter((area) => area.people.some((member) => member.person === person)).map((area) => ({ area: area.id, via: null }))
  for (const direct of held.slice()) {
    for (const outer of above(areas, direct.area)) {
      if (!held.some((kept) => kept.area === outer)) held.push({ area: outer, via: direct.area })
    }
  }
  return held
}

export function areaPath(areas: Areas, id: string): string {
  const names: string[] = []
  const seen = new Set<string>()
  let at = areas.find((area) => area.id === id)
  while (at && !seen.has(at.id)) {
    seen.add(at.id)
    names.unshift(at.name)
    const parent = at.parent
    at = parent ? areas.find((area) => area.id === parent) : undefined
  }
  return names.join(' / ')
}

export function childrenOf(areas: Areas, parent: string | null): DirectoryArea[] {
  return areas.filter((area) => (area.parent ?? null) === parent && (parent === null || areas.some((kept) => kept.id === parent))).sort((a, b) => a.name.localeCompare(b.name))
}

export function rootsOf(areas: Areas): DirectoryArea[] {
  return areas.filter((area) => !area.parent || !areas.some((kept) => kept.id === area.parent)).sort((a, b) => a.name.localeCompare(b.name))
}

export function below(areas: Areas, id: string): string[] {
  const found: string[] = []
  const queue = [id]
  while (queue.length > 0) {
    const next = queue.shift() as string
    for (const child of areas.filter((area) => area.parent === next)) {
      if (!found.includes(child.id) && child.id !== id) {
        found.push(child.id)
        queue.push(child.id)
      }
    }
  }
  return found
}
