import type { Contact, Conversation } from '@/api/contract'
import { AgentAvatar } from '@/ui/agentAvatar'
import { cn } from '@/ui/cn'
import { Avatar } from '@/ui/display'
import { LogoTile } from '@/ui/domain'
import { NamedIcon } from '@/ui/icon'

export function Face({ contact, size = 28 }: { contact: Contact; size?: number }) {
  const look = contact.avatar
  if (look?.kind === 'icon') {
    return (
      <span className="flex shrink-0 items-center justify-center rounded-[28%] text-white" style={{ width: size, height: size, backgroundColor: look.color }}>
        <NamedIcon name={look.icon} size={Math.round(size * 0.55)} />
      </span>
    )
  }
  if (contact.agent) return <AgentAvatar look={look?.kind === 'agent' ? look : null} seed={contact.id} name={contact.name} size={size} />
  return <Avatar name={contact.name} photo={look?.kind === 'image' ? look.url : null} size={size} />
}

export function Faces({ contacts, size = 22, max = 4 }: { contacts: Contact[]; size?: number; max?: number }) {
  const rest = contacts.length - max
  return (
    <span className="flex items-center">
      {contacts.slice(0, max).map((one, at) => (
        <span key={one.id} title={one.name} className={cn('flex rounded-full bg-bg ring-2 ring-bg', at > 0 && '-ml-1.5')}><Face contact={one} size={size} /></span>
      ))}
      {rest > 0 && <span className="ml-1 text-xs tabular-nums text-muted">+{rest}</span>}
    </span>
  )
}

export const others = (conversation: Conversation) => conversation.members.filter((one) => !one.contact.you).map((one) => one.contact)

export function ConversationFace({ conversation, size = 40 }: { conversation: Conversation; size?: number }) {
  const { origin } = conversation
  if (origin?.logo) return <LogoTile logo={origin.logo} name={origin.name ?? ''} size={size} />
  const [first] = others(conversation)
  return first ? <Face contact={first} size={size} /> : null
}
