import { api } from '.'
import { at } from './base'
import { ApiError } from './http'
import { SETTINGS_ROUTES } from './settingsContract'
import type { AuthMethods, DeviceInfo, DevicePairing, DeviceRequest, Me, PasskeyInfo, SignedPerson } from './settingsContract'

export type { AuthMethod, AuthMethods, AuthMode, DeviceInfo, DevicePairing, DeviceRequest, Me, PasskeyInfo } from './settingsContract'

export function isSignedOut(error: unknown): boolean {
  return error instanceof ApiError && error.status === 401
}

export function authMethods(): Promise<AuthMethods> {
  return api().authMethods()
}

export function whoAmI(): Promise<Me | null> {
  return api().me()
}

export function sendCode(email: string): Promise<void> {
  return api().sendCode(email)
}

export function verifyCode(email: string, code: string): Promise<SignedPerson> {
  return api().verifyCode(email, code)
}

export function signInWithPassword(login: string, password: string): Promise<SignedPerson> {
  return api().signInWithPassword(login, password)
}

export function setUpAdmin(token: string, login: string, password: string): Promise<SignedPerson> {
  return api().setUpAdmin(token, login, password)
}

export function changePassword(current: string, password: string): Promise<void> {
  return api().changePassword(current, password)
}

export const PASSWORD_MIN = 8

export function logout(): Promise<void> {
  return api().logout()
}

export function ssoUrl(next: string): string {
  return at(SETTINGS_ROUTES.sso(next))
}

export function nextPath(search: string): string {
  const next = new URLSearchParams(search).get('next') ?? '/'
  return next.startsWith('/') && !next.startsWith('//') && !next.includes('\\') ? next : '/'
}

function bytes(text: string): ArrayBuffer {
  const base = text.replace(/-/g, '+').replace(/_/g, '/')
  const padded = base + '='.repeat((4 - (base.length % 4)) % 4)
  const raw = atob(padded)
  const out = new Uint8Array(raw.length)
  for (let i = 0; i < raw.length; i++) out[i] = raw.charCodeAt(i)
  return out.buffer
}

function text(buffer: ArrayBuffer): string {
  let raw = ''
  for (const byte of new Uint8Array(buffer)) raw += String.fromCharCode(byte)
  return btoa(raw).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '')
}

export { bytes as fromBase64Url, text as toBase64Url }

export function passkeysWork(): boolean {
  return typeof window !== 'undefined' && 'PublicKeyCredential' in window && !!navigator.credentials
}

export async function signInWithPasskey(): Promise<SignedPerson> {
  const options = await api().passkeySignInOptions()
  const credential = (await navigator.credentials.get({
    publicKey: { ...options.publicKey, challenge: bytes(options.publicKey.challenge) },
  })) as PublicKeyCredential | null
  if (!credential) throw new Error('cancelled')
  const response = credential.response as AuthenticatorAssertionResponse
  return api().signInWithPasskey({
    challenge: options.challengeId,
    id: credential.id,
    clientDataJson: text(response.clientDataJSON),
    authenticatorData: text(response.authenticatorData),
    signature: text(response.signature),
  })
}

export async function addPasskey(name: string): Promise<void> {
  const options = await api().passkeyEnrollOptions()
  const key = options.publicKey
  const credential = (await navigator.credentials.create({
    publicKey: {
      ...key,
      challenge: bytes(key.challenge),
      user: { ...key.user, id: bytes(key.user.id) },
      excludeCredentials: key.excludeCredentials.map((c) => ({ type: c.type, id: bytes(c.id) })),
    },
  })) as PublicKeyCredential | null
  if (!credential) throw new Error('cancelled')
  const response = credential.response as AuthenticatorAttestationResponse
  const publicKey = response.getPublicKey()
  if (!publicKey) throw new Error('no public key')
  await api().enrollPasskey({
    challenge: options.challengeId,
    id: credential.id,
    clientDataJson: text(response.clientDataJSON),
    authenticatorData: text(response.getAuthenticatorData()),
    publicKey: text(publicKey),
    publicKeyAlgorithm: response.getPublicKeyAlgorithm(),
    name,
  })
}

export function passkeys(): Promise<PasskeyInfo[]> {
  return api().passkeys()
}

export function removePasskey(id: string): Promise<void> {
  return api().removePasskey(id)
}

export function devices(): Promise<DeviceInfo[]> {
  return api().devices()
}

export function removeDevice(id: string): Promise<void> {
  return api().removeDevice(id)
}

export function pairDevice(): Promise<DevicePairing> {
  return api().pairDevice()
}

export function unpairDevice(): Promise<void> {
  return api().unpairDevice()
}

export function deviceRequest(code: string): Promise<DeviceRequest> {
  return api().deviceRequest(code)
}

export function decideDevice(code: string, approve: boolean): Promise<void> {
  return api().decideDevice(code, approve)
}

export const TERMINAL_PATH = '/terminal'

const HELD_CODE = 'terminal.code'

export function holdTerminalCode(hash: string) {
  const code = hash.replace(/^#/, '')
  if (!code) return
  try {
    sessionStorage.setItem(HELD_CODE, code)
  } catch {
    return
  }
}

export function heldTerminalCode(): string {
  try {
    return sessionStorage.getItem(HELD_CODE) ?? ''
  } catch {
    return ''
  }
}

export function dropTerminalCode() {
  try {
    sessionStorage.removeItem(HELD_CODE)
  } catch {
    return
  }
}
