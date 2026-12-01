import { expect, test } from "bun:test";
import { effects, execute, offered, spec, summary } from "./OpenTask";

const task = { title: "Corrigir o botão", description: "Some no celular" };

test("it is offered where tasks can be opened and names the task it opens", () => {
  expect(offered({ services: { desk: true } })).toBe(true);
  expect(offered({})).toBe(false);
  expect(effects(null)).toEqual([]);
  expect(summary(task)).toBe("Corrigir o botão");
  expect(spec.input.required).toEqual(["title", "description"]);
});

test("it opens what was asked and says which task it is", () => {
  let asked: unknown;
  const desk = { open: (input: unknown) => ((asked = input), { id: "i-1", title: task.title, workflow: "feature" }) };
  expect(execute(task, { desk })).toBe('Opened "Corrigir o botão" [i-1] in feature.');
  expect(asked).toEqual(task);
});

test("what the desk refuses comes back as an error", () => {
  const desk = { open: () => { throw new Error("only a conversation opens tasks"); } };
  expect(execute(task, { desk })).toEqual({ content: "only a conversation opens tasks", isError: true });
});
