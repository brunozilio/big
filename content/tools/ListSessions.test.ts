import { expect, test } from "bun:test";
import { effects, execute, spec, summary } from "./ListSessions";

const run = (peers: any[]) => execute({}, { sessions: { peers: () => peers } });

test("it names this session and the others with their folders", () => {
  expect(effects({})).toEqual([]);
  expect(summary({})).toBe("");
  expect(spec.description({ brand: { NAME: "Product" } })).toContain("other Product sessions");
  expect(run([])).toBe("This session is unnamed; no other session is open.");
  const me = { name: "api-1", cwd: "/work/api", me: true };
  expect(run([me])).toBe("This session is api-1; no other session is open.");
  expect(run([me, { name: "web-2", cwd: "/work/web", me: false }])).toBe("This session is api-1. Others:\nweb-2 (/work/web)");
});
