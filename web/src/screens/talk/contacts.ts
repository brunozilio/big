import { useEffect, useState } from 'react'
import { api } from '@/api'
import type { ContactSection } from '@/api/contract'

export function useContacts(): ContactSection[] {
  const [sections, setSections] = useState<ContactSection[]>([])
  useEffect(() => {
    let alive = true
    api().contacts().then((found) => alive && setSections(found)).catch(() => undefined)
    return () => {
      alive = false
    }
  }, [])
  return sections
}
