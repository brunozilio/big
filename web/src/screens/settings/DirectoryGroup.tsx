import { useRef, useState } from 'react'
import { api } from '@/api'
import type { DirectoryGroup, DirectoryPerson, GroupRole } from '@/api/settingsContract'
import { useT } from '@/i18n'
import { Button, IconButton } from '@/ui/button'
import { Avatar } from '@/ui/display'
import { Select } from '@/ui/form'
import { GroupMark } from '@/ui/groupMark'
import { Icon } from '@/ui/icon'
import { PagedList, PagedPicker, usePaged } from './directoryPaged'
import { ConfirmRemove, NameForm, type Ops, personLabel, Section } from './directoryParts'
import { logoOf } from './groupLogo'

const LIST = 'max-h-96 divide-y rounded-control bg-surface shadow-card'

function MemberRow({ group, person, ops }: { group: DirectoryGroup; person: DirectoryPerson; ops: Ops }) {
  const t = useT()
  const label = personLabel(person, t)
  const roles: { value: GroupRole; label: string }[] = [
    { value: 'member', label: t('directory.member') },
    { value: 'lead', label: t('directory.lead') },
  ]
  return (
    <div className="flex items-center gap-2.5 py-1.5 pl-3 pr-1.5">
      <Avatar name={label} size={18} />
      <button type="button" data-row="true" className="min-w-0 flex-1 truncate text-left text-sm text-fg hover:underline" onClick={() => ops.pick({ kind: 'person', id: person.id })}>{label}</button>
      <Select size="sm" label={t('directory.roleOf', { name: label })} value={person.role ?? 'member'} options={roles} onValueChange={(role) => void ops.run(api().setGroupMember(group.id, person.id, role as GroupRole))} />
      <IconButton size="sm" tooltip={t('directory.takeOut', { name: label })} aria-label={t('directory.takeOut', { name: label })} onClick={() => void ops.run(api().removeGroupMember(group.id, person.id))}>
        <Icon name="close" size={13} />
      </IconButton>
    </div>
  )
}

function Members({ group, ops }: { group: DirectoryGroup; ops: Ops }) {
  const t = useT()
  const paged = usePaged<DirectoryPerson>(`members-${group.id}`, '', ops.version, (ask) => api().directoryPeople({ ...ask, group: group.id }))
  return (
    <Section title={t('directory.members')}>
      <PagedList paged={paged} label={t('directory.members')} none={t('directory.noMembers')} className={LIST} row={(person) => <MemberRow group={group} person={person} ops={ops} />} />
      <PagedPicker<DirectoryPerson>
        source={`out-${group.id}`}
        label={t('directory.addMember')}
        version={ops.version}
        load={(ask) => api().directoryPeople({ ...ask, outOf: group.id })}
        option={(person) => ({ value: person.id, label: personLabel(person, t), icon: <Icon name="user" size={14} className="text-muted" /> })}
        onPick={(person) => void ops.run(api().setGroupMember(group.id, person, 'member'))}
      />
    </Section>
  )
}

function Sharing({ group, ops }: { group: DirectoryGroup; ops: Ops }) {
  const t = useT()
  const paged = usePaged<DirectoryGroup>(`shared-${group.id}`, '', ops.version, (ask) => api().directoryGroups({ ...ask, sharedBy: group.id }))
  const row = (other: DirectoryGroup) => (
    <div className="flex items-center gap-2.5 py-1.5 pl-3 pr-1.5">
      <Icon name="users" size={15} className="text-muted" />
      <button type="button" data-row="true" className="min-w-0 flex-1 truncate text-left text-sm text-fg hover:underline" onClick={() => ops.pick({ kind: 'group', id: other.id })}>{other.name}</button>
      <IconButton size="sm" tooltip={t('directory.stopSharing', { name: other.name })} aria-label={t('directory.stopSharing', { name: other.name })} onClick={() => void ops.run(api().revokeGroup(group.id, other.id))}>
        <Icon name="close" size={13} />
      </IconButton>
    </div>
  )
  return (
    <Section title={t('directory.sharedWith')}>
      <PagedList paged={paged} label={t('directory.sharedWith')} none={t('directory.noGroups')} className={LIST} row={row} />
      <PagedPicker<DirectoryGroup>
        source={`unshared-${group.id}`}
        label={t('directory.shareWith')}
        version={ops.version}
        load={(ask) => api().directoryGroups({ ...ask, unsharedBy: group.id })}
        option={(other) => ({ value: other.id, label: other.name, icon: <Icon name="users" size={14} className="text-muted" /> })}
        onPick={(to) => void ops.run(api().grantGroup(group.id, to))}
      />
    </Section>
  )
}

function Logo({ group, ops }: { group: DirectoryGroup; ops: Ops }) {
  const t = useT()
  const input = useRef<HTMLInputElement>(null)
  const choose = (file: File | undefined) => file && void ops.run(logoOf(file).then((logo) => api().setGroupLogo(group.id, logo)))
  return (
    <span className="flex items-center gap-0.5">
      <IconButton tooltip={t('directory.changeLogo')} aria-label={t('directory.changeLogo')} onClick={() => input.current?.click()}><GroupMark of={{ ...group, id: `group:${group.id}` }} /></IconButton>
      {group.logo && <IconButton size="sm" tooltip={t('directory.removeLogo')} aria-label={t('directory.removeLogo')} onClick={() => void ops.run(api().setGroupLogo(group.id, null))}><Icon name="close" size={13} /></IconButton>}
      <input
        ref={input}
        type="file"
        accept="image/png,image/jpeg,image/webp"
        hidden
        aria-label={t('directory.logo')}
        onChange={(e) => {
          choose(e.target.files?.[0])
          e.target.value = ''
        }}
      />
    </span>
  )
}

function Heading({ group, ops }: { group: DirectoryGroup; ops: Ops }) {
  const t = useT()
  const [renaming, setRenaming] = useState(false)
  if (renaming) {
    return <NameForm label={t('directory.name')} initial={group.name} submit={t('directory.save')} onCancel={() => setRenaming(false)} onSave={(name) => void ops.run(api().renameGroup(group.id, name)).then((next) => next && setRenaming(false))} />
  }
  return (
    <div className="flex flex-wrap items-center gap-2">
      <Logo group={group} ops={ops} />
      <h3 className="min-w-0 flex-1 truncate text-md font-medium text-fg">{group.name}</h3>
      <Button size="sm" variant="ghost" icon={<Icon name="edit" size={13} />} onClick={() => setRenaming(true)}>{t('directory.rename')}</Button>
      <ConfirmRemove name={group.name} onRemove={() => void ops.run(api().removeGroup(group.id)).then((gone) => gone !== null && ops.pick(null))} />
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
