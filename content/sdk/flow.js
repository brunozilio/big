export function slugOf(text, most = 40) {
  const plainText = String(text ?? "")
    .normalize("NFD")
    .replace(/[\u0300-\u036f]/g, "")
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "");
  return plainText.slice(0, most).replace(/-+$/g, "");
}

export function filled(template, values) {
  const text = String(template).replace(/\{(\w+)\}/g, (_, name) => values[name] ?? "");
  return text.replace(/\/{2,}/g, "/").replace(/-{2,}/g, "-").replace(/[-/]+$/g, "").replace(/\/-/g, "/");
}
