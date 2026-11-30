import { step, chat, markdown } from "sdk";
import { agentOptions, branchOf, defined, feedbackText, inLanguage, object, planOf, summaryLine } from "workflows/steps/context.js";

function request(ctx, opts, feedback) {
  const plan = planOf(ctx, opts);
  const parts = [plan.text || plan.title];
  const back = feedbackText(feedback);
  if (back) parts.push(`## What needs fixing\n\n${back}`);
  return inLanguage(ctx, parts.filter(Boolean).join("\n\n"));
}

function unchanged(result) {
  const trees = Array.isArray(result.repositories) && result.repositories.length > 0 ? result.repositories : [result];
  const known = trees.filter((tree) => tree && typeof tree === "object" && tree.commit);
  return known.length > 0 && known.every((tree) => tree.commit === tree.base);
}

export default step({
  name: "engineer",
  label: "Adjust",
  icon: "sCode",
  doing: "Adjusting the factory",
  view: (s) => (s.session ? [chat(s.session)] : s.error ? [markdown(s.error)] : []),
  async run(ctx, opts) {
    if (typeof opts.agent !== "string" || !opts.agent) return ctx.fail({ error: "engineer({ agent }) needs the name of an agent" });
    const feedback = opts.feedback ?? ctx.from;
    const previous = object(ctx.output(ctx.step));
    const branch = previous.branch ?? branchOf(ctx, opts);
    const worktree = opts.worktree ?? branch ?? ctx.item.id;
    const input = defined({ prompt: request(ctx, opts, feedback), feedback, session: previous.session });
    const result = await ctx.agent(opts.agent, input, agentOptions(opts, { worktree }));
    const output = object(result.output);
    if (unchanged(result)) return ctx.fail(defined({ error: `${opts.agent} finished without any commit`, session: result.session }));
    return ctx.pass(defined({ session: result.session, branch: output.branch ?? branch, summary: output.summary ?? summaryLine(result.text) }));
  },
});
