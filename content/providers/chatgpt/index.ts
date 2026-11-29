import type { ConfigSchema } from "sdk/providers/index.ts";
import {
  type Config,
  API_KEY,
  apiKeyConfig,
  apiKeyWay,
  capabilities,
  keyed,
  option,
  type Tokens,
  after,
  bearer,
  browser,
  cacheKey,
  chosen,
  callback,
  claims,
  epoch,
  form,
  formRequest,
  get,
  invalid,
  items,
  jsonHeaders,
  lasting,
  levels,
  model,
  number,
  parsed,
  reasoning,
  unoffered,
  refreshable,
  remove,
  span,
  standard,
  text,
  titled,
  unauthorized,
  window,
} from "sdk/providers/index.ts";
import { OPENAI } from "../prices/openai.ts";
import { PRICE_DATE } from "../prices/date.ts";

const USAGE = "/wham/usage";
const WINDOWS: [string, string][] = [
  ["primary_window", "primary"],
  ["secondary_window", "secondary"],
];

export const config: ConfigSchema = {
  client_id: { default: "app_EMoamEEZ73f0CkXaXp7hrann", description: "The OAuth client id" },
  authorize_url: { default: "https://auth.openai.com/oauth/authorize", description: "Where the browser sign-in starts" },
  token_url: { default: "https://auth.openai.com/oauth/token", description: "Where tokens are issued and renewed" },
  api: { default: "https://chatgpt.com/backend-api", description: "The model API" },
  platform_api: { default: "https://api.openai.com/v1", description: "The public API used with an API key" },
  scopes: { default: "openid profile email offline_access", description: "The OAuth scopes, separated by spaces" },
  account_claim: { default: "https://api.openai.com/auth", description: "The token claim that holds the account" },
  callback_port: { default: "1455", description: "The port the sign-in listens on (0 picks a free one)" },
  callback_path: { default: "/auth/callback", description: "The path the sign-in returns to" },
  originator: { default: "codex_cli_rs", description: "The originator sent" },
  version: { default: "0.172.0", description: "The client version sent" },
  user_agent: { default: "codex_cli_rs/0.172.0 (Mac OS 26.2.0; arm64) Apple_Terminal/464", description: "The user agent sent" },
  instructions: { default: "You are Codex, based on GPT-5. You are running as a coding agent in the Codex CLI on a user's computer.", description: "The instructions the subscription API expects first" },
};

export function provider() {
  return {
    id: "openai-subscription",
    name: "ChatGPT Subscription",
    label: "ChatGPT",
    logo: "logo.svg",
    access: "browser",
    rank: 40,
    slot: "0x7072_6f76_6964_6572_0000_0000_0000_0004",
    window: 400_000,
    wire: "responses",
    path: "/responses",
    prices: OPENAI,
    priceDate: PRICE_DATE,
    searchPrice: 0.01,
    owns: ["gpt-", "o1", "o3", "o4"],
    makers: [["gpt", "openai.svg"], ["codex", "openai.svg"], ["o3", "openai.svg"], ["o4", "openai.svg"]],
    smallModel: "gpt-6-luna",
    region: "unknown",
    dataHandling: { training: "unknown", retention: "unknown" },
  };
}

export const webSearch = () => ({ type: "web_search" });

export const toolsInConversation = ({ name }: { name: string }, ctx) => ctx.models.toolsInConversation({ name });

export function check({ config }: { config: Config }) {
  if (keyed(config)) return;
  if (!refreshable(config).account_id) unauthorized("ChatGPT account_id is missing");
}

export function ways({ language }: { language: string }) {
  return [
    apiKeyWay(language, {
      site: "OpenAI Platform",
      label: ["Use an OpenAI API key", "Usar una API key de OpenAI", "Usar uma API key da OpenAI"],
      field: ["OpenAI API key", "API key de OpenAI", "API key da OpenAI"],
      placeholder: "sk-proj-…",
      help: [
        "In platform.openai.com, open the organization's project → API keys and create a key for this server. It is billed to the organization per use, not to a person's ChatGPT plan.",
        "En platform.openai.com, abre el proyecto de la organización → API keys y crea una clave para este servidor. Se factura a la organización por uso, no al plan de ChatGPT de una persona.",
        "No platform.openai.com, abra o projeto da organização → API keys e crie uma chave para este servidor. Ela é cobrada da organização por uso, não do plano do ChatGPT de uma pessoa.",
      ],
    }),
  ];
}

export function connect({ method, fields }: { method: string; fields: Record<string, unknown> }) {
  if (method !== API_KEY) invalid(`ChatGPT has no way to sign in called ${method}`);
  return apiKeyConfig(fields, "OpenAI");
}

export const base = ({ config }: { config: Config }, ctx) => (keyed(config) ? ctx.config.platform_api : `${ctx.config.api}/codex`);

export function headers({ config }: { config: Config }, ctx) {
  const sent: [string, string][] = [["accept", "text/event-stream"]];
  if (keyed(config)) {
    sent.push(bearer(config.api_key ?? ""));
  } else if (config.auth) {
    sent.push(
      bearer(config.auth.access_token),
      ["chatgpt-account-id", config.auth.account_id ?? ""],
      ["openai-beta", "responses=experimental"],
      ["originator", ctx.config.originator],
      ["version", ctx.config.version],
      ["user-agent", ctx.config.user_agent],
    );
  }
  return sent;
}

export function turnHeaders({ body }) {
  return typeof body?.prompt_cache_key === "string" ? [["session_id", body.prompt_cache_key]] : [];
}

export const retriesAfterRefresh = ({ status }: { status: number }) => status === 401;

const REASONING = ["o1", "o3", "o4", "gpt-5", "gpt-6"];
const LEVELS = ["low", "medium", "high", "xhigh"];

const owned = (slug: string) => slug.startsWith("gpt-") || ["o1", "o3", "o4"].some((prefix) => slug.startsWith(prefix));
const reasons = (slug: string) => owned(slug) && REASONING.some((prefix) => slug.toLowerCase().startsWith(prefix));

export function shape({ model, body, effort, intent }, ctx) {
  cacheKey(body, intent);
  body.instructions = `${ctx.config.instructions}\n\n${typeof body.instructions === "string" ? body.instructions : ""}`;
  body.text = { verbosity: "medium" };
  remove(body, ["parallel_tool_calls", "tool_choice"]);
  if (Array.isArray(body.tools)) for (const tool of body.tools) if (tool && typeof tool === "object") delete tool.strict;
  const asked = effort === "max" ? "xhigh" : effort;
  if (unoffered(chosen(model, body), asked)) invalid(`model ${body.model} does not support reasoning effort ${asked}`);
  body.reasoning = { effort: asked, summary: "auto" };
  return body;
}

export function bind({ config, body }: { config: Config; body: Record<string, unknown> }, ctx) {
  if (!keyed(config) || typeof body.instructions !== "string") return body;
  const opening = `${ctx.config.instructions}\n\n`;
  if (body.instructions.startsWith(opening)) body.instructions = body.instructions.slice(opening.length);
  return body;
}

export function catalog({ config }: { config: Config }, ctx) {
  if (keyed(config)) return get(config, ctx.config.platform_api, jsonHeaders(headers({ config }, ctx)), "/models");
  return get(config, ctx.config.api, headers({ config }, ctx), `/codex/models?client_version=${ctx.config.version}`);
}

const NOT_CHAT = ["audio", "realtime", "tts", "transcribe", "image", "search", "embedding", "moderation", "instruct", "dall-e", "whisper"];

function listed(ctx, item) {
  const id = typeof item?.id === "string" ? item.id : "";
  if (!owned(id) || NOT_CHAT.some((part) => id.includes(part))) return [];
  const found = option(ctx, id, id);
  found.capabilities = capabilities({ reasoning: reasons(id), reasoning_levels: reasons(id) ? LEVELS : [] });
  return [found];
}

export function page({ value, config }: { value; config: Config }, ctx) {
  if (keyed(config)) return { models: items(value, "data").flatMap((item) => listed(ctx, item)), next: null };
  const models = items(value, "models").flatMap((item) => {
    if (item?.visibility === "hide") return [];
    const found = model(ctx, item, { id: "slug", window: "context_window" });
    if (found === null) return [];
    if (levels(item).length === 0 && reasons(found.id.split(":").pop() ?? "") && found.capabilities) found.capabilities.reasoning_levels = LEVELS;
    return [reasoning(found, levels(item).length > 0)];
  });
  return { models, next: null };
}

export function limits({ config }: { config: Config }, ctx) {
  if (keyed(config)) return null;
  const call = get(config, ctx.config.api, headers({ config }, ctx), USAGE);
  return { ...call, headers: jsonHeaders(call.headers) };
}

function limit(ctx, id: string, entry, language: string) {
  const used = number(entry?.used_percent);
  if (used === undefined) return [];
  const seconds = Number.isInteger(entry?.limit_window_seconds) && entry.limit_window_seconds > 0 ? entry.limit_window_seconds : null;
  const label = seconds === null ? id : span(ctx, seconds, language);
  const resets = (Number.isInteger(entry?.reset_at) ? epoch(ctx, entry.reset_at) : null) ?? (Number.isInteger(entry?.reset_after_seconds) ? after(ctx, entry.reset_after_seconds) : null);
  const shaped = window(id, label, used, resets);
  return [seconds === null ? shaped : lasting(ctx, shaped, seconds)];
}

export function windows({ value, language }, ctx) {
  if (value === null || typeof value !== "object" || Array.isArray(value)) invalid("ChatGPT usage is not an object");
  const found = WINDOWS.flatMap(([key, id]) => limit(ctx, id, value.rate_limit?.[key], language));
  return { plan: titled(ctx, value.plan_type), windows: found };
}

function request(ctx, pairs: [string, string][]) {
  return formRequest(ctx, ctx.config.token_url, [...pairs, ["client_id", ctx.config.client_id]]);
}

export function refresh({ previous }: { previous: Tokens }, ctx) {
  if (!previous.refresh_token) return null;
  return request(ctx, [
    ["grant_type", "refresh_token"],
    ["refresh_token", previous.refresh_token ?? ""],
  ]);
}

function accountId(ctx, jwt: string): string | undefined {
  const found = claims(ctx, jwt);
  return text(found?.[ctx.config.account_claim]?.chatgpt_account_id) ?? text(found?.chatgpt_account_id) ?? text(found?.organizations?.[0]?.id);
}

export function tokens(input, ctx) {
  const fresh = standard(ctx, input);
  const value = parsed(input.body) ?? {};
  const found =
    accountId(ctx, typeof value.id_token === "string" ? value.id_token : "") ??
    accountId(ctx, typeof value.access_token === "string" ? value.access_token : "") ??
    text(input.previous?.account_id);
  if (found === undefined) unauthorized("ChatGPT access token has no account id");
  return { ...fresh, account_id: found };
}

function authorize(ctx, challenge: string, state: string, redirect: string) {
  const query = form(ctx, [
    ["response_type", "code"],
    ["client_id", ctx.config.client_id],
    ["redirect_uri", redirect],
    ["scope", ctx.config.scopes],
    ["code_challenge", challenge],
    ["code_challenge_method", "S256"],
    ["state", state],
    ["id_token_add_organizations", "true"],
    ["codex_cli_simplified_flow", "true"],
    ["originator", ctx.config.originator],
  ]);
  return `${ctx.config.authorize_url}?${query}`;
}

export function signIn(_: unknown, ctx) {
  const auth = browser(ctx, {
    callback: callback(ctx.config.callback_port, ctx.config.callback_path),
    stateBytes: 16,
    authorize: (challenge, state, redirect) => authorize(ctx, challenge, state, redirect),
    exchange: (code, _state, verifier, redirect) =>
      request(ctx, [
        ["grant_type", "authorization_code"],
        ["code", code],
        ["code_verifier", verifier],
        ["redirect_uri", redirect],
      ]),
    tokens,
  });
  return { auth };
}
