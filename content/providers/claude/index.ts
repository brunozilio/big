import type { ConfigSchema } from "sdk/providers/index.ts";
import {
  type Config,
  API_KEY,
  apiKeyConfig,
  apiKeyWay,
  keyed,
  pick,
  type Model,
  type Tokens,
  bearer,
  browser,
  EFFORTS,
  cacheMarks,
  capabilities,
  chosen,
  callback,
  form,
  get,
  instant,
  items,
  jsonHeaders,
  jsonRequest,
  lasting,
  lifetime,
  model,
  number,
  option,
  reasoning,
  refreshable,
  remove,
  span,
  standard,
  unoffered,
  window,
  words,
  invalid,
  jsonLines,
  messagesStream,
} from "sdk/providers/index.ts";
import { ANTHROPIC } from "../prices/anthropic.ts";
import { PRICE_DATE } from "../prices/date.ts";

const HOURS_5 = 18_000;
const WEEK = 604_800;
const WINDOWS: [string, string, number][] = [
  ["five_hour", "", HOURS_5],
  ["seven_day", "", WEEK],
  ["seven_day_opus", "Opus", WEEK],
  ["seven_day_sonnet", "Sonnet", WEEK],
];

export const config: ConfigSchema = {
  client_id: { default: "9d1c250a-e61b-44d9-88ed-5944d1962f5e", description: "The OAuth client id" },
  anthropic_beta: { default: "claude-code-20250219,oauth-2025-04-20", description: "The beta flags sent with the subscription" },
  client_platform: { default: "claude_code_cli", description: "The client platform sent" },
  client_version: { default: "2.1.330", description: "The client version sent" },
  user_agent: { default: "claude-cli/2.1.330 (external, cli)", description: "The user agent sent" },
  authorize_url: { default: "https://claude.com/cai/oauth/authorize", description: "Where the browser sign-in starts" },
  token_url: { default: "https://platform.claude.com/v1/oauth/token", description: "Where tokens are issued and renewed" },
  api: { default: "https://api.anthropic.com/v1", description: "The model API" },
  api_version: { default: "2026-10-21", description: "The API version sent" },
  subscription_api_version: { default: "2023-06-01", description: "The API version sent with the subscription" },
  usage_url: { default: "https://api.anthropic.com/api/oauth/usage", description: "Where the plan usage is read" },
  scopes: { default: "user:profile user:inference", description: "The OAuth scopes, separated by spaces" },
  callback_port: { default: "0", description: "The port the sign-in listens on (0 picks a free one)" },
  callback_path: { default: "/callback", description: "The path the sign-in returns to" },
  fallback_models: { default: "claude-opus-5-5 claude-sonnet-5-5 claude-haiku-5-5 claude-fable-5-1", description: "The models offered when the catalog cannot be read, separated by spaces" },
  cache_long: { default: "1h", description: "The long prompt cache lifetime" },
  cache_short: { default: "5m", description: "The short prompt cache lifetime" },
};

export function provider() {
  return {
    id: "claude-subscription",
    name: "Claude Subscription",
    label: "Claude",
    logo: "logo.svg",
    access: "browser",
    rank: 20,
    slot: "0x7072_6f76_6964_6572_0000_0000_0000_0005",
    window: 200_000,
    wire: "messages",
    path: "/messages",
    laterDiscount: 0.5,
    prices: ANTHROPIC,
    priceDate: PRICE_DATE,
    searchPrice: 0.01,
    owns: ["claude-"],
    makers: [["claude", "logo.svg"]],
    aliases: { sonnet: "claude-sonnet-5-5", opus: "claude-opus-5-5", haiku: "claude-haiku-5-5" },
    smallModel: "claude-haiku-5-5",
    region: "unknown",
    dataHandling: { training: "unknown", retention: "unknown" },
  };
}

const FILTERING_SEARCH = ["fable", "mythos", "opus-5", "opus-4-8", "opus-4-7", "opus-4-6", "sonnet-5", "sonnet-4-6"];

export function webSearch({ name }: { name: string }) {
  const filtering = FILTERING_SEARCH.some((family) => name.includes(family));
  return { type: filtering ? "web_search_20260209" : "web_search_20250305", name: "web_search" };
}

const ADAPTIVE = [/^claude-(opus|sonnet|haiku)-[5-9](-|$)/, /^claude-(opus|sonnet)-4-[6-9](-|$)/];
const adaptive = (name: string) => ADAPTIVE.some((pattern) => pattern.test(name));
const dialed = (name: string) => adaptive(name) || name.startsWith("claude-opus-4-5");

function thinking(body, model: Model | null, effort: string) {
  const caps = chosen(model, body);
  const name = typeof body.model === "string" ? body.model : "";
  const thinks = adaptive(name) || caps?.adaptive_thinking === true;
  if (!thinks && !name.startsWith("claude-opus-4-5")) return body;
  if (unoffered(caps, effort)) invalid(`model ${name} does not support effort ${effort}`);
  body.output_config = { effort };
  if (thinks) body.thinking = { type: "adaptive" };
  return body;
}

export function check({ config }: { config: Config }) {
  if (keyed(config)) return;
  refreshable(config);
}

export function ways({ language }: { language: string }) {
  return [
    apiKeyWay(language, {
      site: "Claude Console",
      label: ["Use an Anthropic API key", "Usar una API key de Anthropic", "Usar uma API key da Anthropic"],
      field: ["Anthropic API key", "API key de Anthropic", "API key da Anthropic"],
      placeholder: "sk-ant-api…",
      help: [
        "In platform.claude.com, open the organization's workspace → API Keys and create a key for this server. It is billed to the organization per use, not to a person's subscription.",
        "En platform.claude.com, abre el workspace de la organización → API Keys y crea una clave para este servidor. Se factura a la organización por uso, no a la suscripción de una persona.",
        "No platform.claude.com, abra o workspace da organização → API Keys e crie uma chave para este servidor. Ela é cobrada da organização por uso, não da assinatura de uma pessoa.",
      ],
      extra: [
        {
          name: "workspace",
          label: pick(language, "Workspace ID", "ID del workspace", "ID do workspace"),
          kind: "text",
          mono: true,
          optional: true,
          placeholder: "wrkspc_…",
          help: pick(
            language,
            "Only for a key that is not scoped to a single workspace: the workspace the calls run in.",
            "Solo para una clave que no está limitada a un workspace: el workspace donde corren las llamadas.",
            "Só para uma chave que não é restrita a um workspace: o workspace em que as chamadas rodam.",
          ),
        },
      ],
    }),
  ];
}

export function connect({ method, fields }: { method: string; fields: Record<string, unknown> }) {
  if (method !== API_KEY) invalid(`Claude has no way to sign in called ${method}`);
  const config = apiKeyConfig(fields, "Anthropic");
  const workspace = typeof fields?.workspace === "string" ? fields.workspace.trim() : "";
  if (/\s/.test(workspace)) invalid("the workspace ID contains whitespace");
  return workspace === "" ? config : { ...config, auth: { access_token: config.api_key ?? "", account_id: workspace } };
}

export const base = (_: unknown, ctx) => ctx.config.api;

export function headers({ config }: { config: Config }, ctx) {
  const sent: [string, string][] = [["accept", "text/event-stream"]];
  if (keyed(config)) {
    sent.push(bearer(config.api_key ?? ""), ["anthropic-version", ctx.config.api_version]);
    if (config.auth?.account_id) sent.push(["anthropic-workspace-id", config.auth.account_id]);
  } else if (config.auth) {
    sent.push(
      bearer(config.auth.access_token),
      ["anthropic-version", ctx.config.subscription_api_version],
      ["anthropic-beta", ctx.config.anthropic_beta],
      ["anthropic-dangerous-direct-browser-access", "true"],
      ["anthropic-client-platform", ctx.config.client_platform],
      ["anthropic-client-version", ctx.config.client_version],
      ["x-app", "cli"],
      ["user-agent", ctx.config.user_agent],
    );
  }
  return sent;
}

const IDENTITY = "You are Claude Code, Anthropic's official CLI for Claude.";

export function shape({ model, body, effort, intent }, ctx) {
  const existing = Array.isArray(body.system) ? body.system : [];
  body.system = [{ type: "text", text: IDENTITY }, ...existing];
  const ttl = lifetime(intent, { long: ctx.config.cache_long, short: ctx.config.cache_short });
  cacheMarks(body, ttl ? { type: "ephemeral", ttl } : null);
  body.max_tokens = ctx.models.outputLimit({ model, body });
  remove(body, ["thinking", "output_config"]);
  return thinking(body, model, effort);
}

export function bind({ config, body }: { config: Config; body: Record<string, unknown> }) {
  if (!keyed(config) || !Array.isArray(body.system)) return body;
  const kept = body.system.filter((block) => block?.text !== IDENTITY);
  if (kept.length > 0) body.system = kept;
  else delete body.system;
  return body;
}

function batchCall(config: Config, ctx, path: string, body: unknown) {
  const call = get(config, ctx.config.api, jsonHeaders(headers({ config }, ctx)), `/messages/batches${path}`);
  if (body === null) return call;
  return { ...call, headers: [...call.headers, ["content-type", "application/json"]], body: JSON.stringify(body) };
}

export function batchSubmit({ config, requests }, ctx) {
  const listed = requests.map(({ id, body }) => ({ custom_id: id, params: remove({ ...body }, ["stream"]) }));
  return batchCall(config, ctx, "", { requests: listed });
}

export const batchPoll = ({ config, id }, ctx) => batchCall(config, ctx, `/${id}`, null);

export const batchCancel = ({ config, id }, ctx) => batchCall(config, ctx, `/${id}/cancel`, {});

export const batchResults = ({ config, url }, ctx) => ({ url, headers: jsonHeaders(headers({ config }, ctx)), body: null });

export function batchState({ value }) {
  if (typeof value?.id !== "string") invalid("the batch answer has no id");
  return { id: value.id, done: value.processing_status === "ended", results: typeof value.results_url === "string" ? value.results_url : null };
}

export function batchAnswers({ text }) {
  return jsonLines(text).map((line) => {
    const result = line?.result ?? {};
    if (result.type === "succeeded") return { id: String(line.custom_id), stream: messagesStream(result.message) };
    const why = result.error?.error?.message ?? result.error?.message ?? result.type ?? "failed";
    return { id: String(line.custom_id), error: String(why) };
  });
}

const REFUSALS: Record<string, string> = {
  authentication_error: "unauthorized",
  rate_limit_error: "overloaded",
  overloaded_error: "overloaded",
  api_error: "overloaded",
};

export function refusal({ body }: { status: number; body: string }) {
  let error;
  try {
    error = JSON.parse(body)?.error;
  } catch (_) {
    return null;
  }
  if (typeof error?.message !== "string") return null;
  return { kind: REFUSALS[error.type] ?? "", message: error.message };
}

export const catalog = ({ config }: { config: Config }, ctx) => get(config, ctx.config.api, headers({ config }, ctx), "/models?limit=1000");

export function page({ value }, ctx) {
  const models = items(value, "data")
    .map((item) => model(ctx, item))
    .filter((found) => found !== null)
    .map((found) => reasoning(found, true));
  return { models, next: null };
}

export function finish({ models }: { models: Model[] }, ctx) {
  if (models.length > 0) return models;
  return words(ctx.config.fallback_models).map((id) => {
    const fallback = option(ctx, id, id);
    if (dialed(id)) fallback.capabilities = capabilities({ reasoning_levels: EFFORTS });
    return fallback;
  });
}

export function limits({ config }: { config: Config }, ctx) {
  if (keyed(config)) return null;
  return { url: ctx.config.usage_url, headers: jsonHeaders(headers({ config }, ctx)), body: null };
}

export function windows({ value, language }, ctx) {
  if (value === null || typeof value !== "object" || Array.isArray(value)) invalid("Claude usage is not an object");
  const found = WINDOWS.flatMap(([id, family, length]) => {
    const entry = value[id] ?? {};
    const used = number(entry.utilization);
    if (used === undefined) return [];
    const spanned = span(ctx, length, language);
    const label = family === "" ? spanned : `${spanned} (${family})`;
    return [lasting(ctx, window(id, label, used, instant(ctx, entry.resets_at)), length)];
  });
  return { plan: null, windows: found };
}

function request(ctx, pairs: [string, string][]) {
  const body = Object.fromEntries([...pairs, ["client_id", ctx.config.client_id]]);
  return jsonRequest(ctx.config.token_url, body);
}

export function refresh({ previous }: { previous: Tokens }, ctx) {
  if (!previous.refresh_token) return null;
  return request(ctx, [
    ["grant_type", "refresh_token"],
    ["refresh_token", previous.refresh_token ?? ""],
  ]);
}

export const tokens = (input, ctx) => standard(ctx, input);

function authorize(ctx, challenge: string, state: string, redirect: string) {
  const query = form(ctx, [
    ["code", "true"],
    ["client_id", ctx.config.client_id],
    ["response_type", "code"],
    ["redirect_uri", redirect],
    ["scope", ctx.config.scopes],
    ["code_challenge", challenge],
    ["code_challenge_method", "S256"],
    ["state", state],
  ]);
  return `${ctx.config.authorize_url}?${query}`;
}

export function signIn(_: unknown, ctx) {
  const auth = browser(ctx, {
    callback: callback(ctx.config.callback_port, ctx.config.callback_path),
    stateBytes: 32,
    authorize: (challenge, state, redirect) => authorize(ctx, challenge, state, redirect),
    exchange: (code, state, verifier, redirect) =>
      request(ctx, [
        ["grant_type", "authorization_code"],
        ["code", code],
        ["code_verifier", verifier],
        ["redirect_uri", redirect],
        ["state", state],
      ]),
    tokens,
  });
  return { auth };
}
