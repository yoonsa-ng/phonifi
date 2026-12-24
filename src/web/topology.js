// The network as a picture: Internet, router, satellites and their devices.
//
// The boxes and names are an ordinary list, so names can wrap, keys work and
// a screen reader gets units with their devices. The lines are one SVG behind
// that list, drawn from where the boxes ended up.
import {
  CHECKS, STATES, button, chip, el, facts, fmt, has, live, name, onState, openDialog, placeOf, signal, svg,
} from "./core.js";
import { openDevice } from "./clients.js";
import { controlButton } from "./controls.js";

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

/** The router's words for a kind of device, and a drawing. The first match counts. */
const KINDS = [
  [/\bi?phone|smartphone|mobile/i,
    "M7 2.5h6a1.5 1.5 0 0 1 1.5 1.5v12a1.5 1.5 0 0 1-1.5 1.5H7A1.5 1.5 0 0 1 5.5 16V4A1.5 1.5 0 0 1 7 2.5zM9 15h2"],
  [/tablet|reader/i,
    "M4.5 2.5h11A1.5 1.5 0 0 1 17 4v12a1.5 1.5 0 0 1-1.5 1.5h-11A1.5 1.5 0 0 1 3 16V4a1.5 1.5 0 0 1 1.5-1.5zM8.5 15h3"],
  [/laptop|notebook|computer/i, "M4.5 4h11v8.5h-11zM1.5 15.5h17"],
  [/desktop|server|workstation/i, "M6 2.5h8v15H6zM8.5 5.5h3M8.5 8h3M10 14h.1"],
  [/\btv\b|television/i, "M2 6h16v10.5H2zM6.5 2.5 10 6l3.5-3.5"],
  [/print|scanner/i, "M6 7V2.5h8V7M6 14H2.5V7h15v7H14M6 11.5h8v6H6z"],
  [/speaker|audio|sound/i, "M5 2.5h10v15H5zM10 5.7h.1M10 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6z"],
  [/media|stream/i, "M2.5 4.5h15v11h-15zM8.5 7.3v5.4l4.3-2.7z"],
  [/camera|doorbell/i, "M2.5 5.5h10v9h-10zM12.5 9l5-2.7v7.4l-5-2.7"],
  [/console|game/i,
    "M6 5.5h8a4 4 0 0 1 4 4c0 3-1 5-2.5 5S13 12 12 12H8c-1 0-2 2.5-3.5 2.5S2 12.5 2 9.5a4 4 0 0 1 4-4z"
      + "M6.5 7.5v3M5 9h3M13.5 9h.1"],
  [/storage|\bnas\b/i, "M3 3h14v6H3zM3 11h14v6H3zM6 6h.1M6 14h.1"],
];
const ANY_KIND = "M5.5 3.5h9a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2h-9a2 2 0 0 1-2-2v-9a2 2 0 0 1 2-2zM7 13h.1M10 13h3";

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
  const icon = drawing(20, ANY_KIND, "net-kind");
  const level = bars();
  const cable = plug();
  const press = button("", () => openDevice(mac), "net-device");
  press.append(icon, el("span", "net-who", label, fresh), words, level, cable);
  const tile = { row: el("li", "net-cell", press), wifi: true, isNew: false, update };

  function update(c) {
    tile.wifi = c.link === "wifi";
    tile.isNew = c.is_new;
    const strength = tile.wifi ? signal(c) : null;
    setText(label, c.name);
    setAttribute(press, "title", c.name);
    fresh.hidden = !c.is_new;
    press.classList.toggle("net-is-new", c.is_new);
    const known = c.kind && KINDS.find(([pattern]) => pattern.test(c.kind));
    setAttribute(icon.firstChild, "d", known ? known[1] : ANY_KIND);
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
const BEND = 8;
/** Where the trunk runs, from the left of a device's cell. */
const TRUNK = 6;

export function mountTopology({ body }) {
  const tiles = new Map(); // a device's address -> its tile
  const units = new Map(); // a satellite's address, or "" for the router -> unit
  let shown = []; // the units from top to bottom, the router first
  let open = null; // the window about a unit

  const wires = svg("svg", { class: "net-wires", "aria-hidden": "true" });
  const list = el("ul", "net-units");
  // Safari does not count a list without bullets as one, unless told.
  list.setAttribute("role", "list");
  const net = el("div", "net", wires, list);
  const linkSample = el("li", "", sample("net-link"), "Satellite link");
  const legend = el("ul", "net-legend", linkSample,
    el("li", "", sample("net-cable"), "Cable"),
    el("li", "", sample("net-wifi"), "Wi-Fi"),
    el("li", "", bars("net-bars net-level-3"), "Wi-Fi signal"));
  legend.setAttribute("role", "list");
  legend.setAttribute("aria-label", "What the lines mean");
  net.hidden = legend.hidden = true;
  body.append(net, legend);

  // --- One unit --------------------------------------------------------------

  function makeUnit(mac) {
    const isRouter = mac === "";
    const label = name(isRouter ? "Router" : "");
    const count = el("span", "soft numbers");
    const states = el("span", "net-states", count);
    const box = button("", () => openUnit(mac), "net-box");
    box.setAttribute("aria-haspopup", "dialog");
    box.append(drawing(28, isRouter ? UNITS.router : UNITS.satellite, "net-unit-icon"),
      el("span", "net-unit-words", label, states));

    // What comes before the box: the Internet, or the words on the link.
    const first = el("span", "net-first numbers");
    const second = el("span", "net-second soft");
    const upstream = isRouter
      ? el("div", "net-upstream net-internet", drawing(28, UNITS.internet, "net-unit-icon"),
        el("div", "net-internet-words", el("span", "", "Internet"), unseen(": "), first))
      : el("div", "net-upstream net-link-words", unseen("Link to the router: "), first, " ", second);

    const none = el("p", "net-none soft");
    const devices = el("ul", "net-devices");
    devices.setAttribute("role", "list");
    const more = button("", () => {
      unit.unfolded = !unit.unfolded;
      fit();
    }, "net-more");
    const moreRow = el("li", "net-cell", more);

    const lines = {
      trunk: svg("path", { class: "net-trunk" }),
      cable: svg("path", { class: "net-cable" }),
      wifi: svg("path", { class: "net-wifi" }),
      link: svg("path", { class: "net-link" }),
      // On top of the link: movement if it works, a hollow if it hangs.
      inside: svg("path", { class: "net-inside" }),
    };
    const unit = {
      mac, box, label, count, states, upstream, first, second, none, devices, more, moreRow, lines,
      wiring: svg("g", {}, ...Object.values(lines)),
      row: el("li", "net-unit", upstream, box, none, devices),
      order: [], unfolded: false, state: null, linkState: null, badge: null,
    };
    return unit;
  }

  function updateUnit(unit, { title, state, linkState, first, second = "", clients }) {
    setText(unit.label, title);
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
    setText(unit.count, fmt.plural(clients.length, "device"));
    setText(unit.none, noDevices(state));
    unit.none.hidden = clients.length > 0;
    unit.devices.hidden = clients.length === 0;
    setAttribute(unit.devices, "aria-label", `Devices on ${title}`);

    keepPlaces(unit.order, clients);
    for (const c of clients) {
      if (!tiles.has(c.mac)) tiles.set(c.mac, makeTile(c.mac));
      tiles.get(c.mac).update(c);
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
    const internet = INTERNET[answers ? state.router.internet : null];
    updateUnit(router, {
      title: "Router", state: answers ? "up" : "unknown", clients: on.get(""),
      linkState: internet.state, first: internet.label,
    });
    for (const s of satellites) {
      const [first, second] = linkWords(s, state.freshness.now);
      const clients = on.get(s.mac);
      updateUnit(units.get(s.mac), { title: s.name, state: s.state, linkState: s.state, first, second, clients });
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
    net.classList.toggle("net-still", stale);
    net.hidden = legend.hidden = false;
    fit();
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
    const room = tooMany && !unit.unfolded ? cells - 1 : all.length;
    all.forEach((tile, i) => (tile.row.hidden = i >= room));
    const folded = all.slice(room);
    const news = folded.filter((tile) => tile.isNew).length;
    unit.moreRow.hidden = !tooMany;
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
    if (!unit.badge) return;
    const corner = { x: x - 8, y: y - 8, width: 16, height: 16 };
    for (const [key, value] of Object.entries(corner)) setAttribute(unit.badge, key, String(value));
  }

  /** A trunk for each column of devices, and from it a line to every device. */
  function drawDevices(unit, at, wide) {
    const d = { trunk: "", cable: "", wifi: "" };
    const box = at(unit.box);
    const start = wide ? box.top + 14 : box.bottom;
    const ends = new Map(); // where each trunk is, and how far down it goes
    const connect = (row, kind) => {
      if (row.hidden) return;
      const cell = at(row);
      const x = cell.left + TRUNK;
      ends.set(x, cell.middle);
      d[kind] += `M${x} ${cell.middle}H${at(row.firstChild).left}`;
      if (kind === "cable") d[kind] += "m-4 -2h4v4h-4z"; // a plug at the end
    };
    if (unit.order.length) {
      for (const tile of unit.order.map((mac) => tiles.get(mac))) connect(tile.row, tile.wifi ? "wifi" : "cable");
      connect(unit.moreRow, "trunk");
      if (wide) d.trunk += `M${box.right} ${start}H${Math.max(...ends.keys())}`;
      for (const [x, y] of ends) d.trunk += `M${x} ${start}V${y}`;
    }
    for (const kind in d) setAttribute(unit.lines[kind], "d", d[kind]);
  }

  // --- A window about one unit -----------------------------------------------

  function openUnit(mac) {
    const satellite = live.state.satellites.find((s) => s.mac === mac);
    let action = null;
    if (!mac) action = controlButton("reboot_router", null);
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
    fillWindow(live.state, live.stale);
  }

  function fillWindow(state, stale) {
    const found = state.satellites.find((s) => s.mac === open.mac);
    if (found) open.satellite = found;
    const polled = state.freshness.last_good_poll;
    const notes = [];
    if (stale && has(polled)) notes.push(`Last known, from ${moment(polled, state.freshness.now)}.`);
    if (stale && !has(polled)) notes.push("No data from the router yet.");
    if (open.mac && !found) notes.push("The router does not list this satellite.");
    setText(open.note, notes.join(" "));
    open.note.hidden = notes.length === 0;

    const count = fmt.number(state.clients.filter((c) => (c.satellite || "") === open.mac).length);
    const pairs = open.mac
      ? satelliteFacts(open.satellite, state, stale)
      : routerFacts(state.router, routerAnswers(state, stale));
    open.table = refreshFacts(open.table, facts([...pairs, ["Devices", count]]));
  }

  onState(render);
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

function routerFacts(r, answers) {
  const percent = (v) => `${Math.round(v)} %`;
  return [
    ["State", el("span", "", stateChip(answers ? "up" : "unknown"), answers ? " Working" : " Does not answer")],
    ["Internet", INTERNET[answers ? r.internet : null].text],
    ["Running for", orMissing(r.uptime_s, fmt.duration)],
    ["Processor", orMissing(r.cpu_pct, percent)],
    ["Memory", orMissing(r.mem_pct, percent)],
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
