import { expect, test } from "bun:test";
import { effects, execute, summary } from "./Artifact";

const run = (input: any, publish: (asked: any) => any): any => execute(input, { artifacts: { publish } });

test("it reads the file it publishes and is named by its title", () => {
  expect(effects({ file_path: "q3.html" })).toEqual([{ read: "q3.html" }]);
  expect(effects(null)).toEqual([]);
  expect(summary({ file_path: "q3.html", title: " Q3 " })).toBe("Q3");
  expect(summary({ file_path: "q3.html" })).toBe("q3.html");
});

test("what it published is named for the chat", () => {
  let asked: any;
  const said = run({ file_path: "q3.html" }, (given) => ((asked = given), { title: "Sales Q3", kind: "page", id: "0011" }));
  expect(asked).toEqual({ path: "q3.html", title: undefined });
  expect(said).toBe('Published "Sales Q3" (page). The person sees it in the chat and opens it from there.\nArtifact id: 0011');
});

test("a missing path and a refusal are errors", () => {
  expect(run({ file_path: " " }, () => null)).toEqual({ content: "Missing required parameter `file_path`.", isError: true });
  const refused = () => {
    throw new Error("missing.html: not found");
  };
  expect(run({ file_path: "missing.html" }, refused)).toEqual({ content: "missing.html: not found", isError: true });
});
