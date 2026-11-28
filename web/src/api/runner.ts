import { isMock } from '.'
import { at } from './base'
import { request, type Fetcher, type LiveSource } from './http'
import { mockRunner } from './mock/runner'

export const RUNNER = { events: '/api/runner/events', answer: '/api/runner/answer' }

export interface RunnerApi {
  events(): LiveSource
  answer(form: string, action: string, values: Record<string, string>): Promise<void>
}

const openEventSource = (url: string) => new EventSource(url) as unknown as LiveSource

export function httpRunner(open: (url: string) => LiveSource = openEventSource, fetcher: Fetcher = (input, init) => fetch(input, init)): RunnerApi {
  return {
    events: () => open(at(RUNNER.events)),
    answer: (form, action, values) => request('POST', RUNNER.answer, { form, action, values }, fetcher),
  }
}

export function runnerApi(): RunnerApi {
  return isMock() ? mockRunner() : httpRunner()
}
