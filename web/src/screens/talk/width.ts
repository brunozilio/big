import { useLayoutEffect, useRef, useState, type KeyboardEvent, type PointerEvent } from 'react'

const KEY = 'talk.width'
export const WIDTH = { least: 260, usual: 340, most: 900, step: 20, pane: 420 }

export const clamped = (width: number, room: number) => Math.round(Math.max(WIDTH.least, Math.min(width, WIDTH.most, Math.max(WIDTH.least, room - WIDTH.pane))))

function kept(): number {
  try {
    const found = Number(localStorage.getItem(KEY))
    return found > 0 ? found : WIDTH.usual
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
  const frame = useRef<HTMLDivElement>(null)
  const [wanted, setWanted] = useState(kept)
  const [room, setRoom] = useState(Number.POSITIVE_INFINITY)
  const [dragging, setDragging] = useState(false)
  const drag = useRef<{ grip: number; width: number } | null>(null)
  const width = clamped(wanted, room)
  useLayoutEffect(() => {
    const el = frame.current
    if (!el) return
    const measure = () => setRoom(el.clientWidth || Number.POSITIVE_INFINITY)
    measure()
    if (typeof ResizeObserver === 'undefined') return
    const observer = new ResizeObserver(measure)
    observer.observe(el)
    return () => observer.disconnect()
  }, [])
  const show = (next: number) => frame.current?.style.setProperty('--list', `${next}px`)
  const settle = (next: number) => {
    const fits = clamped(next, room)
    setWanted(fits)
    keep(fits)
  }
  const end = () => {
    if (!drag.current) return
    const { width: last } = drag.current
    drag.current = null
    setDragging(false)
    settle(last)
  }
  const left = () => frame.current?.getBoundingClientRect().left ?? 0
  const handle = {
    onPointerDown: (e: PointerEvent<HTMLElement>) => {
      if (e.button !== 0) return
      e.preventDefault()
      e.currentTarget.setPointerCapture?.(e.pointerId)
      drag.current = { grip: e.clientX - left() - width, width }
      setDragging(true)
    },
    onPointerMove: (e: PointerEvent<HTMLElement>) => {
      if (!drag.current) return
      drag.current.width = clamped(e.clientX - left() - drag.current.grip, room)
      show(drag.current.width)
    },
    onPointerUp: end,
    onPointerCancel: end,
    onLostPointerCapture: end,
    onDoubleClick: () => settle(WIDTH.usual),
    onKeyDown: (e: KeyboardEvent<HTMLElement>) => {
      const next = { ArrowLeft: width - WIDTH.step, ArrowRight: width + WIDTH.step, Home: WIDTH.least, End: WIDTH.most }[e.key]
      if (next === undefined) return
      e.preventDefault()
      settle(next)
    },
  }
  return { frame, width, dragging, handle }
}
