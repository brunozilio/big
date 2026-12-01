import { expect, test } from "bun:test";

import { called, described, drive, ofKind } from "../../plugin-tests/workflow.ts";
import "./btw.ts";

const NAME = "pergunta";

const item = { id: "i9", workflow: NAME, title: "swagger", labels: [], branch: null, description: "o swagger está atualizado?", input: null };

test("the workflow answers side questions and only their route picks it", async () => {
  const found = await described(NAME);
  expect(found.accepts).toEqual([]);
  expect(found.aside).toBe(true);
  expect(found.statuses).toEqual(["Conversando", "Feito"]);
});

test("a side question talks in the application's folder until the person closes it", async () => {
  let waits = 0;
  const { result, asked } = await drive(NAME, item, (command) => {
    if (command.kind === "agent") return { session: "s9", text: "sim" };
    if (command.kind === "wait.human") return { action: (waits += 1) < 2 ? "other" : "close" };
    return command.kind === "status.set" ? null : undefined;
  });
  expect(result.state).toBe("completed");
  const ran = ofKind(asked, "agent");
  expect(ran).toHaveLength(1);
  expect(ran[0].args.inPlace).toBe(true);
  expect(ran[0].args.mode).toBe("plan");
  expect(ran[0].args.worktree ?? null).toBeNull();
  expect(ran[0].args.input.prompt).toBe("o swagger está atualizado?");
  expect(ofKind(asked, "status.set").map((command) => command.args.name)).toEqual(["Conversando", "Feito"]);
  expect(called(asked)).toEqual([]);
});

test("the person talks to the agent they chose, or to the one of the workflow", async () => {
  const talkedTo = async (extra) => {
    const { asked } = await drive(NAME, { ...item, ...extra }, (command) => {
      if (command.kind === "agent") return { session: "s9", text: "sim" };
      if (command.kind === "wait.human") return { action: "close" };
      return command.kind === "status.set" ? null : undefined;
    });
    return ofKind(asked, "agent")[0].args.name;
  };
  expect(await talkedTo({ agent: "researcher" })).toBe("researcher");
  expect(await talkedTo({ agent: "  " })).toBe("aside");
  expect(await talkedTo({})).toBe("aside");
});

test("a conversation that already began elsewhere is kept as it is, without another agent", async () => {
  const begun = { ...item, session: "s-terminal" };
  const { result, asked } = await drive(NAME, begun, (command) => {
    if (command.kind === "wait.human") return { action: "close" };
    return command.kind === "status.set" ? null : undefined;
  });
  expect(result.state).toBe("completed");
  expect(ofKind(asked, "agent")).toEqual([]);
  expect(JSON.stringify(ofKind(asked, "wait.human")[0].args.view)).toContain("s-terminal");
});
