use super::Hub;

pub const STEPS: &str = r#"
import { step, chat, markdown, actions, form, logs } from "sdk";
const block = (type, fields) => Object.freeze({ type, ...fields });
const change = (ref) => block("change", { change: ref, capability: "code" });
const reviewing = (ref) => block("review", { change: ref, capability: "code" });
const merging = (ref, methods) => block("merge", { change: ref, capability: "code", methods: methods || [] });
const belt = (run) => block("belt", { run: String(run ?? ""), capability: "belts", gate: null });
import { defined, feedbackText, gitOf, object, repositoriesOf, writableOf } from "workflows/steps/context.js";

const FINISHED = ["passed", "failed", "cancelled", "skipped"];
const SUCCEEDED = ["passed", "skipped"];
const codeIn = (target) => object(object(target).code);
const repoOf = (target) => codeIn(target).repo ?? undefined;
const targetFields = (target) => defined({ repository: target.id || target.repository, name: target.name, code: target.code });

function codeTargets(ctx) {
  if (repositoriesOf(ctx).length === 0) return [{ id: "", name: "", code: null }];
  return writableOf(ctx).filter((repository) => repository.code && repository.code.repo);
}

async function settle(ctx, opts, run, until, events) {
  const target = defined({ capability: "belts", action: "run", args: { run }, connection: opts.connection });
  for (;;) {
    const waits = events.map((kind) => ctx.event(kind, { run }));
    const polled = ctx.poll(target, opts.every, { until: { state: until } });
    const raced = await ctx.race([...waits, polled]);
    const current = raced.kind === "event" ? await ctx.call("belts", "run", { run }, defined({ connection: opts.connection })) : raced.value;
    if (until.includes(current.state)) return current;
  }
}

const EVERY = 50;
const METHODS = ["squash", "merge", "rebase"];
const talk = (s) => (s.session ? [chat(s.session)] : []);
const proposal = { schema_version: 1, kind: "bid", url: "url", done: { merged: true }, source: "proposal", via: "code" };
const coded = (entry) => defined({ connection: codeIn(entry).connection });
const piped = (entry) => defined({ connection: codeIn(entry).belts ? codeIn(entry).connection : undefined });
const listOf = (value) => (Array.isArray(value) ? value : []);
const bidsOf = (ctx) => listOf(object(ctx.output("bid")).bids);

export const plan = step({
  name: "plan",
  label: "Plan",
  view: talk,
  async run(ctx) {
    const done = await ctx.agent("planner", `Planeje: ${ctx.item.title}`, { mode: "plan" });
    return ctx.pass({ session: done.session, plan: done.text });
  },
});

export const ticket = step({
  name: "ticket",
  label: "Ticket",
  requires: "desk",
  provides: "issue",
  async run(ctx) {
    const origin = ctx.item.origin;
    if (origin) return ctx.pass({ issue: origin.subject, created: false });
    const made = await ctx.call("desk", "create_issue", { project: "K", title: ctx.item.title });
    return ctx.pass({ issue: made.ref, created: true });
  },
});

function handed(ctx, previous) {
  const comments = listOf(object(object(ctx.from).data).comments).map(object);
  const known = listOf(previous.threads);
  const fresh = comments.filter((entry) => entry.thread && !known.some((seen) => seen.thread === entry.thread));
  return [...known, ...fresh.map((entry) => ({ bid: entry.bid, thread: entry.thread }))];
}

export const develop = step({
  name: "develop",
  label: "Develop",
  view: talk,
  async run(ctx) {
    const previous = object(ctx.output(ctx.step));
    const prompt = [`Implemente: ${ctx.item.title}`, feedbackText(ctx.from)].filter(Boolean).join("\n\n");
    const done = await ctx.agent("developer", { prompt }, { worktree: ctx.item.branch ?? ctx.item.id });
    return ctx.pass({ session: done.session, threads: handed(ctx, previous) });
  },
});

export const checks = step({
  name: "checks",
  label: "Checks",
  view: (s) => [logs(listOf(s.ran))],
  async run(ctx) {
    const ran = [];
    for (const repository of writableOf(ctx)) {
      for (const command of listOf(repository.verify)) {
        const result = await ctx.exec(command, { repository: repository.id });
        const passed = result.code === 0;
        ran.push({ name: `${repository.name}: ${command}`, state: passed ? "done" : "failed", seconds: null, log: String(result.output ?? "") });
        if (!passed) return ctx.fail({ ran, error: `${command} exited with ${result.code}` });
      }
    }
    return ctx.pass({ ran });
  },
});

async function openOne(ctx, target) {
  const git = gitOf(ctx, target.id);
  const args = defined({ head: git.head ?? ctx.item.branch, base: git.base, repo: repoOf(target), title: ctx.item.title });
  const made = await ctx.call("code", "open_proposal", args, coded(target));
  return { ...targetFields(target), bid: made.ref, url: made.url, head: made.head, base: made.base };
}

export const bid = step({
  name: "bid",
  label: "proposal",
  requires: "code",
  delivers: proposal,
  view: (s) => listOf(s.bids).map((entry) => change(entry.bid)),
  async run(ctx) {
    const previous = object(ctx.output(ctx.step));
    if (listOf(previous.bids).length > 0) return ctx.pass(previous);
    const bids = [];
    for (const target of codeTargets(ctx)) bids.push(await openOne(ctx, target));
    if (bids.length === 0) return ctx.fail({ error: "no repository to open a proposal in" });
    return ctx.pass({ bid: bids[0].bid, url: bids[0].url, bids });
  },
});

async function follow(ctx, entry, seen) {
  const listed = await ctx.call("belts", "runs", defined({ ref: entry.head, repo: repoOf(entry) }), piped(entry));
  const found = listOf(listed).find((run) => !seen.includes(run.ref));
  if (!found) return { ...targetFields(entry), run: null, state: "none" };
  const run = await settle(ctx, { ...piped(entry), every: EVERY }, found.ref, FINISHED, ["belts.run.finished"]);
  return { ...targetFields(entry), run: run.ref, state: run.state };
}

export const trial = step({
  name: "trial",
  label: "TRIAL",
  requires: "belts",
  view: (s) => listOf(s.runs).filter((run) => run.run).map((run) => belt(run.run)),
  async run(ctx) {
    const seen = listOf(object(ctx.output(ctx.step)).seen);
    const runs = [];
    for (const entry of bidsOf(ctx)) runs.push(await follow(ctx, entry, seen));
    const data = { runs, seen: [...seen, ...runs.filter((run) => run.run).map((run) => run.run)], run: runs[0]?.run, state: runs[0]?.state };
    const failed = runs.find((run) => run.state !== "none" && !SUCCEEDED.includes(run.state));
    return failed ? ctx.fail({ ...data, error: `the belt ${failed.run} finished as ${failed.state}` }) : ctx.pass(data);
  },
});

async function judge(ctx, entry) {
  for (;;) {
    const answer = await ctx.waitHuman([reviewing(entry.bid)]);
    const values = object(answer.values);
    const lines = listOf(values.lines);
    if (!["approve", "request_changes"].includes(answer.action)) continue;
    const args = defined({ bid: entry.bid, verdict: answer.action, body: values.body || undefined, lines: lines.length > 0 ? lines : undefined });
    await ctx.call("code", "submit_review", args, coded(entry));
    return { verdict: answer.action, body: values.body ?? null };
  }
}

async function asked(ctx, entry, body) {
  const threads = await ctx.call("code", "review_comments", { bid: entry.bid }, coded(entry));
  const open = listOf(threads).filter((found) => !found.resolved);
  const comments = open.map((found) => defined({ bid: entry.bid, thread: found.thread, path: found.path, line: found.line, body: found.body }));
  return { bid: entry.bid, verdict: "request_changes", body, comments };
}

async function resolveHanded(ctx, entry) {
  const wanted = listOf(object(ctx.output("develop")).threads).filter((found) => found.bid === entry.bid);
  const threads = await ctx.call("code", "review_comments", { bid: entry.bid }, coded(entry));
  const open = new Set(listOf(threads).filter((found) => !found.resolved).map((found) => found.thread));
  const resolved = [];
  for (const found of wanted.filter((known) => open.has(known.thread))) {
    await ctx.call("code", "resolve_thread", { thread: found.thread, bid: entry.bid }, coded(entry));
    resolved.push(found.thread);
  }
  return resolved;
}

export const review = step({
  name: "review",
  label: "Review",
  requires: "code",
  view: (s) => listOf(s.bids).map((bid) => reviewing(bid)),
  async run(ctx) {
    const resolved = [];
    for (const entry of bidsOf(ctx)) {
      const judged = await judge(ctx, entry);
      if (judged.verdict === "request_changes") return ctx.goto("develop", await asked(ctx, entry, judged.body));
      resolved.push(...(await resolveHanded(ctx, entry)));
    }
    return ctx.pass({ bids: bidsOf(ctx).map((entry) => entry.bid), verdict: "approve", resolved });
  },
});

export const merge = step({
  name: "merge",
  label: "Merge",
  requires: "code",
  view: (s) => listOf(s.merges).map((entry) => merging(entry.bid, METHODS)),
  async run(ctx) {
    const bids = bidsOf(ctx);
    const answer = await ctx.waitHuman(bids.map((entry) => merging(entry.bid, METHODS)));
    const chosen = object(answer.values).method;
    const method = METHODS.includes(chosen) ? chosen : METHODS[0];
    const merges = [];
    for (const entry of bids) {
      const done = await ctx.call("code", "merge", { bid: entry.bid, method }, coded(entry));
      merges.push({ ...targetFields(entry), bid: entry.bid, merged: done.merged === true, sha: done.sha ?? null });
    }
    if (merges.some((done) => !done.merged)) return ctx.fail({ merges, error: "the proposal was not merged" });
    return ctx.pass({ bid: bids[0].bid, url: bids[0].url, merged: true, sha: merges[0].sha, merges });
  },
});

export const promote = step({
  name: "promote",
  label: "Promote",
  requires: "code",
  async run(ctx) {
    const promoted = [];
    for (const entry of listOf(object(ctx.output("merge")).merges)) {
      const first = listOf(gitOf(ctx, entry.repository).promote)[0];
      if (!first) continue;
      const title = `Promote ${first.from} to ${first.into}`;
      const opened = await ctx.call("code", "open_proposal", defined({ repo: repoOf(entry), head: first.from, base: first.into, title }), coded(entry));
      const done = await ctx.call("code", "merge", { bid: opened.ref, method: first.method ?? "merge", delete_branch: false }, coded(entry));
      promoted.push({ bid: opened.ref, merged: done.merged === true });
    }
    return promoted.length > 0 ? ctx.pass({ promoted }) : ctx.skip({ promoted });
  },
});

const REASON = [{ name: "reason", label: "Reason", kind: "textarea" }];

async function decide(ctx, options, run) {
  const view = [belt(run), markdown("Deploy awaiting approval"), actions(["approve_deploy", "reject_deploy"])];
  const raced = await ctx.race([(branch) => branch.waitHuman(view), (branch) => settle(branch, options, run, FINISHED, ["belts.run.finished"])]);
  if (raced.index === 1) return "outside";
  return raced.value.action === "approve_deploy" ? "approved" : "rejected";
}

async function reasonOf(ctx) {
  const view = [markdown("You rejected the deploy. Say why."), form(REASON, { title: "Rejection reason", submit: "Reject deploy" })];
  for (;;) {
    const answer = await ctx.waitHuman(view);
    const reason = String(object(answer.values).reason ?? "").trim();
    if (reason) return reason;
  }
}

async function deploy(ctx, entry) {
  const options = { ...piped(entry), every: EVERY };
  const listed = await ctx.call("belts", "runs", defined({ ref: entry.sha, repo: repoOf(entry) }), piped(entry));
  const found = listOf(listed)[0];
  if (!found) return { ...targetFields(entry), run: null, state: "none" };
  for (;;) {
    const current = await settle(ctx, options, found.ref, [...FINISHED, "waiting"], ["belts.run.finished", "belts.deployment.waiting"]);
    if (FINISHED.includes(current.state)) return { ...targetFields(entry), run: found.ref, state: current.state };
    const pending = listOf(await ctx.call("belts", "pending_deployments", { run: found.ref }, piped(entry)));
    if (pending.length === 0) {
      await ctx.sleep(EVERY);
      continue;
    }
    const decision = await decide(ctx, options, found.ref);
    if (decision === "outside") continue;
    const why = decision === "rejected" ? await reasonOf(ctx) : undefined;
    const args = defined({ run: found.ref, deployments: pending.map((one) => one.id), decision, comment: why });
    await ctx.call("belts", "review_deployment", args, piped(entry));
    if (why) return { ...targetFields(entry), run: found.ref, state: "rejected", why };
  }
}

export const release = step({
  name: "release",
  label: "Release",
  requires: "belts",
  view: (s) => [...listOf(s.runs).filter((run) => run.run).map((run) => belt(run.run)), ...(s.why ? [markdown(`Deploy rejected: ${s.why}`)] : [])],
  async run(ctx) {
    const runs = [];
    for (const entry of listOf(object(ctx.output("merge")).merges)) runs.push(await deploy(ctx, entry));
    const rejected = runs.find((run) => run.why);
    if (rejected) return ctx.fail({ runs, why: rejected.why, error: `the deploy was rejected: ${rejected.why}` });
    const failed = runs.find((run) => run.state !== "none" && !SUCCEEDED.includes(run.state));
    if (failed) return ctx.fail({ runs, error: `the deploy finished as ${failed.state}` });
    return ctx.pass({ runs, run: runs[0]?.run, state: runs[0]?.state });
  },
});
"#;

pub const WORKFLOW: &str = r#"
import { workflow } from "sdk";
import { plan, ticket, develop, checks, bid, trial, review, merge, promote, release } from "../steps/delivery.js";
import { branches } from "../branches.ts";
import { reconcile } from "../reconcile.js";

export default workflow({
  name: "default",
  reconcile,
  accepts: ["issue", "text"],
  statuses: ["A fazer", "Fazendo", "Revisando", "Feito"],
  branches,
  steps: [
    plan({ status: "A fazer" }),
    ticket(),
    develop({ status: "Fazendo" }),
    checks({ onFail: "develop", retries: 3 }),
    bid(),
    trial({ onFail: "develop", retries: 3 }),
    review(),
    merge(),
    promote(),
    release({ doneStatus: "Feito" }),
  ],
});
"#;

pub const BRANCHES: &str = r#"import { filled, slugOf } from "sdk/flow.js";

export function branches(asked) {
  const item = asked.item || {};
  const values = { subject: item.origin ? item.origin.subject : "", slug: slugOf(item.title || "") };
  const head = filled("feature/{subject}-{slug}", values);
  return { head, base: "develop", method: "squash", promote: [{ from: "develop", into: "release", method: "merge" }] };
}
"#;

impl Hub {
    pub fn delivering() -> Hub {
        let hub = Hub::new();
        hub.write("steps/delivery.js", STEPS);
        hub.write("branches.ts", BRANCHES);
        hub.write("workflows/default.ts", WORKFLOW);
        hub
    }
}
