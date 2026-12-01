export default function elsewhere(ctx) {
  const git = ctx.repository ? "It is a git repository." : "It is not a git repository.";
  const own = ctx.instructions ? `\n\nInstructions of that folder:\n${ctx.instructions}` : "";
  return `# You work on the person's computer
The folder of this conversation is ${ctx.folder}, on the person's computer (${ctx.name}, ${ctx.os}, shell ${ctx.shell}), not on this server. ${git}
Every tool that reads, searches, changes or runs something in a folder acts there, through the person's terminal. Relative paths start at that folder; absolute ones are paths of that computer. Any other working directory or platform you were told about is only this server's scratch space: ignore it.
The person's computer refuses what goes outside that folder. If the terminal is closed, those tools fail until it is back.${own}`;
}
