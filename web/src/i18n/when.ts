import { translate } from './index'
import type { Language } from './index'

const MONDAY_TO_FRIDAY = '1,2,3,4,5'
const SUNDAY = Date.UTC(2024, 0, 7)
const DAY = 24 * 60 * 60 * 1000

function within(text: string, low: number, high: number): number | null {
  if (!/^\d{1,2}$/.test(text)) return null
  const value = Number(text)
  return value >= low && value <= high ? value : null
}

function weekdays(text: string): number[] | null {
  const days = new Set<number>()
  for (const part of text.split(',')) {
    const [first, last = first] = part.split('-').map((piece) => within(piece, 0, 7))
    if (first === null || first === undefined || last === null || last === undefined || last < first) return null
    for (let day = first; day <= last; day += 1) days.add(day % 7)
  }
  return [...days].sort((a, b) => ((a + 6) % 7) - ((b + 6) % 7))
}

const coversWeek = (list: number[]) => [1, 2, 3, 4, 5].every((day) => list.includes(day))

const opened = (text: string) => text.charAt(0).toLocaleUpperCase() + text.slice(1)

function days(list: number[], business: boolean, language: Language, locale: string): string {
  if (business && coversWeek(list)) return translate(language, 'settings.when_business')
  if (list.length === 7) return translate(language, 'settings.when_daily')
  if (list.join(',') === MONDAY_TO_FRIDAY) return translate(language, 'settings.when_weekdays')
  const style = list.length > 2 ? 'short' : 'long'
  const named = list.map((day) => new Intl.DateTimeFormat(locale, { weekday: style, timeZone: 'UTC' }).format(SUNDAY + day * DAY).replace(/\.$/, '').replace(/-feira$/, ''))
  return opened(new Intl.ListFormat(locale, { type: 'conjunction' }).format(named))
}

function every(step: RegExpExecArray | null, key: 'settings.when_minutes' | 'settings.when_hours', language: Language): string | null {
  const n = Number(step?.[1] ?? 0)
  return n > 1 ? translate(language, key, { n }) : null
}

export function whenOf(cron: string, business: boolean, language: Language, locale: string): { text: string; business: boolean } | null {
  const text = spoken(cron, business, language, locale)
  return text === null ? null : { text, business: business && text.startsWith(translate(language, 'settings.when_business')) }
}

function spoken(cron: string, business: boolean, language: Language, locale: string): string | null {
  const parts = cron.trim().split(/\s+/)
  if (parts.length !== 5) return null
  const [minute = '', hour = '', date = '', month = '', weekday = ''] = parts
  if (month !== '*') return null
  const open = date === '*' && weekday === '*'
  if (hour === '*') {
    if (!open) return null
    if (minute === '0') return translate(language, 'settings.when_hourly')
    const step = /^\*\/(\d+)$/.exec(minute)
    return step && 60 % Number(step[1]) === 0 ? every(step, 'settings.when_minutes', language) : null
  }
  const step = /^\*\/(\d+)$/.exec(hour)
  if (step) return open && minute === '0' && 24 % Number(step[1]) === 0 ? every(step, 'settings.when_hours', language) : null
  const at = within(minute, 0, 59)
  const hours = hour.split(',').map((one) => within(one, 0, 23))
  if (at === null || hours.some((one) => one === null)) return null
  const clock = new Intl.DateTimeFormat(locale, { hour: '2-digit', minute: '2-digit', timeZone: 'UTC' })
  const time = new Intl.ListFormat(locale, { type: 'conjunction' }).format(hours.map((one) => clock.format(Date.UTC(2024, 0, 1, one ?? 0, at))))
  if (date !== '*') {
    const day = weekday === '*' ? within(date, 1, 31) : null
    return day === null ? null : translate(language, 'settings.when_at', { day: translate(language, 'settings.when_date', { n: day }), time })
  }
  const list = weekday === '*' ? [1, 2, 3, 4, 5, 6, 0] : weekdays(weekday)
  return list && translate(language, 'settings.when_at', { day: days(list, business, language, locale), time })
}

export function zoneName(zone: string | undefined, locale: string): string | null {
  if (!zone) return null
  try {
    const own = new Intl.DateTimeFormat().resolvedOptions().timeZone
    if (zone === own) return null
    return new Intl.DateTimeFormat(locale, { timeZone: zone, timeZoneName: 'longGeneric' }).formatToParts().find((part) => part.type === 'timeZoneName')?.value ?? zone
  } catch {
    return zone
  }
}
