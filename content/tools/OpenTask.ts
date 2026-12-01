export const spec = {
  name: "OpenTask",
  input: {
    additionalProperties: false,
    properties: {
      title: { description: "What the task delivers, in one short line and in the person's language.", type: "string" },
      description: { description: "Everything whoever does it needs: what was asked, what was decided in the conversation and how to know it is done.", type: "string" },
      application: { description: "The application the task is about, by id, when it is not the one of this conversation.", type: "string" },
    },
    required: ["title", "description"],
    type: "object",
  },
  description: (ctx) => `Open a task in ${ctx.brand.NAME} from this conversation. It runs on its own, through the workflow its kind follows, and shows up here with its steps; you do not do its work.

- Use it when the person clearly asks for something to be done. One call per task: several separate requests are several tasks.
- If what to deliver is not clear, ask first. A question, an opinion or an explanation is not a task.
- After opening, say in one line what you opened. Do not repeat its content.`,
  profile: { effects: ["consumes-budget"], risk: "low", reversible: true, untrusted: false, sensitive: false },
};

type Input = { title: string; description: string; application?: string };
type Opened = { id: string; title: string; workflow: string };

export function offered(ctx) {
  return ctx.services?.desk === true;
}

export function effects(_input: Input | null) {
  return [];
}

export function summary(input: Input | null) {
  return typeof input?.title === "string" ? input.title : "";
}

export function execute(input: Input, ctx) {
  try {
    const opened: Opened = ctx.desk.open(input);
    return `Opened "${opened.title}" [${opened.id}] in ${opened.workflow}.`;
  } catch (error) {
    return { content: String(error.message ?? error), isError: true };
  }
}
