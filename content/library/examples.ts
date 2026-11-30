import type { Facts, Hinted, Value } from "./hints.ts";

const FIELDS: Record<string, string> = {
  id: `id: "draft"`,
  label: `label: "Draft"`,
  icon: `icon: "sPlan"`,
  doing: `doing: "Drafting"`,
  needs: `needs: ["draft"]`,
  when: `when: "failure"`,
  if: `if: (ctx) => ctx.output("draft").fields?.urgent === true`,
  forEach: `forEach: (ctx) => ctx.output("draft").fields.parts`,
  concurrency: `concurrency: 2`,
  failFast: `failFast: false`,
  onFail: `onFail: "draft",\nretries: 3`,
  retries: `onFail: "draft",\nretries: 3`,
  rerun: `rerun: 2`,
  status: `status: { category: "doing" }`,
  doneStatus: `doneStatus: { category: "done" }`,
  agent: `agent: "drafter"`,
  prompt: `prompt: (item) => \`Summarize: \${item.title}\``,
  mode: `mode: "read"`,
  timeout: `timeout: 30 * 60 * 1000`,
  askTimeout: `askTimeout: 10 * 60 * 1000`,
  waitTimeout: `waitTimeout: 24 * 60 * 60 * 1000`,
  retry: `retry: { max: 3, initial: 1000, max_interval: 60000, multiplier: 2, jitter: 0.2 }`,
  budgetUsd: `budgetUsd: 5`,
  onBudget: `onBudget: "ask"`,
  onChanges: `onChanges: "draft"`,
  onReject: `onReject: "draft"`,
  args: `args: (item) => ({ title: item.title })`,
  question: `question: (item) => \`What is known about \${item.title}?\``,
  assignTo: `assignTo: role("reviewer")`,
  worktree: `worktree: "draft"`,
  schema_version: `schema_version: 1`,
  name: `name: "delivery"`,
  default: `default: true`,
  accepts: `accepts: ["text"]`,
  run: `async run(ctx) {\n  const made = await ctx.agent("drafter", { prompt: ctx.item.title });\n  return made.text;\n}`,
  branches: `branches: ({ item }) => ({ head: \`work/\${item.id}\`, base: "main" })`,
  statuses: `statuses: ["To do", "Doing", "Done"]`,
  groups: `groups: true`,
  aside: `aside: true`,
  output: `output: {\n  schema_version: 1,\n  kind: "document",\n  url: "url",\n  done: { sent: true },\n}`,
};

const PLATFORM: Record<string, string> = {
  schedule: `on("schedule", { cron: "0 9 * * 1-5", zone: "America/Sao_Paulo", title: "Morning" })`,
  "item.step.finished": `on("item.step.finished", { data: { step: "approve", state: "passed" } })`,
};

const PLATFORM_FIELDS: Record<string, Hinted[]> = {
  schedule: [
    { name: "cron", type: "string", example: `cron: "0 9 * * 1-5"` },
    { name: "zone", type: "string", example: `zone: "America/Sao_Paulo"` },
    { name: "title", type: "string", example: `title: "Morning"` },
    { name: "applications", type: "string" },
    { name: "label", type: "string" },
    { name: "from", type: "string", example: `from: "2026-01-01"` },
    { name: "until", type: "string", example: `until: "2026-12-31"` },
    { name: "businessDays", type: "boolean", example: `businessDays: true` },
    { name: "input", type: "object", example: `input: { text: "Close the week" }` },
  ],
  "item.step.finished": [
    { name: "data", type: "object", fields: [{ name: "step", type: "string" }, { name: "state", type: "string", values: [{ value: "passed" }, { value: "failed" }] }] },
  ],
};

const literal = (value: string): string => JSON.stringify(value);

const DRAFT = `"draft"`;

export function fieldExample(name: string, type: string | undefined, values: Value[] | undefined, declared?: string): string | undefined {
  if (declared) return declared;
  const first = values?.[0]?.value;
  const known = FIELDS[name];
  if (first && ["agent", "accepts"].includes(name)) return name === "agent" ? `agent: ${literal(first)}` : `accepts: [${literal(first)}]`;
  if (known) return first && ["needs", "onFail", "onChanges", "onReject", "retries"].includes(name) ? known.replace(DRAFT, literal(first)) : known;
  if (first) return type?.includes("[]") ? `${name}: [${literal(first)}]` : `${name}: ${literal(first)}`;
  return type === "boolean" ? `${name}: true` : undefined;
}

export function eventExample(name: string, filters: string[]): string {
  if (PLATFORM[name]) return PLATFORM[name];
  return filters.length > 0 ? `on(${literal(name)}, { ${filters[0]}: "…" })` : `on(${literal(name)})`;
}

export function eventMore(name: string, filters: string[], types: Record<string, unknown>): Hinted | undefined {
  const typed = (filter: string): string | undefined => {
    const declared = types[filter];
    const kind = declared !== null && typeof declared === "object" ? (declared as { type?: unknown }).type : undefined;
    const first = Array.isArray(kind) ? kind[0] : kind;
    return typeof first === "string" ? first : undefined;
  };
  const fields = PLATFORM_FIELDS[name] ?? filters.map((filter) => ({ name: filter, type: typed(filter) }));
  return fields.length > 0 ? { name, fields } : undefined;
}

export function stepExample(name: string, source: string, fields: Hinted[], own: string[]): string {
  const declared = /export const example = `([^`]*)`/.exec(source)?.[1]?.trim();
  if (declared) return declared.replace(/^[A-Za-z_]\w*\(/, `${name}(`);
  const shown = ["agent", "onFail", "onChanges", "onReject"].filter((key) => own.includes(key) || (key === "onFail" && own.length === 0));
  const told = shown.flatMap((key) => fields.filter((field) => field.name === key).map((field) => field.example ?? "")).filter((text) => text !== "");
  return told.length > 0 ? `${name}({ ${told.join(", ").replace(/,\n/g, ", ")} })` : `${name}()`;
}

export function workflowExample(facts: Facts, event: string | undefined): string {
  const kind = facts.kinds?.[0] ?? "text";
  const agent = facts.agents?.[0]?.value ?? "drafter";
  return [
    `export default workflow({`,
    `  schema_version: 1,`,
    `  name: "delivery",`,
    `  accepts: [${literal(kind)}],`,
    `  triggers: [${event ? `on(${literal(event)})` : ""}],`,
    `  steps: [`,
    `    draft({ agent: ${literal(agent)}, status: { category: "doing" } }),`,
    `    review({ onChanges: "draft" }),`,
    `    deliver({ doneStatus: { category: "done" } }),`,
    `  ],`,
    `});`,
  ].join("\n");
}

export const GROUP = `group({\n  id: "checks",\n  steps: [\n    verify({ id: "facts", agent: "drafter", needs: [] }),\n    verify({ id: "style", agent: "drafter", needs: [] }),\n  ],\n})`;

export const USE = `use("delivery", { id: "inner" })`;

export const reconcileExample = (event: string | undefined): string =>
  `reconcile: {\n  status: {\n    on: "record",\n    local: "status",\n    read: { action: "desk.record", args: { record: "$subject" } },\n    remote: "/status",\n    rule: "event",\n    event: ${literal(event ?? "desk.status.changed")},\n  },\n}`;
