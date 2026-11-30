export const spec = {
  name: "Pages",
  input: { type: "object", properties: { url: { type: "string" }, accept: { type: "string" } }, required: ["url"] },
  profile: { effects: ["read"], risk: "low", reversible: true, untrusted: true, sensitive: false },
};

export function effects(input) {
  const rest = String(input?.url ?? "").split("://").pop();
  const host = rest.startsWith("[") ? rest.slice(1).split("]")[0] : rest.split(/[\/:?#]/)[0];
  return [{ fetch: host === "" ? null : host.toLowerCase() }];
}

export function summary(input) {
  return input?.url ?? "";
}

export function execute(input, ctx) {
  try {
    const page = ctx.http.fetch(input);
    return `${page.status} ${page.url}\n${page.body}`;
  } catch (error) {
    return { content: String(error.message ?? error), isError: true };
  }
}
