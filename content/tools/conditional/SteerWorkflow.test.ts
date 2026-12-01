import { expect, test } from "bun:test";
import { effects, execute, spec, summary } from "./SteerWorkflow";

test("it shows what the agent did and hands the request to the host", () => {
  expect(effects(null)).toEqual([]);
  expect(summary({ action: "pause", reason: "missing key" })).toBe("pause · missing key");
  expect(summary({ action: "add", id: "check", step: "work" })).toBe("add · check");
  const asked: any[] = [];
  const ctx = { hosted: { call: (given: any) => (asked.push(given), "done") } };
  expect(execute({ action: "look" }, ctx)).toBe("done");
  expect(asked).toEqual([{ name: spec.name, input: { action: "look" } }]);
  const refused = { hosted: { call: () => { throw new Error("not allowed"); } } };
  expect(execute({ action: "pause" }, refused)).toEqual({ content: "not allowed", isError: true });
});
