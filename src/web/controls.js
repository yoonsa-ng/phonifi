// The buttons that act on the network, and the list of what they did.
import { ask, button, chip, el, every, fmt, has, live, name, onState, openDialog, post, refresh, toast } from "./core.js";

/**
 * Each kind of action: the label of its button, where it is sent and what
 * with. `setting` is its name under [controls], if that is not the same.
 */
const KINDS = {
  disconnect: { label: "Disconnect", path: "/api/actions/disconnect", says: (t) => ({ mac: t.mac }) },
  reboot_satellite: { label: "Reboot satellite", path: "/api/actions/reboot-satellite", says: (t) => ({ mac: t.mac }) },
  reboot_router: { label: "Reboot router", path: "/api/actions/reboot-router", says: () => ({}) },
  lights_off: { label: "Switch lights off", path: "/api/actions/lights", setting: "lights", says: () => ({ on: false }) },
  lights_on: { label: "Switch lights on", path: "/api/actions/lights", setting: "lights", says: () => ({ on: true }) },
  port_off: { label: "Switch off", path: "/api/actions/port", setting: "ports", says: (t) => ({ port: t.port, on: false }) },
  port_on: { label: "Switch on", path: "/api/actions/port", setting: "ports", says: (t) => ({ port: t.port, on: true }) },
  block: { label: "Block", path: "/api/actions/block", setting: "block", says: (t) => ({ mac: t.mac, blocked: true }) },
  unblock: { label: "Allow again", path: "/api/actions/block", setting: "block", says: (t) => ({ mac: t.mac, blocked: false }) },
};
/** Buttons that turn into their opposite: what each does, and how to undo it. */
const SWITCHES = {
  lights: ["lights_off", "lights_on"],
  ports: ["port_off", "port_on"],
  block: ["block", "unblock"],
};
const OFF = ["lights_off", "port_off", "block"];
const ON = ["lights_on", "port_on", "unblock"];
const REBOOTS = ["reboot_satellite", "reboot_router"];
const OUTCOMES = {
  sent: ["Under way", ""],
  done: ["Done", "good"],
  failed: ["Failed", "critical"],
  no_response: ["No response", "warning"],
};
const EVERY_MS = 5000;
/** PhoniFi gives up on a reboot after this. */
const REBOOT_S = 600;
/** For this long the button itself says how its last press ended. */
const RECENT_S = 600;
const FIRST_ROWS = 10;
const MORE_ROWS = 20;

export let known = null; // the last answer of /api/actions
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
      else if (pending.delete(a.id)) {
        announce(a);
        // The page shows what the router took, without waiting for its turn.
        if (a.kind in AFTER) refresh();
      }
    }
  } catch (e) {
    trouble = e.message;
  }
  update();
  for (const fn of waiting) fn();
}

/** Says how these actions end. The router usually answers within seconds. */
export function track(ids) {
  for (const id of ids) pending.add(id);
  for (const ms of [0, 700, 2000]) setTimeout(load, ms);
}

/** The last action of one of these kinds on this target. A port has only its name. */
function newest(kinds, target) {
  const mac = target && target.mac ? target.mac : null;
  const port = target && !mac ? `Port ${target.port}` : null;
  return known && known.actions.find((a) => kinds.includes(a.kind) && a.mac === mac && (!port || a.name === port));
}

/** The router's reboot that is under way, if there is one. */
function routerReboot() {
  const a = newest(["reboot_router"], null);
  return a && a.outcome === "sent" && now() - a.at < REBOOT_S ? a : null;
}

const LOADING = "Loading.";
const waiting = new Set();
/** Calls `fn` whenever there is news about the buttons, not only about the network. */
export const onButtons = (fn) => waiting.add(fn);
/** False until the first answer, so that a reason does not flash up. */
export const buttonsKnown = () => Boolean(known || trouble);

/** Why lights, ports or blocking do not work here, or "" if they do. */
export function whyNoSwitch(setting) {
  if (!known) return trouble || LOADING;
  if (known.needs_script) return "The router needs the newer script that came with this version of PhoniFi.";
  return known.enabled[setting] ? "" : `Turned off in PhoniFi's settings: ${setting} under [controls].`;
}

/** Why no channel can be changed here, or "" if it can. */
export function whyNoChannels() {
  if (!known) return trouble || LOADING;
  if (live.stale) return "The router cannot be reached, so nothing can be sent.";
  if (!live.state.router.radios.some((r) => r.channels)) {
    return "Applying needs the router update: the newer script that came with this version of PhoniFi.";
  }
  if (!known.enabled.channels) return "Applying is turned off in PhoniFi's settings: channels under [controls].";
  return routerReboot() ? "The router is rebooting." : "";
}

/**
 * What the router and the owner say about something that can be switched off:
 * { off, wanted }. `off` is null if the router cannot say.
 */
export function switchedOff(what, target) {
  const r = live.state && live.state.router;
  if (!r) return { off: null, wanted: false };
  if (what === "block") {
    const b = r.blocked.find((x) => x.mac === target.mac);
    return b ? { off: b.in_place, wanted: b.wanted } : { off: r.ports_off ? false : null, wanted: false };
  }
  if (what === "lights") return { off: r.ports_off ? r.lights === false : null, wanted: r.wanted_off.lights };
  return { off: r.ports_off ? r.ports_off.includes(target.port) : null, wanted: r.wanted_off.ports.includes(target.port) };
}

/**
 * What keeps itself up to date: elements, each with how to do that. It ends
 * when the element leaves the page. One that never got there is held weakly.
 */
const followers = new Set();
const updates = new WeakMap();

export function follow(element, fn) {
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
  switch (kind) {
    case "reboot_router": return el("span", "", "Reboot the router");
    case "lights_off": return el("span", "", "Switch the router’s lights off");
    case "lights_on": return el("span", "", "Switch the router’s lights on");
    case "port_off": return el("span", "", `Switch ${target.toLowerCase()} off`);
    case "port_on": return el("span", "", `Switch ${target.toLowerCase()} on`);
    case "block": return el("span", "", "Block ", name(target));
    case "unblock": return el("span", "", "Allow ", name(target), " again");
    case "channel": return el("span", "", `Move ${target}`);
    default: return el("span", "", kind === "disconnect" ? "Disconnect " : "Reboot ", name(target));
  }
}

/** How it is after that, as the end of a sentence about it. */
const AFTER = {
  lights_off: "off", lights_on: "on again", port_off: "off", port_on: "on again", block: "blocked", unblock: "allowed again",
};

/** The detail as a sentence. The router's own words have no full stop. */
const detail = (a) => (a.detail && !/[.!?]$/.test(a.detail) ? `${a.detail}.` : a.detail || "");

/** What became of it. */
function result(a) {
  const reboot = REBOOTS.includes(a.kind);
  if (a.outcome === "sent") return detail(a) || (reboot ? "Waiting for it to come back." : "");
  if (a.outcome !== "done") return detail(a);
  return reboot ? `Back after ${fmt.duration(a.finished_at - a.at)}. ${detail(a)}`.trim() : detail(a);
}

function announce(a) {
  const who = a.kind === "reboot_router" ? "The router" : name(a.name);
  if (a.outcome === "failed") {
    toast(el("span", "", act(a.kind, a.name), ` failed: ${detail(a)}`), "critical");
  } else if (a.outcome === "no_response") {
    toast(el("span", "", act(a.kind, a.name), `: ${detail(a)}`), "critical");
  } else if (a.kind === "channel") {
    toast(`The router moved ${a.name}.`, "good");
    refresh();
  } else if (a.kind === "disconnect") {
    toast(el("span", "", who, " was disconnected. It may come back by itself."), "good");
  } else if (a.kind in AFTER) {
    const lights = a.kind === "lights_off" || a.kind === "lights_on";
    toast(el("span", "", lights ? "The router’s lights are " : el("span", "", who, " is "), `${AFTER[a.kind]}.`), "good");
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
 * `what`: "disconnect" with a client, "reboot_satellite" with a satellite,
 * "reboot_router" with null. "lights" with null, "ports" with { port } and
 * "block" with a device are switches: once it is off, the same button undoes
 * it. It asks before it does anything. While it cannot be used, the reason
 * stands next to it. It keeps itself up to date for as long as it is on the
 * page: `target` only says which one is meant.
 */
export function controlButton(what, target) {
  const alone = what === "reboot_router" || what === "lights";
  if (!(KINDS[what] || SWITCHES[what]) || (!alone && !target)) return null;
  if (what === "disconnect" && (target.link !== "wifi" || target.satellite)) return null;

  const note = el("p", "soft");
  note.id = `control-note-${++notes}`;
  let kind = null;
  const press = button("", () => {
    judge();
    if (press.getAttribute("aria-disabled") === "true") return;
    askFirst(kind, current(kind, target), () => note.setAttribute("aria-live", "polite"));
  }, "quiet");
  press.setAttribute("aria-describedby", note.id);
  const box = el("div", "control", press, note);

  const judge = () => {
    const now = kindNow(what, target);
    if (now !== kind) {
      kind = now;
      press.textContent = KINDS[kind].label;
      // Several ports stand side by side.
      if (what === "ports") press.setAttribute("aria-label", act(kind, `Port ${target.port}`).textContent);
    }
    const { off, text } = condition(kind, target);
    // Not `disabled`: that would take the focus away while it waits, and
    // nobody could reach the reason by keyboard.
    press.setAttribute("aria-disabled", String(off));
    if (note.textContent !== text) note.textContent = text;
    note.hidden = !text;
  };
  follow(box, judge);
  return box;
}

/** What the button would do now. */
function kindNow(what, target) {
  if (!SWITCHES[what]) return what;
  const { off, wanted } = switchedOff(what, target);
  return SWITCHES[what][off || wanted ? 1 : 0];
}

/** The target as it is now. */
function current(kind, target) {
  if (!live.state || !target) return null;
  if (kind === "port_off" || kind === "port_on") return { port: target.port, name: `Port ${target.port}` };
  if (kind === "block" || kind === "unblock") {
    const all = [...live.state.clients, ...live.state.router.blocked];
    return all.find((x) => x.mac === target.mac) || { mac: target.mac, name: target.name || target.mac };
  }
  return live.state[kind === "disconnect" ? "clients" : "satellites"].find((x) => x.mac === target.mac);
}

/** Whether a button is off, and what stands next to it. */
function condition(kind, target) {
  const off = (...text) => ({ off: true, text: text.filter(Boolean).join(" ") });
  if (!known) return off(trouble || LOADING);
  if (KINDS[kind].setting) return switchCondition(kind, target, off);
  if (!known.enabled[kind]) return off(`Turned off in PhoniFi's settings: ${kind} under [controls].`);

  const last = lately(newest([kind], target));
  const reboot = routerReboot();
  if (reboot) return off(kind === "reboot_router" ? last : "The router is rebooting.");
  const until = kind === "reboot_router" ? known.wait_until.router : known.wait_until.satellites[target.mac];
  if (has(until) && now() < until) return off(last, `It can be rebooted again at ${fmt.time(until)}.`);
  if (live.stale) return off(last, "The router cannot be reached, so nothing can be sent.");
  if (kind !== "reboot_router") {
    const there = current(kind, target);
    if (!there) return off(last, "It is not connected right now.");
    if (kind === "disconnect" && (there.satellite || there.link !== "wifi")) {
      return off(last, "It is not on the router's own Wi-Fi any more.");
    }
  }
  return { off: false, text: last };
}

function switchCondition(kind, target, off) {
  const { setting } = KINDS[kind];
  const undo = ON.includes(kind);
  const why = whyNoSwitch(setting);
  // An undo works whatever the settings say.
  if (why && !undo) return off(why);
  const a = newest(SWITCHES[setting], target);
  const last = lately(a);
  if (a && a.outcome === "sent") return off(last);
  if (routerReboot()) return off("The router is rebooting.");
  if (live.stale) return off(last, "The router cannot be reached, so nothing can be sent.");

  const is = switchedOff(setting, target);
  let text = last;
  if (is.wanted && !is.off) {
    const should = `${setting === "lights" ? "They" : "This"} should be ${kind === "unblock" ? "blocked" : "off"}`;
    text = why
      ? `${should}, but the router has forgotten it. ${why}`
      : `${should}, but the router has forgotten it. PhoniFi does it again by itself.`;
  }
  return { off: false, text };
}

/** How the last press ended, while that is news. */
function lately(a) {
  if (!a || now() - a.at > RECENT_S) return "";
  const time = fmt.time(a.at);
  if (a.outcome === "failed") return `Failed at ${time}: ${detail(a)}`;
  if (a.outcome === "no_response") return `Tried at ${time}. ${detail(a)}`;
  if (a.outcome === "sent" && !REBOOTS.includes(a.kind)) return "Asking the router.";
  if (a.kind === "disconnect") return `Disconnected at ${time}.`;
  if (a.kind in AFTER) {
    if (a.kind === "block" || a.kind === "unblock") return `${a.kind === "block" ? "Blocked" : "Allowed again"} at ${time}.`;
    return `Switched ${OFF.includes(a.kind) ? "off" : "on"} at ${time}.`;
  }
  return a.outcome === "sent" ? `Asked to reboot at ${time}. ${result(a)}` : `Rebooted at ${time}.`;
}

// ---------------------------------------------------------------------------
// Asking first
// ---------------------------------------------------------------------------

const LOSE_THIS = "If you are using this page through that cable, you lose it too.";
const AFTER_RESTART = "A restart of the router ends this. PhoniFi then does it again by itself, a few minutes later.";

/** A private address: its owner can change it at any time. */
const isPrivate = (mac) => (parseInt(mac.slice(0, 2), 16) & 2) !== 0;

/** Names in a sentence: "A, B and C". */
function listed(names) {
  return names.flatMap((n, i) => [i === 0 ? "" : i === names.length - 1 ? " and " : ", ", name(n)]);
}

function switchConsequences(kind, target) {
  const s = live.state;
  if (kind === "lights_off") {
    return [
      el("p", "", "The router goes dark, and works as before. The satellites keep their lights."),
      el("p", "", "One of the lights can come back by itself, for example when the internet drops out. Then switch them on and off again."),
      el("p", "", AFTER_RESTART),
    ];
  }
  if (kind === "lights_on") return [el("p", "", "The router shows its lights again.")];
  if (kind === "port_on") return [el("p", "", "What is plugged in there is back on the network within a few seconds.")];
  if (kind === "port_off") {
    const there = (s ? s.clients : []).filter((c) => c.link === "wired" && !c.satellite && c.port === target.port);
    const [is, go] = there.length === 1 ? ["is", "goes"] : ["are", "go"];
    return [
      there.length
        ? el("p", "", ...listed(there.map((c) => c.name)), ` ${is} plugged in there, and ${go} offline until the port is switched on again.`)
        : el("p", "", "PhoniFi sees nothing plugged in there right now. What you plug in later stays offline."),
      there.length > 0 && el("p", "", LOSE_THIS),
      el("p", "", AFTER_RESTART),
    ];
  }
  if (kind === "unblock") {
    return [el("p", "", name(target.name), " may use the network again. It can take a minute until it is back.")];
  }
  const satellite = s && s.satellites.find((x) => x.mac === target.satellite);
  return [
    el("p", "", "The router lets nothing through for ", name(target.name), " any more: no internet, and nothing that is connected to the router. ",
      "That stays so until you allow it again."),
    satellite
      ? el("p", "", "It is on ", name(satellite.name), " now. It can stay on that Wi-Fi, and still reach other devices there.")
      : s && s.satellites.length > 0 && el("p", "", "It can still join the Wi-Fi of a satellite, and reach other devices there."),
    isPrivate(target.mac)
      && el("p", "", "It uses a private address, which phones change on purpose. With another one it comes back as a new device."),
    el("p", "", "If it is the device you are using right now, you lose this page too."),
    el("p", "", AFTER_RESTART),
  ];
}

/** What will happen, to whom, and for how long. */
function consequences(kind, target) {
  if (KINDS[kind].setting) return switchConsequences(kind, target);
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
  if (!known.tested[KINDS[kind].setting || kind]) body.append(el("p", "untested", "This button has not been tried on a real router yet."));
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
      const { id } = await post(KINDS[kind].path, { ...KINDS[kind].says(target), confirm: true });
      pending.add(id);
      onSent();
      const who = kind === "reboot_router" ? "The router" : name(targetName);
      // The others are done within a second or two, and say so then.
      if (kind === "disconnect") toast(el("span", "", "Disconnecting ", who, "."));
      else if (REBOOTS.includes(kind)) toast(el("span", "", who, " was asked to reboot."));
      dialog.close();
    } catch (e) {
      // Without an answer nobody knows whether it was sent.
      const text = e.message + (e.silent ? " The request may have been sent. The list of actions will show it." : "");
      if (!dialog.element.open) toast(text, "critical");
      problem.textContent = text;
      // No second try from here: the question may no longer be the right one.
      cancel.textContent = "Close";
      cancel.focus();
      go.remove();
    }
    // The router usually answers within a second or two.
    load();
    setTimeout(load, 700);
    setTimeout(load, 2000);
  }, REBOOTS.includes(kind) || kind === "port_off" || kind === "block" ? "danger" : "");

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
    const news = el("div", "", ...consequences(kind, current(kind, target) || target));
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
