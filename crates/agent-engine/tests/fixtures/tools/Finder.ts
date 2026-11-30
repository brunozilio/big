export const spec = {
  name: "Finder",
  input: { type: "object", properties: { query: { type: "string" } }, required: ["query"] },
  profile: { effects: ["read"], risk: "low", reversible: true, untrusted: true, sensitive: false },
};

export function effects() {
  return [{ fetch: null }];
}

export function summary(input) {
  return input?.query ?? "";
}

export function execute(input, ctx) {
  try {
    return JSON.stringify(ctx.http.search({ query: input.query }));
  } catch (error) {
    return { content: String(error.message ?? error), isError: true };
  }
}
