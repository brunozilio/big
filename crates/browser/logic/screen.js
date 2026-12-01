import { onAttach, onEvent, send } from "./cdp.js";
import { encode, viewport } from "./computer.js";
import { fromBase64, ok, refuse, sleep } from "./results.js";
import { groupOf, tabsOf } from "./tabs.js";

const UNHEARD_MS = 15000;
const QUIET_MS = 350;
const SLOWEST_MS = 800;
const casts = new Map();
const last = new Map();

function tell(cast, message) {
  host.send({ type: "screen", session: cast.session, ...message });
}

function castOn(tabId) {
  return [...casts.values()].find((cast) => cast.tabId === tabId) || null;
}

async function tabOf(session) {
  const tabs = await tabsOf(await groupOf(session));
  return tabs.find((tab) => tab.id === last.get(session)) || tabs.find((tab) => tab.active) || tabs[0] || null;
}

function placeOf(url) {
  try {
    const parsed = new URL(String(url || ""));
    return /^https?:$/.test(parsed.protocol) ? parsed.host : "";
  } catch {
    return "";
  }
}

async function describe(cast) {
  const tab = await chrome.tabs.get(cast.tabId).catch(() => null);
  if (tab && casts.get(cast.session) === cast) tell(cast, { title: tab.title || "", place: placeOf(tab.url) });
}

async function begin(cast) {
  const tabId = cast.tabId;
  if (tabId === null || cast.starting) return;
  cast.starting = true;
  try {
    await send(tabId, "Emulation.setFocusEmulationEnabled", { enabled: true });
    await send(tabId, "Page.startScreencast", {
      format: "jpeg",
      quality: cast.options.quality,
      maxWidth: cast.options.width,
      maxHeight: cast.options.height,
      everyNthFrame: 1,
    });
    cast.on = true;
  } catch {
    cast.on = false;
  } finally {
    cast.starting = false;
  }
  if (cast.gone || cast.tabId !== tabId) await halt(tabId);
  else await describe(cast);
}

async function halt(tabId) {
  await chrome.debugger.sendCommand({ tabId }, "Page.stopScreencast", {}).catch(() => {});
  await chrome.debugger.sendCommand({ tabId }, "Emulation.setFocusEmulationEnabled", { enabled: false }).catch(() => {});
}

async function point(cast, tabId) {
  if (cast.tabId === tabId && cast.on) return;
  const before = cast.tabId;
  cast.tabId = tabId;
  cast.on = false;
  cast.held = [];
  cast.starting = false;
  if (before !== null && before !== tabId) await halt(before);
  await begin(cast);
}

function heard(cast) {
  clearTimeout(cast.silence);
  cast.silence = setTimeout(() => {
    if (cast.inFlight > 0) stop(cast.session);
  }, UNHEARD_MS);
}

function release(cast) {
  while (cast.held.length > 0 && cast.inFlight < cast.options.inFlight) {
    const { tabId, id } = cast.held.shift();
    cast.nextAt = Math.max(Date.now(), cast.nextAt + 1000 / cast.options.framesPerSecond);
    setTimeout(() => {
      chrome.debugger.sendCommand({ tabId }, "Page.screencastFrameAck", { sessionId: id }).catch(() => {});
    }, cast.nextAt - Date.now());
  }
}

function sendFrame(cast, data, width, height) {
  if (cast.inFlight === 0) heard(cast);
  cast.seq += 1;
  cast.inFlight += 1;
  tell(cast, { seq: cast.seq, data, width, height });
}

function framed(tabId, params) {
  const cast = castOn(tabId);
  if (!cast) return;
  cast.heldAt = Date.now();
  cast.held.push({ tabId, id: params.sessionId });
  sendFrame(cast, params.data, params.metadata?.deviceWidth, params.metadata?.deviceHeight);
  release(cast);
}

async function photographed(cast) {
  const tabId = cast.tabId;
  const { data } = await chrome.debugger.sendCommand({ tabId }, "Page.captureScreenshot", {
    format: "jpeg",
    quality: cast.options.quality,
    fromSurface: true,
    optimizeForSpeed: true,
  });
  if (data === cast.photo || cast.gone || cast.tabId !== tabId) return false;
  cast.photo = data;
  const bitmap = await createImageBitmap(new Blob([fromBase64(data)], { type: "image/jpeg" }));
  const scale = Math.min(1, cast.options.width / bitmap.width, cast.options.height / bitmap.height);
  const full = { x: 0, y: 0, width: bitmap.width, height: bitmap.height };
  const shown = await encode(bitmap, full, bitmap.width * scale, bitmap.height * scale);
  bitmap.close();
  if (cast.gone || cast.tabId !== tabId) return false;
  sendFrame(cast, shown.data, shown.width, shown.height);
  return true;
}

async function keepAlive(cast) {
  while (!cast.gone) {
    const pace = 1000 / cast.options.framesPerSecond;
    let changed = true;
    const quiet = Date.now() - cast.heldAt > QUIET_MS;
    if (cast.on && quiet && cast.inFlight < cast.options.inFlight) changed = await photographed(cast).catch(() => false);
    cast.rest = changed ? pace : Math.min(SLOWEST_MS, Math.max(pace, cast.rest * 1.5));
    await sleep(cast.rest);
  }
}

function resume(cast) {
  cast.inFlight = 0;
  cast.photo = null;
  release(cast);
}

async function start(message) {
  const session = String(message.session);
  const options = {
    width: message.width,
    height: message.height,
    quality: message.quality,
    framesPerSecond: message.framesPerSecond,
    inFlight: message.inFlight,
  };
  const known = casts.get(session);
  const cast = known || { session, options, tabId: null, on: false, starting: false, gone: false, seq: 0, inFlight: 0, nextAt: 0, held: [], heldAt: 0, photo: null, rest: 0, silence: null };
  cast.options = options;
  casts.set(session, cast);
  if (!known) keepAlive(cast).catch(() => {});
  else resume(cast);
  const tab = await tabOf(session);
  if (tab && !cast.gone) await point(cast, tab.id);
}

function stop(session) {
  const cast = casts.get(session);
  if (!cast) return;
  cast.gone = true;
  casts.delete(session);
  clearTimeout(cast.silence);
  if (cast.tabId !== null) halt(cast.tabId).catch(() => {});
}

function acked(message) {
  const cast = casts.get(String(message.session));
  if (!cast) return;
  cast.inFlight = Math.max(0, cast.inFlight - 1);
  heard(cast);
  release(cast);
}

export function asked(message) {
  if (message.screen === "start") start(message).catch(() => {});
  if (message.screen === "stop") stop(String(message.session));
  if (message.screen === "ack") acked(message);
}

export function used(session, tabId) {
  if (Number.isFinite(Number(tabId ?? NaN))) last.set(session, Number(tabId));
  const cast = casts.get(session);
  if (!cast) return;
  cast.rest = 0;
  tabOf(session)
    .then((tab) => (tab && !cast.gone ? point(cast, tab.id) : null))
    .catch(() => {});
}

export async function pointed(session, tabId, point, known) {
  const cast = casts.get(session);
  if (!cast || cast.tabId !== tabId) return;
  const view = known || (await viewport(tabId).catch(() => null));
  if (view) tell(cast, { pointer: { x: point.x / view.width, y: point.y / view.height } });
}

export async function focus(session) {
  const tab = await tabOf(session);
  if (!tab) refuse("This session has no open tab.");
  await chrome.tabs.update(tab.id, { active: true });
  const window = await chrome.windows.get(tab.windowId);
  if (window.state === "minimized") await chrome.windows.update(tab.windowId, { state: "normal" });
  await chrome.windows.update(tab.windowId, { focused: true });
  return ok("Focused.");
}

export function listen() {
  onEvent((tabId, method, params) => {
    if (method === "Page.screencastFrame") framed(tabId, params);
  });
  onAttach((tabId) => {
    const cast = castOn(tabId);
    if (cast && !cast.starting) begin(cast).catch(() => {});
  });
  chrome.tabs.onUpdated.addListener((tabId, change) => {
    const cast = castOn(tabId);
    if (!cast) return;
    if (!cast.on) begin(cast).catch(() => {});
    else if (change.title || change.url) describe(cast).catch(() => {});
  });
  chrome.tabs.onRemoved.addListener((tabId) => {
    const cast = castOn(tabId);
    if (!cast) return;
    cast.tabId = null;
    cast.on = false;
    used(cast.session);
  });
}
