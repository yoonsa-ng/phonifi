// The devices: the table, and those that are not connected now.
import {
  arrange, ask, button, chip, el, fmt, has, live, name, onState, placeOf, put, signal, svg, toggle, whileOn,
} from "./core.js";
import { acknowledge, isNew, known, linkText, onKnown, openDevice, PRIVATE, SIGNAL_WORDS, stay } from "./device.js";
import { kindLabel } from "./kinds.js";

// ---------------------------------------------------------------------------
// The table
// ---------------------------------------------------------------------------

/** Two scales, dBm and the satellites' score, can only be compared by their bars. */
function signalRank(c) {
  const s = signal(c);
  return s && s.level * 1000 + (has(c.signal_dbm) ? c.signal_dbm + 200 : c.signal_score);
}

/** What the link can carry, in Mbps. */
const rate = (c) => c.tx_mbps ?? c.rx_mbps;

/** What it moves now, both ways together, or null if nobody counts it. */
function flow(c) {
  return has(c.to_mbps) || has(c.from_mbps) ? (c.to_mbps ?? 0) + (c.from_mbps ?? 0) : null;
}

/** `value` is what to sort by, `then` what comes after it. `down`: the first press puts the highest on top. */
const COLUMNS = [
  { key: "name", title: "Name", value: (c) => (c.name_source === "mac" ? null : c.name) },
  { key: "place", title: "Connected to", value: (c) => placeOf(c) },
  { key: "link", title: "Link", value: linkText, then: (a, b) => (rate(b) ?? -1) - (rate(a) ?? -1) },
  { key: "speed", title: "Mbps now", value: flow, down: true },
  { key: "signal", title: "Signal", value: signalRank, down: true },
  { key: "time", title: "Connected for", value: (c) => (stay(c) ? stay(c).seconds : null) },
];

/** What the owner chose. Kept for this visit only. */
const NO_CHOICE = { text: "", place: "", link: "", owner: "", kind: "", onlyNew: false };
const choice = { sort: "name", down: false, ...NO_CHOICE };
try {
  Object.assign(choice, JSON.parse(sessionStorage.getItem("devices") || "{}"));
} catch {
  // Private windows may refuse. Then a reload starts afresh.
}

function choose(changes) {
  Object.assign(choice, changes);
  try {
    sessionStorage.setItem("devices", JSON.stringify(choice));
  } catch {
    // As above.
  }
  showTable(true);
}

const compareText = new Intl.Collator([], { numeric: true, sensitivity: "base" }).compare;

/** Missing values come last in both directions. */
function compare(a, b) {
  const { value, then } = COLUMNS.find((x) => x.key === choice.sort) || COLUMNS[0];
  const [x, y] = [value(a), value(b)];
  if (has(x) !== has(y)) return has(x) ? -1 : 1;
  const order = !has(x) ? 0 : typeof x === "string" ? compareText(x, y) : x - y;
  return (choice.down ? -order : order) || (then && then(a, b)) || compareText(a.name, b.name) || (a.mac < b.mac ? -1 : 1);
}

function matches(c) {
  const text = [c.name, c.owner, c.ip, c.mac, kindLabel(c.kind), c.model, c.maker, c.hostname, c.announced_name]
    .filter(Boolean).join("\n").toLowerCase();
  return choice.text.toLowerCase().split(/\s+/).every((word) => text.includes(word))
    && (!choice.place || (c.satellite || "router") === choice.place)
    && (!choice.link || c.link === choice.link || c.band === choice.link)
    && (!choice.owner || c.owner === choice.owner)
    && (!choice.kind || c.kind === choice.kind)
    && (!choice.onlyNew || isNew(c));
}

function signalBars() {
  const bars = [0, 1, 2, 3].map((i) => svg("rect", { x: i * 5, y: 9 - i * 3, width: 3, height: 3 + i * 3, rx: 1 }));
  return svg("svg", { class: "bars", viewBox: "0 0 18 12", width: 18, height: 12, role: "img" }, ...bars);
}

/** Set by mountClients. `now`: the owner asked for it, so do not wait for the pointer to leave. */
let showTable = () => {};

function select(label, options, onChange) {
  const s = el("select", "", ...options.map(([value, text]) => new Option(text, value)));
  s.setAttribute("aria-label", label);
  s.addEventListener("change", () => onChange(s.value));
  return s;
}

function newRow(mac) {
  const r = {
    name: el("bdi", "name"),
    isNew: chip("New", "new"),
    isPrivate: chip("Private address"),
    about: el("span", "about"),
    explain: el("span", "about", PRIVATE),
    know: button("I know it", () => acknowledge([mac]), "quiet"),
    place: el("bdi", "name"),
    link: el("span"),
    rate: el("span", "about rate"),
    to: el("span", "to"),
    from: el("span", "from"),
    quiet: el("span", "about"),
    bars: signalBars(),
    signal: el("span"),
    time: el("span"),
    seen: el("span", "about", "observed"),
  };
  r.isPrivate.title = PRIVATE;
  r.seen.title = "The router does not say, so this is how long Phoniquiti has seen it";
  r.open = button(r.name, () => openDevice(mac), "open");
  const who = el("div", "who", el("div", "", r.open, r.isNew, r.isPrivate, r.about, r.explain), r.know);
  r.flow = el("span", "flow", r.to, " ", r.from, el("span", "unit", " Mbps"));
  r.rate.title = "What the link can carry to and from it, not what is in use now";
  const link = el("span", "", r.link, r.rate);
  const contents = [who, r.place, link, el("span", "", r.flow, r.quiet), el("span", "strength", r.bars, r.signal), el("span", "", r.time, r.seen)];
  r.row = el("tr", "", ...contents.map((content, i) => el("td", COLUMNS[i].key, content)));
  // As a card, the row would lose its meaning for screen readers.
  r.row.setAttribute("role", "row");
  for (const cell of r.row.cells) cell.setAttribute("role", "cell");
  r.row.addEventListener("click", (e) => {
    if (!e.target.closest("button") && !String(getSelection())) openDevice(mac);
  });
  return r;
}

function fillRow(r, c) {
  put(r.name, c.name);
  r.isNew.hidden = !isNew(c);
  toggle(r.know, isNew(c), r.open);
  r.know.setAttribute("aria-label", `I know it: ${c.name}`);
  r.isPrivate.hidden = !c.private_mac;
  r.explain.hidden = !(c.private_mac && isNew(c));
  const about = kindLabel(c.kind) || c.model || c.maker;
  put(r.about, [c.name_source === "mac" && "No name known", about, c.owner].filter(Boolean).join(" · "));
  put(r.place, placeOf(c));
  put(r.link, linkText(c));
  const speeds = [c.tx_mbps, c.rx_mbps];
  put(r.rate, speeds.some(has) ? `${[...new Set(speeds.filter(has))].map(fmt.number).join(" / ")} Mbps` : "");
  const now = flow(c);
  r.flow.hidden = !has(now);
  r.row.cells[3].classList.toggle("unsaid", !has(now));
  r.flow.classList.toggle("idle", has(now) && now < 0.05);
  put(r.to, has(c.to_mbps) ? `↓ ${fmt.rate(c.to_mbps)}` : "↓ –");
  put(r.from, has(c.from_mbps) ? `↑ ${fmt.rate(c.from_mbps)}` : "↑ –");
  put(r.quiet, has(now) ? "" : c.satellite ? "Satellites do not say" : "Not counted");
  const s = signal(c);
  r.bars.toggleAttribute("hidden", !s);
  r.bars.dataset.level = s ? s.level : 0;
  r.bars.setAttribute("aria-label", s ? SIGNAL_WORDS[s.level] : "");
  put(r.signal, s ? s.text : "");
  const lasted = stay(c);
  put(r.time, lasted ? `${lasted.atLeast ? "over " : ""}${fmt.duration(lasted.seconds)}` : "");
  r.seen.hidden = !lasted || !lasted.observed;
  r.row.classList.remove("gone");
}

export function mountClients({ heading, tools, body }) {
  const count = el("span", "count");
  heading.append(" ", count);
  // Gets the focus when a pressed button leaves.
  heading.tabIndex = -1;

  const search = el("input");
  search.type = "search";
  search.placeholder = "Search";
  search.value = choice.text;
  search.setAttribute("aria-label", "Search devices by name, person, address, type, model or maker");
  search.addEventListener("input", () => choose({ text: search.value.trim() }));
  const place = select("Connected to", [], (value) => choose({ place: value }));
  const link = select("Link", [["", "Any link"], ["wired", "Cable"], ["wifi", "Wi-Fi"], ["5", "Wi-Fi 5 GHz"], ["2.4", "Wi-Fi 2.4 GHz"]], (value) => choose({ link: value }));
  link.value = choice.link;
  const owner = select("Belongs to", [], (value) => choose({ owner: value }));
  const kind = select("Type", [], (value) => choose({ kind: value }));
  const onlyNew = el("input");
  onlyNew.type = "checkbox";
  onlyNew.addEventListener("change", () => choose({ onlyNew: onlyNew.checked }));
  const onlyNewLabel = el("label", "check", onlyNew, "New only");
  const knowAll = button("", () => acknowledge(live.state.clients.filter(isNew).map((c) => c.mac)), "quiet");

  const sortBy = (key) => {
    const column = COLUMNS.find((x) => x.key === key);
    choose({ sort: key, down: choice.sort === key ? !choice.down : Boolean(column.down) });
  };
  // Cards have no column titles to press.
  const sort = select("Sort by", COLUMNS.map((x) => [x.key, `Sort: ${x.title}`]), sortBy);
  sort.classList.add("sort-cards");
  tools.append(search, place, link, owner, kind, sort, onlyNewLabel, knowAll);

  const titles = COLUMNS.map((x) => {
    const th = el("th", x.key, button(x.title, () => sortBy(x.key)));
    th.scope = "col";
    th.setAttribute("role", "columnheader");
    return th;
  });
  titles[3].title = "What it moves now: ↓ to it, ↑ from it";
  const table = el("table", "", el("thead", "", el("tr", "", ...titles)), el("tbody"));
  const tbody = table.tBodies[0];
  table.setAttribute("aria-labelledby", heading.id);
  table.setAttribute("role", "table");
  tbody.setAttribute("role", "rowgroup");
  const nothing = el("p", "soft");
  const clear = button("Show all devices", () => {
    search.value = link.value = "";
    choose(NO_CHOICE);
    search.focus();
  }, "quiet");
  body.append(table, el("div", "none", nothing, clear));

  // Rows do not come, go or change places while somebody points at one of
  // them or has reached it by keyboard.
  let pointed = false;
  const held = () => pointed || tbody.querySelector(":focus-visible");
  const letGo = () => setTimeout(showTable, 300); // not between a tap and its click
  tbody.addEventListener("pointerenter", () => (pointed = true));
  tbody.addEventListener("pointerleave", () => {
    pointed = false;
    letGo();
  });
  tbody.addEventListener("focusout", letGo);

  const rows = new Map(); // MAC address -> what newRow() gives

  /** Brings a list to pick from up to date. What is gone cannot stay chosen. */
  const offer = (list, what, options) => {
    if (choice[what] && !options.some(([value]) => value === choice[what])) choice[what] = "";
    if (JSON.stringify(options) !== list.dataset.options) {
      list.dataset.options = JSON.stringify(options);
      list.replaceChildren(...options.map(([value, text]) => new Option(text, value)));
    }
    list.value = choice[what];
    list.hidden = options.length < 2;
  };
  const used = (clients, field, word) => [...new Set(clients.map((c) => c[field]).filter(Boolean))]
    .map((value) => [value, word(value)]).sort((a, b) => compareText(a[1], b[1]));

  showTable = (now = false) => {
    if (!live.state) return;
    const { clients, satellites, freshness } = live.state;
    for (const c of clients) {
      if (!c.is_new) known.delete(c.mac);
      if (!rows.has(c.mac)) rows.set(c.mac, newRow(c.mac));
      fillRow(rows.get(c.mac), c);
    }
    offer(place, "place", [["", "Everywhere"], ["router", "Router"], ...satellites.map((s) => [s.mac, s.name])]);
    offer(owner, "owner", [["", "Anybody’s"], ...used(clients, "owner", (o) => `${o}’s`)]);
    offer(kind, "kind", [["", "Any type"], ...used(clients, "kind", kindLabel)]);
    const news = clients.filter(isNew).length;
    if (!news) choice.onlyNew = false;
    onlyNew.checked = choice.onlyNew;
    toggle(onlyNewLabel, news > 0, heading);
    toggle(knowAll, news > 1, heading);
    put(knowAll, `I know all ${news}`);

    const wanted = clients.filter(matches).sort(compare);
    const present = new Set(clients.map((c) => c.mac));
    const gone = [...rows.keys()].filter((mac) => !present.has(mac));
    if (now !== true && held()) {
      for (const mac of gone) {
        rows.get(mac).row.classList.add("gone");
        put(rows.get(mac).about, "No longer connected");
      }
      tbody.append(...wanted.map((c) => rows.get(c.mac).row).filter((row) => !row.isConnected));
    } else {
      arrange(tbody, wanted.map((c) => rows.get(c.mac).row));
      gone.forEach((mac) => rows.delete(mac));
    }

    const total = fmt.number(clients.length);
    put(count, wanted.length === clients.length ? total : `${fmt.number(wanted.length)} of ${total}`);
    COLUMNS.forEach((x, i) => {
      const order = x.key !== choice.sort ? null : choice.down ? "descending" : "ascending";
      if (order) titles[i].setAttribute("aria-sort", order);
      else titles[i].removeAttribute("aria-sort");
    });
    table.dataset.sort = sort.value = choice.sort;
    table.hidden = !tbody.children.length;
    put(nothing, clients.length ? "No device matches." : has(freshness.last_good_poll) ? "No devices are connected." : "");
    nothing.parentElement.hidden = !table.hidden;
    clear.hidden = !clients.length;
  };
  onState(() => showTable());
  onKnown(() => showTable());
}

/** Those that were here in the last 30 days and are not now. */
export function mountAbsent({ section, heading, body }) {
  const count = el("span", "count soft");
  heading.append(" ", count);
  const list = el("ul", "absent");
  const note = el("p", "soft", "Loading…");
  body.append(note, list);
  let devices = null;
  const draw = () => {
    if (!devices || !live.state) return;
    const present = new Set(live.state.clients.map((c) => c.mac));
    const gone = devices.filter((d) => !present.has(d.mac));
    put(count, gone.length ? fmt.number(gone.length) : "");
    put(note, gone.length ? "" : "Everybody who was here in the last 30 days is connected.");
    note.hidden = !note.textContent;
    const wanted = gone.map((d) => `${d.mac} ${d.name} ${d.kind} ${d.last_seen}`).join("\n");
    if (list.dataset.has === wanted) return;
    list.dataset.has = wanted;
    list.replaceChildren(...gone.map((d) => {
      const link = el("a", "", name(d.name || d.mac));
      link.href = `#/devices/${d.mac}`;
      const about = [kindLabel(d.kind), `last here ${fmt.dateTime(d.last_seen)}`].filter(Boolean).join(" · ");
      return el("li", "", link, el("span", "soft", about));
    }));
  };
  whileOn("devices", 60000, async () => {
    try {
      devices = (await ask("/api/devices?days=30")).devices;
      draw();
    } catch (e) {
      put(note, e.message);
      note.hidden = false;
    }
  });
  onState(draw);
}
