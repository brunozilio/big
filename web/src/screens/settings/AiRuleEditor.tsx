import { useId, useState, type ReactNode } from 'react'
import { api } from '@/api'
import type { AiChoice, AiCondition, AiField, AiPool, AiRouting, AiRule } from '@/api/settingsContract'
import { Button, IconButton } from '@/ui/button'
import { Input, MultiSelect, SegmentedControl, Select } from '@/ui/form'
import { Icon } from '@/ui/icon'
import { useT } from '@/i18n'
import { DEFAULT_MODEL, learn, modelsFor, valueLabel, whenText } from './aiRules'
import { type Load, useDebounced, usePaged } from './directoryPaged'
import { RefList, useRefLook } from './AiRefList'

function Labeled({ label, children, id }: { label: string; children: ReactNode; id?: string }) {
  return (
    <div className="space-y-1.5">
      {id ? <label htmlFor={id} className="block text-sm font-medium text-fg">{label}</label> : <p className="text-sm font-medium text-fg">{label}</p>}
      {children}
    </div>
  )
}

function FoundValues({ field, values, onToggle }: { field: AiField; values: string[]; onToggle: (id: string) => void }) {
  const t = useT()
  const [asked, setAsked] = useState(false)
  const [query, setQuery] = useState('')
  const load: Load<AiChoice> = (ask) =>
    api()
      .aiRoutingValues(field.key, ask)
      .then((page) => {
        learn(field.key, page.items)
        return page
      })
  const paged = usePaged(`values-${field.key}`, useDebounced(query), 0, load, asked)
  const option = (choice: AiChoice) => ({ value: choice.id, label: choice.label })
  const chosen = values.map((id) => ({ value: id, label: valueLabel(field, id) ?? t('routing.gone') }))
  const hint = paged.failed ? t('directory.loadFailed') : asked && !paged.loading && paged.items.length === 0 ? t('directory.none') : undefined
  const search = (text: string) => {
    setAsked(true)
    setQuery(text)
  }
  return <MultiSelect label={field.label} placeholder={field.label} values={values} options={paged.items.map(option)} chosen={chosen} className="min-w-0 flex-1" onToggle={onToggle} onSearch={search} onMore={paged.more} hint={hint} />
}

function ConditionRow({ condition, routing, onChange, onRemove }: { condition: AiCondition; routing: AiRouting; onChange: (condition: AiCondition) => void; onRemove: () => void }) {
  const t = useT()
  const field = routing.fields.find((f) => f.key === condition.field)
  const fieldOptions = routing.fields.map((f) => ({ value: f.key, label: f.label }))
  const valueOptions = (field?.values ?? []).map((v) => ({ value: v.id, label: v.label }))
  const label = field?.label ?? t('routing.gone')
  const toggle = (id: string) => onChange({ ...condition, values: condition.values.includes(id) ? condition.values.filter((v) => v !== id) : [...condition.values, id] })
  return (
    <li className="flex items-start gap-2">
      <Select size="sm" label={t('routing.field')} value={condition.field} options={fieldOptions} className="mt-1.5 shrink-0" onValueChange={(key) => onChange({ field: key, values: [] })} />
      {field?.search ? (
        <FoundValues key={field.key} field={field} values={condition.values} onToggle={toggle} />
      ) : (
        <MultiSelect label={label} placeholder={label} values={condition.values} options={valueOptions} className="min-w-0 flex-1" onToggle={toggle} />
      )}
      <IconButton size="sm" className="mt-1.5" tooltip={t('routing.remove')} aria-label={t('routing.removeNamed', { name: label })} onClick={onRemove}>
        <Icon name="close" size={13} />
      </IconButton>
    </li>
  )
}

function Conditions({ rule, routing, onChange }: { rule: AiRule; routing: AiRouting; onChange: (when: AiCondition[]) => void }) {
  const t = useT()
  const unused = routing.fields.find((f) => !rule.when.some((c) => c.field === f.key)) ?? routing.fields[0]
  return (
    <div className="space-y-2">
      {rule.when.length > 0 && (
        <ul aria-label={t('routing.when')} className="space-y-2">
          {rule.when.map((condition, at) => (
            <ConditionRow
              key={`${at}-${condition.field}`}
              condition={condition}
              routing={routing}
              onChange={(next) => onChange(rule.when.map((c, i) => (i === at ? next : c)))}
              onRemove={() => onChange(rule.when.filter((_, i) => i !== at))}
            />
          ))}
        </ul>
      )}
      <div className="flex items-center gap-2.5">
        {unused && <Button size="sm" variant="ghost" icon={<Icon name="plus" size={13} />} onClick={() => onChange([...rule.when, { field: unused.key, values: [] }])}>{t('routing.addCondition')}</Button>}
        {rule.when.length === 0 && <span className="text-sm text-muted">{t('routing.always')}</span>}
      </div>
    </div>
  )
}

function Spread({ rule, routing, onChange }: { rule: AiRule; routing: AiRouting; onChange: (spread: string) => void }) {
  return <SegmentedControl<string> size="sm" value={rule.spread} onChange={onChange} options={routing.spreads.map((s) => ({ value: s.key, label: s.label }))} />
}

export function RuleEditor({ rule, routing, pools, onChange }: { rule: AiRule; routing: AiRouting; pools: AiPool[]; onChange: (rule: AiRule) => void }) {
  const t = useT()
  const id = useId()
  const look = useRefLook(routing, pools)
  const models = modelsFor(rule.use, pools, routing.accounts)
  const modelOptions = [{ value: DEFAULT_MODEL, label: t('routing.defaultModel') }, ...models.map((m) => ({ value: m.id, label: m.label }))]
  return (
    <div className="space-y-4 border-t bg-inset/40 px-4 py-4">
      <Labeled label={t('routing.use')}>
        <RefList label={t('routing.useOf', { name: rule.name.trim() || whenText(rule, routing, t) })} refs={rule.use} options={[...look.poolOptions, ...look.accountOptions]} addLabel={t('routing.addUse')} limited look={look} onChange={(use) => onChange({ ...rule, use })} />
      </Labeled>
      <Labeled label={t('routing.when')}>
        <Conditions rule={rule} routing={routing} onChange={(when) => onChange({ ...rule, when })} />
      </Labeled>
      <div className="grid gap-4 sm:grid-cols-2">
        <Labeled label={t('routing.model')}>
          <Select label={t('routing.model')} value={rule.model ?? DEFAULT_MODEL} options={modelOptions} onValueChange={(v) => onChange({ ...rule, model: v === DEFAULT_MODEL ? null : v })} />
        </Labeled>
        <Labeled label={t('routing.spread')}>
          <div><Spread rule={rule} routing={routing} onChange={(spread) => onChange({ ...rule, spread })} /></div>
        </Labeled>
      </div>
      <Labeled label={t('routing.name')} id={`${id}-name`}>
        <Input id={`${id}-name`} value={rule.name} placeholder={t('routing.unnamed')} onChange={(e) => onChange({ ...rule, name: e.target.value })} />
      </Labeled>
    </div>
  )
}
