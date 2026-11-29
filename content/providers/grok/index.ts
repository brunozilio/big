import type { ConfigSchema } from "sdk/providers/index.ts";
import {
  type Config,
  API_KEY,
  apiKeyConfig,
  apiKeyWay,
  keyed,
  type Model,
  type Reached,
  type Tokens,
  accessToken,
  bearer,
  cacheKey,
  capabilities,
  chosen,
  formRequest,
  get,
  instant,
  invalid,
  items,
  nearest,
  number,
  option,
  parsed,
  pick,
  positive,
  refreshable,
  standard,
  string,
  text,
  titled,
  tryPost,
  unauthorized,
  window,
} from "sdk/providers/index.ts";
import { XAI } from "../prices/xai.ts";
import { PRICE_DATE } from "../prices/date.ts";

const GRANT = "urn:ietf:params:oauth:grant-type:device_code";
const SKIPPED = ["imagine", "image", "embedding", "tts", "video"];
const MAX_INTERVAL = 60;
const FORM: [string, string][] = [
  ["content-type", "application/x-www-form-urlencoded"],
  ["accept", "application/json"],
];

export const config: ConfigSchema = {
  client_id: { default: "b1a00492-073a-47ea-816f-4c329264a828", description: "The OAuth client id" },
  device_code_url: { default: "https://auth.x.ai/oauth2/device/code", description: "Where the device sign-in starts" },
  token_url: { default: "https://auth.x.ai/oauth2/token", description: "Where tokens are issued and renewed" },
  api: { default: "https://api.x.ai/v1", description: "The model API" },
  usage_url: { default: "https://cli-chat-proxy.grok.com/v1/billing?format=credits", description: "Where the plan usage is read" },
  scopes: { default: "openid profile email offline_access grok-cli:access api:access", description: "The OAuth scopes, separated by spaces" },
};

export function provider() {
  return {
    id: "grok-subscription",
    name: "Grok Subscription",
    label: "Grok",
    logo: "logo.svg",
    access: "code",
    rank: 60,
    slot: "0x7072_6f76_6964_6572_0000_0000_0000_0008",
    window: 500_000,
    wire: "responses",
    path: "/responses",
    prices: XAI,
    priceDate: PRICE_DATE,
    owns: ["grok"],
    makers: [["grok", "logo.svg"]],
    region: "unknown",
    dataHandling: { training: "unknown", retention: "unknown" },
  };
}

export const webSearch = () => ({ type: "web_search" });

export function check({ config }: { config: Config }) {
  if (keyed(config)) return;
  refreshable(config);
}

export function ways({ language }: { language: string }) {
  return [
    apiKeyWay(language, {
      site: "xAI",
      label: ["Use an xAI API key", "Usar una API key de xAI", "Usar uma API key da xAI"],
      field: ["xAI API key", "API key de xAI", "API key da xAI"],
      placeholder: "xai-…",
      help: [
        "In console.x.ai, open the organization's team → API Keys and create a key for this server. It is billed to the team, not to a person's subscription.",
        "En console.x.ai, abre el equipo de la organización → API Keys y crea una clave para este servidor. Se factura al equipo, no a la suscripción de una persona.",
        "No console.x.ai, abra o time da organização → API Keys e crie uma chave para este servidor. Ela é cobrada do time, não da assinatura de uma pessoa.",
      ],
    }),
  ];
}

export function connect({ method, fields }: { method: string; fields: Record<string, unknown> }) {
  if (method !== API_KEY) invalid(`Grok has no way to sign in called ${method}`);
  return apiKeyConfig(fields, "xAI");
}

export const base = (_: unknown, ctx) => ctx.config.api;

export function headers({ config }: { config: Config }) {
  const sent: [string, string][] = [["accept", "text/event-stream"]];
  if (config.auth) sent.push(bearer(accessToken(config)));
  return sent;
}

export const retriesAfterRefresh = ({ status }: { status: number }) => status === 401;

const WITH_EFFORT = ["grok-3-mini", "grok-4.20-multi-agent", "grok-4.3", "grok-4.5", "grok-4.6"];
const EXTRA_HIGH = ["grok-4.6"];

const dials = (id: string) => WITH_EFFORT.some((prefix) => id.toLowerCase().startsWith(prefix));

function known(id: string): string[] {
  const lower = id.toLowerCase();
  const extra = EXTRA_HIGH.some((family) => lower === family || lower.startsWith(`${family}-`));
  return extra ? ["low", "medium", "high", "xhigh"] : ["low", "medium", "high"];
}

export function shape({ model, body, effort, intent }) {
  cacheKey(body, intent);
  const caps = chosen(model, body);
  const name = typeof body.model === "string" ? body.model : "";
  const offered: string[] = caps?.reasoning === true && Array.isArray(caps.reasoning_levels) ? caps.reasoning_levels : [];
  if (offered.length === 0 && !dials(name)) {
    delete body.reasoning;
    return body;
  }
  body.reasoning = { effort: nearest(offered.length === 0 ? known(name) : offered, effort) };
  return body;
}

export function limits({ config }: { config: Config }, ctx) {
  if (keyed(config)) return null;
  const sent = headers({ config }).filter(([name]) => name !== "accept");
  return { url: ctx.config.usage_url, headers: [...sent, ["accept", "application/json"]] as [string, string][], body: null };
}

function usedOf(value): number | undefined {
  const config = value?.config ?? value;
  return number(config?.creditUsagePercent ?? config?.credit_usage_percent);
}

function resetOf(ctx, value): string | null {
  const period = value?.config?.currentPeriod ?? value?.currentPeriod ?? value?.config?.current_period;
  return instant(ctx, period?.end ?? period?.endsAt ?? period?.end_at);
}

export function windows({ value, language }: { value: unknown; language: string }, ctx) {
  if (value === null || typeof value !== "object" || Array.isArray(value)) invalid("Grok billing is not an object");
  const used = usedOf(value);
  const label = pick(language, "Credits", "Créditos", "Créditos");
  const found = used === undefined ? [] : [window("credits", label, used, resetOf(ctx, value))];
  return { plan: titled(ctx, value.subscription_tier ?? value.subscriptionTier ?? value.config?.subscription_tier), windows: found };
}

export const catalog = ({ config }: { config: Config }, ctx) => get(config, ctx.config.api, headers({ config }), "/models");

function windowOf(item): number | null {
  const all = Array.isArray(item?.context_windows) ? item.context_windows.filter((n) => typeof n === "number") : [];
  const largest = all.length > 0 ? Math.max(...all) : null;
  return positive(largest ?? item?.context_window ?? item?.context_length);
}

function modelOf(ctx, item): Model | null {
  const id = string(item, "id");
  const lower = id.toLowerCase();
  if (!lower.startsWith("grok") || SKIPPED.some((part) => lower.includes(part))) return null;
  const model = option(ctx, id, `${id} (Grok)`);
  model.window = windowOf(item);
  const reasons = typeof item?.supports_reasoning_effort === "boolean" ? item.supports_reasoning_effort : dials(id);
  model.capabilities = capabilities({ reasoning: reasons, reasoning_levels: dials(id) ? known(id) : [] });
  return model;
}

export function page({ value }, ctx) {
  return { models: items(value, "data").map((item) => modelOf(ctx, item)).filter((model) => model !== null), next: null };
}

export function finish({ models }: { models: Model[] }) {
  return [...models].sort((a, b) => (a.id < b.id ? 1 : a.id > b.id ? -1 : 0));
}

export function refresh({ previous }: { previous: Tokens }, ctx) {
  if (!previous.refresh_token) return null;
  const pairs: [string, string][] = [
    ["grant_type", "refresh_token"],
    ["client_id", ctx.config.client_id],
    ["refresh_token", previous.refresh_token ?? ""],
  ];
  return formRequest(ctx, ctx.config.token_url, pairs);
}

export const tokens = (input, ctx) => standard(ctx, input);

function device(ctx, reached: Reached) {
  const failed = () => unauthorized(`xAI refused the device sign-in (HTTP ${reached.status})`);
  if (reached.status !== 200) failed();
  const value = parsed(reached.body) ?? failed();
  const open = text(value.verification_uri_complete) ?? text(value.verification_uri) ?? failed();
  if (!open.startsWith("https://")) failed();
  return {
    device_code: text(value.device_code) ?? failed(),
    user_code: text(value.user_code) ?? failed(),
    open,
    interval: Math.max(1, Number.isInteger(value.interval) ? value.interval : 5),
    expires_in: Math.max(60, Number.isInteger(value.expires_in) ? value.expires_in : 900),
  };
}

function polled(reached: Reached): "granted" | "pending" | "slow" {
  const value = parsed(reached.body) ?? {};
  if (reached.status === 200 && text(value.access_token)) return "granted";
  if (value.error === "authorization_pending") return "pending";
  if (value.error === "slow_down") return "slow";
  if (typeof value.error === "string") unauthorized(text(value.error_description) ?? value.error);
  return unauthorized(`xAI sign-in failed (HTTP ${reached.status})`);
}

function wait(ctx, code): Reached {
  const body = ctx.oauth.form([
    ["grant_type", GRANT],
    ["client_id", ctx.config.client_id],
    ["device_code", code.device_code],
  ]);
  let pause = code.interval;
  let waited = 0;
  for (;;) {
    if (waited >= code.expires_in) unauthorized("the xAI code expired before it was approved");
    ctx.clock.sleep(pause);
    waited += pause;
    const reached = tryPost(ctx, ctx.config.token_url, FORM, body);
    if (reached === undefined) continue;
    const state = polled(reached);
    if (state === "granted") return reached;
    if (state === "slow") pause = Math.min(pause + 5, MAX_INTERVAL);
  }
}

export function signIn(_: unknown, ctx) {
  const body = ctx.oauth.form([
    ["client_id", ctx.config.client_id],
    ["scope", ctx.config.scopes],
  ]);
  const code = device(ctx, ctx.http.post({ url: ctx.config.device_code_url, headers: FORM, body }));
  ctx.browser.open({ url: code.open, code: code.user_code });
  const { status, body: granted } = wait(ctx, code);
  return { auth: tokens({ status, body: granted, previous: null, now: ctx.clock.now() }, ctx) };
}
