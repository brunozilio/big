import { encode, entries, fail, fetchJson, isObject } from "sdk/connectors/index.ts";

export const REGION = "region";

type Args = Record<string, any>;

type Route = { method: "GET" | "POST" | "PUT"; path: (args: Args) => string; query?: string[]; body?: (args: Args) => unknown };

const segment = (args: Args, name: string) => {
  const value = args?.[name];
  if (typeof value === "string" && value !== "") return encodeURIComponent(value);
  if (typeof value === "number") return String(value);
  return fail("permanent", `the argument \`${name}\` is missing or has the wrong type`);
};

const without = (args: Args, ...names: string[]) => Object.fromEntries(Object.entries(args ?? {}).filter(([name]) => !names.includes(name)));

const fixed = (path: string) => () => path;

const PAGED = ["projectKey", "startAt", "maxResults"];

const ROUTES: Record<string, Route> = {
  zephyr_get_projects: { method: "GET", path: fixed("/projects"), query: ["startAt", "maxResults"] },
  zephyr_get_issue_link_test_cases: { method: "GET", path: (args) => `/issuelinks/${segment(args, "issueKey")}/testcases` },
  zephyr_get_test_case: { method: "GET", path: (args) => `/testcases/${segment(args, "testCaseKey")}` },
  zephyr_get_test_cases: { method: "GET", path: fixed("/testcases/nextgen"), query: ["projectKey", "folderId", "nameOrKey", "limit", "startAtId"] },
  zephyr_create_test_case: { method: "POST", path: fixed("/testcases"), body: (args) => args },
  zephyr_create_test_case_steps: { method: "POST", path: (args) => `/testcases/${segment(args, "testCaseKey")}/teststeps`, body: (args) => without(args, "testCaseKey") },
  zephyr_create_test_case_issue_link: { method: "POST", path: (args) => `/testcases/${segment(args, "testCaseKey")}/links/issues`, body: (args) => without(args, "testCaseKey") },
  zephyr_get_folders: { method: "GET", path: fixed("/folders"), query: [...PAGED, "folderType"] },
  zephyr_create_folder: { method: "POST", path: fixed("/folders"), body: (args) => args },
  zephyr_get_test_cycles: { method: "GET", path: fixed("/testcycles"), query: [...PAGED, "folderId", "jiraProjectVersionId"] },
  zephyr_create_test_cycle: { method: "POST", path: fixed("/testcycles"), body: (args) => args },
  zephyr_create_test_cycle_issue_link: { method: "POST", path: (args) => `/testcycles/${segment(args, "testCycleIdOrKey")}/links/issues`, body: (args) => without(args, "testCycleIdOrKey") },
  zephyr_get_test_executions: { method: "GET", path: fixed("/testexecutions/nextgen"), query: ["projectKey", "testCycle", "testCase", "limit", "startAtId"] },
  zephyr_create_test_execution: { method: "POST", path: fixed("/testexecutions"), body: (args) => args },
  zephyr_create_test_execution_issue_link: {
    method: "POST",
    path: (args) => `/testexecutions/${segment(args, "testExecutionIdOrKey")}/links/issues`,
    body: (args) => without(args, "testExecutionIdOrKey"),
  },
  zephyr_get_statuses: { method: "GET", path: fixed("/statuses"), query: [...PAGED, "statusType"] },
};

export function baseOf(regions: string, region: string): string | undefined {
  const wanted = region.trim().toLowerCase();
  return entries(regions).find(([name]) => name === wanted)?.[1];
}

export function knownRegions(regions: string): string {
  return entries(regions).map(([name]) => name).join(", ");
}

function urlOf(base: string, route: Route, args: Args): string {
  const given = (route.query ?? [])
    .filter((name) => args?.[name] !== undefined && args?.[name] !== null && args?.[name] !== "")
    .map((name) => `${encode(name)}=${encode(String(args[name]))}`);
  return `${base}${route.path(args)}${given.length > 0 ? `?${given.join("&")}` : ""}`;
}

function send(ctx: any, token: string, method: string, url: string, body?: unknown) {
  const headers: Record<string, string> = { authorization: `Bearer ${token}`, accept: "application/json" };
  if (body === undefined) return fetchJson(ctx, { method, url, headers });
  return fetchJson(ctx, { method, url, headers: { ...headers, "content-type": "application/json" }, body: JSON.stringify(body) });
}

function updateCycle(ctx: any, token: string, base: string, args: Args) {
  const url = `${base}/testcycles/${segment(args, "testCycleIdOrKey")}`;
  const existing = send(ctx, token, "GET", url);
  if (!isObject(existing)) return fail("permanent", "the answer could not be read: the test cycle is not an object");
  send(ctx, token, "PUT", url, { ...existing, status: { id: args?.statusId } });
  return {};
}

export function restTool(ctx: any, token: string, base: string) {
  return (name: string, args: unknown) => {
    const given = (isObject(args) ? args : {}) as Args;
    if (name === "zephyr_update_test_cycle") return updateCycle(ctx, token, base, given);
    const route = ROUTES[name] ?? fail("permanent", `the operation \`${name}\` has no REST route`);
    const answer = send(ctx, token, route.method, urlOf(base, route, given), route.body?.(given));
    return answer ?? {};
  };
}
