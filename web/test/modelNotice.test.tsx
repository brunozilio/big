import { describe, expect, test } from 'bun:test'
import { render, screen } from '@testing-library/react'
import { StatusLine } from '@/chat/events'
import { modelNotice } from '@/chat/modelNotice'
import { TooltipProvider } from '@/ui/overlay'

const status = (text: string) => ({ id: 'e1', type: 'status', status: 'info', text, at: '' }) as never

describe('troca de modelo no item', () => {
  test('a troca mostra o modelo novo', () => {
    const text = 'The model call failed; going on with claude-sonnet-5-5.'
    expect(modelNotice(text)).toEqual({ kind: 'switched', model: 'claude-sonnet-5-5' })
    render(<StatusLine event={status(text)} />)
    expect(screen.getByText('Trocou para')).toBeTruthy()
    expect(screen.getByText('claude-sonnet-5-5')).toBeTruthy()
  })

  test('o modelo pulado pela política guarda o motivo', () => {
    const text = 'Skipped kiro-subscription:claude-sonnet-4.5: region unknown is not eu.'
    expect(modelNotice(text)).toEqual({ kind: 'skipped', model: 'kiro-subscription:claude-sonnet-4.5', why: 'region unknown is not eu' })
    render(<TooltipProvider><StatusLine event={status(text)} /></TooltipProvider>)
    expect(screen.getByText('Pulou')).toBeTruthy()
  })

  test('outro aviso continua como texto', () => {
    expect(modelNotice('Contexto resumido para continuar')).toBeNull()
  })
})
