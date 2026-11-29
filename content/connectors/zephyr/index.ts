import { type ConfigSchema, type Creds, type Language, fail, isObject, optionalText, pick, setting, settingField, text, textAt, tokenAlternative, tokenField, unknownAction, useApiToken, words } from "sdk/connectors/index.ts";
import { binding, options, projectOptions, tests } from "sdk/connectors/contracts.ts";
import { items } from "sdk/connectors/mcp.ts";
import { cases, createCase, createCycle, finishCycle, record } from "./cases.ts";
import { type Api, idOf, lastPage, MOST_PAGES, PAGE } from "./api.ts";
import { REGION, baseOf, knownRegions, restTool } from "./rest.ts";

export { messages } from "sdk/connectors/index.ts";

export const API_TOKEN = "api_token";

type Ctx = { config: { mcp_url: string; oauth_redirect: string; scopes: string; region: string; regions: string } } & Record<string, any>;

export const config: ConfigSchema = {
  mcp_url: { required: true, default: "https://zephyr.mcp.smartbear.com/mcp", description: "The Zephyr MCP server" },
  region: { default: "us", description: "The REST API region used when none is entered" },
  regions: {
    default: "us=https://api.zephyrscale.smartbear.com/v2 eu=https://eu.api.zephyrscale.smartbear.com/v2",
    description: "The REST API of each region as region=base URL, separated by spaces",
  },
  oauth_redirect: { required: true, default: "http://127.0.0.1:33418/oauth/callback", description: "Where the sign-in returns, on this computer" },
  scopes: { required: true, default: "api", description: "The OAuth scopes, separated by spaces" },
};

export function provider() {
  return { schema_version: 2, name: "Zephyr", logo: "logo.svg", capabilities: ["tests"], auth: { kind: "loopback" }, actions: [...tests(), options("tests")] };
}

export function presentation({ language }: { language: Language }) {
  return {
    description: pick(language, "Your Zephyr Scale account", "Tu cuenta de Zephyr Scale", "Sua conta Zephyr Scale"),
    group: "tests",
    button: pick(language, "Continue on SmartBear", "Continuar en SmartBear", "Continuar na SmartBear"),
    site: pick(language, "SmartBear", "de SmartBear", "da SmartBear"),
    choose_title: pick(language, "Zephyr account", "Cuenta de Zephyr", "Conta do Zephyr"),
    hidden: false,
    capability_labels: { tests: pick(language, "test cases, cycles and executions", "casos, ciclos y ejecuciones de prueba", "casos, ciclos e execuções de teste") },
    bindings: [binding("tests", "application", "Zephyr", { section: pick(language, "Quality and security", "Calidad y seguridad", "Qualidade e segurança"), order: 60 })],
  };
}

function tokenHelp(language: Language) {
  return pick(
    language,
    "Sign in to Jira as the service user this connection acts as (a dedicated Atlassian account with access to the Zephyr projects), open ⚙ → System settings → Apps → Zephyr API Access Tokens and click Generate access token. The token acts with that user's Zephyr permissions.",
    "Entra en Jira con el usuario de servicio con el que actúa esta conexión (una cuenta de Atlassian dedicada con acceso a los proyectos de Zephyr), abre ⚙ → Configuración del sistema → Apps → Zephyr API Access Tokens y haz clic en Generar token de acceso. El token actúa con los permisos de Zephyr de ese usuario.",
    "Entre no Jira com o usuário de serviço com que esta conexão age (uma conta Atlassian dedicada com acesso aos projetos do Zephyr), abra ⚙ → Configurações gerais → Apps → Zephyr API Access Tokens e clique em Gerar token de acesso. O token age com as permissões do Zephyr desse usuário.",
  );
}

function regionField(language: Language, ctx: Ctx) {
  const known = knownRegions(ctx.config.regions);
  const label = pick(language, "Zephyr region", "Región de Zephyr", "Região do Zephyr");
  const help = pick(
    language,
    `Where your Zephyr data is hosted: ${known}. Use eu when Zephyr runs in the EU data center.`,
    `Dónde están tus datos de Zephyr: ${known}. Usa eu cuando Zephyr corre en el centro de datos de la UE.`,
    `Onde ficam seus dados do Zephyr: ${known}. Use eu quando o Zephyr roda no data center da UE.`,
  );
  return settingField(REGION, label, help, ctx.config.region);
}

export function alternatives({ language }: { language: Language }, ctx: Ctx) {
  const label = pick(language, "Zephyr API token", "API token de Zephyr", "API token do Zephyr");
  const site = pick(language, "Zephyr", "de Zephyr", "do Zephyr");
  const fields = [regionField(language, ctx), tokenField("token", label, tokenHelp(language), true)];
  const alternative = tokenAlternative(language, API_TOKEN, useApiToken(language), site, fields, "json");
  return [{ ...alternative, auth: { ...alternative.auth, holder: "service" } }];
}

const portOf = (redirect: string) => {
  if (redirect.includes("{port}")) return null;
  const found = /^[a-z]+:\/\/[^/:]+:(\d+)/i.exec(redirect);
  return found ? Number(found[1]) : null;
};

const flow = (ctx: Ctx) => ({ server: ctx.config.mcp_url, redirect: ctx.config.oauth_redirect, scopes: words(ctx.config.scopes) });

export const signIn = {
  name: (_: unknown, ctx: Ctx) => ctx.config.mcp_url,
  port: (_: unknown, ctx: Ctx) => portOf(ctx.config.oauth_redirect),
  begin: ({ port }, ctx: Ctx) => ctx.oauth.mcp.begin({ ...flow(ctx), port }),
  exchange: ({ authorization, code, now }, ctx: Ctx) => ctx.oauth.mcp.exchange({ ...flow(ctx), authorization, code, now }),
  refresh: ({ grant, now }, ctx: Ctx) => ctx.oauth.mcp.refresh({ ...flow(ctx), grant, now }),
};

function restToken(token: string): string | undefined {
  try {
    const parsed = JSON.parse(token);
    const found = isObject(parsed) && typeof parsed.token === "string" ? parsed.token.trim() : "";
    return found === "" ? undefined : found;
  } catch (_) {
    return undefined;
  }
}

function restBase(ctx: Ctx, creds: Creds): string {
  const region = setting(creds, REGION) ?? ctx.config.region;
  const base = baseOf(ctx.config.regions, region);
  return base ?? fail("permanent", `${JSON.stringify(region)} is not a Zephyr region; use one of ${knownRegions(ctx.config.regions)}`);
}

function apiOf(ctx: Ctx, creds: Creds): Api {
  const token = restToken(creds.token);
  if (token !== undefined) return { tool: restTool(ctx, token, restBase(ctx, creds)), project: setting(creds, "project"), ctx };
  const url = ctx.config.mcp_url;
  return {
    tool: (name: string, args: unknown) => ctx.mcp.call({ url, token: creds.token, tool: name, arguments: args }),
    project: setting(creds, "project"),
    ctx,
  };
}

function projectOf(project: unknown) {
  const key = textAt(project, ["key"]);
  const name = textAt(project, ["name"]);
  return { id: idOf(project, ["id"]), name: name === "" ? key : name, key };
}

function allProjects(api: Api) {
  const found: { id: string; name: string; key: string }[] = [];
  for (let page = 0; page < MOST_PAGES; page++) {
    const answer = api.tool("zephyr_get_projects", { startAt: page * PAGE, maxResults: PAGE });
    const projects = items(answer, "values");
    found.push(...projects.map(projectOf).filter((project) => project.key !== ""));
    if (lastPage(answer, projects.length)) break;
  }
  return found;
}

function projects(api: Api, args: Record<string, unknown>) {
  const query = (optionalText(args, "query") ?? "").trim().toLowerCase();
  return allProjects(api).filter(
    (project) => query === "" || project.key.toLowerCase().includes(query) || project.name.toLowerCase().includes(query),
  );
}

export function call(
  { action, args, creds, idempotencyKey }: { action: string; args: Record<string, unknown>; creds: Creds; idempotencyKey: string },
  ctx: Ctx,
) {
  const api = apiOf(ctx, creds);
  if (action === "tests.create_case") return createCase(api, args, idempotencyKey);
  if (action === "tests.cases") return cases(api, text(args, "issue"));
  if (action === "tests.create_cycle") return createCycle(api, args, idempotencyKey);
  if (action === "tests.record") return record(api, args, idempotencyKey);
  if (action === "tests.finish_cycle") return finishCycle(api, args);
  if (action === "tests.projects") return projects(api, args);
  if (action === "tests.options") return projectOptions(projects(api, args));
  return unknownAction(action);
}

export function accounts({ creds }: { creds: Creds }, ctx: Ctx) {
  const found = allProjects(apiOf(ctx, creds));
  const keys = found.map((project) => project.key);
  const settings: Record<string, unknown> = { shown: { projects: keys } };
  const region = setting(creds, REGION);
  if (region !== undefined) settings[REGION] = region;
  if (keys.length === 1) settings.project = keys[0];
  return [{ id: "zephyr", label: "Zephyr Scale", settings }];
}
