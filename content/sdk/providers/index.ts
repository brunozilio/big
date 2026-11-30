import type { TierPurpose } from "../tiers.ts";

export type Tokens = {
  access_token: string;
  refresh_token?: string;
  account_id?: string;
  expires_at?: string | null;
  client?: unknown;
  email?: string | null;
  subject?: string | null;
};
export type Config = { api_key?: string; base_url?: string; auth?: Tokens | null; method?: string };
export type { ConfigField, ConfigSchema } from "../config.ts";
export type Headers = [string, string][];
export type Call = { url: string; headers: Headers; body?: string | null };
export type TokenRequest = { url: string; contentType: string; body: string };
export type Model = {
  id: string;
  label: string;
  provider?: string;
  window?: number | null;
  capabilities?: Record<string, unknown> | null;
};
export type CacheWrite = number | { long?: number; short?: number; [lifetime: string]: number | undefined };
export type ModalityRates = { input?: number; output?: number; cacheRead?: number };
export type Rates = { input: number; output: number; cacheRead: number; cacheWrite: CacheWrite; modalities?: Record<string, ModalityRates> };
export type SearchUnit = "query" | "prompt";
export type Tier = Rates & { above: number };
export type Price = Rates & { tiers: Tier[]; laterDiscount?: number; search?: number; searchPer?: SearchUnit; from?: string };
export type Prices = Record<string, Price | Price[]>;
export type Basis = "subscription" | "api";
export type WayUsage = { name?: string; prices?: Prices; priceDate?: string };
export type TierModels = Record<string, string> & Partial<Record<TierPurpose, string>>;
export type TierPick = { tier: string; weight: string | null; way: string; models: Model[] };
export type Training = "yes" | "no" | "unknown";
export type Retention = number | "none" | "unknown";
export type DataHandling = { training: Training; retention: Retention };
export type Handling = { region?: string; dataHandling?: Partial<DataHandling> };

export const over = (above: number, input: number, output: number, cacheRead: number, cacheWrite: CacheWrite): Tier => ({
  above,
  input,
  output,
  cacheRead,
  cacheWrite,
});

export const usd = (input: number, output: number, cacheRead: number, cacheWrite: CacheWrite, ...tiers: Tier[]): Price => ({
  input,
  output,
  cacheRead,
  cacheWrite,
  tiers,
});

export const from = (day: string, price: Price): Price => ({ ...price, from: day });

export const searched = (usdPerSearch: number, price: Price, per: SearchUnit = "query"): Price => ({ ...price, search: usdPerSearch, searchPer: per });

export const modal = <R extends Rates>(modality: string, own: ModalityRates, rates: R): R => ({ ...rates, modalities: { ...rates.modalities, [modality]: own } });

export function priceOn(prices: Prices, model: string, day: string): Price | undefined {
  const listed = prices[model];
  const dated = listed === undefined ? [] : Array.isArray(listed) ? listed : [listed];
  const due = dated.filter((price) => (price.from ?? "") <= day);
  return due.reduce<Price | undefined>((latest, price) => ((latest?.from ?? "") <= (price.from ?? "") ? price : latest), undefined);
}

export type Window = { id: string; label: string; used_percent: number; resets_at: string | null; starts_at?: string | null };
export type Reached = { status: number; body: string };

const thrown = (kind: string, message: string) => new Error(JSON.stringify({ kind, message }));

export function unauthorized(message: string): never {
  throw thrown("unauthorized", message);
}

export function invalid(message: string): never {
  throw thrown("invalid", message);
}

export function described(error: unknown): string {
  const message = String((error as Error)?.message ?? error);
  try {
    const parsed = JSON.parse(message);
    if (parsed?.kind === "unauthorized") return `not signed in: ${parsed.message}`;
    if (parsed?.message) return String(parsed.message);
  } catch (_) {}
  return message;
}

export const words = (text: unknown): string[] => (typeof text === "string" ? text.split(/\s+/).filter((word) => word !== "") : []);

export const regional = (template: string, region: string) => template.replaceAll("{region}", region);

export const callback = (port: string, path: string): [number, string] => [Number.parseInt(port, 10) || 0, path];

export const text = (value: unknown): string | undefined => (typeof value === "string" && value.trim() !== "" ? value : undefined);

export const accessToken = (config: Config) => config.auth?.access_token ?? "";

export const account = (config: Config) => config.auth?.account_id ?? "";

export type Spoken = [string, string, string];

export const API_KEY = "api_key";

export const keyed = (config: Config, method = API_KEY) =>
  config.method === method || (!config.method && Boolean(config.api_key) && accessToken(config) === config.api_key);

export function apiKeyWay(
  language: string,
  way: {
    site: string;
    label: Spoken;
    field: Spoken;
    placeholder: string;
    help: Spoken;
    key?: string;
    basis?: Basis;
    usage?: WayUsage;
    tierModels?: TierModels;
    catalogTiers?: boolean;
    extra?: Record<string, unknown>[];
  },
) {
  const said = (spoken: Spoken) => pick(language, ...spoken);
  return {
    key: way.key ?? API_KEY,
    holder: "service",
    basis: way.basis ?? "api",
    ...(way.usage === undefined ? {} : { usage: way.usage }),
    ...(way.tierModels === undefined ? {} : { tierModels: way.tierModels }),
    ...(way.catalogTiers === undefined ? {} : { catalogTiers: way.catalogTiers }),
    label: said(way.label),
    name: pick(language, "API key", "Clave de API", "Chave de API"),
    button: pick(language, "Connect", "Conectar", "Conectar"),
    site: way.site,
    fields: [
      { name: "key", label: said(way.field), kind: "text", mono: true, secret: true, placeholder: way.placeholder, help: said(way.help) },
      ...(way.extra ?? []),
    ],
  };
}

export function apiKeyConfig(fields: Record<string, unknown> | undefined, name: string): Config {
  const key = typeof fields?.key === "string" ? fields.key.trim() : "";
  if (key === "" || /\s/.test(key)) unauthorized(`the ${name} API key is empty or contains whitespace`);
  return { api_key: key, auth: { access_token: key } };
}

export function refreshable(config: Config): Tokens {
  const tokens = config.auth;
  if (!tokens) unauthorized("subscription credential is missing");
  if (!tokens.access_token || !tokens.refresh_token) unauthorized("subscription needs access_token and refresh_token");
  return tokens;
}

export const baseOf = (config: Config, own: string) => (config.base_url ? config.base_url.replace(/\/+$/, "") : own);

export function get(config: Config, own: string, headers: Headers, path: string): Call {
  return { url: `${baseOf(config, own)}${path}`, headers, body: null };
}

export function jsonHeaders(headers: Headers): Headers {
  return [...headers.filter(([name]) => name.toLowerCase() !== "accept"), ["accept", "application/json"]];
}

export const bearer = (token: string): [string, string] => ["authorization", `Bearer ${token}`];

export function form(ctx, pairs: [string, string][]): string {
  return ctx.oauth.form(pairs);
}

export function formRequest(ctx, url: string, pairs: [string, string][]): TokenRequest {
  return { url, contentType: "application/x-www-form-urlencoded", body: form(ctx, pairs) };
}

export function jsonRequest(url: string, body: unknown): TokenRequest {
  return { url, contentType: "application/json", body: JSON.stringify(body) };
}

export function post(ctx, request: TokenRequest): Reached {
  return ctx.http.post({ url: request.url, headers: [["content-type", request.contentType]], body: request.body });
}

export function parsed(body: string): any {
  try {
    return JSON.parse(body);
  } catch (_) {
    return undefined;
  }
}

export function claims(ctx, jwt: string): any {
  const parts = jwt.split(".");
  if (parts.length !== 3) return undefined;
  try {
    return JSON.parse(ctx.encoding.convert({ data: parts[1], from: "base64url", to: "text" }));
  } catch (_) {
    return undefined;
  }
}

export const later = (ctx, at: string, seconds: number): string | null => ctx.clock.later({ at, seconds });

export function standard(ctx, input: { status: number; body: string; previous?: Tokens | null; now: string; email?: string | null }): Tokens {
  return ctx.oauth.standard({ status: input.status, body: input.body, previous: input.previous ?? null, now: input.now, email: input.email ?? null });
}

export type Browser = {
  callback: [number, string];
  stateBytes: number;
  authorize: (challenge: string, state: string, redirect: string) => string;
  exchange: (code: string, state: string, verifier: string, redirect: string) => TokenRequest;
  tokens: (input: { status: number; body: string; previous: Tokens | null; now: string }, ctx) => Tokens;
  account?: (body: string) => string | null | undefined;
};

export function browser(ctx, flow: Browser): Tokens {
  const [port, path] = flow.callback;
  const listened = ctx.callback.listen({ port, path });
  const verifier = ctx.crypto.random(64);
  const state = ctx.crypto.random(flow.stateBytes);
  ctx.browser.open({ url: flow.authorize(ctx.oauth.challenge(verifier), state, listened.redirect), code: null });
  const answer = ctx.callback.next({ listener: listened.listener, state, others: [] }).answer;
  try {
    const code = ctx.callback.code({ answer });
    const { status, body } = post(ctx, flow.exchange(code, state, verifier, listened.redirect));
    const tokens = flow.tokens({ status, body, previous: null, now: ctx.clock.now() }, ctx);
    ctx.callback.signedIn({ answer, account: flow.account?.(body) ?? ctx.oauth.account(body) });
    return tokens;
  } catch (error) {
    ctx.callback.finish({ answer, error: described(error) });
    throw error;
  }
}

export function tryPost(ctx, url: string, headers: Headers, body: string): Reached | undefined {
  try {
    return ctx.http.post({ url, headers, body });
  } catch (_) {
    return undefined;
  }
}

export function items(value: any, key: string): any[] {
  const found = value?.[key];
  return Array.isArray(found) ? found : invalid("model catalog has no model array");
}

export const string = (item: any, key: string): string => (typeof item?.[key] === "string" ? item[key].trim() : "");

export const positive = (value: unknown): number | null => (typeof value === "number" && Number.isInteger(value) && value > 0 ? value : null);

export function option(ctx, id: string, label: string): Model {
  return ctx.catalog.option({ id, label });
}

export function capabilities(caps: Record<string, unknown>) {
  return {
    reasoning: false,
    max_output_tokens: null,
    auto_compact_token_limit: null,
    reasoning_levels: [],
    endpoints: [],
    ...caps,
  };
}

export function reasoning(model: Model, reasons: boolean): Model {
  if (model.capabilities) model.capabilities.reasoning = reasons;
  return model;
}

export function number(value: unknown): number | undefined {
  if (typeof value === "number") return value;
  if (typeof value === "string" && value.trim() !== "" && !Number.isNaN(Number(value.trim()))) return Number(value.trim());
  return undefined;
}

export function window(id: string, label: string, used: number, resetsAt: string | null | undefined): Window {
  return { id, label, used_percent: Math.min(100, Math.max(0, used)), resets_at: resetsAt ?? null, starts_at: null };
}

export const lasting = (ctx, shaped: Window, seconds: number): Window => ctx.limits.lasting({ window: shaped, seconds });

export const monthly = (ctx, shaped: Window): Window => ctx.limits.monthly(shaped);

export const span = (ctx, seconds: number, language: string): string => ctx.limits.span({ seconds, language });

export const instant = (ctx, value: unknown): string | null => (typeof value === "string" ? ctx.limits.instant(value) : null);

export const epoch = (ctx, seconds: number): string | null => ctx.limits.epoch({ seconds });

export const after = (ctx, seconds: number): string | null => ctx.limits.after({ seconds });

export const titled = (ctx, value: unknown): string | null => (typeof value === "string" ? ctx.limits.titled(value) : null);

export function pick<T>(language: string, english: T, spanish: T, portuguese: T): T {
  if (language === "es") return spanish;
  if (language === "pt-BR" || language === "pt") return portuguese;
  return english;
}

export function remove(body: Record<string, unknown>, keys: string[]) {
  for (const key of keys) delete body[key];
  return body;
}

export type Intent = { cache?: "long" | "short" | "none"; priority?: "now" | "later"; key?: string } | null | undefined;

export function lifetime<T>(intent: Intent, lifetimes: { long: T; short: T }): T | null {
  const cache = intent?.cache ?? "short";
  if (cache === "none") return null;
  return cache === "long" ? lifetimes.long : lifetimes.short;
}

export function jsonLines(text: string): any[] {
  return String(text ?? "")
    .split("\n")
    .map((line) => line.trim())
    .filter((line) => line !== "")
    .flatMap((line) => {
      const found = parsed(line);
      return found === undefined ? [] : [found];
    });
}

export const EFFORTS = ["low", "medium", "high", "xhigh", "max"];

export function chosen(model: Model | null | undefined, body): Record<string, any> | undefined {
  const id = typeof model?.id === "string" ? model.id.split(":").pop() : undefined;
  return id !== undefined && id === body?.model && model?.capabilities ? model.capabilities : undefined;
}

export function unoffered(caps: Record<string, any> | undefined, effort: string): boolean {
  const levels = Array.isArray(caps?.reasoning_levels) ? caps.reasoning_levels : [];
  return levels.length > 0 && !levels.includes(effort);
}

export function nearest(levels: string[], effort: string): string {
  const wanted = EFFORTS.indexOf(effort);
  const asked = wanted < 0 ? 1 : wanted;
  const below = [...EFFORTS.slice(0, asked + 1)].reverse().find((level) => levels.includes(level));
  return below ?? EFFORTS.find((level) => levels.includes(level)) ?? "medium";
}

export type Image = { media_type: string; data: string };
export type Block =
  | { type: "text"; text: string }
  | { type: "reminder"; text: string }
  | ({ type: "image" } & Image)
  | { type: "tool_use"; id: string; name: string; input: unknown }
  | { type: "tool_result"; id: string; content: string; is_error: boolean; images?: Image[] }
  | { type: "thinking"; text: string; payload: unknown; origin: string | null }
  | { type: "native"; origin: string; item: unknown };
export type Turn = {
  model: string;
  system: string;
  messages: { role: "user" | "assistant"; blocks: Block[] }[];
  tools: { name: string; description: string; schema: unknown }[];
  effort: string;
  max_tokens: number;
  intent: { cache: "long" | "short" | "none"; priority: "now" | "later"; key: string };
  conversation: string;
  kept: { value: unknown; sent: number } | null;
};
export type ModalityTokens = { input?: number; output?: number; cache_read?: number };
export type Framing = "sse" | "ndjson" | "binary" | "raw";
export type EncodeInput = { turn: Turn; model: Model | null; config: Config; base: string };
export type Encoded = { url: string; headers: Headers; body: string | object; state?: unknown; framing?: Framing };
export type Stop = "end_turn" | "tool_use" | "max_tokens" | "refusal" | "pause_turn";
export type FailureKind = "unauthorized" | "overloaded" | "too_long" | "provider" | "network";
export type TurnEvent =
  | { type: "text"; text: string }
  | { type: "thinking"; text: string }
  | { type: "seal"; payload: unknown; origin: string }
  | { type: "break" }
  | { type: "block"; block: Block }
  | { type: "tool_input"; name: string; piece: string }
  | { type: "searching"; id: string; query: string }
  | { type: "searched"; id: string; found: string }
  | { type: "usage"; input?: number; output?: number; cache_read?: number; cache_write?: number; searches?: number; cache_writes?: Record<string, number>; modalities?: Record<string, ModalityTokens> }
  | { type: "stop"; reason: Stop }
  | { type: "served"; model: string }
  | { type: "keep"; value: unknown }
  | { type: "error"; kind: FailureKind; message: string; retry_after_ms?: number }
  | { type: "done" };
export type FrameInput<S = unknown> = { state: S; frames: unknown[]; end: boolean };
export type Framed<S = unknown> = { state: S; out: TurnEvent[] };
export type Classified = { kind: FailureKind; message: string; retry_after_ms?: number } | null;
