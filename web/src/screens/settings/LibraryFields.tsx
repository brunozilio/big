import { type ReactNode, useLayoutEffect, useRef, useState } from 'react'
import { useStore } from '@/api/store'
import { ModelGlyph } from '@/chat/ModelPicker'
import { AGENT_COLORS, AgentAvatar, knownLook } from '@/ui/agentAvatar'
import { cn } from '@/ui/cn'
import { Input, MultiSelect, Select, Switch, Textarea } from '@/ui/form'
import { Icon } from '@/ui/icon'
import { Dialog } from '@/ui/overlay'
import { useT } from '@/i18n'
import { NewItemForm } from './LibraryNew'
import { type FieldValue, type LibraryField, type LibraryTool, fileName, optionValue, problemOf, sizeOf, toggled } from './libraryData'

interface Props {
  fields: LibraryField[]
  values: Record<string, FieldValue>
  disabled: boolean
  tools?: LibraryTool[]
  onChange: (key: string, value: FieldValue) => void
  onCreated?: () => void
}

const labelClass = 'text-sm font-medium text-muted'

const textOf = (value: FieldValue | undefined): string => (typeof value === 'string' ? value : '')
const listOf = (value: FieldValue | undefined): string[] => (Array.isArray(value) ? value : [])

function Swatches({ label, value, disabled, onChange }: { label: string; value: string; disabled: boolean; onChange: (color: string) => void }) {
  const colors = value && !AGENT_COLORS.includes(value) ? [...AGENT_COLORS, value] : AGENT_COLORS
  return (
    <div role="radiogroup" aria-label={label} className="flex flex-wrap gap-2">
      {colors.map((color) => (
        <button
          key={color}
          type="button"
          role="radio"
          aria-checked={color === value}
          aria-label={color}
          disabled={disabled}
          onClick={() => onChange(color)}
          style={{ backgroundColor: color }}
          className={cn('size-6 rounded-full transition-shadow duration-150 disabled:opacity-45', color === value ? 'shadow-[0_0_0_2px_rgb(var(--surface)),0_0_0_4px_rgb(var(--text))]' : 'hover:shadow-[0_0_0_2px_rgb(var(--surface)),0_0_0_3px_rgb(var(--border-strong))]')}
        />
      ))}
    </div>
  )
}

function AutoArea({ label, value, disabled, invalid, onChange }: { label: string; value: string; disabled: boolean; invalid: boolean; onChange: (value: string) => void }) {
  const area = useRef<HTMLTextAreaElement>(null)
  useLayoutEffect(() => {
    const el = area.current
    if (!el) return
    el.style.height = 'auto'
    if (el.scrollHeight > 0) el.style.height = `${el.scrollHeight + 2}px`
  }, [value])
  return <Textarea ref={area} aria-label={label} aria-invalid={invalid || undefined} rows={2} value={value} disabled={disabled} onChange={(e) => onChange(e.target.value)} className="block resize-none overflow-hidden text-sm leading-relaxed" />
}

interface Shown {
  value: string
  label: ReactNode
  text: string
  icon?: ReactNode
  search?: string
  copy?: string
}

function toolOption({ value, label, group }: LibraryTool): Shown {
  return {
    value,
    text: label,
    search: `${group} ${label} ${value}`,
    label: <span className="flex min-w-0 gap-2"><span className="truncate">{label}</span><span className="ml-auto shrink-0 text-sm text-muted">{group}</span></span>,
  }
}

function useOptions(field: LibraryField, value: FieldValue | undefined, tools: LibraryTool[]): Shown[] {
  const models = useStore((s) => s.models)
  const options: Shown[] = (field.options ?? []).map((option) => {
    const label = typeof option === 'string' ? option : option.label
    return { value: optionValue(option), label: label || '—', text: label || '—' }
  })
  const add = (more: Shown[]) => more.forEach((option) => options.some((had) => had.value === option.value) || options.push(option))
  if (field.from === 'models') {
    for (const model of models?.models ?? []) {
      const at = options.findIndex((option) => option.value === model.id)
      const shown = { value: model.id, label: model.name, text: model.name, icon: <ModelGlyph model={model} /> }
      if (at >= 0) options[at] = shown
      else options.push(shown)
    }
  }
  if (field.from === 'tools') {
    for (const tool of tools) {
      const at = options.findIndex((option) => option.value === tool.value)
      if (at >= 0) options[at] = toolOption(tool)
      else options.push(toolOption(tool))
    }
  }
  add(listOf(value).map((one) => ({ value: one, label: one, text: one })))
  return field.copies ? options.map((option) => ({ ...option, copy: option.value })) : options
}

function IconChoice({ field, value, color, disabled, onChange }: { field: LibraryField; value: string; color: string; disabled: boolean; onChange: (value: FieldValue) => void }) {
  const options = (field.options ?? []).map((option) => {
    const shape = optionValue(option)
    const look = knownLook({ shape, color: color || AGENT_COLORS[0] })
    return { value: shape, text: shape, label: look ? <AgentAvatar look={look} name={shape} size={22} className="block" /> : shape }
  })
  return <Select label={field.label} placeholder="—" value={value} options={options} onValueChange={(option) => !disabled && onChange(option)} className="w-full" />
}

function Chips({ field, value, options, locked, onChange, onCreated }: { field: LibraryField; value: FieldValue | undefined; options: Shown[]; locked: boolean; onChange: (value: FieldValue) => void; onCreated?: () => void }) {
  const [creating, setCreating] = useState(false)
  const { creates } = field
  const actions = creates && !locked ? [{ key: 'create', label: creates.label, icon: <Icon name="plus" size={15} />, onSelect: () => setCreating(true) }] : undefined
  const created = (path: string) => {
    const [, folder] = path.split('/')
    const name = path.split('/').length > 2 ? folder : fileName(path).replace(/\.[a-z]+$/, '')
    setCreating(false)
    onChange([...listOf(value), name])
    onCreated?.()
  }
  return (
    <>
      <MultiSelect label={field.label} placeholder={field.empty ?? '—'} values={listOf(value)} options={options} onToggle={(option) => !locked && onChange(toggled(listOf(value), option))} className="w-full" actions={actions} />
      {creates && (
        <div onKeyDown={(e) => e.stopPropagation()}>
          <Dialog open={creating} onOpenChange={setCreating} title={creates.label} size="sm">
            <NewItemForm section={creates.section} onCreated={(made) => created(made.path)} />
          </Dialog>
        </div>
      )}
    </>
  )
}

interface ControlProps {
  field: LibraryField
  value: FieldValue | undefined
  color: string
  tools: LibraryTool[]
  disabled: boolean
  onChange: (value: FieldValue) => void
  onCreated?: () => void
}

function Control({ field, value, color, tools, disabled, invalid, onChange, onCreated }: ControlProps & { invalid: boolean }) {
  const options = useOptions(field, value, tools)
  const locked = disabled || field.readOnly === true
  if (field.kind === 'area') return <AutoArea label={field.label} value={textOf(value)} disabled={locked} invalid={invalid} onChange={onChange} />
  if (field.kind === 'chips') return <Chips field={field} value={value} options={options} locked={locked} onChange={onChange} onCreated={onCreated} />
  if (field.kind === 'icon') return <IconChoice field={field} value={textOf(value)} color={color} disabled={locked} onChange={onChange} />
  if (field.kind === 'select') return <Select label={field.label} placeholder="—" value={textOf(value)} options={options} onValueChange={(option) => !locked && onChange(option)} className="w-full" />
  if (field.kind === 'color') return <Swatches label={field.label} value={textOf(value)} disabled={locked} onChange={onChange} />
  return <Input aria-label={field.label} aria-invalid={invalid || undefined} value={textOf(value)} disabled={locked} onChange={(e) => onChange(e.target.value)} className={cn(locked && 'opacity-60')} />
}

function Note({ field, value }: { field: LibraryField; value: FieldValue | undefined }) {
  const t = useT()
  const problem = problemOf(field, value)
  const size = sizeOf(textOf(value))
  const counted = field.max !== undefined && (field.kind === 'area' || size > field.max * 0.8)
  if (!problem && !counted) return null
  const text = problem?.kind === 'required' ? t('settings.lib_required') : problem?.kind === 'shape' ? problem.hint : ''
  return (
    <p className={cn('flex justify-between gap-3 text-xs', problem ? 'text-danger-fg' : 'text-faint')}>
      <span role={text ? 'alert' : undefined}>{text}</span>
      {counted && <span className="tabular-nums">{`${size}/${field.max}`}</span>}
    </p>
  )
}

function Row(props: ControlProps) {
  const { field, value, disabled, onChange } = props
  if (field.kind === 'switch') {
    return (
      <div className="flex items-center justify-between gap-4">
        <span className={labelClass}>{field.label}</span>
        <Switch label={field.label} checked={value === true} disabled={disabled} onCheckedChange={onChange} />
      </div>
    )
  }
  return (
    <div className="space-y-1.5">
      <p className={labelClass}>{field.label}</p>
      <Control {...props} invalid={problemOf(field, value) !== null} />
      <Note field={field} value={value} />
    </div>
  )
}

export function LibraryFields({ fields, values, disabled, tools = [], onChange, onCreated }: Props) {
  const t = useT()
  const [more, setMore] = useState(false)
  const main = fields.filter((field) => !field.more)
  const extra = fields.filter((field) => field.more)
  const row = (field: LibraryField) => <Row key={field.key} field={field} value={values[field.key]} color={textOf(values[field.tint ?? ''])} tools={tools} disabled={disabled} onChange={(value) => onChange(field.key, value)} onCreated={onCreated} />
  return (
    <div className="space-y-5">
      {main.map(row)}
      {extra.length > 0 && (
        <button type="button" aria-expanded={more} onClick={() => setMore(!more)} className="flex items-center gap-1.5 text-sm text-muted transition-colors hover:text-fg">
          <Icon name={more ? 'down' : 'right'} size={14} />
          {t('settings.lib_more')}
        </button>
      )}
      {more && extra.map(row)}
    </div>
  )
}
