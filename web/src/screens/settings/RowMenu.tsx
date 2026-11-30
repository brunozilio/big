import { useState } from 'react'
import { Button } from '@/ui/button'
import { Icon, type IconName } from '@/ui/icon'
import { Dialog, Menu, MenuContent, MenuItem, MenuTrigger } from '@/ui/overlay'
import { useT } from '@/i18n'

interface Props {
  name: string
  action: string
  confirm?: string
  title: string
  text: string
  icon: IconName
  onConfirm: () => void
}

export function RowMenu({ name, action, confirm = action, title, text, icon, onConfirm }: Props) {
  const t = useT()
  const [asking, setAsking] = useState(false)
  const accept = () => {
    setAsking(false)
    onConfirm()
  }
  const footer = (
    <>
      <Button variant="ghost" onClick={() => setAsking(false)}>{t('settings.cancel')}</Button>
      <Button variant="danger" onClick={accept}>{confirm}</Button>
    </>
  )
  return (
    <>
      <Menu>
        <MenuTrigger aria-label={t('routing.local_more', { name })} className="flex size-7 shrink-0 items-center justify-center rounded-control-sm text-muted hover:bg-active hover:text-fg"><Icon name="more" size={15} /></MenuTrigger>
        <MenuContent align="end">
          <MenuItem danger icon={<Icon name={icon} size={14} />} onSelect={() => setAsking(true)}>{action}</MenuItem>
        </MenuContent>
      </Menu>
      <Dialog open={asking} onOpenChange={setAsking} size="sm" title={title} footer={footer}>
        <p className="text-base text-muted">{text}</p>
      </Dialog>
    </>
  )
}
