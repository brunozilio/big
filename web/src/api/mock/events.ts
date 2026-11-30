import type { ConnectorEvent, EventCatalog } from '../contract'
import { say } from './say'

const text = { type: 'string' }

function event(name: string, label: string, capability: string, fields: string[], aliases: string[] = []): ConnectorEvent {
  return { name, label, capability, aliases, schema: { properties: Object.fromEntries(fields.map((field) => [field, text])) }, filters: fields, cadence: 'poll', backfill: 'none' }
}

export function mockEvents(): EventCatalog {
  return {
    connectors: [
      {
        connector: 'desk',
        name: say('deskName'),
        events: [
          event('acme.record.created', say('recordCreated'), 'desk', ['type', 'status'], ['desk.record.created']),
          event('acme.status.changed', say('recordMoved'), 'desk', ['from', 'to'], ['desk.status.changed']),
        ],
      },
      { connector: 'billing', name: say('billingName'), events: [event('billing.invoice.received', say('invoiceReceived'), 'billing', ['number'])] },
    ],
    platform: [
      { name: 'item.step.finished', namespace: 'item' },
      { name: 'schedule', namespace: 'schedule' },
    ],
  }
}
