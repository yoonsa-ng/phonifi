// One device: everything known about it now, and what it did before. The page
// also works for a device that is not connected.
import {
  arrange, ask, button, el, facts, fmt, has, live, name, onPage, onState, placeOf, post, put, refresh, signal, toast,
  toggle, whileOn,
} from "./core.js";
import { historyPart, lanes, minus, single } from "./chart.js";
import { controlButton } from "./controls.js";
import { allKinds, kindLabel } from "./kinds.js";
import { eventParts } from "./outages.js";

export const SIGNAL_WORDS = ["Very weak", "Weak", "Fair", "Good", "Very good"];
export const PRIVATE = "Phones change this address on purpose, so a phone you know can look new again.";

/** Opens the page of one device. */
export function openDevice(mac) {
  location.hash = `#/devices/${mac}`;
}

export const linkText = (c) => (c.link === "wired" ? "Cable" : c.band ? `Wi-Fi ${c.band} GHz` : "Wi-Fi");

/**
 * How long a device has been connected, as { since, seconds, observed, atLeast },
 * or null. The router says it for Wi-Fi. For a cable nobody does, so there it
 * is how long Phoniquiti has seen it: `observed`. `atLeast`: it was there
 * already when Phoniquiti began to look.
 */
export function stay(c) {
  const { last_good_poll: poll } = live.state.freshness;
  if (!has(poll)) return null;
  if (has(c.connected_s)) return { since: poll - c.connected_s, seconds: c.connected_s, observed: false, atLeast: false };
  if (!c.here) return null;
  return { since: c.here.since, seconds: Math.max(0, poll - c.here.since), observed: true, atLeast: !c.here.witnessed };
}

// ---------------------------------------------------------------------------
// The "new" mark
// ---------------------------------------------------------------------------

/** Marked as known here. The server's own data follows within a minute. */
export const known = new Set();
export const isNew = (c) => c.is_new && !known.has(c.mac);

const waiting = new Set();
/** Calls `fn` whenever `known` changed. */
export const onKnown = (fn) => waiting.add(fn);
const changed = () => waiting.forEach((fn) => fn());

/** Takes the "new" mark off these devices. */
export async function acknowledge(macs) {
  macs.forEach((mac) => known.add(mac));
  changed();
  const answers = await Promise.allSettled(macs.map((mac) => post(`/api/devices/${mac}/acknowledge`)));
  const failed = answers.filter((a) => a.status === "rejected");
  if (!failed.length) return;
  answers.forEach((a, i) => a.status === "rejected" && known.delete(macs[i]));
  changed();
  toast(`That did not work. ${failed[0].reason.message}`, "critical");
}

// ---------------------------------------------------------------------------
// The facts
// ---------------------------------------------------------------------------

const NAMED_BY = {
  owner: "you",
  alias: "your file of names",
  router: "the router's list of devices",
  dhcp: "the device itself, when it joined",
  announced: "the device itself",
  mac: "nobody: this is its MAC address",
};

const KNOWN_BY = {
  owner: "you picked it",
  announced: "the device says so",
  name: "a guess from its name",
  maker: "a guess from its maker",
};

/** "Laptop (a guess from its name)" */
const kindText = (c) => (c.kind ? `${kindLabel(c.kind)}${c.kind_source ? ` (${KNOWN_BY[c.kind_source]})` : ""}` : "");
/** Another name of the device, unless it is the one on top. */
const alsoNamed = (text, c) => (text && text !== c.name ? text : "");
const wired = (c) => c.link === "wired";

function sinceText(c) {
  const s = stay(c);
  if (!s) return "";
  const time = `${s.atLeast ? "before " : ""}${fmt.dateTime(s.since)}`;
  const lasted = `${s.atLeast ? "at least " : ""}${fmt.duration(s.seconds)}`;
  return `${time} (${lasted})${s.observed ? ", observed by Phoniquiti" : ""}`;
}

function daySeen(ts) {
  if (!has(ts)) return "";
  const year = new Date(ts * 1000).getFullYear();
  return fmt.dateTime(ts) + (year === new Date().getFullYear() ? "" : `, ${year}`);
}

function signalText(c) {
  const s = signal(c);
  return s ? `${SIGNAL_WORDS[s.level]} (${s.text})` : "";
}

/** The speed of a cable is that of the jack it is in. */
function cableText(c) {
  if (!wired(c)) return "";
  const speed = c.tx_mbps ?? c.rx_mbps;
  if (!has(speed)) return "";
  if (!has(c.port)) return fmt.mbps(speed);
  const others = live.state.clients.filter((x) => x.mac !== c.mac && wired(x) && x.satellite === c.satellite && x.port === c.port);
  const shared = others.length ? `, shared with ${fmt.plural(others.length, "other device")} on the same cable` : "";
  return `${fmt.mbps(speed)} (the speed of port ${c.port}${shared})`;
}

const FACTS = [
  ["Type", kindText],
  ["Model", (c) => c.model || ""],
  ["Maker", (c) => c.maker || ""],
  ["Connected to", (c) => (c.link ? placeOf(c) + (has(c.port) ? `, port ${c.port}` : "") : "")],
  ["Link", (c) => (c.link ? linkText(c) : "")],
  ["Signal", signalText],
  ["Link speed", cableText],
  ["Link speed to it", (c) => (wired(c) ? "" : fmt.mbps(c.tx_mbps))],
  ["Link speed from it", (c) => (wired(c) ? "" : fmt.mbps(c.rx_mbps))],
  ["Connected since", sinceText],
  ["Data to it since then", (c) => fmt.bytes(c.tx_bytes)],
  ["Data from it since then", (c) => fmt.bytes(c.rx_bytes)],
  ["Address", (c) => c.ip || ""],
  ["MAC address", (c) => c.mac],
  ["First seen", (c) => daySeen(c.first_seen)],
  ["Last seen", (c) => (c.link ? "" : daySeen(c.last_seen))],
  ["Named by", (c) => NAMED_BY[c.name_source] || ""],
  ["Calls itself", (c) => alsoNamed(c.announced_name, c)],
  ["Name on the network", (c) => alsoNamed(c.hostname, c)],
];

function unreported(c) {
  if (!c.link) return "";
  const missing = [
    !has(c.tx_mbps) && !has(c.rx_mbps) && "speed",
    c.link === "wifi" && !signal(c) && "signal",
    !stay(c) && "connected since when",
    !c.ip && "address",
  ].filter(Boolean);
  return missing.length ? `Not reported: ${missing.join(", ")}.` : "";
}

/** Why the page does not show the present, or "". */
function outdated(c, present) {
  if (live.stale) return "The router cannot be asked. This is the last known picture.";
  if (present) return "";
  const s = live.state.satellites.find((x) => x.mac === c.satellite);
  if (s && ["hung", "down"].includes(s.state)) return `${s.name} is out, and this device with it. Below is what was last known.`;
  return "This device is not connected now.";
}

/**
 * The form for a device's name and type. What the owner leaves as Phoniquiti
 * found it stays automatic. `done` is called at the end, whatever happened.
 */
function labelForm(c, done) {
  const { name: found, kind: foundKind } = c.automatic;
  const field = el("input");
  field.type = "text";
  field.maxLength = 64;
  field.autocomplete = "off";
  field.value = c.name_source === "mac" ? "" : c.name;
  field.placeholder = found;
  const automatic = kindLabel(foundKind);
  const type = el(
    "select",
    "",
    new Option(automatic ? `Automatic (${automatic})` : "Automatic (not known)", ""),
    ...allKinds().map(([kind, word]) => new Option(word, kind)),
  );
  type.value = c.kind_source === "owner" ? c.kind : "";

  // Other names it goes by, to take over with one press.
  const others = [...new Set([c.announced_name, c.hostname, found])].filter((x) => x && x !== c.name && x !== c.mac);
  const offers = others.map((x) => button(el("span", "", "Use “", name(x), "”"), () => {
    field.value = x;
    field.focus();
  }, "quiet"));

  const save = el("button", "primary", "Save");
  const form = el(
    "form",
    "label-form",
    el("label", "", "Name", field),
    offers.length ? el("div", "offers", ...offers) : null,
    el("label", "", "Type", type),
    el("p", "soft", "An empty name brings back the automatic one."),
    el("div", "buttons", button("Cancel", done, "quiet"), save),
  );
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    if (save.disabled) return;
    save.disabled = true;
    const typed = field.value.trim();
    try {
      await post(`/api/devices/${c.mac}/label`, {
        name: typed && typed !== found ? typed : null,
        kind: type.value || null,
      });
    } catch (e) {
      save.disabled = false;
      toast(`That was not saved. ${e.message}`, "critical");
      return;
    }
    known.add(c.mac);
    await refresh();
    done();
  });
  return { form, field };
}

// ---------------------------------------------------------------------------
// The page
// ---------------------------------------------------------------------------

/** What is known of the device shown: from the present, or from the history. */
let shown = { mac: null, c: null };
let update = () => {};

export function mountDevice(about, past, events) {
  mountAbout(about);
  mountPast(past);
  mountEvents(events);
}

function mountAbout({ heading, tools, body }) {
  const all = el("a", "", "All devices");
  all.href = "#/devices";
  tools.append(all);

  const note = el("p", "note");
  note.setAttribute("role", "status");
  const values = FACTS.map(() => el("bdi"));
  const list = facts(FACTS.map(([label], i) => [label, values[i]]));
  const missing = el("p", "soft");
  const isPrivate = el("p", "soft", `This is a private address. ${PRIVATE}`);
  const know = button("I know it", () => acknowledge([shown.mac]));
  let form = null;
  const closeForm = () => {
    if (!form) return;
    form.replaceWith(view);
    form = null;
    update();
  };
  const edit = button("Change name or type", () => {
    const made = labelForm(shown.c, () => {
      closeForm();
      edit.focus();
    });
    form = made.form;
    view.replaceWith(form);
    made.field.focus();
    made.field.select();
  }, "quiet");
  const buttons = el("div", "buttons", edit, know);
  const view = el("div", "device", note, list, missing, isPrivate, buttons);
  body.append(view);

  let control = null;
  let controlFor = null;
  update = () => {
    if (!live.state || !shown.mac) return;
    const present = live.state.clients.find((x) => x.mac === shown.mac);
    if (present) shown.c = present;
    const c = shown.c;
    view.hidden = !c;
    put(heading, c ? c.name || c.mac : shown.trouble || shown.mac);
    if (!c) return;
    put(note, outdated(c, present));
    note.hidden = !note.textContent;
    list.classList.toggle("old", Boolean(c.link) && !note.hidden);
    FACTS.forEach(([, value], i) => {
      put(values[i], value(c));
      const cell = values[i].parentElement;
      cell.hidden = cell.previousElementSibling.hidden = !values[i].textContent;
    });
    put(missing, unreported(c));
    isPrivate.hidden = !c.private_mac;
    edit.hidden = !present;
    toggle(know, Boolean(present) && isNew(c), all);
    // What can be done depends on where the device is, so ask again if it moves.
    const place = present ? `${c.mac} ${c.satellite} ${c.link}` : null;
    if (place !== controlFor) {
      const next = present ? controlButton("disconnect", c) : null;
      if (control) control.remove();
      if (next) buttons.append(next);
      [control, controlFor] = [next, place];
    }
  };
  onPage(({ page, arg }) => {
    if (page !== "device") return closeForm();
    if (arg === shown.mac) return;
    closeForm();
    shown = { mac: arg, c: null };
    update();
  });
  onState(() => update());
  onKnown(() => update());
}

/** Where it was and when, from the history's points. */
function spansOf(points, step, satellites) {
  const spans = [];
  for (const p of points) {
    if (!p.online) continue;
    const last = spans[spans.length - 1];
    if (last && last.satellite === p.satellite && p.ts <= last.to) last.to = p.ts + step;
    else spans.push({ from: p.ts, to: p.ts + step, satellite: p.satellite });
  }
  return spans.map((s) => ({ ...s, ...placeLook(s.satellite, satellites) }));
}

/** The colour of a place, the same in every lane. */
export function placeLook(satellite, satellites) {
  if (!satellite) return { look: "on-router", text: "On the router" };
  const i = satellites.findIndex((s) => s.mac === satellite);
  return { look: i > 0 ? "on-other" : "on-satellite", text: `On ${i < 0 ? "a satellite" : satellites[i].name}` };
}

const dbm = (v) => `${minus(Math.round(v))} dBm`;
const score = (v) => `${Math.round(v)} of 100`;
export const mbps = (v) => `${fmt.rate(v)} Mbps`;

function mountPast({ body }) {
  const lane = lanes("When it was connected");
  lane.element.classList.add("bare");
  const note = el("p", "soft");
  let of = null;
  const part = historyPart({
    page: "device",
    label: "The history of this device",
    empty: "Nothing is saved about this device for this time.",
    above: lane.element,
    extra: [{ field: "here", label: "Connected", words: (v) => `${Math.round(v * 100)}%` }],
    specs: [
      {
        title: "Signal at the router", unit: "in dBm, closer to 0 is stronger", height: 190, optional: true,
        series: [{ field: "dbm", look: "one", label: "Signal at the router", words: dbm }],
        range: (low, high) => [low - 3, Math.min(0, high + 3)], words: minus,
      },
      {
        title: "Signal at the satellite", unit: "as the satellite scores it, 0 to 100", height: 190, optional: true,
        series: [{ field: "score", look: "three", label: "Signal at the satellite", words: score }],
        range: () => [0, 100], words: fmt.number,
      },
      {
        title: "Traffic", unit: "in Mbps, on average", height: 200, optional: true,
        series: [
          { field: "down", look: "one", label: "To it", words: mbps },
          { field: "up", look: "two", label: "From it", words: mbps },
        ],
        range: (_, high) => [0, Math.max(1, high)], words: String,
      },
    ],
    async load(hours, mac) {
      if (mac !== of) lane.show(null);
      if (mac !== of) put(note, "");
      of = mac;
      let answer;
      try {
        answer = await ask(`/api/devices/${mac}/history?hours=${hours}`);
      } catch (e) {
        if (shown.mac === mac && !shown.c) shown.trouble = "Unknown device";
        update();
        throw e;
      }
      const { device, points, from, to, step_s: step } = answer;
      if (shown.mac === mac && !shown.c) {
        shown.c = device;
        update();
      }
      const satellites = live.state ? live.state.satellites : [];
      const rate = (n) => (has(n) ? single((n * 8) / step / 1e6) : null);
      const all = points.map((p) => ({
        ts: p.ts,
        here: single(p.online),
        dbm: p.satellite ? null : p.signal,
        score: p.satellite ? p.signal : null,
        down: rate(p.tx_bytes),
        up: rate(p.rx_bytes),
      }));
      const traffic = all.some((p) => p.down || p.up);
      const wifi = all.some((p) => p.dbm || p.score);
      put(note, traffic || !points.length ? "" : wifi
        ? "Traffic is known only while a device is on the router's own Wi-Fi. Satellites do not report it."
        : "For a cable there is neither a signal nor traffic of its own to show.");
      const gaps = [];
      let at = from;
      for (const p of points) {
        if (p.ts > at) gaps.push({ from: at, to: p.ts });
        at = p.ts + step;
      }
      const row = { key: mac, title: device.name || mac, spans: spansOf(points, step, satellites) };
      lane.show(points.length ? { from, to, hours, gaps, rows: [row] } : null);
      return points.length ? { from, to, step, points: all } : null;
    },
  });
  part.element.append(note);
  body.append(part.element);
}

function mountEvents({ section, body }) {
  section.classList.add("feed", "dated");
  const list = el("ul");
  const note = el("p", "soft");
  body.append(list, note);
  let of = null;
  whileOn("device", 30000, async (mac) => {
    if (mac !== of) {
      list.replaceChildren();
      put(note, "Loading…");
    }
    of = mac;
    try {
      const { events } = await ask(`/api/events?mac=${mac}&limit=60`);
      if (of !== mac) return;
      arrange(list, events.map((e) => el("li", "line", ...eventParts(fmt.dateTime(e.at), e.kind, name(e.text)))));
      put(note, events.length ? "" : "Nothing has happened with this device yet.");
    } catch (e) {
      if (of === mac) put(note, e.message);
    }
  });
}
