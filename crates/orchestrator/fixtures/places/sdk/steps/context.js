import { bindingOf, codeOf } from "sdk/bindings.js";
import { markdown, actions } from "sdk";

const LIMIT = 8000;

export const LANGUAGES = { en: "English", es: "Spanish", "pt-BR": "Brazilian Portuguese" };

export function languageOf(ctx) {
  const chosen = ctx?.item?.language;
  return Object.hasOwn(LANGUAGES, chosen ?? "") ? chosen : "pt-BR";
}

export function inLanguage(ctx, text) {
  return `${text}\n\nReply and write everything in ${LANGUAGES[languageOf(ctx)]}.`;
}

export function defined(fields) {
  const chosen = {};
  for (const [key, value] of Object.entries(fields)) {
    if (value !== undefined && value !== null) chosen[key] = value;
  }
  return chosen;
}

export function effects(opts) {
  return defined({ connection: opts.connection, timeout: opts.timeout, retry: opts.retry });
}

export function agentOptions(opts, extra) {
  return defined({
    model: opts.model,
    mode: opts.mode,
    askTimeout: opts.askTimeout,
    timeout: opts.timeout,
    retry: opts.retry,
    lease: opts.lease,
    budgetUsd: opts.budgetUsd,
    onBudget: opts.onBudget,
    ...extra,
  });
}

export function tail(text, limit) {
  const value = String(text ?? "");
  const most = limit ?? LIMIT;
  return value.length > most ? value.slice(value.length - most) : value;
}

export function object(value) {
  return value !== null && typeof value === "object" && !Array.isArray(value) ? value : {};
}

export function source(ctx, opts, kind) {
  const ids = object(opts.sources);
  return object(ctx.output(ids[kind] ?? kind));
}

export function planOf(ctx, opts) {
  const found = source(ctx, opts, "plan");
  return { title: opts.title ?? found.title ?? ctx.item.title ?? "", text: opts.plan ?? found.plan ?? "" };
}

export function summaryLine(text) {
  const found = String(text ?? "").match(/^\**(?:Summary|Resumo|Resumen):?\**:?\s*(.+)$/im);
  if (found) return found[1].trim();
  const first = String(text ?? "").split(/\n\s*\n/).map((part) => part.trim()).find((part) => part && !part.startsWith("#"));
  return first ? first.split("\n")[0].slice(0, 280) : "";
}

export function sourcesOf(ctx, kind) {
  const input = object(ctx.item.input);
  const listed = Array.isArray(input.sources) ? input.sources : Array.isArray(ctx.item.sources) ? ctx.item.sources : [];
  return listed.filter((entry) => entry && entry.kind === kind && typeof entry.subject === "string" && entry.subject);
}

export function gitOf(ctx, repository) {
  return object(object(ctx.item.git)[repository ?? ""]);
}

export function issueOf(ctx, opts) {
  const named = object(opts.sources).issue;
  const provided = named ? object(ctx.output(named)).issue : ctx.provided("issue");
  return opts.issue ?? provided ?? ctx.item.issue ?? sourcesOf(ctx, "issue")[0]?.subject ?? null;
}

export function branchOf(ctx, opts) {
  return opts.branch ?? ctx.item.branch ?? null;
}

function folderName(directory) {
  const parts = String(directory ?? "").split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] ?? "";
}

export function nameOf(repository) {
  const code = object(codeOf(repository));
  return code.repo || folderName(object(repository).directory);
}

export function repositoriesOf(ctx) {
  const application = object(ctx.item.application);
  const listed = Array.isArray(application.repositories) ? application.repositories : [];
  return listed
    .filter((repository) => repository && repository.id)
    .map((repository) => ({ ...repository, name: nameOf(repository), code: codeOf(repository) }));
}

export function writableOf(ctx) {
  return repositoriesOf(ctx).filter((repository) => repository.readOnly !== true);
}

export async function eachOf(ctx, targets, work) {
  if (targets.length === 1) return [await work(ctx, targets[0], 0)];
  return ctx.all(targets.map((target, index) => (branch) => work(branch, target, index)));
}

export function waitOptions(opts) {
  return defined({ timeout: opts.waitTimeout, assignTo: opts.assignTo });
}

function comment(entry) {
  const where = entry.path ? `${entry.path}${entry.line ? `:${entry.line}` : ""}: ` : "";
  return `- ${where}${entry.body ?? ""}`;
}

export function feedbackText(from) {
  if (!from) return "";
  const data = object(from.data);
  const parts = [`Step ${from.step} sent the work back.`];
  if (data.summary) parts.push(String(data.summary));
  if (data.error) parts.push(String(data.error));
  if (data.body) parts.push(String(data.body));
  if (Array.isArray(data.comments) && data.comments.length > 0) parts.push(data.comments.map(comment).join("\n"));
  if (data.output) parts.push(`\`\`\`\n${tail(data.output)}\n\`\`\``);
  return parts.join("\n\n");
}

const CHOICES = [
  { id: "retry", label: "I connected it, try again", icon: "refresh", variant: "primary" },
  { id: "skip", label: "Skip step", icon: "right" },
  { id: "cancel", label: "Cancel item", icon: "stop", variant: "danger" },
];

export function unbound(ctx, opts, capability) {
  const application = object(ctx.item.application);
  if (!application.id || opts.connection) return false;
  return !bindingOf(application, capability);
}

export async function missingConnection(ctx, opts, capability, what) {
  const reason = `connect an account for ${capability}`;
  const text = `**A ${what} connection is missing.** Connect an account in Settings › Connections and try again, or continue without this step.`;
  await ctx.impediment(true, reason);
  const answer = await ctx.waitHuman([markdown(text), actions(CHOICES)], waitOptions(opts));
  await ctx.impediment(false);
  const chosen = object(answer).action;
  return chosen === "skip" || chosen === "cancel" ? chosen : "retry";
}

export async function attempt(work) {
  try {
    return await work();
  } catch {
    return undefined;
  }
}
