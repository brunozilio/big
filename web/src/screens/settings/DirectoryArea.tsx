import { useState } from 'react'
import { api } from '@/api'
import { areaPath, below, wouldLoop } from '@/api/directoryModel'
import type { DirectoryArea, DirectoryMember } from '@/api/settingsContract'
import { useT } from '@/i18n'
import { Button, IconButton } from '@/ui/button'
import { Avatar, Badge } from '@/ui/display'
import { Checkbox, Select } from '@/ui/form'
import { Icon } from '@/ui/icon'
import { ConfirmRemove, NameForm, type Ops, personLabel, Picker, Section } from './directoryParts'

function Move({ area, ops }: { area: DirectoryArea; ops: Ops }) {
  const t = useT()
  const areas = ops.directory.areas
  const blocked = [area.id, ...below(areas, area.id)]
  const options = [
    { value: '', label: t('directory.top') },
    ...areas.filter((other) => !blocked.includes(other.id)).map((other) => ({ value: other.id, label: areaPath(areas, other.id) })).sort((a, b) => a.label.localeCompare(b.label)),
  ]
  return <Select size="sm" label={t('directory.moveTo')} value={area.parent ?? ''} options={options} onValueChange={(parent) => void ops.run(api().editArea(area.id, { parent }))} />
}

function PersonRow({ area, member, ops }: { area: DirectoryArea; member: DirectoryMember; ops: Ops }) {
  const t = useT()
  const person = ops.directory.people.find((entry) => entry.id === member.person)
  const label = personLabel(person, ops.directory.me, t)
  const lead = member.role === 'lead'
  return (
    <li className="flex items-center gap-2.5 py-1.5 pl-3 pr-1.5">
      <Avatar name={label} size={18} />
      <button type="button" className="min-w-0 flex-1 truncate text-left text-sm text-fg hover:underline" onClick={() => ops.pick({ kind: 'person', id: member.person })}>{label}</button>
      {ops.shared ? <Checkbox checked={lead} label={t('directory.lead')} onCheckedChange={(on) => void ops.run(api().addAreaPerson(area.id, member.person, on ? 'lead' : 'member'))} /> : lead && <Badge>{t('directory.lead')}</Badge>}
      <IconButton size="sm" tooltip={t('directory.takeOut', { name: label })} aria-label={t('directory.takeOut', { name: label })} onClick={() => void ops.run(api().removeAreaPerson(area.id, member.person))}>
        <Icon name="close" size={13} />
      </IconButton>
    </li>
  )
}

function AreaRow({ area, member, ops }: { area: DirectoryArea; member: string; ops: Ops }) {
  const t = useT()
  const label = areaPath(ops.directory.areas, member)
  return (
    <li className="flex items-center gap-2.5 py-1.5 pl-3 pr-1.5">
      <Icon name="folder" size={15} className="text-muted" />
      <button type="button" className="min-w-0 flex-1 truncate text-left text-sm text-fg hover:underline" onClick={() => ops.pick({ kind: 'area', id: member })}>{label}</button>
      <IconButton size="sm" tooltip={t('directory.takeOut', { name: label })} aria-label={t('directory.takeOut', { name: label })} onClick={() => void ops.run(api().removeAreaArea(area.id, member))}>
        <Icon name="close" size={13} />
      </IconButton>
    </li>
  )
}

function Members({ area, ops }: { area: DirectoryArea; ops: Ops }) {
  const t = useT()
  const { areas, people, me } = ops.directory
  const candidates = [
    ...people.filter((person) => !area.people.some((member) => member.person === person.id)).map((person) => ({ value: `p:${person.id}`, label: personLabel(person, me, t), icon: <Icon name="user" size={14} className="text-muted" /> })),
    ...areas.filter((other) => !area.areas.includes(other.id) && other.parent !== area.id && !wouldLoop(areas, other.id, area.id)).map((other) => ({ value: `a:${other.id}`, label: areaPath(areas, other.id), icon: <Icon name="folder" size={14} className="text-muted" /> })),
  ].sort((a, b) => a.label.localeCompare(b.label))
  const add = (value: string) => {
    const id = value.slice(2)
    void ops.run(value.startsWith('p:') ? api().addAreaPerson(area.id, id, 'member') : api().addAreaArea(area.id, id))
  }
  const empty = area.people.length === 0 && area.areas.length === 0
  return (
    <Section title={t('directory.members')}>
      {empty ? (
        <p className="text-sm text-faint">{t('directory.noMembers')}</p>
      ) : (
        <ul aria-label={t('directory.members')} className="divide-y rounded-control bg-surface shadow-card">
          {area.people.map((member) => <PersonRow key={member.person} area={area} member={member} ops={ops} />)}
          {area.areas.map((member) => <AreaRow key={member} area={area} member={member} ops={ops} />)}
        </ul>
      )}
      <Picker label={t('directory.addMemberTo', { name: area.name })} options={candidates} onPick={add} />
    </Section>
  )
}

function Sharing({ area, ops }: { area: DirectoryArea; ops: Ops }) {
  const t = useT()
  const areas = ops.directory.areas
  const others = areas.filter((other) => other.id !== area.id && !area.grantsTo.includes(other.id)).map((other) => ({ value: other.id, label: areaPath(areas, other.id) }))
  const changed = (call: Promise<unknown>) => void ops.run(call.then(() => api().directory()))
  return (
    <Section title={t('directory.sharedWith')}>
      {area.grantsTo.length > 0 && (
        <ul className="flex flex-wrap gap-1.5">
          {area.grantsTo.map((to) => {
            const name = areaPath(areas, to)
            return (
              <li key={to} className="flex items-center gap-1 rounded-full bg-inset py-0.5 pl-2.5 pr-1 text-sm text-fg2">
                {name}
                <IconButton size="sm" tooltip={t('directory.stopSharing', { name })} aria-label={t('directory.stopSharing', { name })} onClick={() => changed(api().revokeTeam(area.id, to))}>
                  <Icon name="close" size={12} />
                </IconButton>
              </li>
            )
          })}
        </ul>
      )}
      <Picker label={t('directory.shareWith')} options={others} onPick={(to) => changed(api().grantTeam(area.id, to))} />
    </Section>
  )
}

function Heading({ area, ops }: { area: DirectoryArea; ops: Ops }) {
  const t = useT()
  const [renaming, setRenaming] = useState(false)
  const parent = area.parent ? ops.directory.areas.find((other) => other.id === area.parent) : undefined
  if (renaming) {
    return <NameForm label={t('directory.name')} initial={area.name} submit={t('directory.save')} onCancel={() => setRenaming(false)} onSave={(name) => void ops.run(api().editArea(area.id, { name })).then((next) => next && setRenaming(false))} />
  }
  const remove = () => void ops.run(api().removeArea(area.id)).then((next) => next && ops.pick(area.parent ? { kind: 'area', id: area.parent } : null))
  return (
    <div className="flex flex-wrap items-start gap-2">
      <div className="min-w-0 flex-1">
        <h3 className="truncate text-md font-medium text-fg">{area.name}</h3>
        {parent && <p className="truncate text-sm text-muted">{t('directory.inside', { name: areaPath(ops.directory.areas, parent.id) })}</p>}
      </div>
      <Button size="sm" variant="ghost" icon={<Icon name="edit" size={13} />} onClick={() => setRenaming(true)}>{t('directory.rename')}</Button>
      <ConfirmRemove name={area.name} onRemove={remove} />
    </div>
  )
}

function NewChild({ area, ops }: { area: DirectoryArea; ops: Ops }) {
  const t = useT()
  const [adding, setAdding] = useState(false)
  const label = t('directory.newAreaIn', { name: area.name })
  if (!adding) return <Button size="sm" variant="ghost" icon={<Icon name="plus" size={13} />} onClick={() => setAdding(true)}>{label}</Button>
  const save = (name: string) => {
    const before = ops.directory.areas
    void ops.run(api().createArea(name, area.id)).then((next) => {
      if (!next) return
      setAdding(false)
      const made = next.areas.find((entry) => !before.some((known) => known.id === entry.id))
      if (made) ops.pick({ kind: 'area', id: made.id })
    })
  }
  return <NameForm label={label} submit={t('directory.create')} onCancel={() => setAdding(false)} onSave={save} />
}

export function AreaPane({ area, ops }: { area: DirectoryArea; ops: Ops }) {
  const t = useT()
  return (
    <div className="space-y-5">
      <Heading key={area.id} area={area} ops={ops} />
      <div className="flex flex-wrap items-center gap-2">
        <span className="text-sm text-muted">{t('directory.moveTo')}</span>
        <Move area={area} ops={ops} />
      </div>
      <Members area={area} ops={ops} />
      <NewChild key={`new-${area.id}`} area={area} ops={ops} />
      {ops.shared && <Sharing area={area} ops={ops} />}
    </div>
  )
}
