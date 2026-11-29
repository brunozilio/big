import { classOf, encode, fail, fetchJson, isObject, listIn, listOf, optionalNumber, optionalText, text } from "sdk/connectors/index.ts";
import { type Action, type Schema, looks, object, read } from "sdk/connectors/contracts.ts";

export const API_KEY = "api_key";
export const APPLICATION_KEY = "application_key";

export type Keys = { api_key: string; application_key: string };

export type Rest = { base: string; keys: Keys; ctx: any };

type Source = { search: string; aggregate?: string; wrapped: boolean };

const SOURCES: Record<string, Source> = {
  logs: { search: "/api/v2/logs/events/search", aggregate: "/api/v2/logs/analytics/aggregate", wrapped: false },
  spans: { search: "/api/v2/spans/events/search", aggregate: "/api/v2/spans/analytics/aggregate", wrapped: true },
  rum: { search: "/api/v2/rum/events/search", aggregate: "/api/v2/rum/analytics/aggregate", wrapped: false },
  events: { search: "/api/v2/events/search", wrapped: false },
};

const PAGE = 50;
const MOST = 1000;
const UNITS: Record<string, number> = { s: 1, m: 60, h: 3600, d: 86400, w: 604800 };

export function keysOf(token: string): Keys | undefined {
  let parsed: unknown;
  try {
    parsed = JSON.parse(token);
  } catch (_) {
    return undefined;
  }
  if (!isObject(parsed)) return undefined;
  const api = typeof parsed[API_KEY] === "string" ? parsed[API_KEY].trim() : "";
  const application = typeof parsed[APPLICATION_KEY] === "string" ? parsed[APPLICATION_KEY].trim() : "";
  return api !== "" && application !== "" ? { api_key: api, application_key: application } : undefined;
}

const headers = (keys: Keys) => ({ "dd-api-key": keys.api_key, "dd-application-key": keys.application_key, accept: "application/json" });

type Param = [string, string | number | boolean | undefined];

export function get(rest: Rest, path: string, params: Param[] = []) {
  const given = params.filter(([, value]) => value !== undefined && value !== "").map(([name, value]) => `${encode(name)}=${encode(String(value))}`);
  const url = `${rest.base}${path}${given.length > 0 ? `?${given.join("&")}` : ""}`;
  return fetchJson(rest.ctx, { method: "GET", url, headers: headers(rest.keys) });
}

function post(rest: Rest, path: string, body: unknown) {
  const sent = { ...headers(rest.keys), "content-type": "application/json" };
  return fetchJson(rest.ctx, { method: "POST", url: `${rest.base}${path}`, headers: sent, body: JSON.stringify(body) });
}

const segment = (value: string) => encodeURIComponent(value);

const limitOf = (args: Record<string, unknown>, fallback = PAGE) => Math.min(optionalNumber(args, "limit") ?? fallback, MOST);

function sourceOf(args: Record<string, unknown>, aggregate: boolean): Source {
  const name = optionalText(args, "source") ?? "logs";
  const found = SOURCES[name];
  if (found && (!aggregate || found.aggregate)) return found;
  const known = Object.keys(SOURCES).filter((key) => !aggregate || SOURCES[key].aggregate).join(", ");
  return fail("permanent", `${JSON.stringify(name)} is not a source; use one of ${known}`);
}

function filterOf(args: Record<string, unknown>, from = "now-15m") {
  const filter: Record<string, unknown> = { query: optionalText(args, "query") ?? "*", from: optionalText(args, "from") ?? from, to: optionalText(args, "to") ?? "now" };
  const indexes = listOf(args, "indexes").filter((index) => typeof index === "string");
  if (indexes.length > 0) filter.indexes = indexes;
  return filter;
}

const wrap = (source: Source, type: string, attributes: Record<string, unknown>) => (source.wrapped ? { data: { type, attributes } } : attributes);

const itemOf = (found: any) => ({ id: typeof found?.id === "string" ? found.id : "", ...(isObject(found?.attributes) ? found.attributes : {}) });

const nextOf = (answer: any) => (typeof answer?.meta?.page?.after === "string" ? answer.meta.page.after : "");

function search(rest: Rest, args: Record<string, unknown>, query?: string, from?: string) {
  const source = sourceOf(args, false);
  const page: Record<string, unknown> = { limit: limitOf(args) };
  const cursor = optionalText(args, "cursor");
  if (cursor !== undefined) page.cursor = cursor;
  const filter = filterOf(args, from);
  if (query !== undefined) filter.query = query;
  const body = { filter, page, sort: optionalText(args, "sort") ?? "-timestamp" };
  const answer = post(rest, source.search, wrap(source, "search_request", body));
  return { items: listIn(answer?.data).map(itemOf), next: nextOf(answer) };
}

function aggregate(rest: Rest, args: Record<string, unknown>) {
  const source = sourceOf(args, true);
  const compute: Record<string, unknown> = { aggregation: optionalText(args, "aggregation") ?? "count", type: "total" };
  const metric = optionalText(args, "metric");
  if (metric !== undefined) compute.metric = metric;
  const interval = optionalText(args, "interval");
  if (interval !== undefined) Object.assign(compute, { type: "timeseries", interval });
  const groups = listOf(args, "group_by").filter((facet) => typeof facet === "string").map((facet) => ({ facet, limit: limitOf(args, 10) }));
  const body: Record<string, unknown> = { compute: [compute], filter: filterOf(args) };
  if (groups.length > 0) body.group_by = groups;
  const answer = post(rest, source.aggregate as string, wrap(source, "aggregate_request", body));
  const buckets = listIn(answer?.data?.buckets ?? answer?.data?.attributes?.buckets);
  return { buckets, next: nextOf(answer) };
}

function trace(rest: Rest, args: Record<string, unknown>) {
  const id = text(args, "trace");
  if (!/^[A-Za-z0-9]+$/.test(id)) fail("permanent", `${JSON.stringify(id)} is not a trace id`);
  const found = search(rest, { ...args, source: "spans", limit: optionalNumber(args, "limit") ?? MOST, sort: "timestamp" }, `trace_id:${id}`, "now-1d");
  return { trace: id, spans: found.items, next: found.next };
}

export function seconds(value: unknown, fallback: number, now: number): number {
  if (typeof value === "number" && Number.isFinite(value)) return Math.floor(value > 1e11 ? value / 1000 : value);
  if (typeof value !== "string" || value.trim() === "") return fallback;
  const given = value.trim();
  if (/^\d+$/.test(given)) return seconds(Number(given), fallback, now);
  if (given === "now") return now;
  const relative = /^now-(\d+)([smhdw])$/.exec(given);
  if (relative) return now - Number(relative[1]) * UNITS[relative[2]];
  const parsed = Date.parse(given);
  return Number.isNaN(parsed) ? fail("permanent", `${JSON.stringify(given)} is not a moment; use now-1h, an ISO date or epoch seconds`) : Math.floor(parsed / 1000);
}

function timeseries(rest: Rest, args: Record<string, unknown>) {
  const now = Math.floor(Date.now() / 1000);
  const to = seconds(args?.to, now, now);
  const from = seconds(args?.from, to - 3600, now);
  const answer = get(rest, "/api/v1/query", [["from", from], ["to", to], ["query", text(args, "query")]]);
  const series = listIn(answer?.series).map((found) => ({
    metric: found?.metric ?? "",
    scope: found?.scope ?? "",
    expression: found?.expression ?? "",
    unit: found?.unit ?? null,
    points: listIn(found?.pointlist),
  }));
  return { from, to, series };
}

function metrics(rest: Rest, args: Record<string, unknown>) {
  const now = Math.floor(Date.now() / 1000);
  const from = seconds(args?.from, now - 86400, now);
  const answer = get(rest, "/api/v1/metrics", [["from", from], ["host", optionalText(args, "host")], ["tag_filter", optionalText(args, "tags")]]);
  const query = (optionalText(args, "query") ?? "").toLowerCase();
  const names = listIn(answer?.metrics).filter((name) => typeof name === "string" && name.toLowerCase().includes(query));
  return { metrics: names.slice(0, limitOf(args, MOST)) };
}

function metricContext(rest: Rest, args: Record<string, unknown>) {
  const name = segment(text(args, "metric"));
  const metadata = get(rest, `/api/v1/metrics/${name}`);
  const tagged = get(rest, `/api/v2/metrics/${name}/all-tags`);
  return { metric: text(args, "metric"), metadata: isObject(metadata) ? metadata : {}, tags: listIn(tagged?.data?.attributes?.tags) };
}

function monitors(rest: Rest, args: Record<string, unknown>) {
  const params: Param[] = [["query", optionalText(args, "query")], ["page", optionalNumber(args, "page") ?? 0], ["per_page", limitOf(args, 30)]];
  const answer = get(rest, "/api/v1/monitor/search", params);
  return { items: listIn(answer?.monitors), total: typeof answer?.metadata?.total_count === "number" ? answer.metadata.total_count : 0 };
}

function incidents(rest: Rest, args: Record<string, unknown>) {
  const params: Param[] = [["query", optionalText(args, "query") ?? "state:active"], ["page[size]", Math.min(limitOf(args, 10), 100)], ["page[offset]", optionalNumber(args, "offset")]];
  const answer = get(rest, "/api/v2/incidents/search", params);
  const found = listIn(answer?.data?.attributes?.incidents).map((incident) => itemOf(incident?.data ?? incident));
  return { items: found, total: typeof answer?.data?.attributes?.total === "number" ? answer.data.attributes.total : found.length };
}

const incident = (rest: Rest, args: Record<string, unknown>) => itemOf(get(rest, `/api/v2/incidents/${segment(text(args, "incident"))}`)?.data);

function dashboards(rest: Rest, args: Record<string, unknown>) {
  const answer = get(rest, "/api/v1/dashboard", [["count", MOST], ["start", optionalNumber(args, "start")]]);
  const query = (optionalText(args, "query") ?? "").toLowerCase();
  const matches = (found: any) => query === "" || `${found?.title ?? ""} ${found?.description ?? ""}`.toLowerCase().includes(query);
  return { items: listIn(answer?.dashboards).filter(matches).slice(0, limitOf(args)) };
}

const dashboard = (rest: Rest, args: Record<string, unknown>) => get(rest, `/api/v1/dashboard/${segment(text(args, "dashboard"))}`) ?? {};

function hosts(rest: Rest, args: Record<string, unknown>) {
  const answer = get(rest, "/api/v1/hosts", [["filter", optionalText(args, "query")], ["count", limitOf(args, 100)], ["start", optionalNumber(args, "start")]]);
  return { items: listIn(answer?.host_list), total: typeof answer?.total_matching === "number" ? answer.total_matching : 0 };
}

function entities(rest: Rest, args: Record<string, unknown>) {
  const params: Param[] = [
    ["filter[name]", optionalText(args, "query")],
    ["filter[kind]", optionalText(args, "kind")],
    ["filter[owner]", optionalText(args, "owner")],
    ["page[limit]", limitOf(args, 100)],
    ["page[offset]", optionalNumber(args, "offset")],
    ["include", "relation"],
  ];
  return { items: listIn(get(rest, "/api/v2/catalog/entity", params)?.data).map(itemOf) };
}

function notebooks(rest: Rest, args: Record<string, unknown>) {
  const params: Param[] = [["query", optionalText(args, "query")], ["count", limitOf(args)], ["start", optionalNumber(args, "start")], ["include_cells", false]];
  return { items: listIn(get(rest, "/api/v1/notebooks", params)?.data).map(itemOf) };
}

const notebook = (rest: Rest, args: Record<string, unknown>) => itemOf(get(rest, `/api/v1/notebooks/${segment(text(args, "notebook"))}`)?.data);

type Handler = (rest: Rest, args: Record<string, unknown>) => unknown;

type Offered = { name: string; input: Schema; output: Schema; description: string; handler: Handler; sensitive: boolean };

const window: [string, string][] = [["query", "string"], ["from", "string"], ["to", "string"]];
const paged = object([["items", "array"]], [["next", "string"], ["total", "integer"]]);

const OFFERED: Offered[] = [
  { name: "observability.search", handler: (rest, args) => search(rest, args), sensitive: true, input: object([], [["source", "string"], ...window, ["indexes", "array"], ["limit", "integer"], ["cursor", "string"], ["sort", "string"]]), output: paged, description: "Search Datadog logs, spans, RUM events or events (source: logs, spans, rum, events) with a Datadog query between two moments (now-15m, ISO dates or epoch milliseconds); pass `next` back as `cursor` for more." },
  { name: "observability.aggregate", handler: aggregate, sensitive: false, input: object([], [["source", "string"], ...window, ["aggregation", "string"], ["metric", "string"], ["interval", "string"], ["group_by", "array"], ["limit", "integer"]]), output: object([["buckets", "array"]], [["next", "string"]]), description: "Count or aggregate Datadog logs, spans or RUM events (source: logs, spans, rum), optionally grouped by facets and over time with an interval such as 5m." },
  { name: "observability.trace", handler: trace, sensitive: true, input: object([["trace", "string"]], [["from", "string"], ["to", "string"], ["limit", "integer"]]), output: object([["trace", "string"], ["spans", "array"]], [["next", "string"]]), description: "Read the spans of one Datadog APM trace by its trace id." },
  { name: "observability.metric", handler: timeseries, sensitive: false, input: object([["query", "string"]], [["from", "string"], ["to", "string"]]), output: object([["series", "array"]], [["from", "integer"], ["to", "integer"]]), description: "Query a Datadog metric's timeseries, such as avg:system.cpu.user{env:prod} by {host}, between two moments (default: the last hour)." },
  { name: "observability.metrics", handler: metrics, sensitive: false, input: object([], [["query", "string"], ["from", "string"], ["host", "string"], ["tags", "string"], ["limit", "integer"]]), output: object([["metrics", "array"]]), description: "List the Datadog metrics reported since a moment (default: a day ago) whose name contains the query." },
  { name: "observability.metric_context", handler: metricContext, sensitive: false, input: object([["metric", "string"]]), output: object([["metric", "string"], ["metadata", "object"], ["tags", "array"]]), description: "Read a Datadog metric's metadata (type, unit, description) and its tags." },
  { name: "observability.monitors", handler: monitors, sensitive: false, input: object([], [["query", "string"], ["page", "integer"], ["limit", "integer"]]), output: paged, description: "Find Datadog monitors and their status with a monitor search such as status:alert service:web." },
  { name: "observability.incidents", handler: incidents, sensitive: false, input: object([], [["query", "string"], ["limit", "integer"], ["offset", "integer"]]), output: paged, description: "List Datadog incidents matching a query (default: state:active), such as severity:(SEV-1 OR SEV-2)." },
  { name: "observability.incident", handler: incident, sensitive: false, input: object([["incident", "string"]]), output: object([["id", "string"]]), description: "Read one Datadog incident by its id." },
  { name: "observability.dashboards", handler: dashboards, sensitive: false, input: object([], [["query", "string"], ["start", "integer"], ["limit", "integer"]]), output: object([["items", "array"]]), description: "List Datadog dashboards whose title or description contains the query." },
  { name: "observability.dashboard", handler: dashboard, sensitive: false, input: object([["dashboard", "string"]]), output: object([["id", "string"]], [["title", "string"], ["widgets", "array"]]), description: "Read one Datadog dashboard and its widgets by its id." },
  { name: "observability.hosts", handler: hosts, sensitive: false, input: object([], [["query", "string"], ["start", "integer"], ["limit", "integer"]]), output: paged, description: "List the hosts Datadog knows, filtered by name, alias or tag." },
  { name: "observability.entities", handler: entities, sensitive: false, input: object([], [["query", "string"], ["kind", "string"], ["owner", "string"], ["offset", "integer"], ["limit", "integer"]]), output: object([["items", "array"]]), description: "Search the Datadog software catalog (services, datastores, queues, systems) by name, kind or owner, with their relations." },
  { name: "observability.notebooks", handler: notebooks, sensitive: false, input: object([], [["query", "string"], ["start", "integer"], ["limit", "integer"]]), output: object([["items", "array"]]), description: "List Datadog notebooks by name or author." },
  { name: "observability.notebook", handler: notebook, sensitive: false, input: object([["notebook", "string"]]), output: object([["id", "string"]]), description: "Read one Datadog notebook and its cells by its id." },
];

export const actions = (): Action[] =>
  OFFERED.map((offered) => ({ ...read(offered.name, offered.input, offered.output, looks(true, offered.sensitive)), description: offered.description }));

export const names = (): string[] => OFFERED.map((offered) => offered.name);


export function run(rest: Rest, action: string, args: Record<string, unknown>) {
  const found = OFFERED.find((offered) => offered.name === action);
  return found ? found.handler(rest, args ?? {}) : fail("permanent", `the action \`${action}\` is not offered here`);
}

export const WRONG_API_KEY = "Datadog refused the API key. Copy it again from Organization Settings → API Keys of the chosen site.";

export const WRONG_APPLICATION_KEY =
  "Datadog accepted the API key but refused the application key. Copy it again from the service account's panel and check that the account can read dashboards (dashboards_read).";

function refusedAs(rest: Rest, path: string, params: Param[], told: string) {
  try {
    return get(rest, path, params);
  } catch (error) {
    if (classOf(error) === "auth") fail("auth", told);
    throw error;
  }
}

export function validate(rest: Rest) {
  refusedAs(rest, "/api/v1/validate", [], WRONG_API_KEY);
  refusedAs(rest, "/api/v1/dashboard", [["count", 1]], WRONG_APPLICATION_KEY);
}

