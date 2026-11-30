import { expect, test } from "bun:test";
import { effects, execute, offered, spec, summary } from "./Worklog";

const ITEM = {
  id: "i-1",
  title: "Fix sign-in",
  workflow: "feature",
  owner: "u-ana",
  group: "in_progress",
  ended: false,
  updated_ms: 0,
  steps: [{ id: "plan", state: "passed", attempt: 1 }],
  checkpoint: {
    work_done: [{ kind: "step", step: "plan", state: "passed", at_ms: Date.UTC(2026, 0, 2, 3, 4) }],
    next_steps: [{ kind: "running", step: "build" }, { kind: "impediment", reason: "no access" }],
  },
  cost: { usd: 1.5, unpriced_calls: 2 },
};

const run = (input: any, worklog: any): any => execute(input, { worklog });

test("it is offered with a work log and reads only", () => {
  expect(offered({ services: { worklog: true } })).toBe(true);
  expect(offered({})).toBe(false);
  expect(effects(null)).toEqual([]);
  expect(spec.profile.effects).toEqual(["read"]);
  expect(summary({ action: "item", item: "i-1" })).toBe("item i-1");
});

test("the items of a period show what was done and what is left", () => {
  let asked: any;
  const said = run({ action: "items", days: 2 }, { items: (period: any) => ((asked = period), [ITEM]) });
  expect(asked.until_ms - asked.since_ms).toBe(2 * 24 * 60 * 60 * 1000);
  expect(said).toContain("Fix sign-in [i-1] feature, in progress, owner u-ana");
  expect(said).toContain("cost $1.50 + 2 unpriced calls");
  expect(said).toContain("\n  done: 2026-01-02 03:04 step plan passed");
  expect(said).toContain("\n  next: build running\n  next: blocked: no access");
  expect(run({ action: "items" }, { items: () => [] })).toContain("No work item");
});

test("one item reads its whole life and the cost is added up", () => {
  let asked: any;
  expect(run({ action: "item", item: "i-1" }, { item: (period: any) => ((asked = period), ITEM) })).toContain("\n  step plan passed, attempt 1");
  expect(asked).toMatchObject({ since_ms: 0, item: "i-1" });
  const spend = { usd: 2, unpriced_calls: 0 };
  const cost = { ...spend, since_ms: 0, until_ms: 0, conversations: { usd: 1, unpriced_calls: 0 }, items: [{ ...spend, id: "i-1", title: "Fix", steps: [{ ...spend, step: "plan" }] }] };
  expect(run({ action: "cost" }, { cost: () => cost })).toContain("conversations $1.00\n  Fix [i-1] $2.00: plan $2.00");
});

test("what the log refuses comes back as an error", () => {
  const refused = () => {
    throw new Error("reading it needs the admin grant");
  };
  expect(run({ action: "items", person: "u-bia" }, { items: refused })).toEqual({ content: "reading it needs the admin grant", isError: true });
  expect(run({ action: "items", since: "soon" }, {})).toEqual({ content: "soon is not a date", isError: true });
  expect(run({ action: "other" }, {})).toEqual({ content: "Unknown action other.", isError: true });
});
