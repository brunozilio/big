import type { Interpreted, Routine, RoutineDraft, RoutineStart, RoutineStarter } from '../routines'
import { say } from './say'

const DAY_MS = 86_400_000
const ZONE = /^(UTC|[A-Za-z_]+(\/[A-Za-z0-9_+-]+)+)$/
const WEEKDAYS = ['domingo', 'segunda', 'terca', 'quarta', 'quinta', 'sexta', 'sabado']
const NAMED: Record<string, number> = { sunday: 0, monday: 1, tuesday: 2, wednesday: 3, thursday: 4, friday: 5, saturday: 6, lunes: 1, martes: 2, miercoles: 3, jueves: 4, viernes: 5 }
const SHOWN = ['domingo', 'segunda', 'terça', 'quarta', 'quinta', 'sexta', 'sábado']

function plain(text: string): string {
  return text.toLowerCase().normalize('NFD').replace(/[̀-ͯ]/g, '').replace(/-feira/g, '').replace(/dias? uteis?/g, 'diasuteis')
}

function weekday(word: string | undefined): number {
  const day = WEEKDAYS.indexOf((word ?? '').replace(/s$/, ''))
  return day >= 0 ? day : NAMED[word ?? ''] ?? NAMED[(word ?? '').replace(/s$/, '')] ?? -1
}

function timeOf(words: string[]): [number, number] | null {
  for (const [at, word] of words.entries()) {
    const caught = /^(\d{1,2})(?:h(\d{2})?|:(\d{2})|(am|pm))$/.exec(word)
    const bare = at > 0 && (words[at - 1] === 'as' || words[at - 1] === 'a') && /^\d{1,2}$/.test(word)
    if (!caught && !bare) continue
    const told = Number(caught ? caught[1] : word)
    const hour = caught?.[4] ? (told % 12) + (caught[4] === 'pm' ? 12 : 0) : told
    const minute = Number(caught?.[2] ?? caught?.[3] ?? 0)
    return hour <= 23 && minute <= 59 ? [hour, minute] : null
  }
  return null
}

export function interpretMock(text: string): Interpreted | null {
  const raw = text.split(/\s+/).filter(Boolean)
  const zone = raw.find((word) => ZONE.test(word)) ?? null
  const words = plain(raw.filter((word) => word !== zone).join(' ')).split(/[\s,;.]+/).filter(Boolean)
  const time = timeOf(words)
  if (!time) return null
  const business = words.includes('diasuteis')
  const range = words.findIndex((word, at) => weekday(word) >= 0 && ['a', 'to'].includes(words[at + 1] ?? '') && weekday(words[at + 2]) >= weekday(word))
  let days = business ? [1, 2, 3, 4, 5] : words.map(weekday).filter((day) => day >= 0)
  if (range >= 0) {
    const [from, to] = [weekday(words[range]), weekday(words[range + 2])]
    days = Array.from({ length: to - from + 1 }, (_, at) => from + at)
  }
  const daily = words.includes('diariamente') || words.includes('dias') || words.includes('daily') || /todo dia|every day|cada dia/.test(words.join(' '))
  if (days.length === 0 && !daily) return null
  const contiguous = days.length > 2 && days.every((day, at) => at === 0 || day === days[at - 1] + 1)
  const field = days.length === 0 ? '*' : contiguous ? `${days[0]}-${days[days.length - 1]}` : days.join(',')
  const [hour, minute] = time
  const clock = `${String(hour).padStart(2, '0')}:${String(minute).padStart(2, '0')}`
  const said = business ? 'Todo dia útil' : days.length === 0 ? 'Todo dia' : contiguous ? `De ${SHOWN[days[0]]} a ${SHOWN[days[days.length - 1]]}` : days.length === 1 ? `Toda ${SHOWN[days[0]]}` : `Toda ${days.slice(0, -1).map((day) => SHOWN[day]).join(', ')} e ${SHOWN[days[days.length - 1]]}`
  return { cron: `${minute} ${hour} * * ${field}`, zone, businessDays: business, summary: `${said} às ${clock}${zone ? ` (${zone})` : ''}` }
}

export function mockStarters(): RoutineStarter[] {
  const zone = 'America/Sao_Paulo'
  return [
    { id: 'office/week-closing', area: 'office', title: say('routineWeek'), description: '', workflow: 'default', text: 'toda segunda 9h', cron: '0 9 * * 1', zone, businessDays: false, needs: [], input: {} },
    { id: 'office/pending-today', area: 'office', title: say('routineDay'), description: '', workflow: 'default', text: 'dias úteis às 10h', cron: '0 10 * * 1-5', zone, businessDays: true, needs: [], input: {} },
  ]
}

function seeded(now: number): Routine[] {
  const base = { schemaVersion: 1, owner: 'voce', input: {}, from: null, application: null, calendar: null, reason: null, target: { person: 'voce' }, zone: 'America/Sao_Paulo' }
  const weekly = { ...base, id: 'r-weekly', title: say('routineWeek'), workflow: 'default', until: null, businessDays: false, starter: 'office/week-closing', created: now - 40 * DAY_MS }
  const ended = { ...base, id: 'r-ended', version: 1, status: 'fulfilled' as const, title: say('routineDay'), workflow: 'default', cron: '0 18 * * 5', until: now - 3 * DAY_MS, businessDays: true, starter: null, created: now - 90 * DAY_MS, at: now - 90 * DAY_MS }
  return [
    { ...weekly, version: 1, status: 'updated', cron: '0 8 * * 1', at: weekly.created },
    { ...weekly, version: 2, status: 'active', cron: '0 9 * * 1', at: now - 12 * DAY_MS },
    ended,
  ]
}

export function mockRoutines(now: () => number = Date.now) {
  let kept = seeded(now())
  const current = () => {
    const latest = new Map<string, Routine>()
    for (const routine of kept) if ((latest.get(routine.id)?.version ?? 0) < routine.version) latest.set(routine.id, routine)
    return [...latest.values()].sort((a, b) => a.created - b.created)
  }
  const found = (id: string) => current().find((routine) => routine.id === id) ?? null
  const made = (id: string, version: number, draft: RoutineDraft, created: number): Routine => {
    const at = now()
    return { ...draft, schemaVersion: 1, id, version, status: 'active', owner: 'voce', target: { person: 'voce', ...(draft.application ? { application: draft.application } : {}) }, reason: null, created, at }
  }
  return {
    list: () => ({ routines: current() }),
    create: (draft: RoutineDraft) => {
      const routine = made(`r-${now()}-${kept.length}`, 1, draft, now())
      kept = [...kept, routine]
      return routine
    },
    save: (id: string, version: number, draft: RoutineDraft) => {
      const before = found(id)
      if (!before) throw new Error(say('noSuchRoutine'))
      if (before.version !== version) throw new Error(say('routineStale'))
      const next = made(id, version + 1, draft, before.created)
      kept = [...kept.map((routine) => (routine === before ? { ...routine, status: 'updated' as const } : routine)), next]
      return next
    },
    cancel: (id: string) => {
      const before = found(id)
      if (!before) throw new Error(say('noSuchRoutine'))
      const canceled = { ...before, status: 'canceled' as const, reason: null }
      kept = kept.map((routine) => (routine === before ? canceled : routine))
      return canceled
    },
    versions: (id: string) => {
      const versions = kept.filter((routine) => routine.id === id).sort((a, b) => a.version - b.version)
      if (versions.length === 0) throw new Error(say('noSuchRoutine'))
      return { versions }
    },
    interpret: (text: string) => {
      const interpreted = interpretMock(text)
      if (!interpreted) throw new Error(say('routineUnclear'))
      return { interpreted, confirm: true }
    },
    start: (): RoutineStart => ({ starters: mockStarters(), interprets: true }),
  }
}
