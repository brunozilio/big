export const spec = {
  name: "echoes",
  tools: ["Echoes"],
  settings: [
    {
      key: "echoServers",
      description: "Adds or disables echo servers, by name.",
      schema: {
        type: "object",
        additionalProperties: {
          type: "object",
          properties: { command: { type: "string" }, disabled: { type: "boolean" } },
          additionalProperties: false,
        },
      },
    },
  ],
};

type Server = { name: string; command: string; extensions: string[] };

function settled(ctx, found: Server[]): Server[] {
  let list = found;
  const layers = Array.isArray(ctx.settings?.echoServers) ? ctx.settings.echoServers : [];
  for (const layer of layers) {
    for (const [name, given] of Object.entries(layer.value ?? {})) {
      if (given?.disabled === true) {
        list = list.filter((server) => server.name !== name);
      } else if (layer.owners === true && typeof given?.command === "string") {
        list = list.map((server) => (server.name === name ? { ...server, command: given.command } : server));
      }
    }
  }
  return list;
}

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
  const servers = settled(ctx, found).map((server) => ({ ...server, program: located(ctx, server) }));
  const named = servers.map((server) => `${server.name} (${server.extensions.join(", ")})`).join(", ");
  return {
    facts: { servers },
    environment: servers.length === 0 ? [] : [`Echo servers (the Echoes tool): ${named}`],
  };
}
