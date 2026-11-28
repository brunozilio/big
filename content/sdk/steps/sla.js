import { attempt, defined, object } from "./context.js";

const UNITS = { ms: 1, s: 1000, m: 60000, h: 3600000, d: 86400000 };
const EXPIRED = "expired";

export function span(value) {
  if (typeof value === "number") return value > 0 ? Math.round(value) : undefined;
  const found = /^\s*(\d+(?:\.\d+)?)\s*(ms|s|m|h|d)\s*$/i.exec(String(value ?? ""));
  return found ? Math.round(Number(found[1]) * UNITS[found[2].toLowerCase()]) : undefined;
}

function listed(value) {
  if (Array.isArray(value)) return value;
  return value === undefined || value === null ? [] : [value];
}

async function calendarOf(ctx, opts) {
  if (opts.calendar === false) return undefined;
  const chosen = object(opts.calendar);
  const year = new Date(ctx.now()).getUTCFullYear();
  const args = { from: `${year}-01-01`, to: `${year + 1}-12-31` };
  const options = chosen.connection ? { connection: chosen.connection } : { optional: true };
  const answer = object(await attempt(() => ctx.call(chosen.capability ?? "calendar", "holidays", args, options)));
  const weekend = Array.isArray(answer.weekend) ? answer.weekend : undefined;
  return defined({ holidays: Array.isArray(answer.holidays) ? answer.holidays : [], weekend, zone: chosen.zone });
}

export async function deadline(ctx, opts) {
  const within = span(opts.sla);
  if (!within) return undefined;
  const remind = listed(opts.remind).map(span).filter((after) => after !== undefined);
  const ends = opts.onExpire !== undefined && opts.onExpire !== null ? { ends: true } : {};
  return { within, remind, escalate: listed(opts.escalate), ...defined({ calendar: await calendarOf(ctx, opts) }), ...ends };
}

export async function humanOptions(ctx, opts, base) {
  const sla = await deadline(ctx, opts);
  return sla ? { ...base, sla } : base;
}

export function expired(answer) {
  return object(answer).outcome === EXPIRED;
}

export function onExpired(ctx, opts, data) {
  const ending = { ...data, outcome: EXPIRED };
  const chosen = opts.onExpire ?? "fail";
  if (chosen === "fail") return ctx.fail({ ...ending, error: EXPIRED });
  if (chosen === "pass") return ctx.pass(ending);
  return ctx.goto(String(chosen), ending);
}
