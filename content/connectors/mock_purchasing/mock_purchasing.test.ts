import { expect, test } from "bun:test";

import { checkedCall, connector, refusal } from "../../../plugin-tests/connector.ts";
import * as purchasing from "./index.ts";

const books = () => connector(purchasing, { now: 1_795_000_000 });

test("an invoice cites its order and both carry lines and totals", () => {
  const system = books();
  const invoice = checkedCall(system, "purchasing.invoice", { invoice: "4521" });
  expect([invoice.order, invoice.total, invoice.key.length, invoice.status]).toEqual(["4500012345", 4899, 44, "received"]);
  const order = checkedCall(system, "purchasing.order", { order: "4500012345" });
  expect([order.status, order.total]).toEqual(["approved", 4899]);
  expect(order.supplier.document).toBe(invoice.issuer.document);
  for (const line of order.lines) expect([typeof line.received, typeof line.total]).toEqual(["number", "number"]);
});

test("the seeded invoices diverge from their orders the way real ones do", () => {
  const system = books();
  const priced = system.call("purchasing.invoice", { invoice: "4533" });
  expect(priced.lines.find((line: any) => line.code === "CHP-3").unit_price).toBe(412.5);
  expect(system.call("purchasing.invoice", { invoice: "4540" }).issuer.document).not.toBe(priced.issuer.document);
  const pending = system.call("purchasing.invoice", { invoice: "4547" });
  expect(system.call("purchasing.order", { order: pending.order }).status).toBe("awaiting_approval");
  expect(refusal(() => system.call("purchasing.invoice", { invoice: "9999" })).kind).toBe("permanent");
});

test("an invoice is released only after it is matched to its order", () => {
  const system = books();
  expect(refusal(() => system.call("purchasing.release", { invoice: "4521" })).kind).toBe("conflict");
  expect(refusal(() => system.call("purchasing.match", { invoice: "4521", order: "4500012399" })).kind).toBe("conflict");
  expect(checkedCall(system, "purchasing.match", { invoice: "4521", order: "4500012345" }).status).toBe("matched");
  const released = checkedCall(system, "purchasing.release", { invoice: "4521" });
  expect([released.status, released.ref, released.due.length]).toEqual(["released", "PAG-4521", 10]);
  expect(system.call("purchasing.invoice", { invoice: "4521" }).status).toBe("released");
});

test("what it records is kept between calls and belongs to its own key", () => {
  const system = books();
  expect(system.descriptor().key).toBe("mock-purchasing");
  expect(system.action("purchasing.release").effects).toEqual(["write", "money"]);
  system.call("purchasing.match", { invoice: "4521", order: "4500012345" });
  expect([...system.host.memory.keys()]).toEqual(["mock-purchasing:ledger"]);
});
