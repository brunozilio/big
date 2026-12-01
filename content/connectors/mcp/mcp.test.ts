import { expect, test } from "bun:test";

import { connector, creds } from "../../../plugin-tests/connector.ts";
import * as mcp from "./index.ts";

const SERVER = "https://tools.test/mcp";

const safe = { net: { safeEndpoint: ({ url }: { url: string }) => url.startsWith("https://") || url.startsWith("http://localhost"), site: () => "tools.test" } };

test("the person enters the address and the name, and only a safe address passes", () => {
  const declared = connector(mcp).signIn("fields", { language: "en" });
  expect(declared.map((field: any) => field.name)).toEqual(["url", "label", "client_name", "client_version", "user_agent"]);
  expect(declared.slice(0, 2).some((field: any) => field.optional)).toBe(false);
  expect(declared.slice(2).every((field: any) => field.optional)).toBe(true);
  expect(mcp.enteredUrl(safe, { url: ` ${SERVER} ` }, "en")).toBe(SERVER);
  expect(() => mcp.enteredUrl(safe, { url: "http://tools.test/mcp" }, "pt-BR")).toThrow("https");
  expect(() => mcp.enteredUrl(safe, {}, "en")).toThrow("address");
});

test("it is shown as a custom connection in each language", () => {
  const told = ["en", "es", "pt-BR"].map((language) => mcp.presentation({ language: language as any }));
  expect(told.every((look) => look.custom && look.group === "customization")).toBe(true);
  expect(new Set(told.map((look) => look.description)).size).toBe(3);
});

test("an unnamed server is named after its host", () => {
  const ctx = { ...safe, mcp: { tools: () => ["search", "create"] } };
  const [named] = mcp.accounts({ creds: creds("at", { url: SERVER, label: "Tracker" }) }, ctx);
  expect(named).toEqual({ id: SERVER, label: "Tracker", settings: { url: SERVER, shown: { tools: 2, host: "tools.test" } } });
  expect(mcp.accounts({ creds: creds("", { url: SERVER }) }, ctx)[0].label).toBe("tools.test");
});
