import { alters, looks, object, read, write } from "sdk/connectors/contracts.ts";
import { unknownAction } from "sdk/connectors/index.ts";

export function provider() {
  return {
    schema_version: 2,
    name: "Books",
    capabilities: ["books"],
    auth: { kind: "token", fields: [] },
    actions: [
      read("books.entry", object([["entry", "string"]]), object([["entry", "string"], ["total", "number"]]), looks()),
      write("books.settle", object([["entry", "string"]]), object([["ref", "string"]]), "native", alters("high", "compensate")),
    ],
  };
}

export function call({ action, args }: { action: string; args: { entry: string } }) {
  if (action === "books.entry") return { entry: args.entry, total: 120 };
  if (action === "books.settle") return { ref: `SET-${args.entry}` };
  return unknownAction(action);
}
