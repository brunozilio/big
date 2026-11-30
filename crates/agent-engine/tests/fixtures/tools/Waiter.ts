export const spec = {
  name: "Waiter",
  input: { type: "object", properties: { tool: { type: "string" } }, required: ["tool"] },
  profile: { effects: ["read", "consumes-budget"], risk: "low", reversible: true, untrusted: true, sensitive: false },
};

export function effects() {
  return [{ spawn: "watch" }];
}

export function summary(input) {
  return input?.description ?? "";
}

export function execute(input, ctx) {
  const started = ctx.watch.start(input);
  const content = [started.status, started.id, started.tool, started.explained, started.reason, started.told]
    .filter(Boolean)
    .join(" | ");
  return { content, isError: started.status !== "watching" && started.status !== "met" };
}
