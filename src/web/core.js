// What every panel shares: the live data, asking the server, words and
// numbers, and the few pieces of page furniture.
//
// Names of devices come from the devices themselves. Text only ever goes in
// as text: use el() and svg(), never a string of markup.

const STATE_EVERY_MS = 5000;
/** No answer for this long: Phoniquiti itself is gone. */
const SILENCE_MS = 12000;

// ---------------------------------------------------------------------------
// Live data
// ---------------------------------------------------------------------------

/** The last answer of /api/state, and whether it is too old to be true. */
export const live = { state: null, stale: true };
const listeners = new Set();
let answeredAt = 0; // by this device's clock
let trouble = null; // why the last request failed
let busy = null; // the request under way

/**
 * Calls `fn(state, stale)` now, if there is data, and after every change.
 * `state` is a Snapshot, see docs/api.md. While `stale` is true, the page is
 * greyed out by itself, but a panel must not animate or count time upwards.
 */
export function onState(fn) {
  listeners.add(fn);
  if (live.state) call(fn);
}

function call(fn) {
  try {
    fn(live.state, live.stale);
  } catch (e) {
    console.error(e);
  }
}

/** Fetch the state now, for example after a change. */
export async function refresh() {
  // An answer that is on its way may be from before the change.
  while (busy) await busy;
  busy = load();
  await busy;
}

async function load() {
  try {
    live.state = await ask("/api/state");
    answeredAt = Date.now();
    trouble = null;
  } catch (e) {
    trouble = e.message;
  } finally {
    busy = null;
    judge();
    if (live.state) for (const fn of listeners) call(fn);
  }
}

/** Seconds since the router's last answer, or null. */
export function dataAge() {
  const f = live.state && live.state.freshness;
  return f && f.age_s !== null ? f.age_s + Math.floor((Date.now() - answeredAt) / 1000) : null;
}

function judge() {
  const was = live.stale;
  let alert = null;
  if (!live.state) {
    alert = trouble;
  } else {
    const f = live.state.freshness;
    if (trouble && Date.now() - answeredAt > SILENCE_MS) {
      alert = `${trouble} Below is what it said at ${fmt.time(answeredAt / 1000)}.`;
    } else if (f.stale) {
      const why = f.error ? ` ${f.error}` : "";
      alert = f.last_good_poll === null
        ? `No data from the router yet.${why}`
        : `Router unreachable for ${fmt.duration(dataAge())}.${why} Below is the last known picture.`;
    }
  }
  live.stale = alert !== null || !live.state;
  document.body.classList.toggle("stale", live.stale);
  const box = document.getElementById("alert");
  // Unchanged text is left alone, or screen readers repeat it.
  if (box.textContent !== (alert || "")) box.textContent = alert || "";
  box.hidden = alert === null;
  return was !== live.stale;
}

/** Runs `fn` now and every `ms`, but not while nobody looks. */
export function every(ms, fn) {
  let last = 0;
  const run = () => {
    if (document.hidden || Date.now() - last < ms - 50) return;
    last = Date.now();
    fn();
  };
  run();
  setInterval(run, Math.min(ms, 1000));
  document.addEventListener("visibilitychange", run);
}

// ---------------------------------------------------------------------------
// Pages
// ---------------------------------------------------------------------------

/** What stands in the bar, in this order: page and title. */
const PAGES = [
  ["overview", "Overview"],
  // Second, because on a phone the end of the bar is out of sight.
  ["alerts", "Alerts"],
  ["devices", "Devices"],
  ["internet", "Internet"],
  ["wifi", "Wi-Fi"],
  ["router", "Router"],
  ["statistics", "Statistics"],
  ["timeline", "Timeline"],
];
const MAC = /^([0-9a-f]{2}:){5}[0-9a-f]{2}$/;

/**
 * The page in the address. "#/devices/<mac>" is the page "device" about that
 * one, and "#/timeline/<mac>" is the timeline of only that one.
 */
export function here() {
  const [page, about = ""] = location.hash.replace(/^#\/?/, "").toLowerCase().split("/");
  if (page === "devices" && MAC.test(about)) return { page: "device", arg: about };
  if (page === "timeline" && MAC.test(about)) return { page, arg: about };
  return { page: PAGES.some(([p]) => p === page) ? page : "overview", arg: null };
}

const turned = new Set();

/** Calls `fn({ page, arg })` now, and whenever another page is opened. */
export function onPage(fn) {
  turned.add(fn);
  fn(here());
}

/** Runs `fn(arg)` when this page is opened, and every `ms` while somebody looks at it. */
export function whileOn(page, ms, fn) {
  let last = 0;
  const run = (now) => {
    const { page: open, arg } = here();
    if (document.hidden || open !== page || (!now && Date.now() - last < ms - 50)) return;
    last = Date.now();
    fn(arg);
  };
  onPage(() => run(true));
  setInterval(() => run(false), Math.min(ms, 1000));
  document.addEventListener("visibilitychange", () => run(false));
}

/** Fills the bar and shows the panels of the page that is open. */
export function startPages(bar) {
  const links = PAGES.map(([page, title]) => {
    const link = el("a", "", title);
    link.href = page === "overview" ? "#/" : `#/${page}`;
    return link;
  });
  bar.append(...links);
  onPage(({ page }) => {
    const top = page === "device" ? "devices" : page;
    links.forEach((link, i) => {
      if (PAGES[i][0] !== top) return link.removeAttribute("aria-current");
      link.setAttribute("aria-current", "page");
      // On a phone the bar is wider than the screen.
      bar.scrollLeft = link.offsetLeft - (bar.clientWidth - link.offsetWidth) / 2;
    });
    // Not `hidden`: some panels hide themselves while they have nothing to say.
    for (const s of document.querySelectorAll("#main > section")) s.classList.toggle("elsewhere", s.dataset.page !== page);
  });
  addEventListener("hashchange", () => {
    const now = here();
    for (const fn of turned) {
      try {
        fn(now);
      } catch (e) {
        console.error(e);
      }
    }
    scrollTo(0, 0);
  });
}

/** A number beside the name of a page in the bar, or none for 0. `what`: the word for screen readers. */
export function badge(page, count, what) {
  const link = document.querySelector(`#pages a[href="#/${page}"]`);
  if (!link) return;
  let mark = link.querySelector(".badge");
  if (!count) return mark && mark.remove();
  if (!mark) link.append((mark = el("span", "badge", el("span", ""), el("span", "unseen", ` ${what}`))));
  put(mark.firstChild, count > 99 ? "99+" : String(count));
}

export function start() {
  every(STATE_EVERY_MS, () => busy || refresh());
  every(1000, () => {
    if (judge() && live.state) for (const fn of listeners) call(fn);
  });
}

// ---------------------------------------------------------------------------
// Asking the server
// ---------------------------------------------------------------------------

/**
 * The JSON answer. Throws an Error whose message can be shown as it is; its
 * `silent` is true if no answer came, so that nobody knows what happened.
 */
export async function ask(path, options = {}) {
  const stop = new AbortController();
  const timer = setTimeout(() => stop.abort(), 15000);
  try {
    const r = await fetch(path, { cache: "no-store", ...options, signal: stop.signal });
    const body = await r.json().catch(() => null);
    if (!r.ok) throw new Error((body && body.error) || `Phoniquiti answered with error ${r.status}.`);
    if (!body) throw new Error("Phoniquiti's answer made no sense.");
    return body;
  } catch (e) {
    // The browser's own wording for "no connection" helps nobody.
    if (e instanceof TypeError || e.name === "AbortError") {
      throw Object.assign(new Error("Phoniquiti is not answering."), { silent: true });
    }
    throw e;
  } finally {
    clearTimeout(timer);
  }
}

export const post = (path, body = {}) =>
  ask(path, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) });

// ---------------------------------------------------------------------------
// Page furniture
// ---------------------------------------------------------------------------

const present = (c) => c !== null && c !== undefined && c !== false && c !== "";

/** An element with children; strings become text. */
export function el(tag, className, ...children) {
  const e = document.createElement(tag);
  if (className) e.className = className;
  e.append(...children.filter(present));
  return e;
}

/** An SVG element. `attributes` with a null value are left out. */
export function svg(tag, attributes = {}, ...children) {
  const e = document.createElementNS("http://www.w3.org/2000/svg", tag);
  for (const [k, v] of Object.entries(attributes)) if (v !== null && v !== undefined) e.setAttribute(k, v);
  e.append(...children.filter(present));
  return e;
}

/** A name from outside. `bdi` keeps right-to-left tricks inside it. */
export const name = (text) => el("bdi", "name", text);

/** Unchanged text is left alone, so that a selection survives and nothing is read out twice. */
export function put(node, text) {
  if (node.textContent !== text) node.textContent = text;
}

/** Hides or shows an element. If it had the focus, `next` gets it. */
export function toggle(node, visible, next) {
  if (!visible && node.contains(document.activeElement)) next.focus();
  node.hidden = !visible;
}

/** Puts `nodes` into `parent` in this order and moves only what is out of place. */
export function arrange(parent, nodes) {
  const focused = document.activeElement;
  nodes.forEach((n, i) => {
    if (parent.children[i] !== n) parent.insertBefore(n, parent.children[i] || null);
  });
  while (parent.children.length > nodes.length) parent.lastElementChild.remove();
  // A moved element loses the focus.
  if (focused !== document.activeElement && focused.isConnected) focused.focus({ preventScroll: true });
}

/** A small labelled mark. `kind`: good, warning, serious, critical or "". */
export const chip = (text, kind = "") => el("span", `chip ${kind}`, text);

export function button(label, onClick, className = "") {
  const b = el("button", className, label);
  b.type = "button";
  b.addEventListener("click", onClick);
  return b;
}

/** A card on the page. `tools` is the space at the right of its title. */
export function panel(id, title, { wide = false, page = "overview" } = {}) {
  const heading = el("h2", "", title);
  heading.id = `${id}-title`;
  const tools = el("div", "tools");
  const body = el("div", "body");
  const section = el("section", wide ? "card wide" : "card", el("div", "card-top", heading, tools), body);
  section.id = id;
  section.dataset.page = page;
  section.setAttribute("aria-labelledby", heading.id);
  document.getElementById("main").append(section);
  return { section, heading, tools, body };
}

let windows = 0;

/**
 * Opens a window over the page. `body` is an element, `buttons` a list of
 * elements. Returns { close, element }. Escape and a click outside close it.
 */
export function openDialog({ title, body, buttons = [], onClose = null }) {
  const heading = el("h2", "", title);
  heading.id = `window-${++windows}-title`;
  const dialog = el("dialog", "");
  const close = () => dialog.close();
  const x = button("×", close, "quiet close");
  x.setAttribute("aria-label", "Close");
  dialog.append(el("div", "card-top", heading, x), body, buttons.length ? el("div", "buttons", ...buttons) : "");
  dialog.setAttribute("aria-labelledby", heading.id);
  dialog.addEventListener("click", (e) => e.target === dialog && close());
  dialog.addEventListener("close", () => {
    dialog.remove();
    if (onClose) onClose();
  });
  document.body.append(dialog);
  dialog.showModal();
  return { close, element: dialog };
}

/** A short message at the edge of the page that goes away by itself. */
export function toast(text, kind = "") {
  const t = el("div", `toast ${kind}`, text);
  const box = document.getElementById("toasts");
  box.append(t);
  // Opened again, it lies above a window that was opened since.
  if (box.showPopover) {
    if (box.matches(":popover-open")) box.hidePopover();
    box.showPopover();
  }
  setTimeout(() => {
    t.remove();
    if (box.hidePopover && !box.children.length && box.matches(":popover-open")) box.hidePopover();
  }, 8000);
}

/** Label and value pairs. Pairs without a value are left out. */
export function facts(pairs) {
  const list = el("dl", "facts");
  for (const [label, value] of pairs) if (present(value)) list.append(el("dt", "", label), el("dd", "", value));
  return list;
}

// ---------------------------------------------------------------------------
// Words and numbers
// ---------------------------------------------------------------------------

export const has = (v) => v !== null && v !== undefined;
const DAY = { month: "short", day: "numeric" };
const HOUR = { hour: "numeric", minute: "2-digit" };

export const fmt = {
  /** 45 s, 12 min, 3 h 5 min, 4 days */
  duration(s) {
    if (!has(s)) return "";
    s = Math.max(0, Math.round(s));
    if (s < 60) return `${s} s`;
    const m = Math.floor(s / 60);
    if (m < 60) return `${m} min`;
    const h = Math.floor(m / 60);
    if (h < 48) return m % 60 ? `${h} h ${m % 60} min` : `${h} h`;
    return `${Math.floor(h / 24)} days`;
  },
  /** Server times are Unix seconds. */
  time: (ts) => new Date(ts * 1000).toLocaleTimeString([], HOUR),
  day: (ts) => new Date(ts * 1000).toLocaleDateString([], DAY),
  dateTime: (ts) => new Date(ts * 1000).toLocaleString([], { ...DAY, ...HOUR }),
  number: (n) => n.toLocaleString("en-US"),
  /** 0.4, 19.8 or 245: as many digits as mean something. */
  rate: (n) => (n < 0.05 ? "0" : n < 99.95 ? n.toFixed(1) : Math.round(n).toLocaleString("en-US")),
  /** 1,921 Mbps */
  mbps: (n) => (has(n) ? `${Math.round(n).toLocaleString("en-US")} Mbps` : ""),
  bytes(n) {
    if (!has(n)) return "";
    const units = ["B", "KB", "MB", "GB", "TB"];
    let i = 0;
    while (n >= 1000 && i < units.length - 1) [n, i] = [n / 1000, i + 1];
    return `${n >= 100 || i === 0 ? Math.round(n) : n.toFixed(1)} ${units[i]}`;
  },
  plural: (n, one, many = `${one}s`) => `${fmt.number(n)} ${n === 1 ? one : many}`,
};

/** How each satellite state is shown. `kind` goes with chip(). */
export const STATES = {
  up: { label: "Up", kind: "good", text: "Working" },
  degraded: { label: "Degraded", kind: "warning", text: "Partly working" },
  hung: { label: "Hung", kind: "critical", text: "Connected, but nothing behind it answers" },
  down: { label: "Down", kind: "critical", text: "Gone from the network" },
  unknown: { label: "Unknown", kind: "", text: "The router cannot be asked" },
};

/** Where the internet was broken. */
export const FAULTS = {
  router: { label: "The router did not answer", text: "The router itself was gone or restarting." },
  cable: { label: "No signal from the modem", text: "The cable to the modem was out, or the modem was off." },
  provider: { label: "The modem or the provider", text: "The router and its cable to the modem worked, but nothing beyond answered." },
};

/** Why a satellite is not simply up. */
export const CHECKS = {
  backhaul: "the router does not list its link",
  ping: "it does not answer the router",
  canary: "the device behind it does not answer",
};

/**
 * A client's signal as { level: 0-4, text }, or null for a cable. The router
 * reports dBm; a satellite reports only its own score from 0 to 100.
 */
export function signal(client) {
  if (has(client.signal_dbm)) {
    const d = client.signal_dbm;
    return { level: d >= -55 ? 4 : d >= -65 ? 3 : d >= -72 ? 2 : d >= -80 ? 1 : 0, text: `${d} dBm` };
  }
  if (has(client.signal_score)) {
    const s = client.signal_score;
    return { level: s >= 60 ? 4 : s >= 45 ? 3 : s >= 30 ? 2 : s >= 15 ? 1 : 0, text: `${s} of 100` };
  }
  return null;
}

/** "Router" or the satellite's name. */
export function placeOf(client, state = live.state) {
  if (!client.satellite) return "Router";
  const s = state && state.satellites.find((x) => x.mac === client.satellite);
  return s ? s.name : "Satellite";
}

// ---------------------------------------------------------------------------
// Dark or light
// ---------------------------------------------------------------------------

const root = document.documentElement;

export const theme = () => root.dataset.theme;

export function setTheme(t) {
  root.dataset.theme = t;
  try {
    localStorage.setItem("theme", t);
  } catch {
    // Private windows may refuse. Dark comes back next time.
  }
}

try {
  if (localStorage.getItem("theme") === "light") root.dataset.theme = "light";
} catch {
  // As above.
}
