// The buttons that act on the network, and the list of what they did.
import { ask, button, chip, el, every, fmt, has, live, name, onState, openDialog, post, toast } from "./core.js";

/** Each kind of button: its label, and where it is sent. */
const KINDS = {
  disconnect: { label: "Disconnect", path: "/api/actions/disconnect" },
  reboot_satellite: { label: "Reboot satellite", path: "/api/actions/reboot-satellite" },
  reboot_router: { label: "Reboot router", path: "/api/actions/reboot-router" },
};
const OUTCOMES = {
  sent: ["Under way", ""],
  done: ["Done", "good"],
  failed: ["Failed", "critical"],
  no_response: ["No response", "warning"],
};
const EVERY_MS = 5000;
/** Phoniquiti gives up on a reboot after this. */
const REBOOT_S = 600;
/** For this long the button itself says how its last press ended. */
const RECENT_S = 600;
const FIRST_ROWS = 10;
const MORE_ROWS = 20;

let known = null; // the last answer of /api/actions
let trouble = null; // why there is none
let shown = FIRST_ROWS;
/** Actions without an outcome so far. The page says when they get one. */
const pending = new Set();
let draw = () => {};

// ---------------------------------------------------------------------------
// What the server knows
// ---------------------------------------------------------------------------

let ahead = 0; // the server's clock minus this device's, in seconds
let heard = null;
const now = () => Date.now() / 1000 + ahead;

async function load() {
  try {
    known = await ask(`/api/actions?limit=${Math.min(500, Math.max(50, shown + 1))}`);
    trouble = null;
    for (const a of known.actions) {
      if (a.outcome === "sent") pending.add(a.id);
      else if (pending.delete(a.id)) announce(a);
    }
  } catch (e) {
    trouble = e.message;
  }
  update();
}

const newest = (kind, mac) => known && known.actions.find((a) => a.kind === kind && a.mac === mac);

/** The router's reboot that is under way, if there is one. */
function routerReboot() {
  const a = newest("reboot_router", null);
  return a && a.outcome === "sent" && now() - a.at < REBOOT_S ? a : null;
}

/**
 * What keeps itself up to date: elements, each with how to do that. It ends
 * when the element leaves the page. One that never got there is held weakly.
 */
const followers = new Set();
const updates = new WeakMap();

function follow(element, fn) {
  updates.set(element, fn);
  followers.add({ ref: new WeakRef(element), arrived: false });
  fn();
}

function update() {
  for (const f of followers) {
    const element = f.ref.deref();
    if (!element || (f.arrived && !element.isConnected)) {
      followers.delete(f);
      continue;
    }
    f.arrived = element.isConnected;
    updates.get(element)();
  }
  draw();
}

// ---------------------------------------------------------------------------
// Words
// ---------------------------------------------------------------------------

/** "Reboot Upstairs", for a title, a button and the list. */
function act(kind, target) {
  if (kind === "reboot_router") return el("span", "", "Reboot the router");
  return el("span", "", kind === "disconnect" ? "Disconnect " : "Reboot ", name(target));
}

/** The detail as a sentence. The router's own words have no full stop. */
const detail = (a) => (a.detail && !/[.!?]$/.test(a.detail) ? `${a.detail}.` : a.detail || "");

/** What became of it. */
function result(a) {
  const reboot = a.kind !== "disconnect";
  if (a.outcome === "sent") return detail(a) || (reboot ? "Waiting for it to come back." : "");
  if (a.outcome !== "done") return detail(a);
  return reboot ? `Back after ${fmt.duration(a.finished_at - a.at)}. ${detail(a)}`.trim() : "";
}

function announce(a) {
  const who = a.kind === "reboot_router" ? "The router" : name(a.name);
  if (a.outcome === "failed") {
    toast(el("span", "", act(a.kind, a.name), ` failed: ${detail(a)}`), "critical");
  } else if (a.outcome === "no_response") {
    toast(el("span", "", act(a.kind, a.name), `: ${detail(a)}`), "critical");
  } else if (a.kind === "disconnect") {
    toast(el("span", "", who, " was disconnected. It may come back by itself."), "good");
  } else {
    toast(el("span", "", who, ` has rebooted. ${result(a)}`), "good");
  }
}

// ---------------------------------------------------------------------------
// The buttons
// ---------------------------------------------------------------------------

let notes = 0;

/**
 * A button for one action, or null if it makes no sense for this target.
 * `kind`: "disconnect" with a client, "reboot_satellite" with a satellite,
 * "reboot_router" with null. It asks before it does anything. While it cannot
 * be used, the reason stands next to it. It keeps itself up to date for as
 * long as it is on the page: `target` only says which one is meant.
 */
export function controlButton(kind, target) {
  if (!KINDS[kind] || (kind !== "reboot_router" && !target)) return null;
  if (kind === "disconnect" && (target.link !== "wifi" || target.satellite)) return null;

  const mac = target ? target.mac : null;
  const note = el("p", "soft");
  note.id = `control-note-${++notes}`;
  const press = button(KINDS[kind].label, () => {
    judge();
    if (press.getAttribute("aria-disabled") === "true") return;
    askFirst(kind, current(kind, mac), () => note.setAttribute("aria-live", "polite"));
  }, "quiet");
  press.setAttribute("aria-describedby", note.id);
  const box = el("div", "control", press, note);

  const judge = () => {
    const { off, text } = condition(kind, mac);
    // Not `disabled`: that would take the focus away while it waits, and
    // nobody could reach the reason by keyboard.
    press.setAttribute("aria-disabled", String(off));
    if (note.textContent !== text) note.textContent = text;
    note.hidden = !text;
  };
  follow(box, judge);
  return box;
}

/** The target as it is now. */
function current(kind, mac) {
  if (!live.state || kind === "reboot_router") return null;
  return live.state[kind === "disconnect" ? "clients" : "satellites"].find((x) => x.mac === mac);
}

/** Whether a button is off, and what stands next to it. */
function condition(kind, mac) {
  const off = (...text) => ({ off: true, text: text.filter(Boolean).join(" ") });
  if (!known) return off(trouble || "Loading.");
  if (!known.enabled[kind]) return off(`Turned off in Phoniquiti's settings: ${kind} under [controls].`);

  const last = lately(newest(kind, mac));
  const reboot = routerReboot();
  if (reboot) return off(kind === "reboot_router" ? last : "The router is rebooting.");
  const until = kind === "reboot_router" ? known.wait_until.router : known.wait_until.satellites[mac];
  if (has(until) && now() < until) return off(last, `It can be rebooted again at ${fmt.time(until)}.`);
  if (live.stale) return off(last, "The router cannot be reached, so nothing can be sent.");
  if (kind !== "reboot_router") {
    const target = current(kind, mac);
    if (!target) return off(last, "It is not connected right now.");
    if (kind === "disconnect" && (target.satellite || target.link !== "wifi")) {
      return off(last, "It is not on the router's own Wi-Fi any more.");
    }
  }
  return { off: false, text: last };
}

/** How the last press ended, while that is news. */
function lately(a) {
  if (!a || now() - a.at > RECENT_S) return "";
  const time = fmt.time(a.at);
  if (a.outcome === "failed") return `Failed at ${time}: ${detail(a)}`;
  if (a.outcome === "no_response") return `Tried at ${time}. ${detail(a)}`;
  if (a.kind === "disconnect") return a.outcome === "sent" ? "Asking the router." : `Disconnected at ${time}.`;
  return a.outcome === "sent" ? `Asked to reboot at ${time}. ${result(a)}` : `Rebooted at ${time}.`;
}

// ---------------------------------------------------------------------------
// Asking first
// ---------------------------------------------------------------------------

/** What will happen, to whom, and for how long. */
function consequences(kind, target) {
  if (kind === "disconnect") {
    return [
      el("p", "", "The router drops ", name(target.name), " from its Wi-Fi."),
      el("p", "", "Most devices come back by themselves within seconds. This does not keep a device out."),
    ];
  }
  if (kind === "reboot_router") {
    const s = live.state;
    const units = s && `${fmt.plural(s.satellites.length, "satellite")} and ${fmt.plural(s.clients.length, "device")}`;
    const all = units ? `The whole network, with ${units},` : "The whole network";
    return [
      el("p", "", `${all} goes down for a few minutes, and the internet with it.`),
      el("p", "", "This page loses contact too. It carries on by itself when the router is back."),
    ];
  }
  const n = target.client_count;
  const devices = n === 1 ? "Its device" : `Its ${n} devices`;
  const back = n === 1 ? "comes back by itself" : "come back by themselves";
  if (target.state === "hung" || target.state === "down") {
    const what = target.state === "hung"
      ? " is connected to the router, but nothing behind it answers. A reboot may cure that."
      : " is gone from the network, so the request may not reach it.";
    return [
      el("p", "", name(target.name), what),
      el("p", "", "A reboot takes about 2 minutes. Its devices come back by themselves afterwards."),
    ];
  }
  return [
    n > 0
      ? el("p", "", `${devices} will be offline for about 2 minutes and then ${back}.`)
      : el("p", "", "It will be gone for about 2 minutes. No device is connected to it right now."),
    n > 0 && el("p", "", "If you are using one of them, this page loses contact for that time."),
  ];
}

function askFirst(kind, target, onSent) {
  const targetName = target ? target.name : "";
  const warning = el("div", "confirm");
  const body = el("div", "confirm", warning);
  if (!known.tested) body.append(el("p", "untested", "This button has not been tried on a real router yet."));
  const problem = el("p", "problem");
  problem.setAttribute("role", "alert");
  body.append(problem);
  body.id = "confirm-text";

  let pressed = false;
  const cancel = button("Cancel", () => dialog.close(), "quiet");
  const go = button(act(kind, targetName), async () => {
    if (pressed) return;
    pressed = true;
    go.setAttribute("aria-disabled", "true");
    go.textContent = "Sending";
    try {
      const { id } = await post(KINDS[kind].path, { ...(target && { mac: target.mac }), confirm: true });
      pending.add(id);
      onSent();
      const who = kind === "reboot_router" ? "The router" : name(targetName);
      toast(kind === "disconnect"
        ? el("span", "", "Disconnecting ", who, ".")
        : el("span", "", who, " was asked to reboot."));
      dialog.close();
    } catch (e) {
      // Without an answer nobody knows whether it was sent.
      const unsure = e.message === "Phoniquiti is not answering.";
      const text = e.message + (unsure ? " The request may have been sent. The list of actions will show it." : "");
      if (!dialog.element.open) toast(text, "critical");
      problem.textContent = text;
      // No second try from here: the question may no longer be the right one.
      cancel.textContent = "Close";
      cancel.focus();
      go.remove();
    }
    // The router usually answers within a second or two.
    load();
    setTimeout(load, 2000);
  }, kind === "disconnect" ? "" : "danger");

  const title = act(kind, targetName);
  title.append("?");
  const dialog = openDialog({ title, body, buttons: [cancel, go] });
  // It may lie over another window, which has the usual name already.
  const heading = dialog.element.querySelector("h2");
  heading.id = "confirm-title";
  dialog.element.setAttribute("aria-labelledby", heading.id);
  dialog.element.setAttribute("aria-describedby", body.id);
  cancel.focus();
  // A window can be open for long, and the number of devices changes.
  follow(warning, () => {
    const news = el("div", "", ...consequences(kind, current(kind, target && target.mac) || target));
    if (!pressed && news.textContent !== warning.textContent) warning.replaceChildren(...news.childNodes);
  });
}

// ---------------------------------------------------------------------------
// The panel
// ---------------------------------------------------------------------------

export function mountActions({ section, body }) {
  const counters = el("p", "numbers");
  const meaning = el("p", "soft",
    "A walk is saved when a satellite that was hung or down comes back after a reboot from here.");
  const none = el("p", "soft");
  const list = el("ul", "list");
  list.setAttribute("role", "list");
  list.tabIndex = -1;
  const more = button("Show more", () => {
    shown += MORE_ROWS;
    draw();
    if (more.hidden) list.focus();
    load();
  }, "quiet");
  body.append(counters, meaning, none, list, more);
  section.hidden = true;

  const notice = el("p", "");
  notice.id = "rebooting";
  notice.setAttribute("role", "status");
  document.getElementById("alert").before(notice);

  const rows = new Map(); // by the action's id
  draw = () => {
    drawNotice(notice);
    if (!known) return;
    const c = known.counts;
    const unused = known.actions.length === 0;
    section.hidden = unused && !Object.values(known.enabled).includes(true);
    say(counters, [
      `Satellite reboots: ${fmt.number(c.satellite_reboots)}`,
      `Router reboots: ${fmt.number(c.router_reboots)}`,
      `Devices disconnected: ${fmt.number(c.disconnects)}`,
      `Walks saved: ${fmt.number(c.walks_saved)}`,
    ].join(" · "));
    say(none, unused ? "No button has been used yet." : "");
    none.hidden = !unused;

    const visible = known.actions.slice(0, shown);
    for (const [id, r] of rows) {
      if (visible.some((a) => a.id === id)) continue;
      r.element.remove();
      rows.delete(id);
    }
    visible.forEach((a, i) => {
      if (!rows.has(a.id)) rows.set(a.id, row(a));
      const r = rows.get(a.id);
      r.update(a);
      if (list.children[i] !== r.element) list.insertBefore(r.element, list.children[i] || null);
    });
    more.hidden = known.actions.length <= shown;
  };

  onState((state) => {
    if (state.freshness.now !== heard) {
      heard = state.freshness.now;
      ahead = heard - Date.now() / 1000;
    }
    update();
  });
  every(EVERY_MS, load);
}

/** Unchanged text is left alone, or screen readers repeat it. */
function say(element, text) {
  if (element.textContent !== text) element.textContent = text;
}

/** Losing contact is expected now, so this takes the place of the alarm. */
function drawNotice(notice) {
  const a = routerReboot();
  document.body.classList.toggle("router-rebooting", Boolean(a));
  notice.hidden = !a;
  if (!a) return;
  say(notice, [
    `The router was asked to reboot at ${fmt.time(a.at)}.`,
    detail(a),
    "The network goes down for a few minutes, and this page may lose contact. It carries on by itself.",
  ].filter(Boolean).join(" "));
}

function row(a) {
  const status = el("div", "status");
  const time = el("time", "soft numbers", fmt.dateTime(a.at));
  time.dateTime = new Date(a.at * 1000).toISOString();
  const element = el("li", "", time, el("div", "what", act(a.kind, a.name)), status);
  let before = null;
  return {
    element,
    update(a) {
      const text = result(a);
      const same = `${a.outcome} ${a.walk_saved} ${text}`;
      if (same === before) return;
      before = same;
      const [word, kind] = OUTCOMES[a.outcome] || [a.outcome, ""];
      status.replaceChildren(chip(word, kind));
      if (text) status.append(el("span", "", text));
      if (a.walk_saved) status.append(chip("Walk saved", "good"));
    },
  };
}
