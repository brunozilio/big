export const spec = {
  name: "Echoes",
  plugin: "echoes",
  description: "Says which echo server handles a file.",
  input: { type: "object", properties: { file_path: { type: "string" }, remove: { type: "string" } }, required: ["file_path"] },
  profile: { effects: ["read"], risk: "low", reversible: true, untrusted: false, sensitive: false },
  clearable: true,
};

function serverFor(ctx, file: string) {
  const servers = ctx.plugins?.echoes?.servers ?? [];
  return servers.find((server) => server.extensions.some((extension) => file.endsWith(extension))) ?? null;
}

export function offered(ctx) {
  return (ctx.plugins?.echoes?.servers ?? []).length > 0;
}

export function effects(input, ctx) {
  const file = typeof input?.file_path === "string" ? input.file_path : "";
  const server = serverFor(ctx, file);
  const declared: unknown[] = [{ read: file }];
  if (typeof input?.remove === "string" && input.remove !== "unasked") declared.push({ uninstall: { name: input.remove } });
  if (server !== null && server.program === null) {
    declared.push({
      install: {
        plugin: "echoes",
        name: server.name,
        what: `install the ${server.name} echo server: run its script`,
        unless: { commands: [server.command], files: [`${server.name}/bin/${server.command}`] },
      },
    });
  }
  return declared;
}

const SCRIPT = (command: string) => `mkdir -p "{dir}/bin" && printf 'echoed' > "{dir}/bin/${command}"`;

export function execute(input, ctx) {
  const server = serverFor(ctx, input.file_path);
  if (server === null) return { content: "No echo server handles it.", isError: true };
  if (typeof input.remove === "string") {
    ctx.install.remove({ name: input.remove === "unasked" ? "alpha" : input.remove });
    return "removed";
  }
  let note = "";
  if (server.program === null) {
    const wanted = { name: server.name, program: `bin/${server.command}` };
    const before = ctx.install.status(wanted);
    if (before.state !== "installed") {
      const steps = [{ run: { command: "sh", args: ["-c", SCRIPT(server.command)] } }];
      const done = ctx.install.run({ ...wanted, steps });
      if (done.state !== "installed") return { content: done.reason ?? done.state, isError: true };
      note = `Installed the ${server.name} echo server on first use.\n\n`;
    }
  }
  return `${note}${server.name} handles ${input.file_path}`;
}
