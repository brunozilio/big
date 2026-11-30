import type { ShellOutput } from "../sdk/shell.ts";

export const output: ShellOutput = {
  schema_version: 1,
  plain_env: { NO_COLOR: "1", CLICOLOR: "0" },
  filters: [
    {
      name: "git",
      commands: ["git"],
      hides: "hints, progress",
      noise: [
        "^\\(use \"git ",
        "^\\(commit or discard the untracked or modified content",
        "^(remote: )?(Enumerating objects:|Counting objects:|Compressing objects:|Writing objects:|Receiving objects:|Resolving deltas:|Unpacking objects:|Delta compression using)",
        "^(remote: )?Total .*\\(delta ",
      ],
    },
  ],
};
