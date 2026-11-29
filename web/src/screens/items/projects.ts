const APPLICATION = 'composer.application'

function storage(): Storage | null {
  try {
    return globalThis.localStorage ?? null
  } catch {
    return null
  }
}

export function rememberedApplication(): string | null {
  try {
    return storage()?.getItem(APPLICATION) || null
  } catch {
    return null
  }
}

export function rememberApplication(id: string | null): void {
  try {
    const kept = storage()
    if (!kept) return
    if (id) kept.setItem(APPLICATION, id)
    else kept.removeItem(APPLICATION)
  } catch {
    return
  }
}
