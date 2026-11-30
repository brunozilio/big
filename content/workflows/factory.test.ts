import { expect, test } from "bun:test";

import { type Command, described, drive, ofKind } from "../../plugin-tests/workflow.ts";
import "./factory-evals.ts";
import "./factory-tune.ts";

const ORIGIN = "orig:trial:1:escape:read:1";

const CASE = JSON.stringify({ name: "login", origin: ORIGIN, commit: "bad1", command: "test login" });

const finding = { id: ORIGIN, kind: "escape", gate: "trial", caught_by: "read", detail: { caught: { body: "quebrou o login" } } };

const item = (autonomy: string, dir: string | null = ".home") => ({
  id: "i1", workflow: "factory-evals", title: "Avaliação", labels: [], branch: "item/i1", issue: null,
  factory: {
    kind: "factory.gate.escaped", subject: ORIGIN, autonomy, origin: "orig", base: "/home/u/factories/acme", chain: ["acme"], dir,
    data: { workflow: "entrega", step: "make", gate: "trial", caught_by: "read", findings: [finding] },
  },
});

function exec(args: any, catches: boolean, listed: string) {
  const { command, env = {} } = args;
  if (typeof env.EVALS === "string") return [0, listed];
  if (typeof env.COMMIT === "string") return [catches ? 1 : 0, "rodou no commit"];
  if (command.includes("merge-base")) return [0, "base0\n"];
  return [0, typeof env.TARGET === "string" ? "evals/login.json\n" : "ok"];
}

function host(catches: boolean, listed: string, human = "approve") {
  return (command: Command): unknown => {
    if (command.kind === "agent") return { text: "Resumo: caso novo", session: "s1", output: { branch: "item/i1" } };
    if (command.kind === "wait.human") return { action: human, values: {}, by: "ana" };
    if (command.kind === "child") return { tuned: true };
    if (command.kind !== "exec") return null;
    const [code, output] = exec(command.args, catches, listed);
    return { code, output, stdout: output, stderr: "" };
  };
}

const commandsOf = (asked: Command[]) => ofKind(asked, "exec").map((command) => command.args);

test("the loops declare the events that open them", async () => {
  for (const [name, kind] of [["factory-tune", "factory.step.recurring"], ["factory-evals", "factory.gate.escaped"]]) {
    const found = await described(name);
    expect(found.triggers[0].kind).toBe(kind);
    expect(found.steps.length).toBeGreaterThanOrEqual(4);
  }
});

test("the meta loop writes a case, checks it, promotes it into the base factory and hands off the gate", async () => {
  const { result, asked } = await drive("factory-evals", item("near"), host(true, `evals/login.json\t${CASE}\n`));
  expect(result.state).toBe("completed");
  const agents = ofKind(asked, "agent");
  expect(agents).toHaveLength(1);
  expect(agents[0].args.name).toBe("eval-engineer");
  expect(agents[0].args.input.prompt).toContain("quebrou o login");
  expect(agents[0].args.input.prompt).toContain(".home/evals/");
  expect(ofKind(asked, "wait.human")).toHaveLength(1);
  const execs = commandsOf(asked);
  expect(execs.some((args) => args.env?.EVALS === ".home/evals")).toBe(true);
  expect(execs.some((args) => args.env?.COMMIT === "bad1")).toBe(true);
  expect(execs.some((args) => args.command === "test login")).toBe(true);
  const inherit = execs.find((args) => typeof args.env?.TARGET === "string");
  expect([inherit.env.TARGET, inherit.env.BASE, inherit.env.DIR]).toEqual(["/home/u/factories/acme", "base0", ".home"]);
  const child = ofKind(asked, "child");
  expect(child).toHaveLength(1);
  expect(child[0].args.workflow).toBe("factory-tune");
  expect(child[0].args.input.factory.data.step).toBe("trial");
});

test("rejecting the promotion cancels the item without merging", async () => {
  const { result, asked } = await drive("factory-evals", item("near"), host(true, `evals/login.json\t${CASE}\n`, "reject"));
  expect(result.state).toBe("cancelled");
  expect(commandsOf(asked).some((args) => args.command.includes("merge --no-ff"))).toBe(false);
  expect(ofKind(asked, "child")).toEqual([]);
});

const evals = { step: "evals", options: { requireOrigin: true } };

test("an eval fails when the detector misses the defect, a case is missing or a case file is broken", async () => {
  const missing = await drive(evals, item("near"), host(true, ""));
  expect(missing.result.result.outcome).toBe("failed");
  expect(missing.result.result.data.missing).toEqual([ORIGIN]);
  const blind = await drive(evals, item("near"), host(false, `f\t${CASE}\n`));
  expect(blind.result.result.outcome).toBe("failed");
  const broken = await drive(evals, item("near"), host(true, `f\t${CASE}\nbroken\t{\n`));
  expect(broken.result.result.outcome).toBe("failed");
});

test("without the folder the factory lives in the evals fail instead of guessing one", async () => {
  const { result, asked } = await drive(evals, item("near", null), host(true, `f\t${CASE}\n`));
  expect(result.result.outcome).toBe("failed");
  expect(ofKind(asked, "exec")).toEqual([]);
});

test("autonomy decides where the human stands", async () => {
  const out = await drive("factory-evals", item("out"), host(true, `f\t${CASE}\n`));
  expect(out.result.state).toBe("completed");
  expect(ofKind(out.asked, "wait.human")).toEqual([]);
  const { asked } = await drive("factory-evals", item("in"), host(true, `f\t${CASE}\n`));
  const waits = ofKind(asked, "wait.human");
  expect(waits).toHaveLength(2);
  expect(JSON.stringify(waits[0].args.view)).toContain("quebrou o login");
});
