import { useState } from 'react'
import { api } from '@/api'
import type { Contact, NewConversation } from '@/api/contract'
import { useT } from '@/i18n'
import { handleOf, mentionsIn } from '@/chat/mentions'
import { IconButton } from '@/ui/button'
import { Icon } from '@/ui/icon'
import { NewItem } from '../items/NewItem'
import { useContacts } from './contacts'
import { Face } from './faces'
import { useMentionables } from './Thread'

export function Start({ onStarted, onBack }: { onStarted: (conversation: string) => void; onBack: () => void }) {
  const t = useT()
  const sections = useContacts()
  const mentions = useMentionables()
  const [seed, setSeed] = useState({ text: '', n: 0 })
  const agents = sections.flatMap((one) => one.contacts).filter((one) => one.agent)
  const start = (wanted: NewConversation) => api().startConversation(wanted).then((made) => onStarted(made.id))
  const talkTo = (contact: Contact) => setSeed((now) => ({ text: `@${handleOf(contact)} `, n: now.n + 1 }))
  return (
    <div className="scrollbar-thin flex h-full flex-col overflow-y-auto">
      <div className="p-3 md:hidden"><IconButton tooltip={t('talk.back')} onClick={onBack}><Icon name="left" size={18} /></IconButton></div>
      <div className="m-auto w-full max-w-[760px] px-5 py-10">
        <h1 className="mb-6 text-center text-2xl font-medium tracking-tighter2 text-fg">{t('talk.start')}</h1>
        <NewItem mentions={mentions} seed={seed} onStart={(first) => start({ members: mentionsIn(first.text, mentions), title: null, first })} />
        <ul aria-label={t('talk.talkTo')} className="mt-6 flex flex-wrap justify-center gap-2">
          {agents.map((one) => (
            <li key={one.id}>
              <button title={one.about ?? undefined} onClick={() => talkTo(one)} className="flex h-9 items-center gap-2 rounded-full bg-inset pl-1.5 pr-3 text-base text-fg2 transition-colors hover:bg-hover hover:text-fg">
                <Face contact={one} size={24} />
                {one.name}
              </button>
            </li>
          ))}
        </ul>
      </div>
    </div>
  )
}
