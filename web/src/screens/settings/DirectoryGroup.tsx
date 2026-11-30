import { useState } from 'react'
import { api } from '@/api'
import type { DirectoryGroup, DirectoryMember, GroupRole } from '@/api/settingsContract'
import { useT } from '@/i18n'
import { Button, IconButton } from '@/ui/button'
import { Avatar } from '@/ui/display'
import { Select } from '@/ui/form'
import { Icon } from '@/ui/icon'
import { ConfirmRemove, NameForm, type Ops, personLabel, Picker, Section } from './directoryParts'

function MemberRow({ group, member, ops }: { group: DirectoryGroup; member: DirectoryMember; ops: Ops }) {
  const t = useT()
  const label = personLabel(ops.directory.people.find((entry) => entry.id === member.person), ops.directory.me, t)
  const roles: { value: GroupRole; label: string }[] = [
    { value: 'member', label: t('directory.member') },
    { value: 'lead', label: t('directory.lead') },
  ]
  return (
    <li className="flex items-center gap-2.5 py-1.5 pl-3 pr-1.5">
      <Avatar name={label} size={18} />
      <button type="button" className="min-w-0 flex-1 truncate text-left text-sm text-fg hover:underline" onClick={() => ops.pick({ kind: 'person', id: member.person })}>{label}</button>
      <Select size="sm" label={t('directory.roleOf', { name: label })} value={member.role} options={roles} onValueChange={(role) => void ops.run(api().setGroupMember(group.id, member.person, role as GroupRole))} />
      <IconButton size="sm" tooltip={t('directory.takeOut', { name: label })} aria-label={t('directory.takeOut', { name: label })} onClick={() => void ops.run(api().removeGroupMember(group.id, member.person))}>
        <Icon name="close" size={13} />
      </IconButton>
    </li>
  )
}

function Members({ group, ops }: { group: DirectoryGroup; ops: Ops }) {
  const t = useT()
  const { people, me } = ops.directory
  const candidates = people
    .filter((person) => !group.people.some((member) => member.person === person.id))
    .map((person) => ({ value: person.id, label: personLabel(person, me, t), icon: <Icon name="user" size={14} className="text-muted" /> }))
    .sort((a, b) => a.label.localeCompare(b.label))
  return (
    <Section title={t('directory.members')}>
      {group.people.length === 0 ? (
        <p className="text-sm text-faint">{t('directory.noMembers')}</p>
      ) : (
        <ul aria-label={t('directory.members')} className="divide-y rounded-control bg-surface shadow-card">
          {group.people.map((member) => <MemberRow key={member.person} group={group} member={member} ops={ops} />)}
        </ul>
      )}
      <Picker label={t('directory.addMember')} options={candidates} onPick={(person) => void ops.run(api().setGroupMember(group.id, person, 'member'))} />
    </Section>
  )
}

function Sharing({ group, ops }: { group: DirectoryGroup; ops: Ops }) {
  const t = useT()
  const groups = ops.directory.groups
  const others = groups.filter((other) => other.id !== group.id && !group.grantsTo.includes(other.id)).map((other) => ({ value: other.id, label: other.name }))
  const shared = groups.filter((other) => group.grantsTo.includes(other.id))
  const changed = (call: Promise<unknown>) => void ops.run(call.then(() => api().directory()))
  return (
    <Section title={t('directory.sharedWith')}>
      {shared.length > 0 && (
        <ul className="flex flex-wrap gap-1.5">
          {shared.map((other) => (
            <li key={other.id} className="flex items-center gap-1 rounded-full bg-inset py-0.5 pl-2.5 pr-1 text-sm text-fg2">
              {other.name}
              <IconButton size="sm" tooltip={t('directory.stopSharing', { name: other.name })} aria-label={t('directory.stopSharing', { name: other.name })} onClick={() => changed(api().revokeGroup(group.id, other.id))}>
                <Icon name="close" size={12} />
              </IconButton>
            </li>
          ))}
        </ul>
      )}
      <Picker label={t('directory.shareWith')} options={others} onPick={(to) => changed(api().grantGroup(group.id, to))} />
    </Section>
  )
}

function Heading({ group, ops }: { group: DirectoryGroup; ops: Ops }) {
  const t = useT()
  const [renaming, setRenaming] = useState(false)
  if (renaming) {
    return <NameForm label={t('directory.name')} initial={group.name} submit={t('directory.save')} onCancel={() => setRenaming(false)} onSave={(name) => void ops.run(api().renameGroup(group.id, name)).then((next) => next && setRenaming(false))} />
  }
  return (
    <div className="flex flex-wrap items-start gap-2">
      <h3 className="min-w-0 flex-1 truncate text-md font-medium text-fg">{group.name}</h3>
      <Button size="sm" variant="ghost" icon={<Icon name="edit" size={13} />} onClick={() => setRenaming(true)}>{t('directory.rename')}</Button>
      <ConfirmRemove name={group.name} onRemove={() => void ops.run(api().removeGroup(group.id)).then((next) => next && ops.pick(null))} />
    </div>
  )
}

export function GroupPane({ group, ops }: { group: DirectoryGroup; ops: Ops }) {
  return (
    <div className="space-y-5">
      <Heading key={group.id} group={group} ops={ops} />
      <Members group={group} ops={ops} />
      {ops.shared && <Sharing group={group} ops={ops} />}
    </div>
  )
}
