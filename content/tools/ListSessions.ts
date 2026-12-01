export const spec = {
  name: "ListSessions",
  deferred: true,
  input: {
    "additionalProperties": false,
    "properties": {
      "query": {
        "description": "Words the task must have in its title, goal, application, workflow or branch. Every open one if omitted.",
        "type": "string"
      }
    },
    "type": "object"
  },
  description: (ctx) => `List the other ${ctx.brand.NAME} tasks and conversations still open that the user can see, with what each one does and where. Message one with SendMessage (\`to\` its id); its answer reaches you as an event.`,
  profile: { effects: ["read"], risk: "low", reversible: true, untrusted: false, sensitive: false },
};

type Input = { query?: string };
type Task = { id: string; title: string; goal: string; application: string; workflow: string; branch: string; step: string; state: string };

export function offered(ctx) {
  return ctx.services.mail === true;
}

export function effects(_input: unknown) {
  return [];
}

export function summary(input: Input | null) {
  return typeof input?.query === "string" ? input.query : "";
}

function line(task: Task): string {
  const place = [task.application, task.workflow, task.branch, task.step, task.state].filter((text) => text !== "");
  const goal = task.goal !== "" && task.goal !== task.title ? `\n  ${task.goal}` : "";
  return `- ${task.title} (id ${task.id}; ${place.join(", ")})${goal}`;
}

export function execute(input: Input | null, ctx) {
  const query = typeof input?.query === "string" ? input.query.trim() : "";
  const tasks: Task[] = ctx.sessions.peers({ query });
  if (tasks.length === 0) {
    return query === "" ? "No other task or conversation is open." : `No other open task or conversation matches "${query}".`;
  }
  return tasks.map(line).join("\n");
}
