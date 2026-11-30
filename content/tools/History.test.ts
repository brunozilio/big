import { expect, test } from "bun:test";
import { effects, execute, offered, summary } from "./History";

const SESSION = { session: "0123456789abcdef", kept_in: "current", title: "Deploy", cwd: "/work", updated_ms: Date.UTC(2026, 0, 2) };

const run = (input: any, history: any): any => execute(input, { history });

test("it is offered with a history and reads only", () => {
  expect(offered({ services: { history: true } })).toBe(true);
  expect(offered({})).toBe(false);
  expect(effects(null)).toEqual([]);
  expect(summary({ action: "read", session: "ab" })).toBe("read ab");
  expect(summary({ action: "search", text: "deploy" })).toBe("search deploy");
});

test("a search names the session and the turn it found", () => {
  const said = run({ action: "search", text: "x" }, { search: () => [{ ...SESSION, role: "user", turn: 3, excerpt: "the deploy" }] });
  expect(said).toBe('0123456789ab "Deploy" in /work, last 2026-01-02 00:00\n  user, turn 3: the deploy');
  expect(run({ action: "search" }, { search: () => [] })).toStartWith("Nothing found.");
  expect(run({ action: "sessions" }, { sessions: () => [{ ...SESSION, kept_in: "Older" }] })).toEndWith("[kept as Older]");
});

test("a reading says how much is left and where the app keeps its data", () => {
  const kept = { ...SESSION, total: 5, turns: [{ turn: 1, role: "user", text: "hi" }] };
  expect(run({ action: "read", session: "0123" }, { read: () => kept })).toEndWith("5 turns\n[1] user: hi\n… 3 more turns; read from 2.");
  expect(run({ action: "places" }, { places: () => [{ name: "logs", path: "/l", holds: "what happened", exists: false }] })).toBe(
    "logs: /l (not there)\n  what happened",
  );
  expect(run({ action: "other" }, {})).toEqual({ content: "Unknown action other.", isError: true });
});
