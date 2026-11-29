import {
  type Config,
  type Tokens,
  API_KEY,
  accessToken,
  apiKeyConfig,
  apiKeyWay,
  bearer,
  formRequest,
  get,
  invalid,
  items,
  keyed,
  option,
  refreshable,
  standard,
} from "sdk/providers/index.ts";

export const LOGO = '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1 1"></svg>';

const API = "http://127.0.0.1:9/fixture";

export function check({ config }: { config: Config }) {
  if (keyed(config)) return;
  refreshable(config);
}

export const base = () => API;

export function headers({ config }: { config: Config }) {
  const sent: [string, string][] = [["accept", "text/event-stream"]];
  if (config.auth) sent.push(bearer(accessToken(config)));
  return sent;
}

export function encode({ turn, config, base }) {
  const { model, system, messages, tools, effort, max_tokens } = turn;
  return { url: `${base}/turns`, headers: headers({ config }), body: { model, system, messages, tools, effort, max_tokens } };
}

export const frame = ({ state, frames }) => ({ state, out: frames });

export const retriesAfterRefresh = ({ status }: { status: number }) => status === 401;

export const catalog = ({ config }: { config: Config }) => get(config, API, headers({ config }), "/models");

export function page({ value }, ctx) {
  return { models: items(value, "models").map((item) => ({ ...option(ctx, item.id, item.display_name ?? item.id), window: item.max_input_tokens ?? null })), next: null };
}

export function refresh({ previous }: { previous: Tokens }, ctx) {
  if (!previous.refresh_token) return null;
  return formRequest(ctx, `${API}/token`, [
    ["grant_type", "refresh_token"],
    ["refresh_token", previous.refresh_token],
  ]);
}

export const tokens = (input, ctx) => standard(ctx, input);

export function keyWays(site: string) {
  return ({ language }: { language: string }) => [
    apiKeyWay(language, {
      site,
      label: [`Use a ${site} API key`, `Usar una API key de ${site}`, `Usar uma API key da ${site}`],
      field: [`${site} API key`, `API key de ${site}`, `API key da ${site}`],
      placeholder: "key-…",
      help: ["Create a key.", "Crea una clave.", "Crie uma chave."],
    }),
  ];
}

export function keyConnect(site: string) {
  return ({ method, fields }: { method: string; fields: Record<string, unknown> }) => {
    if (method !== API_KEY) invalid(`${site} has no way to sign in called ${method}`);
    return apiKeyConfig(fields, site);
  };
}
