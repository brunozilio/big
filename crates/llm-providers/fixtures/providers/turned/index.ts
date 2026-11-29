export function provider() {
  return { id: "turned", name: "Turned", access: "key", rank: 230, slot: "0x7475_726e_6564_0000_0000_0000_0000_0001", window: 1000 };
}

export const base = () => "https://turned.test";

export const headers = ({ config }) => [["authorization", `Bearer ${config.api_key}`]];

export const catalog = () => ({ url: "https://turned.test/models", headers: [], body: null });

export const page = () => ({ models: [], next: null });

export function encode({ turn, base, config }) {
  const lines = turn.model === "lines";
  const encoded = { url: `${base}/turn/${turn.model}`, headers: headers({ config }), body: { turn }, state: { seen: 0 } };
  return lines ? { ...encoded, framing: "sse" } : encoded;
}

function events(value, seen) {
  if (value.t) return [{ type: "text", text: value.t }];
  if (value.k) return [{ type: "thinking", text: value.k }];
  if (value.sig) return [{ type: "seal", payload: value.sig, origin: "turned" }];
  if (value.call) return [{ type: "block", block: { type: "tool_use", id: "c1", name: value.call, input: { path: "a" } } }];
  if (value.fail) return [{ type: "error", kind: "overloaded", message: value.fail }];
  if (value.keep) return [{ type: "keep", value: value.keep }, { type: "done" }];
  if (value.end) return [{ type: "usage", input: 4, output: 2, cache_read: seen }, { type: "stop", reason: value.end }, { type: "served", model: "model-x" }, { type: "done" }];
  return [];
}

export function frame({ state, frames, end }) {
  const seen = state.seen + frames.length;
  const out = frames.flatMap((frame) => events(frame.data === undefined ? frame : JSON.parse(frame.data), seen));
  if (end && state.closes) out.push({ type: "done" });
  return { state: { seen }, out };
}

export function classify({ status, body }) {
  if (status === 400 && body.includes("long")) return { kind: "too_long", message: "the turn is too long" };
  if (status === 429) return { kind: "overloaded", message: "slow down", retry_after_ms: 1 };
  return null;
}
