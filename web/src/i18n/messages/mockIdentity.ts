import { namespace } from './define'

export default namespace(
  'mockIdentity',
  {
    clientName: 'Nome do cliente (opcional)',
    clientNameHelp: 'Para um servidor que só aceita certos clientes. Em branco, o app usa o próprio nome.',
    clientVersion: 'Versão do cliente (opcional)',
    userAgent: 'User-Agent (opcional)',
  },
  {
    clientName: 'Client name (optional)',
    clientNameHelp: 'For a server that only accepts certain clients. Blank, the app uses its own name.',
    clientVersion: 'Client version (optional)',
    userAgent: 'User-Agent (optional)',
  },
  {
    clientName: 'Nombre del cliente (opcional)',
    clientNameHelp: 'Para un servidor que solo acepta ciertos clientes. En blanco, la app usa su propio nombre.',
    clientVersion: 'Versión del cliente (opcional)',
    userAgent: 'User-Agent (opcional)',
  },
)
