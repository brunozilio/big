import { expect, test } from "bun:test";

import { checkedCall, connector, creds, refusal } from "../../../plugin-tests/connector.ts";
import * as holidays from "./index.ts";

const days = (config = {}) => connector(holidays, { config });

test("the holidays of the span come in order with the extras and the weekend", () => {
  const calendar = days({ extra: "2026-12-24=Eve, nonsense" });
  const answer = checkedCall(calendar, "calendar.holidays", { from: "2026-12-20", to: "2026-12-31" });
  expect(answer.holidays).toEqual([{ date: "2026-12-24", name: "Eve" }, { date: "2026-12-25", name: "Natal" }]);
  expect(answer.weekend).toEqual([6, 7]);
  const given = calendar.call("calendar.holidays", { from: "2026-12-30", to: "2026-12-31" }, creds("", { extra: "2026-12-31=Last" }));
  expect(given.holidays).toEqual([{ date: "2026-12-31", name: "Last" }]);
});

test("the moving holiday follows Easter", () => {
  expect([holidays.easter(2026), holidays.easter(2027)]).toEqual(["2026-04-05", "2027-03-28"]);
  expect(holidays.national(2026).at(-1)).toEqual({ date: "2026-04-03", name: "Paixão de Cristo" });
});

test("a bad span and an unknown action are refused", () => {
  const calendar = days();
  for (const span of [{ from: "20/12/2026", to: "2026-12-31" }, { from: "2026-12-31", to: "2026-01-01" }, { from: "2000-01-01", to: "2026-01-01" }]) {
    expect(refusal(() => calendar.call("calendar.holidays", span)).kind).toBe("permanent");
  }
  expect(refusal(() => calendar.call("calendar.other")).kind).toBe("permanent");
  expect(calendar.descriptor().capabilities).toEqual(["calendar"]);
});
