export const spec = {
  name: "echoes",
  tools: ["Echoes"],
};

type Server = { name: string; command: string; extensions: string[] };

function located(ctx, server: Server) {
  const found = ctx.process.which({ command: server.command });
  if (typeof found === "string") return found;
  if (typeof ctx.data !== "string") return null;
  const installed = ctx.install.status({ name: server.name, program: `bin/${server.command}` });
  return installed.state === "installed" ? installed.program : null;
}

export function sessionStart(ctx) {
  const declared = ctx.content.declared({ folder: "echo-servers/", export: "spec" });
  const found = declared.map((entry) => entry.value).filter((value) => typeof value?.name === "string");
  const servers = found.map((server) => ({ ...server, program: located(ctx, server) }));
  const named = servers.map((server) => `${server.name} (${server.extensions.join(", ")})`).join(", ");
  return {
    facts: { servers },
    environment: servers.length === 0 ? [] : [`Echo servers (the Echoes tool): ${named}`],
  };
}
