import { expect, test } from "bun:test";
import { effects, execute, summary } from "./Watch";

const started = (answer: any): any => execute({ tool: "Read" }, { watch: { start: () => answer } });

test("it starts a watch and is named by what it waits for", () => {
  expect(effects(null)).toEqual([{ spawn: "watch" }]);
  expect(summary({ tool: "Read", description: "the record closes" })).toBe("the record closes");
  expect(summary({ tool: "Read" })).toBe("Read");
  expect(summary(null)).toBe("");
});

test("a started watch tells the agent to end its turn", () => {
  const said = started({ status: "watching", id: "watch_1", explained: "Read every 60s" });
  expect(said).toStartWith("Watching as watch_1: Read every 60s.");
  expect(said).toContain("End your turn now");
});

test("every other end is told as it is", () => {
  expect(started({ status: "met", told: "It reads: Done." })).toBe("Already true on the first check, so nothing is watched. It reads: Done.");
  const failed = (answer: any) => expect(started(answer)).toMatchObject({ isError: true, content: expect.any(String) });
  for (const status of ["refused", "missing", "unloaded", "unwatchable", "blocked", "failed"]) failed({ status, tool: "Bash", reason: "why" });
  expect(started({ status: "refused", reason: "why" }).content).toBe("why");
  expect(started({ status: "unwatchable", tool: "Bash" }).content).toStartWith("Bash cannot be watched");
  expect(started({ status: "unloaded", tool: "X" }).content).toContain("ToolSearch");
  expect(started({ status: "blocked", reason: "why" }).content).toBe("Nothing is watched. why");
  expect(started({ status: "failed", reason: "why" }).content).toBe("The first check failed, so nothing is watched: why");
});
