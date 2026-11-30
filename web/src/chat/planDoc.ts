import { plugins, type PlanSection, type PlanSectionPlugin } from '@/plugins/registry'

export interface ParsedSection extends PlanSection {
  known: PlanSectionPlugin | null
}

export interface PlanDoc {
  title: string | null
  intro: string
  sections: ParsedSection[]
}

const knownOf = (heading: string, known: PlanSectionPlugin[]): PlanSectionPlugin | null => known.find((section) => section.matches(heading)) ?? null

const headingOf = (line: string, known: PlanSectionPlugin[]): { heading: string; rest: string } | null => {
  const hashed = /^#{2,4}\s+(.+?)\s*#*\s*$/.exec(line)
  if (hashed) return { heading: hashed[1].replace(/\*\*/g, '').replace(/:$/, '').trim(), rest: '' }
  const bold = /^\*\*([^*]+?):?\*\*:?\s*(.*)$/.exec(line.trim())
  if (!bold) return null
  const heading = bold[1].replace(/:$/, '').trim()
  if (bold[2] && !knownOf(heading, known)) return null
  return { heading, rest: bold[2] }
}

const bullet = /^\s{0,3}(?:[-*+]|\d+[.)])\s+(.*)$/

export function listItems(body: string): string[] {
  const items: string[] = []
  let loose = false
  for (const line of body.split('\n')) {
    const hit = bullet.exec(line)
    if (hit) items.push(hit[1].trim())
    else if (line.trim() && items.length > 0 && /^\s+/.test(line)) items[items.length - 1] += `\n${line.trim()}`
    else if (line.trim()) loose = true
  }
  return loose ? [] : items
}

export function parsePlan(text: string, known: PlanSectionPlugin[] = plugins().planSections): PlanDoc {
  const lines = text.replace(/\r\n/g, '\n').split('\n')
  let title: string | null = null
  const intro: string[] = []
  const sections: { heading: string; lines: string[] }[] = []
  let fence = false
  for (const line of lines) {
    if (/^\s*```/.test(line)) fence = !fence
    const top = fence ? null : /^#\s+(.+)$/.exec(line)
    if (top && title === null && sections.length === 0) {
      title = top[1].trim()
      continue
    }
    const open = sections[sections.length - 1]
    const nested = open && knownOf(open.heading, known)?.nested && /^###\s+/.test(line)
    const heading = fence || nested ? null : headingOf(line, known)
    if (heading) sections.push({ heading: heading.heading, lines: heading.rest ? [heading.rest] : [] })
    else if (sections.length > 0) sections[sections.length - 1].lines.push(line)
    else intro.push(line)
  }
  return {
    title,
    intro: intro.join('\n').trim(),
    sections: sections.map((s) => {
      const body = s.lines.join('\n').trim()
      return { known: knownOf(s.heading, known), heading: s.heading, body, items: listItems(body) }
    }),
  }
}

export const structured = (doc: PlanDoc) => doc.sections.length >= 2
