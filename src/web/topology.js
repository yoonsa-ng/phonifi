// The network as a picture: Internet, router, satellites and their devices.
//
// The boxes and names are an ordinary list, so names can wrap, keys work and
// a screen reader gets units with their devices. The lines are one SVG behind
// that list, drawn from where the boxes ended up.
import {
  CHECKS, FAULTS, STATES, arrange, button, chip, el, facts, fmt, has, live, name, onState, openDialog, placeOf, signal,
  svg,
} from "./core.js";
import { openDevice } from "./device.js";
import { controlButton } from "./controls.js";
import { kindDrawing, kindLabel } from "./kinds.js";
import { mountRail } from "./rail.js";

// ---------------------------------------------------------------------------
// Drawings
// ---------------------------------------------------------------------------

const UNITS = {
  internet:
    "M14 3a11 11 0 1 0 0 22 11 11 0 0 0 0-22zM3 14h22M14 3c3.5 3 5 6.8 5 11s-1.5 8-5 11c-3.5-3-5-6.8-5-11s1.5-8 5-11z",
  router:
    "M4 14h20a2 2 0 0 1 2 2v5a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2v-5a2 2 0 0 1 2-2z"
    + "M7 14V5M21 14V5M7 18.5h.1M11 18.5h.1M17 18.5h4",
  satellite:
    "M10 15h8a2 2 0 0 1 2 2v6a2 2 0 0 1-2 2h-8a2 2 0 0 1-2-2v-6a2 2 0 0 1 2-2z"
    + "M14 20h.1M10 11a5.6 5.6 0 0 1 8 0M6.5 7a10.6 10.6 0 0 1 15 0",
};

const ROUND = "M8 1.5a6.5 6.5 0 1 0 0 13 6.5 6.5 0 0 0 0-13z";
/** A shape for every state, so that nothing hangs on colour. */
const MARKS = {
  up: `${ROUND}M5 8.3l2.1 2.1L11 6`,
  degraded: "M8 1.8 15 14H1zM8 6.2v3.6M8 11.9h.1",
  hung: "M5.2 1.5h5.6l3.7 3.7v5.6l-3.7 3.7H5.2l-3.7-3.7V5.2zM5 8h6",
  down: `${ROUND}M5.7 5.7l4.6 4.6M10.3 5.7l-4.6 4.6`,
  unknown: `${ROUND}M6.2 6.4a1.9 1.9 0 1 1 2.8 1.7c-.7.4-1 .7-1 1.3M8 11.6h.1`,
};

/** A line drawing on a square of `size` units. */
const drawing = (size, d, className) =>
  svg("svg", { class: className, viewBox: `0 0 ${size} ${size}`, "aria-hidden": "true" }, svg("path", { d }));

const mark = (state) => drawing(16, MARKS[state], `net-mark net-${state}`);

function stateChip(state) {
  const c = chip("", STATES[state].kind);
  c.classList.add("net-chip");
  c.append(mark(state), STATES[state].label);
  return c;
}

/** Four bars. The class `net-level-0` to `net-level-4` says how many are lit. */
const bars = (className = "net-bars") =>
  svg("svg", { class: className, viewBox: "0 0 16 14", "aria-hidden": "true" },
    ...[4, 7, 10, 13].map((height, i) => svg("rect", { x: i * 4, y: 14 - height, width: 3, height, rx: 0.8 })));

/** The end of a network cable: contacts, clip, and the cable leaving below. */
const plug = () =>
  svg("svg", { class: "net-plug", viewBox: "0 0 16 16", "aria-hidden": "true" },
    svg("path", { class: "net-cord", d: "M8 12v4" }),
    svg("path", { class: "net-body", d: "M2.7 1.2h10.6v8.6h-2.2V12H4.9V9.8H2.7zM6.1 9.8V7.2h3.8v2.6" }),
    svg("path", { class: "net-contacts", d: "M4.7 1.9v3M6.9 1.9v3M9.1 1.9v3M11.3 1.9v3" }));

/** Words for screen readers, where the page shows a drawing. */
const unseen = (text) => el("span", "net-unseen", text);

// What did not change is left alone, so nothing flickers or loses a selection.
function setText(node, text) {
  if (node.textContent !== text) node.textContent = text;
}

function setAttribute(node, key, value) {
  if (node.getAttribute(key) !== value) node.setAttribute(key, value);
}

// ---------------------------------------------------------------------------
// Words
// ---------------------------------------------------------------------------

/** 2:02 PM, and the day too if it was not today. */
const moment = (ts, now) => (fmt.day(ts) === fmt.day(now) ? fmt.time(ts) : fmt.dateTime(ts));

const INTERNET = {
  true: { state: "up", label: "Works", text: "The router says it is online" },
  false: { state: "down", label: "Not working", text: "The router says it is offline" },
  null: { state: "unknown", label: "Not reported", text: "not reported" },
};

/** Phoniquiti's own check says it, or the router if there is none. */
function internetOf(state, answers) {
  const { internet: checked, router } = state;
  if (!checked) return INTERNET[answers ? router.internet : null];
  const text = checked.answers ? "Phoniquiti's check is answered" : FAULTS[checked.fault].text;
  const ms = has(checked.ms) ? `, ${Math.round(checked.ms)} ms` : "";
  return { ...INTERNET[checked.answers], text, label: INTERNET[checked.answers].label + ms };
}

/** "2.5 Gbps", "100 Mbps" */
const jackSpeed = (mbps) => (mbps >= 1000 ? `${mbps / 1000} Gbps` : `${mbps} Mbps`);

/** ↓ is towards the device, or into the home. */
const flowWords = (down, up) => `↓ ${fmt.rate(down)}  ↑ ${fmt.rate(up)} Mbps`;
const flowing = (c) => (has(c.to_mbps) && has(c.from_mbps) ? c.to_mbps + c.from_mbps : 0);

/** How a device is connected, in a few words: "Port 3 · 1 Gbps", "5 GHz · -49 dBm". */
function linkDetail(c) {
  if (c.link === "wired") {
    const speed = c.tx_mbps ?? c.rx_mbps;
    return [has(c.port) ? `Port ${c.port}` : "Cable", has(speed) && jackSpeed(speed)].filter(Boolean).join(" · ");
  }
  const heard = signal(c);
  return [c.band ? `${c.band} GHz` : "Wi-Fi", heard && heard.text.replace("-", "−")].filter(Boolean).join(" · ");
}

/** What the lines show besides who is where. */
const lines = { traffic: false };
try {
  lines.traffic = localStorage.getItem("traffic") === "on";
} catch {
  // Private windows may refuse. Then it starts without.
}
/** Above this, a flow gets a thick line: background chatter does not. */
const FLOW_FROM = 0.05;
const flowWidth = (mbps) => (2.5 + 1.7 * Math.log10(1 + mbps * 10)).toFixed(1);

/** One missed answer is no news. The satellites' states wait for `stale` too. */
const routerAnswers = (state, stale) => state.router.reachable || !stale;

/** What the line to a satellite says, and since when if that matters. */
function linkWords(satellite, now) {
  const since = has(satellite.since) ? `since ${moment(satellite.since, now)}` : "";
  if (satellite.state === "down") return ["No link", since];
  if (satellite.state === "hung") return ["No answer", since];
  const speed = satellite.backhaul && satellite.backhaul.tx_mbps;
  return [has(speed) ? fmt.mbps(speed) : "Speed not reported", ""];
}

function noDevices(state) {
  if (state === "down" || state === "hung") return "Its devices are cut off until it is back.";
  return state === "up" ? "No devices connected." : "No devices reported.";
}

// ---------------------------------------------------------------------------
// Devices
// ---------------------------------------------------------------------------

function makeTile(mac) {
  const label = name("");
  const fresh = el("span", "net-new", "New");
  const words = unseen("");
  const icon = drawing(20, kindDrawing(), "net-kind");
  const level = bars();
  const cable = plug();
  const detail = el("span", "net-detail soft numbers");
  const press = button("", () => openDevice(mac), "net-device");
  press.append(icon, el("span", "net-who", el("span", "net-label", label, fresh), detail), words, level, cable);
  const tile = { row: el("li", "net-cell", press), wifi: true, isNew: false, lit: true, load: 0, update, light };

  /** `lit`: it is what the owner looks for, or they look for nothing. */
  function light(lit) {
    tile.lit = lit;
    tile.row.classList.toggle("net-dim", !lit);
  }

  function update(c) {
    tile.wifi = c.link === "wifi";
    tile.isNew = Boolean(c.is_new);
    tile.load = flowing(c);
    const known = lines.traffic && has(c.to_mbps) && has(c.from_mbps);
    setText(detail, !known ? linkDetail(c) : tile.load < FLOW_FROM ? "Idle" : flowWords(c.to_mbps, c.from_mbps));
    const strength = tile.wifi ? signal(c) : null;
    setText(label, c.name);
    const kind = kindLabel(c.kind);
    const said = c.name.toLowerCase().includes(kind.toLowerCase());
    setAttribute(press, "title", said ? c.name : `${c.name} (${kind})`);
    fresh.hidden = !c.is_new;
    press.classList.toggle("net-is-new", tile.isNew);
    setAttribute(icon.firstChild, "d", kindDrawing(c.kind));
    level.toggleAttribute("hidden", !strength);
    if (strength) setAttribute(level, "class", `net-bars net-level-${strength.level}`);
    cable.toggleAttribute("hidden", tile.wifi);
    setText(words, !tile.wifi ? ", cable" : strength ? `, Wi-Fi, signal ${strength.level} of 4` : ", Wi-Fi");
  }
  return tile;
}

/**
 * Everybody keeps their place. If somebody leaves, the last one takes the gap,
 * so one device moves and not all that came after it. Newcomers go to the end.
 */
function keepPlaces(order, devices) {
  const here = new Set(devices.map((c) => c.mac));
  for (let i = 0; i < order.length; i++) {
    while (i < order.length && !here.has(order[i])) {
      const last = order.pop();
      if (i < order.length) order[i] = last;
    }
  }
  const placed = new Set(order);
  const newcomers = devices.filter((c) => !placed.has(c.mac));
  // New devices first, so that they are not folded away when the page opens.
  newcomers.sort((a, b) => b.is_new - a.is_new);
  order.push(...newcomers.map((c) => c.mac));
}

// ---------------------------------------------------------------------------
// The picture
// ---------------------------------------------------------------------------

// The lines to the satellites run side by side in a gutter left of the boxes.
const LANE_FIRST = 5;
const LANE_STEP = 10;
/** From the last lane to the boxes: a bend and a state mark. */
const LANE_REST = 22;
const BEND = 10;
/** How far a line to a device bends. */
const TURN = 7;
/** Where the trunk runs, from the left of a device's cell. */
const TRUNK = 6;

/** What a device is found by: its kind of link, and whose it is. */
const linkKey = (c) => (c.link === "wired" ? "cable" : c.band || "wifi");
const LINK_WORDS = { cable: "Cable", 5: "5 GHz", 2.4: "2.4 GHz", wifi: "Wi-Fi" };

/** The buttons that light up some devices and dim the rest. */
function mountSpotlight(changed) {
  const chosen = { link: new Set(), owner: new Set() };
  const buttons = new Map();
  const row = el("div", "net-picks");
  const count = el("span", "soft hint");
  count.setAttribute("role", "status");
  const clear = button("Clear", () => {
    chosen.link.clear();
    chosen.owner.clear();
    changed();
  }, "quiet net-pick");
  const element = el("div", "net-spot", el("span", "soft", "Light up"), row, count, clear);
  element.setAttribute("role", "group");
  element.setAttribute("aria-label", "Light up some devices");

  const pick = (what, value, text) => {
    const key = `${what} ${value}`;
    if (!buttons.has(key)) {
      buttons.set(key, button(name(text), () => {
        if (!chosen[what].delete(value)) chosen[what].add(value);
        changed();
      }, `quiet net-pick net-pick-${what}`));
    }
    const b = buttons.get(key);
    b.setAttribute("aria-pressed", chosen[what].has(value));
    return b;
  };
  const on = () => chosen.link.size + chosen.owner.size > 0;
  const matches = (c) => (!chosen.link.size || chosen.link.has(linkKey(c)))
    && (!chosen.owner.size || chosen.owner.has(c.owner));
  return {
    element, on, matches,
    show(clients) {
      const links = Object.keys(LINK_WORDS).filter((k) => chosen.link.has(k) || clients.some((c) => linkKey(c) === k));
      links.sort((a, b) => ["cable", "5", "2.4", "wifi"].indexOf(a) - ["cable", "5", "2.4", "wifi"].indexOf(b));
      const owners = [...new Set([...chosen.owner, ...clients.map((c) => c.owner).filter(Boolean)])];
      owners.sort((a, b) => a.localeCompare(b));
      arrange(row, [
        ...links.map((k) => pick("link", k, LINK_WORDS[k])),
        ...owners.map((o) => pick("owner", o, o)),
      ]);
      setText(count, on() ? `${clients.filter(matches).length} of ${clients.length}` : "");
      clear.hidden = !on();
    },
  };
}

export function mountTopology({ tools, body }) {
  const tiles = new Map(); // a device's address -> its tile
  const units = new Map(); // a satellite's address, or "" for the router -> unit
  let shown = []; // the units from top to bottom, the router first
  let open = null; // the window about a unit
  let past = null; // the moment shown, or null for the present

  const spot = mountSpotlight(() => redraw());
  const traffic = button("Traffic", () => {
    lines.traffic = !lines.traffic;
    try {
      localStorage.setItem("traffic", lines.traffic ? "on" : "off");
    } catch {
      // As above.
    }
    redraw();
  }, "quiet");
  traffic.title = "Shows what flows right now, as the width of the lines";
  tools.append(traffic);
  const rail = mountRail({
    show(moment) {
      past = moment && { ...moment, freshness: { now: moment.to, last_good_poll: moment.to } };
      redraw();
    },
    fail(text) {
      setText(nothing, `This moment could not be loaded. ${text}`);
      nothing.hidden = false;
    },
  });
  const nothing = el("p", "net-nothing soft");
  nothing.hidden = true;

  const wires = svg("svg", { class: "net-wires", "aria-hidden": "true" });
  const list = el("ul", "net-units");
  // Safari does not count a list without bullets as one, unless told.
  list.setAttribute("role", "list");
  const net = el("div", "net", wires, list);
  const linkSample = el("li", "", sample("net-link"), "Satellite link");
  const legend = el("ul", "net-legend", linkSample,
    el("li", "", sample("net-cable"), "Cable"),
    el("li", "", sample("net-wifi"), "Wi-Fi"),
    el("li", "", bars("net-bars net-level-3"), "Wi-Fi signal"),
    el("li", "", sample("net-load"), "Traffic, wider is more"));
  legend.setAttribute("role", "list");
  legend.setAttribute("aria-label", "What the lines mean");
  net.hidden = legend.hidden = true;
  body.append(rail.element, spot.element, nothing, net, legend);

  // --- One unit --------------------------------------------------------------

  function makeUnit(mac) {
    const isRouter = mac === "";
    const label = name(isRouter ? "Router" : "");
    const count = el("span", "soft numbers");
    const states = el("span", "net-states", count);
    const box = button("", () => openUnit(mac), "net-box");
    box.setAttribute("aria-haspopup", "dialog");
    const vitals = el("span", "net-vitals soft numbers");
    box.append(drawing(28, isRouter ? UNITS.router : UNITS.satellite, "net-unit-icon"),
      el("span", "net-unit-words", label, states, vitals));

    // What comes before the box: the Internet, or the words on the link.
    const first = el("span", "net-first numbers");
    const second = el("span", "net-second soft");
    const upstream = isRouter
      ? el("div", "net-upstream net-internet", drawing(28, UNITS.internet, "net-unit-icon"),
        el("div", "net-internet-words", el("span", "", "Internet"), unseen(": "), first, second))
      : el("div", "net-upstream net-link-words", unseen("Link to the router: "), first, " ", second);

    const none = el("p", "net-none soft");
    const devices = el("ul", "net-devices");
    devices.setAttribute("role", "list");
    const more = button("", () => {
      unit.unfolded = !unit.unfolded;
      fit();
    }, "net-more");
    const moreRow = el("li", "net-cell", more);

    const paths = {
      load: svg("g", { class: "net-loads" }),
      dim: svg("path", { class: "net-trunk net-dimmed" }),
      trunk: svg("path", { class: "net-trunk" }),
      cable: svg("path", { class: "net-cable" }),
      wifi: svg("path", { class: "net-wifi" }),
      link: svg("path", { class: "net-link" }),
      // On top of the link: movement if it works, a hollow if it hangs.
      inside: svg("path", { class: "net-inside" }),
    };
    const unit = {
      mac, box, label, count, states, vitals, upstream, first, second, none, devices, more, moreRow, lines: paths,
      wiring: svg("g", {}, ...Object.values(paths)), load: 0,
      row: el("li", "net-unit", upstream, box, none, devices),
      order: [], unfolded: false, state: null, linkState: null, badge: null,
    };
    return unit;
  }

  function updateUnit(unit, { title, state, linkState, first, second = "", vitals, load = 0, clients }) {
    setText(unit.label, title);
    setText(unit.vitals, vitals);
    unit.load = load;
    setAttribute(unit.box, "title", title);
    if (unit.state !== state) {
      unit.state = state;
      unit.states.replaceChildren(stateChip(state), unit.count);
    }
    if (unit.linkState !== linkState) {
      unit.linkState = linkState;
      unit.wiring.setAttribute("class", `net-is-${linkState}`);
      if (unit.badge) unit.badge.remove();
      unit.badge = linkState === "up" ? null : mark(linkState);
      if (unit.badge) unit.wiring.append(unit.badge);
    }
    setText(unit.first, first);
    setText(unit.second, second);
    const unsaved = past && !past.devices_known;
    setText(unit.count, unsaved ? "" : fmt.plural(clients.length, "device"));
    setText(unit.none, unsaved ? "Its devices were not saved then." : noDevices(state));
    unit.none.hidden = clients.length > 0;
    unit.devices.hidden = clients.length === 0;
    setAttribute(unit.devices, "aria-label", `Devices on ${title}`);

    keepPlaces(unit.order, clients);
    for (const c of clients) {
      if (!tiles.has(c.mac)) tiles.set(c.mac, makeTile(c.mac));
      tiles.get(c.mac).update(c);
      tiles.get(c.mac).light(!spot.on() || spot.matches(c));
    }
    place(unit.devices, [...unit.order.map((mac) => tiles.get(mac).row), unit.moreRow]);
  }

  /** Puts `rows` into `parent` in this order and touches only those out of place. */
  function place(parent, rows) {
    rows.forEach((row, i) => {
      if (parent.children[i] === row) return;
      const focused = row.contains(document.activeElement) ? document.activeElement : null;
      parent.insertBefore(row, parent.children[i] || null);
      if (focused) focused.focus({ preventScroll: true });
    });
  }

  /** Takes something off the page. Keyboard focus in it goes to `refuge`. */
  function drop(row, refuge) {
    const focused = row.contains(document.activeElement);
    row.remove();
    if (focused) refuge.focus({ preventScroll: true });
  }

  // --- All of it -------------------------------------------------------------

  /** The present, or the moment that the rail points at. */
  function redraw() {
    if (!live.state) return;
    traffic.setAttribute("aria-pressed", lines.traffic);
    net.classList.toggle("net-past", Boolean(past));
    const empty = past && !past.watched;
    const text = !past ? "" : empty ? "Nobody was watching then, so there is nothing to show."
      : past.devices_known ? "" : "Devices were not saved at that time, only the satellites were.";
    setText(nothing, text);
    nothing.hidden = !text;
    const [state, stale] = past ? [past, false] : [live.state, live.stale];
    spot.show(state.clients);
    render(state, stale);
    net.hidden = legend.hidden = spot.element.hidden = Boolean(empty);
    if (!empty) fit();
  }

  function render(state, stale) {
    const satellites = [...state.satellites];
    const on = new Map([["", []]]);
    for (const s of satellites) on.set(s.mac, []);
    for (const c of state.clients) {
      const mac = c.satellite || "";
      // A device can be on a satellite that the router does not list.
      if (!on.has(mac)) {
        satellites.push({ mac, name: placeOf(c, state), state: "unknown", since: null, backhaul: null });
        on.set(mac, []);
      }
      on.get(mac).push(c);
    }
    const wanted = ["", ...satellites.map((s) => s.mac)];

    // Leavers go first, or they would be in the way of those who stay.
    const connected = new Set(state.clients.map((c) => c.mac));
    for (const [mac, tile] of tiles) {
      if (connected.has(mac)) continue;
      drop(tile.row, shown.find((u) => u.devices.contains(tile.row)).box);
      tiles.delete(mac);
    }
    for (const mac of wanted) {
      if (units.has(mac)) continue;
      const unit = makeUnit(mac);
      units.set(mac, unit);
      wires.append(unit.wiring);
    }

    const router = units.get("");
    const answers = routerAnswers(state, stale);
    const internet = internetOf(state, answers);
    const { cpu_pct: cpu, mem_pct: memory, temperature_c: heat, down_mbps: down, up_mbps: up } = state.router;
    const flows = has(down) && has(up) && answers;
    updateUnit(router, {
      title: "Router", state: answers ? "up" : "unknown", clients: on.get(""),
      linkState: internet.state, first: internet.label, second: flows ? flowWords(down, up) : "",
      load: flows ? down + up : 0,
      vitals: [has(cpu) && `CPU ${Math.round(cpu)}%`, has(memory) && `RAM ${Math.round(memory)}%`,
        has(heat) && `${Math.round(heat)} °C`].filter(Boolean).join(" · "),
    });
    for (const s of satellites) {
      const [first, second] = linkWords(s, state.freshness.now);
      const clients = on.get(s.mac);
      const [link, ms] = [s.backhaul, s.ping_ms];
      const vitals = [link && has(link.rssi_dbm) && `Link ${fmt.number(link.rssi_dbm).replace("-", "−")} dBm`,
        has(ms) && s.state === "up" && `${ms.toFixed(1)} ms`].filter(Boolean).join(" · ");
      updateUnit(units.get(s.mac), { title: s.name, state: s.state, linkState: s.state, first, second, vitals, clients });
    }
    for (const [mac, unit] of units) {
      if (wanted.includes(mac)) continue;
      drop(unit.row, router.box);
      unit.wiring.remove();
      units.delete(mac);
    }
    shown = wanted.map((mac) => units.get(mac));
    place(list, shown.map((u) => u.row));

    const lanes = satellites.length;
    const gutter = lanes ? LANE_FIRST + (lanes - 1) * LANE_STEP + LANE_REST : 0;
    net.style.setProperty("--net-gutter", `${gutter}px`);
    linkSample.hidden = lanes === 0;
    net.classList.toggle("net-still", stale || Boolean(past));
    legend.lastChild.hidden = !lines.traffic;
    if (open) fillWindow(state, stale);
  }

  /** Folds what is too much, then draws the lines. Both depend on the room there is. */
  function fit() {
    if (net.hidden) return;
    for (const unit of shown) fold(unit);
    draw();
  }

  function fold(unit) {
    const all = unit.order.map((mac) => tiles.get(mac));
    if (!all.length) return;
    const columns = getComputedStyle(unit.devices).gridTemplateColumns.split(" ").length;
    const cells = columns * (columns > 2 ? 5 : 4);
    const tooMany = all.length > cells;
    let room = tooMany && !unit.unfolded ? cells - 1 : all.length;
    // What the owner looks for is never folded away.
    if (spot.on()) room = Math.max(0, room - all.filter((tile) => tile.lit).length);
    const folded = [];
    for (const tile of all) {
      const shows = (spot.on() && tile.lit) || room-- > 0;
      tile.row.hidden = !shows;
      if (!shows) folded.push(tile);
    }
    const news = folded.filter((tile) => tile.isNew).length;
    unit.moreRow.hidden = !tooMany;
    unit.moreRow.classList.toggle("net-dim", spot.on());
    setText(unit.more, unit.unfolded ? "Show fewer" : `${folded.length} more${news ? `, ${news} new` : ""}`);
    setAttribute(unit.more, "aria-expanded", String(unit.unfolded));
  }

  // --- The lines -------------------------------------------------------------

  function draw() {
    const origin = net.getBoundingClientRect();
    const at = (node) => {
      const r = node.getBoundingClientRect();
      const [left, right] = [r.left - origin.left, r.right - origin.left].map(Math.round);
      const [top, bottom] = [r.top - origin.top, r.bottom - origin.top].map(Math.round);
      return { left, right, top, bottom, middle: Math.round((top + bottom) / 2) };
    };
    const [router, ...satellites] = shown;
    const from = at(router.box);
    // With enough room everything goes from left to right, else downwards.
    const wide = at(router.upstream).right <= from.left;

    const globe = at(router.upstream.firstChild);
    if (wide) {
      const start = at(router.upstream.lastChild).right + 8;
      drawLink(router, `M${start} ${globe.middle}H${from.left}`, (start + from.left) / 2, globe.middle);
    } else {
      const x = (globe.left + globe.right) / 2;
      drawLink(router, `M${x} ${globe.bottom + 3}V${from.top}`, x, (globe.bottom + 3 + from.top) / 2);
    }

    satellites.forEach((unit, i) => {
      const to = at(unit.box);
      // The first satellite has the innermost lane, so no line crosses another.
      const x = LANE_FIRST + (satellites.length - 1 - i) * LANE_STEP;
      const y1 = from.bottom - 16 - i * LANE_STEP;
      const y2 = wide ? Math.min(at(unit.first).bottom + 5, to.bottom - 12) : to.middle;
      drawLink(unit, `M${from.left} ${y1}H${x + BEND}Q${x} ${y1} ${x} ${y1 + BEND}V${y2 - BEND}`
        + `Q${x} ${y2} ${x + BEND} ${y2}H${to.left}`, to.left - 11, y2);
    });

    for (const unit of shown) drawDevices(unit, at, wide);
  }

  /** The line that leads to a unit, with its state mark centred on x and y. */
  function drawLink(unit, d, x, y) {
    setAttribute(unit.lines.link, "d", d);
    setAttribute(unit.lines.inside, "d", d);
    unit.linkPath = d;
    if (!unit.badge) return;
    const corner = { x: x - 8, y: y - 8, width: 16, height: 16 };
    for (const [key, value] of Object.entries(corner)) setAttribute(unit.badge, key, String(value));
  }

  /**
   * A trunk for each column of devices, and from it a line that bends to every
   * device. Beside the trunk of those lit up there is a dim one for the rest,
   * and below both lie broad ones for the traffic.
   */
  function drawDevices(unit, at, wide) {
    const d = { dim: "", trunk: "", cable: "", wifi: "" };
    const loads = [];
    const load = (mbps, path) => {
      if (lines.traffic && mbps >= FLOW_FROM) loads.push([flowWidth(mbps), path]);
    };
    load(unit.load, unit.linkPath);
    const box = at(unit.box);
    const start = wide ? box.top + 14 : box.bottom;
    const columns = new Map(); // where each trunk is -> the devices on it, from top to bottom
    const add = (row, tile) => {
      if (row.hidden) return;
      const cell = at(row);
      const x = cell.left + TRUNK;
      if (!columns.has(x)) columns.set(x, []);
      columns.get(x).push({ tile, y: cell.middle, end: at(row.firstChild).left });
    };
    if (unit.order.length) {
      for (const tile of unit.order.map((mac) => tiles.get(mac))) add(tile.row, tile);
      add(unit.moreRow, null);
    }
    const xs = [...columns.keys()].sort((a, b) => a - b);
    /** From the box to the top of the trunk at `x` and down to `y`. */
    const down = (x, y) => (wide
      ? `M${box.right} ${start}H${x - TURN}Q${x} ${start} ${x} ${start + TURN}V${y - TURN}`
      : `M${x} ${start}V${y - TURN}`);
    for (const x of xs) {
      const rows = columns.get(x);
      const lit = rows.filter((r) => (r.tile ? r.tile.lit : !spot.on()));
      if (lit.length) d.trunk += down(x, lit[lit.length - 1].y);
      if (lit.length < rows.length) d.dim += down(x, rows[rows.length - 1].y);
      let through = 0;
      for (const { tile, y, end } of rows.slice().reverse()) {
        const bend = `M${x} ${y - TURN}Q${x} ${y} ${x + TURN} ${y}H${end}`;
        const kind = !lit.some((r) => r.y === y) ? "dim" : !tile ? "trunk" : tile.wifi ? "wifi" : "cable";
        d[kind] += bend;
        if (tile && tile.lit && tile.load >= FLOW_FROM) {
          through += tile.load;
          load(tile.load, bend);
        }
      }
      const last = rows.filter((r) => r.tile && r.tile.lit && r.tile.load >= FLOW_FROM).pop();
      if (last) load(through, down(x, last.y));
    }
    for (const kind in d) setAttribute(unit.lines[kind], "d", d[kind]);
    const group = unit.lines.load;
    while (group.children.length > loads.length) group.lastChild.remove();
    loads.forEach(([width, path], i) => {
      if (!group.children[i]) group.append(svg("path", {}));
      setAttribute(group.children[i], "d", path);
      setAttribute(group.children[i], "stroke-width", width);
    });
  }

  // --- A window about one unit -----------------------------------------------

  function openUnit(mac) {
    const picture = past || live.state;
    const satellite = picture.satellites.find((s) => s.mac === mac);
    let action = null;
    // Nothing can be done to the past.
    if (past) action = null;
    else if (!mac) action = controlButton("reboot_router", null);
    else if (satellite) action = controlButton("reboot_satellite", satellite);
    const note = el("p", "net-note soft");
    const table = facts([]);
    const opened = (open = { mac, note, table, satellite });
    openDialog({
      title: name(units.get(mac).label.textContent), body: el("div", "", note, table),
      buttons: action ? [action] : [],
      // By the time a window says it is closed, the next one may be open.
      onClose: () => open === opened && (open = null),
    });
    fillWindow(picture, !past && live.stale);
  }

  function fillWindow(state, stale) {
    const found = state.satellites.find((s) => s.mac === open.mac);
    if (found) open.satellite = found;
    const polled = state.freshness.last_good_poll;
    const notes = [];
    if (stale && has(polled)) notes.push(`Last known, from ${moment(polled, state.freshness.now)}.`);
    if (stale && !has(polled)) notes.push("No data from the router yet.");
    if (past) notes.push(`This is how it was at ${moment(past.from, live.state.freshness.now)}.`);
    if (open.mac && !found) notes.push("The router does not list this satellite.");
    setText(open.note, notes.join(" "));
    open.note.hidden = notes.length === 0;

    const count = fmt.number(state.clients.filter((c) => (c.satellite || "") === open.mac).length);
    const pairs = past ? pastFacts(open.mac, open.satellite, state) : open.mac
      ? satelliteFacts(open.satellite, state, stale)
      : routerFacts(state.router, routerAnswers(state, stale), internetOf(state, routerAnswers(state, stale)));
    open.table = refreshFacts(open.table, facts([...pairs, ["Devices", count]]));
  }

  onState(() => past || redraw());
  let waiting = false;
  new ResizeObserver(() => {
    if (waiting) return;
    waiting = true;
    requestAnimationFrame(() => {
      waiting = false;
      fit();
    });
  }).observe(net);
}

/** A short piece of line for the legend. */
function sample(className) {
  const d = className === "net-cable" ? "M1 6H27m-4 -2h4v4h-4z" : "M2 6H28";
  return svg("svg", { class: "net-sample", viewBox: "0 0 30 12", "aria-hidden": "true" },
    svg("path", { class: className, d }));
}

// ---------------------------------------------------------------------------
// Facts for the windows
// ---------------------------------------------------------------------------

const orMissing = (value, words) => (has(value) ? words(value) : "not reported");

function satelliteFacts(s, state, stale) {
  if (!s) return [];
  const b = s.backhaul;
  // While the data is old, nobody knows whether the state still lasts.
  const lasting = stale ? "" : ` (for ${fmt.duration(state.freshness.now - s.since)})`;
  const why = s.state === "up" ? "" : s.failing.map((check) => CHECKS[check]).join("; ");
  return [
    ["State", el("span", "", stateChip(s.state), ` ${STATES[s.state].text}`)],
    // For one that works, this is often only when Phoniquiti started. How long
    // the link has lasted says more.
    ["Since", s.state === "up" ? null : orMissing(s.since, (ts) => fmt.dateTime(ts) + lasting)],
    ["Why", why && why[0].toUpperCase() + why.slice(1)],
    // Without a link there is nothing to report about it.
    ...(b ? [
      ["Link speed", orMissing(b.tx_mbps, fmt.mbps)],
      ["Highest possible", orMissing(b.ceiling_mbps, fmt.mbps)],
      ["Connected for", orMissing(b.connected_s, fmt.duration)],
      ["Signal", orMissing(b.rssi_dbm, (v) => `${v} dBm`)],
      ["Signal to noise", orMissing(b.snr_db, (v) => `${v} dB`)],
      ["Channel", orMissing(b.channel, (v) => (has(b.width_mhz) ? `${v}, ${b.width_mhz} MHz wide` : `${v}`))],
    ] : [["Link speed", "no link reported"]]),
    ["Ping", s.failing.includes("ping") ? "no answer" : orMissing(s.ping_ms, (v) => `${v.toFixed(1)} ms`)],
    ["Address", orMissing(s.ip, String)],
    ["Model", orMissing(s.model, String)],
    ["Firmware", orMissing(s.firmware, String)],
  ];
}

function routerFacts(r, answers, internet) {
  const percent = (v) => `${Math.round(v)} %`;
  return [
    ["State", el("span", "", stateChip(answers ? "up" : "unknown"), answers ? " Working" : " Does not answer")],
    ["Internet", internet.text],
    ["Running for", orMissing(r.uptime_s, fmt.duration)],
    ["Processor", orMissing(r.cpu_pct, percent)],
    ["Memory", orMissing(r.mem_pct, percent)],
    ["Temperature", has(r.temperature_c) ? `${Math.round(r.temperature_c)} °C` : ""],
  ];
}

/** What is saved about a unit. */
function pastFacts(mac, s, { router, internet }) {
  if (!mac) {
    const works = internet ? (internet.answers ? "Answered" : FAULTS[internet.fault].text) : "";
    return [
      ["Internet", works],
      ["Download", has(router.down_mbps) ? `${fmt.rate(router.down_mbps)} Mbps` : ""],
      ["Upload", has(router.up_mbps) ? `${fmt.rate(router.up_mbps)} Mbps` : ""],
      ["Temperature", has(router.temperature_c) ? `${Math.round(router.temperature_c)} °C` : ""],
    ];
  }
  if (!s) return [];
  const b = s.backhaul;
  return [
    ["State", el("span", "", stateChip(s.state), ` ${STATES[s.state].text}`)],
    ["Link speed", b && has(b.tx_mbps) ? fmt.mbps(b.tx_mbps) : "no link"],
    ["Signal", b && has(b.rssi_dbm) ? `${b.rssi_dbm} dBm` : ""],
  ];
}

/** Changes only values that differ, so a selection and the scroll position survive. */
function refreshFacts(old, fresh) {
  const labels = (table) => [...table.querySelectorAll("dt")].map((dt) => dt.textContent).join("\n");
  if (labels(old) !== labels(fresh)) {
    old.replaceWith(fresh);
    return fresh;
  }
  const values = [...fresh.querySelectorAll("dd")];
  old.querySelectorAll("dd").forEach((dd, i) => {
    if (dd.textContent !== values[i].textContent) dd.replaceChildren(...values[i].childNodes);
  });
  return old;
}
