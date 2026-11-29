export const spec = {
  name: "Outline",
  input: {
    additionalProperties: false,
    properties: { file_path: { description: "The file to outline.", type: "string" } },
    required: ["file_path"],
    type: "object",
  },
  description: "Lists the symbols the file's language server declares in it.",
  profile: { effects: ["read"], risk: "low", reversible: true, untrusted: false, sensitive: false },
};

export function effects(input) {
  return typeof input?.file_path === "string" ? [{ read: input.file_path }, { installFor: input.file_path }] : [];
}

export function offered(ctx) {
  return ctx.services?.lsp === true;
}

export function summary(input) {
  return typeof input?.file_path === "string" ? input.file_path : "";
}

function listed(answer) {
  const symbols = Array.isArray(answer) ? answer : [];
  return symbols.map((symbol) => `${symbol.name} (line ${(symbol.range?.start?.line ?? 0) + 1})`);
}

export function execute(input, ctx) {
  try {
    const opened = ctx.lsp.open({ path: input.file_path });
    const reply = ctx.lsp.request({ path: input.file_path, method: "textDocument/documentSymbol", params: { textDocument: { uri: opened.uri } } });
    if ("failed" in reply) return { content: reply.failed, isError: true };
    const names = listed(reply.answer);
    const answer = names.length === 0 ? `No symbols in ${opened.file}.` : `${opened.file}: ${names.join(", ")}`;
    return opened.installed ? `Installed the ${opened.installed} language server on first use.\n\n${answer}` : answer;
  } catch (error) {
    return { content: String(error?.message ?? error), isError: true };
  }
}
