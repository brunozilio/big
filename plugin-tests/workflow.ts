import { expect } from "bun:test";

export type Command = { seq: number; kind: string; args?: any; [key: string]: any };

export type Reply = (command: Command) => unknown;

const plain = (value: unknown): any => JSON.parse(JSON.stringify(value ?? null));

export type Target = { workflow: string } | { step: string; options?: unknown };

const targetOf = (named: string | Target): Target => (typeof named === "string" ? { workflow: named } : named);

async function activated(named: string | Target, item: any, journal: unknown[]): Promise<any> {
  const { host } = await import("../content/sdk/index.js");
  return plain(await host.activate(plain({ item, journal, start: 1000, seed: item.id, target: targetOf(named) })));
}

export async function described(name: string): Promise<any> {
  const { host } = await import("../content/sdk/index.js");
  return plain(host.describe()).workflows.find((found: any) => found.name === name);
}

export async function drive(name: string | Target, item: any, reply: Reply): Promise<{ result: any; asked: Command[] }> {
  const journal: unknown[] = [];
  const asked: Command[] = [];
  for (let round = 0; round < 200; round += 1) {
    const result = await activated(name, item, journal);
    if (result.state !== "running") {
      expect(await activated(name, item, journal)).toEqual(result);
      return { result, asked };
    }
    let answered = false;
    for (const command of result.pending as Command[]) {
      if (!asked.some((known) => known.seq === command.seq)) asked.push(command);
      const value = reply(command);
      if (value === undefined) continue;
      answered = true;
      journal.push({ seq: command.seq, kind: command.kind, ok: plain(value), at: 2000 + round });
    }
    if (!answered) throw new Error(`nothing answered ${JSON.stringify(result)}`);
  }
  throw new Error("the workflow never ended");
}

export const ofKind = (asked: Command[], kind: string): Command[] => asked.filter((command) => command.kind === kind);

export const called = (asked: Command[]): string[] => ofKind(asked, "call").map((command) => command.args.action);
