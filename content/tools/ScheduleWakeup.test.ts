import { expect, test } from "bun:test";
import { effects, execute, summary } from "./ScheduleWakeup";

function run(input: any, schedule: (asked: any) => any = () => ({ id: "wakeup_1", local: "10:30" })): any {
  return execute(input, { sessions: { schedule } });
}

test("it declares a schedule and is named by its reason", () => {
  expect(effects(null)).toEqual([{ spawn: "schedule" }]);
  expect(summary({ delaySeconds: 1, prompt: "p", reason: "the build takes a while" })).toBe("the build takes a while");
  expect(summary(null)).toBe("");
});

test("the delay is kept within its bounds", () => {
  const asked: any[] = [];
  const keep = (wanted: any) => {
    asked.push(wanted.after);
    return { id: "wakeup_1", local: "10:30" };
  };
  expect(run({ delaySeconds: 5, prompt: "check the build" }, keep)).toBe("Wakeup in 60s: wakeup_1, at 10:30: check the build");
  for (const delaySeconds of [99999.7, 90.9, Number.NaN]) run({ delaySeconds, prompt: "later" }, keep);
  expect(asked).toEqual([60, 3600, 90, 60]);
});

test("a missing field and a full schedule are errors", () => {
  expect(run({ delaySeconds: 90 })).toEqual({ content: "Missing required parameter `prompt`.", isError: true });
  expect(run({ prompt: "x" })).toEqual({ content: "Missing required parameter `delaySeconds`.", isError: true });
  const full = () => {
    throw new Error("At most 50 wakeups can be scheduled.");
  };
  expect(run({ delaySeconds: 90, prompt: "x" }, full)).toEqual({ content: "At most 50 wakeups can be scheduled.", isError: true });
});
