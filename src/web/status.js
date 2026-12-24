// A plain status page, until the real interface is built. Device names come
// from the devices themselves, so text only ever goes in as text.
"use strict";

const STATE_EVERY_MS = 5000;
const LISTS_EVERY_MS = 30000;
/** No answer for this long: Phoniquiti itself is gone. */
const SILENCE_MS = 12000;

const STATES = {
  up: "Working",
  degraded: "Partly working",
  hung: "Connected, but nothing behind it answers",
  down: "Down",
  unknown: "Unknown, because the router cannot be reached",
};
const CHECKS = {
  backhaul: "the router does not list its link",
  ping: "it does not answer the router",
  canary: "the device behind it does not answer",
};

const $ = (id) => document.getElementById(id);
let state = null; // the last good answer
let answeredAt = 0; // when it came, by this device's clock
let trouble = null; // why the last request failed
const rows = new Map(); // MAC address -> table row
const known = new Set(); // acknowledged here, not yet in a poll

/** An element with children; strings become text. */
function el(tag, className, ...children) {
  const e = document.createElement(tag);
  if (className) e.className = className;
  e.append(...children.filter((c) => c !== null && c !== undefined && c !== ""));
  return e;
}

/** A name from outside. `bdi` keeps right-to-left tricks inside it. */
const name = (text) => el("bdi", "", text);

function duration(s) {
  if (s === null || s === undefined) return "";
  s = Math.max(0, Math.round(s));
  if (s < 60) return `${s} s`;
  const m = Math.floor(s / 60);
  if (m < 60) return `${m} min`;
  const h = Math.floor(m / 60);
  if (h < 48) return m % 60 ? `${h} h ${m % 60} min` : `${h} h`;
  return `${Math.floor(h / 24)} days`;
}

const clock = (ts) =>
  new Date(ts * 1000).toLocaleString([], { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" });

const joined = (parts) => parts.filter(Boolean).join(" · ");
const has = (v) => v !== null && v !== undefined;

async function ask(path, options = {}) {
  const stop = new AbortController();
  const timer = setTimeout(() => stop.abort(), 10000);
  try {
    const r = await fetch(path, { cache: "no-store", ...options, signal: stop.signal });
    const body = await r.json().catch(() => null);
    if (!r.ok) throw new Error((body && body.error) || `Phoniquiti answered with error ${r.status}.`);
    if (!body) throw new Error("Phoniquiti's answer made no sense.");
    return body;
  } catch (e) {
    // The browser's own wording for "no connection" helps nobody.
    if (e instanceof TypeError || e.name === "AbortError") throw new Error("Phoniquiti is not answering.");
    throw e;
  } finally {
    clearTimeout(timer);
  }
}

// --- freshness ------------------------------------------------------------

function showFreshness() {
  const silent = Date.now() - answeredAt;
  let alert = null;
  if (!state) {
    alert = trouble;
    $("fresh").textContent = trouble ? "Trying again every few seconds." : "Loading…";
  } else {
    const f = state.freshness;
    const age = has(f.age_s) ? f.age_s + Math.floor(silent / 1000) : null;
    $("fresh").textContent = age === null ? "" : `Data from ${duration(age)} ago.`;
    if (trouble || silent > SILENCE_MS) {
      const at = new Date(answeredAt).toLocaleTimeString();
      alert = `${trouble || "Phoniquiti is not answering."} Below is what it said at ${at}.`;
    } else if (f.stale) {
      const why = f.error ? ` ${f.error}` : "";
      alert = has(f.last_good_poll)
        ? `No news from the router for ${duration(age)}.${why} Below is the last known picture.`
        : `No data from the router yet.${why}`;
    } else {
      const notes = [];
      if (f.error) notes.push(`The last try failed: ${f.error}`);
      if (f.problems.length) notes.push(`Could not read: ${f.problems.join(", ")}.`);
      if (notes.length) $("fresh").textContent += ` ${notes.join(" ")}`;
    }
  }
  document.body.classList.toggle("stale", alert !== null);
  // Unchanged text is left alone, or screen readers repeat it.
  if ($("alert").textContent !== (alert || "")) $("alert").textContent = alert || "";
  $("alert").hidden = alert === null;
}

// --- the picture ----------------------------------------------------------

function routerLine(r) {
  if (!r.reachable) return "Cannot be reached.";
  const online = { true: "Online", false: "No internet connection" }[r.internet] || "Reachable";
  return joined([
    online,
    has(r.uptime_s) && `running for ${duration(r.uptime_s)}`,
    has(r.cpu_pct) && `processor ${Math.round(r.cpu_pct)} %`,
    has(r.mem_pct) && `memory ${Math.round(r.mem_pct)} %`,
    has(r.load1) && `load ${r.load1.toFixed(1)}`,
  ]);
}

function satellite(s, now) {
  const card = el("div", "card", el("h3", "", name(s.name)));
  card.append(el("p", `state ${s.state}`, STATES[s.state] || s.state));
  if (has(s.since)) card.append(el("p", "soft", `for ${duration(now - s.since)}, since ${clock(s.since)}`));
  if (s.failing.length) card.append(el("p", "", `What fails: ${s.failing.map((c) => CHECKS[c] || c).join("; ")}.`));
  const b = s.backhaul;
  if (!b) {
    card.append(el("p", "", "No link to the router."));
  } else {
    const best = has(b.ceiling_mbps) ? ` of at most ${b.ceiling_mbps}` : "";
    card.append(el("p", "", has(b.tx_mbps) ? `Link: ${b.tx_mbps}${best} Mbit/s` : "Link speed unknown"));
    if (has(b.tx_mbps) && b.ceiling_mbps) {
      const bar = el("meter");
      bar.max = b.ceiling_mbps;
      bar.value = b.tx_mbps;
      bar.setAttribute("aria-label", "Link speed compared with the most it can do");
      card.append(bar);
    }
    const signal = [
      has(b.rssi_dbm) && `signal ${b.rssi_dbm} dBm`,
      has(b.snr_db) && `${b.snr_db} dB above the noise`,
      has(b.channel) && `channel ${b.channel}`,
      has(b.connected_s) && `linked for ${duration(b.connected_s)}`,
    ];
    card.append(el("p", "soft", joined(signal)));
  }
  const rest = [
    `${s.client_count} ${s.client_count === 1 ? "device" : "devices"}`,
    has(s.ping_ms) && `answers in ${s.ping_ms.toFixed(1)} ms`,
    s.model,
    s.firmware,
    s.ip,
  ];
  card.append(el("p", "soft", joined(rest)));
  return card;
}

const COLUMNS = ["Name", "Connected to", "Link", "Speed to / from it", "Signal", "For"];

function newRow(mac) {
  const row = el("tr");
  for (const label of COLUMNS) {
    const cell = el("td");
    cell.dataset.label = label;
    row.append(cell);
  }
  const button = el("button", "", "OK, I know it");
  button.type = "button";
  button.addEventListener("click", () => acknowledge(mac, button));
  row.cells[0].append(el("bdi"), el("span", "mark", "new"), el("span", "mark", "private address"), button);
  return row;
}

/** Rows are kept and refilled: a button must not vanish under a finger. */
function fillRow(row, c, satellites) {
  const [label, isNew, isPrivate, button] = row.cells[0].children;
  if (!c.is_new) known.delete(c.mac);
  label.textContent = c.name;
  isNew.hidden = button.hidden = !c.is_new || known.has(c.mac);
  isPrivate.hidden = !c.private_mac;
  row.title = joined([c.kind, c.model, c.ip, c.mac]);
  const speed = has(c.tx_mbps) || has(c.rx_mbps) ? `${c.tx_mbps ?? "?"} / ${c.rx_mbps ?? "?"} Mbit/s` : "";
  const signal = has(c.signal_dbm) ? `${c.signal_dbm} dBm` : has(c.signal_score) ? `${c.signal_score} of 100` : "";
  const values = [
    c.satellite ? satellites.get(c.satellite) || c.satellite : "Router",
    c.link === "wired" ? "Cable" : joined(["Wi-Fi", c.band && `${c.band} GHz`]),
    speed,
    signal,
    duration(c.connected_s),
  ];
  values.forEach((v, i) => (row.cells[i + 1].textContent = v));
}

function showState() {
  $("main").hidden = false;
  $("version").textContent = state.version;
  $("demo").hidden = !state.demo;
  $("router").textContent = routerLine(state.router);
  const now = state.freshness.now;
  const satellites = state.satellites.map((s) => satellite(s, now));
  $("satellites").replaceChildren(...(satellites.length ? satellites : ["None known."]));

  const names = new Map(state.satellites.map((s) => [s.mac, s.name]));
  const present = new Set(state.clients.map((c) => c.mac));
  for (const [mac, row] of rows) {
    if (!present.has(mac)) {
      row.remove();
      rows.delete(mac);
    }
  }
  $("count").textContent = `(${state.clients.length})`;
  state.clients.forEach((c, i) => {
    if (!rows.has(c.mac)) rows.set(c.mac, newRow(c.mac));
    const row = rows.get(c.mac);
    fillRow(row, c, names);
    if ($("clients").rows[i] !== row) $("clients").insertBefore(row, $("clients").rows[i] || null);
  });
}

function showLists(outages, events) {
  const names = new Map(((state && state.satellites) || []).map((s) => [s.mac, s.name]));
  const outageLines = outages.map((o) => {
    const what = o.kind === "hung" ? " stopped answering " : " lost its link ";
    const rest = [
      o.ended_at === null ? "still going on" : `out for ${duration(o.dark_s)}`,
      o.aftershocks > 0 && `${o.aftershocks} more short ${o.aftershocks === 1 ? "drop" : "drops"} included`,
      o.requested && "a restart you asked for",
    ];
    return el("li", "", el("span", "soft", clock(o.started_at)), " ", name(names.get(o.satellite) || o.satellite), what, `(${rest.filter(Boolean).join(", ")})`);
  });
  const eventLines = events.map((e) => el("li", "", el("span", "soft", clock(e.at)), " ", name(e.text)));
  $("outages").replaceChildren(...(outageLines.length ? outageLines : [el("li", "", "None in the last 30 days.")]));
  $("events").replaceChildren(...(eventLines.length ? eventLines : [el("li", "", "Nothing yet.")]));
}

async function acknowledge(mac, button) {
  button.disabled = true;
  $("trouble").hidden = true;
  try {
    await ask(`/api/devices/${encodeURIComponent(mac)}/acknowledge`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: "{}",
    });
    known.add(mac);
    showState();
  } catch (e) {
    $("trouble").textContent = `That did not work. ${e.message}`;
    $("trouble").hidden = false;
  }
  button.disabled = false;
}

// --- keeping it going -----------------------------------------------------

let busy = false;
let listsAt = 0;

/** Apart from the rest: a broken history does not make the live data old. */
async function refreshLists() {
  listsAt = Date.now();
  try {
    const [o, e] = await Promise.all([ask("/api/outages?days=30"), ask("/api/events?limit=20")]);
    showLists(o.outages.slice(0, 10), e.events);
  } catch (e) {
    for (const id of ["outages", "events"]) $(id).replaceChildren(el("li", "", e.message));
  }
}

async function refresh() {
  if (busy) return;
  busy = true;
  try {
    state = await ask("/api/state");
    answeredAt = Date.now();
    trouble = null;
    showState();
    if (Date.now() - listsAt >= LISTS_EVERY_MS) refreshLists();
  } catch (e) {
    trouble = e.message;
  } finally {
    busy = false;
    showFreshness();
  }
}

refresh();
setInterval(refresh, STATE_EVERY_MS);
setInterval(showFreshness, 1000);
// A phone that wakes up shows old numbers: refresh at once.
document.addEventListener("visibilitychange", () => {
  if (!document.hidden) {
    showFreshness();
    refresh();
  }
});
