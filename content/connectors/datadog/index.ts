import { type ConfigSchema, type Creds, type Language, entries, fail, pick, settingField, tokenAlternative, tokenField, unknownAction } from "sdk/connectors/index.ts";
import { mcp, offering } from "sdk/connectors/contracts.ts";
import { API_KEY, APPLICATION_KEY, type Rest, WRONG_API_KEY, WRONG_APPLICATION_KEY, actions as restActions, keysOf, names, run, validate } from "./rest.ts";

export const SITE = "site";

type Ctx = { config: { site: string; sites: string; mcp_url: string; api_url: string } } & Record<string, any>;

export const config: ConfigSchema = {
  mcp_url: { required: true, default: "https://mcp.{site}/v1/mcp", description: "The MCP server, with {site} for the chosen site" },
  api_url: { default: "https://api.{site}", description: "The REST API a service account reaches, with {site} for the chosen site" },
  site: { required: true, default: "datadoghq.com", description: "The site used when none is entered" },
  sites: {
    required: true,
    default: "datadoghq.com=US1 us3.datadoghq.com=US3 us5.datadoghq.com=US5 datadoghq.eu=EU1 ap1.datadoghq.com=AP1 ap2.datadoghq.com=AP2 uk1.datadoghq.com=UK1",
    description: "The known sites as site=label, separated by spaces",
  },
};

export const sites = (ctx: Ctx): string[][] => entries(ctx.config.sites);

export function siteOf(ctx: Ctx, entered: string, fallback: string): string | undefined {
  let bare = entered.trim().replace(/^https:\/\//, "").replace(/^http:\/\//, "");
  bare = (bare.split("/")[0] ?? "").toLowerCase();
  bare = bare.replace(/^app\./, "").replace(/^mcp\./, "");
  if (bare === "") bare = fallback;
  return sites(ctx).map(([site]) => site).find((site) => site === bare);
}

export const serverOf = (ctx: Ctx, site: string) => ctx.config.mcp_url.replace("{site}", site);

export const apiOf = (ctx: Ctx, site: string) => ctx.config.api_url.replace("{site}", site);

export function labelOf(ctx: Ctx, site: string): string {
  const region = sites(ctx).find(([known]) => known === site)?.[1];
  return region !== undefined && site !== ctx.config.site ? `Datadog ${region}` : "Datadog";
}

function unknownSite(ctx: Ctx, language: Language): string {
  const known = sites(ctx).map(([site]) => site).join(", ");
  return pick(language, `Use one of the Datadog sites: ${known}.`, `Usa uno de los sitios de Datadog: ${known}.`, `Use um dos sites do Datadog: ${known}.`);
}

const siteField = (ctx: Ctx, language: Language) =>
  settingField(SITE, pick(language, "Datadog site", "Sitio de Datadog", "Site do Datadog"), "", ctx.config.site);

const chosenSite = (ctx: Ctx, state: { site?: string }) => siteOf(ctx, state?.site ?? "", ctx.config.site) ?? ctx.config.site;

export function provider() {
  return {
    schema_version: 2,
    name: "Datadog",
    logo: "logo.svg",
    capabilities: ["mcp"],
    auth: { kind: "loopback" },
    actions: mcp(),
  };
}

export const messages = ({ language }: { language: Language }): Record<string, string> => ({
  [WRONG_API_KEY]: pick(
    language,
    WRONG_API_KEY,
    "Datadog rechazó la API key. Cópiala de nuevo desde Organization Settings → API Keys del sitio elegido.",
    "O Datadog recusou a API key. Copie de novo em Organization Settings → API Keys do site escolhido.",
  ),
  [WRONG_APPLICATION_KEY]: pick(
    language,
    WRONG_APPLICATION_KEY,
    "Datadog aceptó la API key pero rechazó la application key. Cópiala de nuevo desde el panel de la service account y comprueba que la cuenta puede leer dashboards (dashboards_read).",
    "O Datadog aceitou a API key mas recusou a application key. Copie de novo no painel da service account e confira se a conta pode ler dashboards (dashboards_read).",
  ),
});

export function presentation({ language }: { language: Language }) {
  return {
    description: pick(language, "Your Datadog account", "Tu cuenta de Datadog", "Sua conta Datadog"),
    group: "observability",
    button: pick(language, "Continue on Datadog", "Continuar en Datadog", "Continuar no Datadog"),
    site: pick(language, "Datadog", "de Datadog", "do Datadog"),
    choose_title: pick(language, "Datadog site", "Sitio de Datadog", "Site do Datadog"),
    hidden: false,
    capability_labels: {
      mcp: pick(language, "Datadog MCP tools", "herramientas MCP de Datadog", "ferramentas MCP do Datadog"),
      observability: pick(language, "logs, metrics, monitors and incidents", "logs, métricas, monitores y incidentes", "logs, métricas, monitores e incidentes"),
    },
  };
}

function keyHelp(language: Language) {
  return pick(
    language,
    "In Datadog, open Organization Settings → API Keys and click New Key. Name it after this service so it can be revoked on its own.",
    "En Datadog, abre Organization Settings → API Keys y haz clic en New Key. Ponle el nombre de este servicio para poder revocarla por separado.",
    "No Datadog, abra Organization Settings → API Keys e clique em New Key. Dê o nome deste serviço para poder revogá-la separadamente.",
  );
}

function applicationHelp(language: Language) {
  return pick(
    language,
    "An admin opens Organization Settings → Service Accounts → New Service Account and gives it the Datadog Read Only Role (or a custom role with the read permissions below). In the service account's panel, New Key creates the application key; copy it at once, it is shown only once. To narrow it, edit its scopes to: logs_read_data, timeseries_query, metrics_read, monitors_read, events_read, incident_read, apm_read, rum_apps_read, dashboards_read, notebooks_read, hosts_read and apm_service_catalog_read.",
    "Un admin abre Organization Settings → Service Accounts → New Service Account y le da el rol Datadog Read Only Role (o un rol propio con los permisos de lectura de abajo). En el panel de la service account, New Key crea la application key; cópiala enseguida, se muestra una sola vez. Para restringirla, edita sus scopes a: logs_read_data, timeseries_query, metrics_read, monitors_read, events_read, incident_read, apm_read, rum_apps_read, dashboards_read, notebooks_read, hosts_read y apm_service_catalog_read.",
    "Um admin abre Organization Settings → Service Accounts → New Service Account e dá o papel Datadog Read Only Role (ou um papel próprio com as permissões de leitura abaixo). No painel da service account, New Key cria a application key; copie na hora, ela aparece uma vez só. Para restringir, edite os scopes para: logs_read_data, timeseries_query, metrics_read, monitors_read, events_read, incident_read, apm_read, rum_apps_read, dashboards_read, notebooks_read, hosts_read e apm_service_catalog_read.",
  );
}

export function alternatives({ language }: { language: Language }, ctx: Ctx) {
  const api = pick(language, "Datadog API key", "API key de Datadog", "API key do Datadog");
  const application = pick(language, "Service account application key", "Application key de la service account", "Application key da service account");
  const way = pick(language, "Use a service account", "Usar una service account", "Usar service account");
  const site = pick(language, "Datadog", "de Datadog", "do Datadog");
  const fields = [siteField(ctx, language), tokenField(API_KEY, api, keyHelp(language), true), tokenField(APPLICATION_KEY, application, applicationHelp(language), true)];
  const alternative = tokenAlternative(language, "access_token", way, site, fields, "json");
  return [offering({ ...alternative, auth: { ...alternative.auth, holder: "service" } }, ["observability"], restActions())];
}

export const signIn = {
  name: () => "datadog",
  fields: ({ language }: { language: Language }, ctx: Ctx) => [siteField(ctx, language)],
  forFields({ fields, language }: { fields: Record<string, string>; language: Language }, ctx: Ctx) {
    const site = siteOf(ctx, fields?.[SITE] ?? "", ctx.config.site);
    if (site === undefined) throw new Error(unknownSite(ctx, language));
    return { state: { site } };
  },
  begin: ({ state, port }, ctx: Ctx) => ctx.oauth.mcp.begin({ server: serverOf(ctx, chosenSite(ctx, state)), port }),
  exchange({ state, authorization, code, now }, ctx: Ctx) {
    const server = serverOf(ctx, chosenSite(ctx, state));
    const grant = ctx.oauth.mcp.exchange({ server, authorization, code, now });
    grant.extra = { ...(grant.extra ?? {}), resource: server };
    return grant;
  },
  refresh({ state, grant, now }, ctx: Ctx) {
    const server = grant?.extra?.resource || serverOf(ctx, chosenSite(ctx, state));
    return ctx.oauth.mcp.refresh({ server, grant, now });
  },
};

function siteIn(ctx: Ctx, creds: Creds): string {
  const entered = typeof creds.settings?.[SITE] === "string" ? (creds.settings[SITE] as string) : "";
  return siteOf(ctx, entered, ctx.config.site) ?? fail("permanent", unknownSite(ctx, "en"));
}

function restOf(ctx: Ctx, creds: Creds): Rest | undefined {
  const keys = keysOf(creds.token);
  return keys === undefined ? undefined : { base: apiOf(ctx, siteIn(ctx, creds)), keys, ctx };
}

export function call({ action, args, creds }: { action: string; args: Record<string, unknown>; creds: Creds }, ctx: Ctx) {
  const rest = restOf(ctx, creds);
  if (rest !== undefined) return run(rest, action, args);
  if (action !== "mcp.tools") return unknownAction(action);
  const url = typeof creds.settings?.url === "string" && creds.settings.url !== "" ? creds.settings.url : fail("permanent", "the argument `url` is missing or has the wrong type");
  return ctx.mcp.tools({ url, token: creds.token }).map((name: string) => ({ name }));
}

export function accounts({ creds }: { creds: Creds }, ctx: Ctx) {
  const site = siteIn(ctx, creds);
  const rest = restOf(ctx, creds);
  if (rest !== undefined) {
    validate(rest);
    return [{ id: site, label: labelOf(ctx, site), settings: { [SITE]: site, shown: { tools: names().length, host: site } } }];
  }
  const url = serverOf(ctx, site);
  const found = ctx.mcp.tools({ url, token: creds.token });
  return [{ id: site, label: labelOf(ctx, site), settings: { url, [SITE]: site, shown: { tools: found.length, host: site } } }];
}
