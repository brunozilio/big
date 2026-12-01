import { useEffect, useId, useMemo, useState } from 'react'
import { cn } from './cn'
import { iconData } from './iconData'

export type IconName = keyof typeof iconData

export function isIconName(name: string): name is IconName {
  return name in iconData
}

export function NamedIcon({ name, fallback = 'dashedCircle', ...rest }: { name: string; fallback?: IconName; size?: number; className?: string; strokeWidth?: number }) {
  return <Icon name={isIconName(name) ? name : fallback} {...rest} />
}

export function Icon({ name, size = 18, className, strokeWidth = 1.5 }: { name: IconName; size?: number; className?: string; strokeWidth?: number }) {
  const def = iconData[name]
  const body = def.body.replace(/stroke-width="[\d.]+"/g, `stroke-width="${strokeWidth}"`)
  return (
    <svg
      aria-hidden
      width={size}
      height={size}
      viewBox={`0 0 ${def.w} ${def.h}`}
      className={cn('shrink-0', className)}
      dangerouslySetInnerHTML={{ __html: body }}
    />
  )
}

export interface IconDefLike {
  body: string
  x?: number
  y?: number
  w: number
  h: number
}

export function svgDef(markup: string): IconDefLike | null {
  const open = markup.match(/^\s*<svg\b([^>]*)>/i)
  const box = open?.[1].match(/viewBox="\s*([-\d.]+)\s+([-\d.]+)\s+([\d.]+)\s+([\d.]+)\s*"/i)
  const end = markup.lastIndexOf('</svg>')
  if (!open || !box || end < 0) return null
  return { x: Number(box[1]), y: Number(box[2]), w: Number(box[3]), h: Number(box[4]), body: markup.slice(open[0].length + markup.indexOf(open[0]), end) }
}

export function ownIds(body: string, own: string): string {
  const ids = [...body.matchAll(/\sid="([^"]+)"/g)].flatMap((found) => found[1] ?? [])
  return ids.reduce((text, id) => text.split(`id="${id}"`).join(`id="${own}${id}"`).split(`url(#${id})`).join(`url(#${own}${id})`).split(`href="#${id}"`).join(`href="#${own}${id}"`), body)
}

export function Logo({ name, size = 20, className, tile, def }: { name: string; size?: number; className?: string; tile?: boolean; def?: IconDefLike | null }) {
  const own = useId().replace(/\W/g, '')
  const body = useMemo(() => ownIds(def?.body ?? '', own), [def?.body, own])
  const svg = def ? (
    <svg aria-label={name} fill="currentColor" className="text-fg" width={tile ? size * 0.62 : size} height={tile ? size * 0.62 : size} viewBox={`${def.x ?? 0} ${def.y ?? 0} ${def.w} ${def.h}`} preserveAspectRatio="xMidYMid meet" dangerouslySetInnerHTML={{ __html: body }} />
  ) : (
    <span className="font-semibold text-muted" style={{ fontSize: size * 0.45 }}>
      {name.slice(0, 1).toUpperCase()}
    </span>
  )
  if (!tile) return <span className={cn('inline-flex shrink-0 items-center justify-center', className)} style={{ width: size, height: size }}>{svg}</span>
  return (
    <span className={cn('inline-flex shrink-0 items-center justify-center rounded-[28%] bg-surface shadow-card', className)} style={{ width: size, height: size }}>
      {svg}
    </span>
  )
}

const avatarCache = new Map<string, string>()

export function avatarUri(seed: string): Promise<string> {
  const hit = avatarCache.get(seed)
  if (hit) return Promise.resolve(hit)
  return import('./avatarArt').then(({ drawAvatar }) => {
    const uri = drawAvatar(seed)
    avatarCache.set(seed, uri)
    return uri
  })
}

export function AvatarImg({ seed, size = 24, className, ring = true }: { seed: string; size?: number; className?: string; ring?: boolean }) {
  const [src, setSrc] = useState(() => avatarCache.get(seed) ?? null)
  useEffect(() => {
    let alive = true
    setSrc(avatarCache.get(seed) ?? null)
    void avatarUri(seed).then((uri) => alive && setSrc(uri)).catch(() => undefined)
    return () => {
      alive = false
    }
  }, [seed])
  const look = cn('shrink-0 rounded-full object-cover', ring && 'ring-2 ring-bg', className)
  if (!src) return <span aria-hidden className={cn(look, 'inline-block bg-inset')} style={{ width: size, height: size }} />
  return <img src={src} alt="" width={size} height={size} className={look} style={{ width: size, height: size }} />
}
