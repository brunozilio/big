export const spec = {
  name: "Alarm",
  input: { type: "object", properties: { after: { type: "number" } }, required: ["after"] },
  profile: { effects: ["consumes-budget"], risk: "low", reversible: true, untrusted: false, sensitive: false },
};

export function effects() {
  return [{ spawn: "schedule" }];
}

export function summary() {
  return "";
}

export function execute(input, ctx) {
  try {
    return ctx.sessions.schedule({ prompt: "go on", after: input.after }).id;
  } catch (error) {
    return { content: String(error.message ?? error), isError: true };
  }
}
