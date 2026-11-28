import type { LiveSource } from '../http'

type Words = { 'pt-BR': string; en: string; es: string }

const words = (pt: string, en: string, es: string): Words => ({ 'pt-BR': pt, en, es })

const STEP_MS = 900

const BEFORE = [
  { type: 'step', id: 'network', title: words('Criar a rede', 'Create the network', 'Crear la red'), state: 'running' },
  { type: 'step', id: 'network', title: words('Criar a rede', 'Create the network', 'Crear la red'), state: 'done' },
  { type: 'step', id: 'account', title: words('Configurar a conta', 'Set up the account', 'Configurar la cuenta'), state: 'running' },
  {
    type: 'form',
    id: 'account',
    title: words('Conta da nuvem', 'Cloud account', 'Cuenta de la nube'),
    description: words('Escolha onde instalar.', 'Choose where to install.', 'Elige dónde instalar.'),
    fields: [
      { key: 'region', label: words('Região', 'Region', 'Región'), kind: 'select', value: 'us-east-1', options: [{ value: 'us-east-1', label: 'us-east-1' }, { value: 'sa-east-1', label: 'sa-east-1' }] },
      { key: 'name', label: words('Nome do ambiente', 'Environment name', 'Nombre del entorno'), kind: 'text', required: true },
    ],
    actions: [{ id: 'install', label: words('Instalar', 'Install', 'Instalar'), primary: true }],
  },
]

const AFTER = [
  { type: 'step', id: 'account', title: words('Configurar a conta', 'Set up the account', 'Configurar la cuenta'), state: 'done' },
  { type: 'step', id: 'deploy', title: words('Publicar o servidor', 'Deploy the server', 'Publicar el servidor'), state: 'running' },
  { type: 'step', id: 'deploy', title: words('Publicar o servidor', 'Deploy the server', 'Publicar el servidor'), state: 'done' },
  { type: 'finish', next: '/', message: words('Tudo pronto.', 'All set.', 'Todo listo.') },
]

export function mockRunner() {
  const timers: ReturnType<typeof setTimeout>[] = []
  let source: LiveSource | null = null
  const play = (events: unknown[]) =>
    events.forEach((event, at) => timers.push(setTimeout(() => source?.onmessage?.({ data: JSON.stringify(event) }), STEP_MS * (at + 1))))
  return {
    events(): LiveSource {
      const opened: LiveSource = {
        onmessage: null,
        onopen: null,
        onerror: null,
        close: () => timers.splice(0).forEach(clearTimeout),
      }
      source = opened
      play(BEFORE)
      return opened
    },
    answer: () =>
      new Promise<void>((resolve) => {
        play(AFTER)
        resolve()
      }),
  }
}
