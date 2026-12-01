import type { ScreenEvent, ScreenFrame } from '../contract'

const WIDTH = 960
const HEIGHT = 720
const ROWS = 7
const FRAME_MS = 120

function drawn(step: number): string {
  const typed = Math.min(26, step % 60)
  const cursor = { x: 180 + ((step * 14) % 600), y: 160 + Math.abs(((step * 9) % 800) - 400) }
  const rows = Array.from({ length: ROWS }, (_, row) => `<rect x="120" y="${300 + row * 56 - (step % 56)}" width="${620 - ((row * 83) % 260)}" height="22" rx="6" fill="#d7dce5"/>`).join('')
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${WIDTH} ${HEIGHT}"><rect width="${WIDTH}" height="${HEIGHT}" fill="#fff"/>${rows}<rect width="${WIDTH}" height="250" fill="#fff"/><rect width="${WIDTH}" height="84" fill="#eef1f6"/><circle cx="60" cy="42" r="18" fill="#7a8699"/><rect x="120" y="130" width="720" height="72" rx="12" fill="#fff" stroke="#aab3c2" stroke-width="3"/><rect x="146" y="156" width="${typed * 14}" height="20" rx="5" fill="#4a5568"/><path d="M${cursor.x} ${cursor.y}l0 40 11 -10 9 20 8 -4 -9 -19 15 0z" fill="#111"/></svg>`
}

function frameOf(step: number): ScreenFrame {
  return { data: btoa(drawn(step)), mime: 'image/svg+xml', width: WIDTH, height: HEIGHT }
}

export function mockScreen(onEvent: (event: ScreenEvent) => void, tickMs: number): () => void {
  let step = 0
  let clicks = 0
  const next = () => {
    step += 1
    const clicked = step % 24 === 1
    if (clicked) clicks += 1
    onEvent({ frame: frameOf(step), ...(step === 1 ? { title: 'Checkout', place: 'loja.example.com' } : {}), ...(clicked ? { pointer: { x: 0.5, y: 0.23, count: clicks } } : {}) })
  }
  const first = setTimeout(next, 0)
  const timer = tickMs > 0 ? setInterval(next, FRAME_MS) : null
  return () => {
    clearTimeout(first)
    if (timer) clearInterval(timer)
  }
}
