export const spec = {
  name: "SteerWorkflow",
  serial: true,
  topLevelOnly: true,
  input: {
    "additionalProperties": false,
    "properties": {
      "action": {
        "description": "look: the workflow's steps, what ran and what you may do. pause: stop after this step until the user continues. resume: go on after a pause. back: send the workflow back to an earlier step when you finish, keeping the work done. add: ask the user to approve one more step right after this one.",
        "enum": ["look", "pause", "resume", "back", "add"],
        "type": "string"
      },
      "id": { "description": "add: the new step's id (letters, digits, - and _).", "type": "string" },
      "options": { "description": "add: the new step's options, as that step type takes them.", "type": "object" },
      "reason": { "description": "Why, in one sentence the user reads.", "type": "string" },
      "step": { "description": "back: the id of the step to go back to. add: the step type (look lists them).", "type": "string" }
    },
    "required": ["action"],
    "type": "object"
  },
  description: `Act on the workflow this task runs in: pause it, resume it, send it back to an earlier step or add a step. What you ask takes effect when you finish this step. Use it only when the work needs it (something blocks the next steps, an earlier step must be redone, a check is missing), never to skip a check or an approval. Use look first when you are not sure which steps there are.`,
  profile: { effects: ["write"], risk: "low", reversible: true, untrusted: false, sensitive: false },
};

type Input = { action?: string; id?: string; options?: Record<string, unknown>; reason?: string; step?: string };

export function effects(_input: Input | null) {
  return [];
}

export function summary(input: Input | null) {
  const told = [input?.action, input?.id ?? input?.step, input?.reason].filter((text) => typeof text === "string" && text.trim() !== "");
  return told.join(" · ");
}

export function execute(input: Input, ctx) {
  try {
    return ctx.hosted.call({ name: spec.name, input });
  } catch (error) {
    return { content: String(error.message ?? error), isError: true };
  }
}
