import { workflow } from "sdk";
import { act, deliver, review, verify } from "workflows/steps/general.js";

type Item = { title: string };

const entryOf = (item: Item) => /\d+/.exec(item.title)?.[0] ?? "";

export default workflow({
  schema_version: 1,
  name: "settlement",
  accepts: [],
  triggers: [],
  steps: [
    act({ id: "entry", run: (item: Item, ctx) => ctx.call("books", "entry", { entry: entryOf(item) }) }),
    verify({ id: "check", criterion: [{ name: "Total", check: (_item: Item, ctx) => ({ met: ctx.output("entry").result.total > 0, reason: "ok" }) }] }),
    review({ id: "approval", of: "check", onChanges: "entry" }),
    deliver({ capability: "books", action: "settle", args: (item: Item) => ({ entry: entryOf(item) }) }),
  ],
});
