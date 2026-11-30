import { expect, test } from "bun:test";

import { type Command, called, described, drive, ofKind } from "../../plugin-tests/workflow.ts";
import "./invoice-match.ts";

const NAME = "nf-pedido";

const item = (number: string) => ({ id: `nf${number}`, workflow: NAME, title: `Conferir NF ${number}`, labels: [], branch: null, issue: null, input: null });

const party = { document: "12.345.678/0001-90", name: "Metalúrgica Andrade Ltda" };

const lines = (sheet: number) => [
  { code: "PAR-M8", description: "Parafuso sextavado M8 x 30", quantity: 2000, unit_price: 0.42 },
  { code: "CHP-3", description: "Chapa de aço 3 mm", quantity: 10, unit_price: sheet },
];

const invoice = (number: string, sheet: number) => ({ number, series: "1", issuer: party, order: "4500012345", total: 840 + sheet * 10, lines: lines(sheet) });

const order = (sheet: number) => ({
  number: "4500012345",
  status: "approved",
  tolerance: 0.02,
  supplier: party,
  total: 840 + sheet * 10,
  lines: lines(sheet).map((line) => ({ ...line, received: line.quantity })),
});

function purchasing(billed: any, orders: any[]) {
  let read = 0;
  return (command: Command): unknown => {
    if (command.kind === "wait.human") {
      const buttons = (command.args.view ?? []).flatMap((block: any) => block.buttons ?? []);
      return { action: buttons.some((button: any) => button.id === "continue") ? "continue" : "approve", values: {}, by: "ana" };
    }
    if (command.kind !== "call") return null;
    const { action, args } = command.args;
    if (action === "invoice") return billed;
    if (action === "order") return orders[Math.min(read++, orders.length - 1)];
    if (action === "match") return { invoice: args.invoice, status: "matched" };
    if (action === "release") return { invoice: args.invoice, status: "released", due: "2026-12-26" };
    return {};
  };
}

const viewOf = (command: Command) => JSON.stringify(command.args.view);

test("the workflow declares its steps and holds when the match fails", async () => {
  const { steps } = await described(NAME);
  expect(steps.map((step: any) => step.step)).toEqual(["wait", "act", "verify", "assess", "act", "deliver"]);
  expect(steps[2].options.onFail).toBe("hold");
});

test("an invoice that matches its order is approved by a person and released", async () => {
  const { result, asked } = await drive(NAME, item("4521"), purchasing(invoice("4521", 389.9), [order(389.9)]));
  expect(result.state).toBe("completed");
  expect(called(asked)).toEqual(["invoice", "order", "match", "release"]);
  expect(ofKind(asked, "call")[0].args.args.invoice).toBe("4521");
  const humans = ofKind(asked, "wait.human");
  expect(humans).toHaveLength(1);
  expect(viewOf(humans[0])).toContain("✓ Preço");
  expect(viewOf(humans[0])).toContain("✓ Mesmo fornecedor");
  expect([...ofKind(asked, "exec"), ...ofKind(asked, "agent")]).toEqual([]);
});

test("a price off the tolerance waits for a fix and is checked again", async () => {
  const { result, asked } = await drive(NAME, item("4533"), purchasing(invoice("4533", 412.5), [order(389.9), order(412.5)]));
  expect(result.state).toBe("completed");
  expect(called(asked)).toEqual(["invoice", "order", "invoice", "order", "match", "release"]);
  expect(viewOf(ofKind(asked, "wait.human")[0])).toContain("Conferir de novo");
});

test("an invoice that never matches stops after its retries and asks a person", async () => {
  const answered = purchasing(invoice("4533", 412.5), [order(389.9)]);
  let decided = false;
  const { result, asked } = await drive(NAME, item("4533"), (command) => {
    if (command.kind !== "wait.human" || !viewOf(command).includes('"cancel"')) return answered(command);
    decided = true;
    return { action: "cancel", values: {}, by: "ana" };
  });
  expect(decided).toBe(true);
  expect(result.state).toBe("cancelled");
  expect(called(asked).filter((action) => action === "order")).toHaveLength(3);
  expect(called(asked)).not.toContain("release");
});
