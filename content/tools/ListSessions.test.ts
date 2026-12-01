import { expect, test } from "bun:test";
import { effects, execute, offered, spec, summary } from "./ListSessions";

const reset = {
  id: "i-2", title: "Password reset", goal: "Send the reset mail", application: "Shop", workflow: "default",
  branch: "feature/reset", step: "develop", state: "running",
};
const run = (tasks: any[], input: any = {}) => {
  const asked: any[] = [];
  const said = execute(input, { sessions: { peers: (given: any) => (asked.push(given), tasks) } });
  return { said, asked };
};

test("it names the other tasks with what they do and where", () => {
  expect(effects({})).toEqual([]);
  expect(summary({})).toBe("");
  expect(summary({ query: "reset" })).toBe("reset");
  expect(offered({ services: { mail: true } })).toBe(true);
  expect(offered({ services: {} })).toBe(false);
  expect(spec.description({ brand: { NAME: "Product" } })).toContain("other Product tasks");
  expect(run([]).said).toBe("No other task or conversation is open.");
  expect(run([], { query: " login " })).toEqual({ said: 'No other open task or conversation matches "login".', asked: [{ query: "login" }] });
  const line = "- Password reset (id i-2; Shop, default, feature/reset, develop, running)\n  Send the reset mail";
  expect(run([reset]).said).toBe(line);
  expect(run([{ ...reset, goal: "", step: "" }]).said).toBe("- Password reset (id i-2; Shop, default, feature/reset, running)");
});
