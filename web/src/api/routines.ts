export type RoutineStatus = 'active' | 'fulfilled' | 'failed' | 'canceled' | 'updated'

export interface RoutineDraft {
  title: string
  workflow: string
  input: Record<string, unknown>
  cron: string
  zone: string
  from: number | null
  until: number | null
  application: string | null
  businessDays: boolean
  calendar: string | null
  starter: string | null
}

export interface Routine extends RoutineDraft {
  schemaVersion: number
  id: string
  version: number
  status: RoutineStatus
  owner: string
  target: { person: string; application?: string }
  reason: string | null
  created: number
  at: number
}

export interface Interpreted {
  cron: string
  zone: string | null
  businessDays: boolean
  summary: string
}

export interface RoutineStarter {
  id: string
  area: string
  title: string
  description: string
  workflow: string
  text: string
  cron: string
  zone: string
  businessDays: boolean
  needs: string[]
  input: Record<string, unknown>
}

export interface RoutineStart {
  starters: RoutineStarter[]
  interprets: boolean
}

export const emptyRoutine = (): RoutineDraft => ({
  title: '',
  workflow: '',
  input: {},
  cron: '',
  zone: Intl.DateTimeFormat().resolvedOptions().timeZone,
  from: null,
  until: null,
  application: null,
  businessDays: false,
  calendar: null,
  starter: null,
})

export function draftOf(routine: Routine): RoutineDraft {
  const { title, workflow, input, cron, zone, from, until, businessDays, calendar, starter } = routine
  return { title, workflow, input, cron, zone, from, until, application: routine.target.application ?? null, businessDays, calendar, starter }
}

export function fromStarter(starter: RoutineStarter): RoutineDraft {
  return { ...emptyRoutine(), title: starter.title, workflow: starter.workflow, input: starter.input, cron: starter.cron, zone: starter.zone || emptyRoutine().zone, businessDays: starter.businessDays, starter: starter.id }
}
