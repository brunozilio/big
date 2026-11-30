import { expect, test } from "bun:test";
import { effects, execute, summary } from "./NotebookEdit";

const NOTEBOOK = `{"cells":[
    {"cell_type":"markdown","id":"a","metadata":{},"source":["# Title\\n"]},
    {"cell_type":"code","id":"b","metadata":{},"execution_count":1,"source":["print(1)\\n","x = 2"],
     "outputs":[{"output_type":"stream","name":"stdout","text":["1\\n"]}]}
],"metadata":{},"nbformat":4,"nbformat_minor":5}`;

function run(text: string | null, change: Record<string, unknown>, freshness = "fresh") {
  const calls: string[] = [];
  let written = text;
  const ctx = {
    files: {
      place: ({ path }: any) => ({ full: `/w/${path}` }),
      freshness: () => freshness,
      checkpoint: () => {
        calls.push("checkpoint");
        return "";
      },
      markRead: () => calls.push("markRead"),
    },
    fs: {
      read: () => ({ text }),
      write: (asked: any) => {
        calls.push("write");
        written = asked.text;
      },
    },
  };
  const out: any = execute({ notebook_path: "n.ipynb", ...change } as any, ctx);
  const failed = typeof out === "object";
  return { content: failed ? out.content : out, failed, calls, text: written as string };
}

const cells = (text: string): any[] => JSON.parse(text).cells;

test("it declares the file it writes", () => {
  expect(effects({ notebook_path: "n" })).toEqual([{ write: "n" }]);
  expect(effects(null)).toEqual([{ edits: true }]);
  expect(summary({ notebook_path: "n" })).toBe("n");
  expect(execute({} as any, {})).toEqual({ content: "Missing required parameter `notebook_path`.", isError: true });
});

test("a cell is replaced, inserted or deleted", () => {
  const replaced = run(NOTEBOOK, { cell_number: 1, new_source: "print(3)" });
  expect(replaced.content).toBe("Updated /w/n.ipynb.");
  expect(replaced.calls).toEqual(["checkpoint", "write", "markRead"]);
  expect(cells(replaced.text)[1]).toEqual({ cell_type: "code", id: "b", metadata: {}, execution_count: null, source: ["print(3)"], outputs: [] });
  const inserted = run(NOTEBOOK, { edit_mode: "insert", cell_number: 0, new_source: "y = 1\nz", cell_type: "code" });
  expect(cells(inserted.text)[1]).toEqual({ cell_type: "code", metadata: {}, source: ["y = 1\n", "z"], outputs: [], execution_count: null });
  expect(cells(run(NOTEBOOK, { edit_mode: "delete", cell_number: 0 }).text).map((cell) => cell.id)).toEqual(["b"]);
});

test("what cannot be changed is refused and nothing is written", () => {
  const refused: [Record<string, unknown>, string][] = [
    [{ edit_mode: "delete", cell_number: 9 }, "the notebook has 2 cells"],
    [{ edit_mode: "delete" }, "delete needs cell_number"],
    [{ new_source: "x" }, "replace needs cell_number"],
    [{ cell_number: 7 }, "the notebook has no cell 7"],
    [{ edit_mode: "swap", cell_number: 0 }, "unknown edit_mode swap"],
  ];
  for (const [change, why] of refused) expect(run(NOTEBOOK, change)).toMatchObject({ content: why, failed: true, calls: [] });
  expect(run(NOTEBOOK, { cell_number: 0 }, "unread")).toMatchObject({ content: "Read the notebook before editing it.", failed: true, calls: [] });
  expect(run(NOTEBOOK, { cell_number: 0 }, "changed").content).toContain("changed on disk since you last read it");
  expect(run("{", { cell_number: 0 }).content).toStartWith("not a notebook: ");
  expect(run("{}", { cell_number: 0 }).content).toBe("not a notebook: no cells");
  expect(run(null, { cell_number: 0 }).content).toContain("valid UTF-8");
});

test("an edited notebook is pretty printed in the order its keys came", () => {
  const edited = run(NOTEBOOK, { cell_number: 1, new_source: "print(3)" }).text;
  const expected = JSON.parse(NOTEBOOK);
  Object.assign(expected.cells[1], { source: ["print(3)"], outputs: [], execution_count: null });
  expect(JSON.parse(edited)).toEqual(expected);
  expect(edited).toStartWith('{\n  "cells": [\n    {\n      "cell_type": "markdown",\n      "id": "a"');
});

test("an edited notebook keeps its line endings and trailing newline state", () => {
  const edited = run(`${NOTEBOOK.replaceAll("\n", "\r\n")}\r\n`, { cell_number: 1, new_source: "print(3)\nprint(4)" }).text;
  expect(edited).toEndWith("}\r\n");
  expect(edited.split("\n").length).toBe(edited.split("\r\n").length);
  expect(cells(edited)[1].source).toEqual(["print(3)\n", "print(4)"]);
  const bare = run(NOTEBOOK, { cell_number: 1, new_source: "print(3)" }).text;
  expect(bare).toEndWith("}");
  expect(bare).not.toContain("\r");
});
