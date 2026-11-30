export const spec = {
  name: "Ledger",
  input: { type: "object", properties: { person: { type: "string" } } },
  profile: { effects: ["read"], risk: "low", reversible: true, untrusted: true, sensitive: true },
};

export function effects() {
  return [];
}

export function summary() {
  return "";
}

export function execute(input, ctx) {
  try {
    return JSON.stringify(ctx.worklog.items({ since_ms: 100, until_ms: 200, person: input.person }));
  } catch (error) {
    return { content: String(error.message ?? error), isError: true };
  }
}
