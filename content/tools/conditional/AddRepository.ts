import { fields, kinds } from "../../declarations/repository-kinds.ts";

function declared() {
  const listed = fields({ language: "en" }).filter((field) => field.describe);
  return Object.fromEntries(listed.map((field) => [field.key, field.type === "lines"
    ? { description: field.describe, items: { type: "string" }, type: "array" }
    : { description: field.describe, type: "string" }]));
}

export const spec = {
  name: "AddRepository",
  serial: true,
  input: {
    "additionalProperties": false,
    "properties": {
      "directory": {
        "description": "Absolute path of the repository's local checkout.",
        "type": "string"
      },
      "repo": {
        "description": "The full name of the remote repository as its host writes it (for example owner/name), when it has one.",
        "type": "string"
      },
      "kind": {
        "description": `What the repository holds: ${kinds({ language: "en" }).map((kind) => (kind.describe ? `${kind.key} (${kind.describe})` : kind.key)).join(", ")}.`,
        "enum": kinds({ language: "en" }).map((kind) => kind.key),
        "type": "string"
      },
      ...declared(),
      "readOnly": {
        "description": "true when the repository must only be consulted (shared configuration, another team's code): later steps read it, but never edit, branch, commit or push in it. Only the person can make a read-only repository writable again.",
        "type": "boolean"
      }
    },
    "required": [
      "directory"
    ],
    "type": "object"
  },
  description: `Add a repository to the application this task belongs to, or update the one already registered at that directory. Call it whenever you create a new repository or service for the application, or learn what it holds, how it is run, verified or how its end-to-end suite runs, so the next steps of this task and later tasks in {{NAME}} work in it too. Fields you leave out keep their current value.`,
  profile: { effects: ["write"], risk: "low", reversible: true, untrusted: false, sensitive: false },
};

type Input = { directory?: string; repo?: string; kind?: string; readOnly?: boolean } & Record<string, unknown>;

export function effects(_input: Input | null) {
  return [{ edits: true }];
}

export function summary(input: Input | null) {
  return typeof input?.directory === "string" ? input.directory.trim() : "";
}

export function execute(input: Input, ctx) {
  try {
    return ctx.hosted.call({ name: spec.name, input });
  } catch (error) {
    return { content: String(error.message ?? error), isError: true };
  }
}
