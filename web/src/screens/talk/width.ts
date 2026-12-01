import { useRef, useState, type KeyboardEvent, type PointerEvent } from 'react'

const KEY = 'talk.width'
export const WIDTH = { least: 260, usual: 340, most: 620, step: 20 }

export const clamped = (width: number) => Math.round(Math.min(WIDTH.most, Math.max(WIDTH.least, width)))

function kept(): number {
  try {
    const found = Number(localStorage.getItem(KEY))
    return found > 0 ? clamped(found) : WIDTH.usual
  } catch {
    return WIDTH.usual
  }
}

function keep(width: number) {
  try {
    localStorage.setItem(KEY, String(width))
  } catch {
    return
  }
}

export function useWidth() {
  const [width, setWidth] = useState(kept)
  const [dragging, setDragging] = useState(false)
  const from = useRef<{ x: number; width: number } | null>(null)
  const settle = (next: number) => {
    setWidth(clamped(next))
    keep(clamped(next))
  }
  const end = () => {
    if (!from.current) return
    from.current = null
    setDragging(false)
    keep(width)
  }
  const handle = {
    onPointerDown: (e: PointerEvent<HTMLElement>) => {
      if (e.button !== 0) return
      e.preventDefault()
      e.currentTarget.setPointerCapture?.(e.pointerId)
      from.current = { x: e.clientX, width }
      setDragging(true)
    },
    onPointerMove: (e: PointerEvent<HTMLElement>) => {
      if (from.current) setWidth(clamped(from.current.width + e.clientX - from.current.x))
    },
    onPointerUp: end,
    onPointerCancel: end,
    onDoubleClick: () => settle(WIDTH.usual),
    onKeyDown: (e: KeyboardEvent<HTMLElement>) => {
      const next = { ArrowLeft: width - WIDTH.step, ArrowRight: width + WIDTH.step, Home: WIDTH.least, End: WIDTH.most }[e.key]
      if (next === undefined) return
      e.preventDefault()
      settle(next)
    },
  }
  return { width, dragging, handle }
}
