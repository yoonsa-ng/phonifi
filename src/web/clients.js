// The devices: the table, and one device's details.
import {
  button, chip, el, facts, fmt, has, live, name, onState, openDialog, placeOf, post, refresh, signal, svg, toast,
} from "./core.js";
import { controlButton } from "./controls.js";
import { allKinds, kindLabel } from "./kinds.js";

const SIGNAL_WORDS = ["Very weak", "Weak", "Fair", "Good", "Very good"];
const PRIVATE = "Phones change this address on purpose, so a phone you know can look new again.";

/** Marked as known here. The server's own data follows within a minute. */
const known = new Set();
const isNew = (c) => c.is_new && !known.has(c.mac);

const linkText = (c) => (c.link === "wired" ? "Cable" : c.band ? `Wi-Fi ${c.band} GHz` : "Wi-Fi");

/** Unchanged text is left alone, so that a selection survives. */
function put(node, text) {
  if (node.textContent !== text) node.textContent = text;
}

/** Hides or shows an element. If it had the focus, `next` gets it. */
function toggle(node, visible, next) {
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

/** Takes the "new" mark off these devices. */
async function acknowledge(macs) {
  macs.forEach((mac) => known.add(mac));
  changed();
  const answers = await Promise.allSettled(macs.map((mac) => post(`/api/devices/${mac}/acknowledge`)));
  const failed = answers.filter((a) => a.status === "rejected");
  if (!failed.length) return;
  answers.forEach((a, i) => a.status === "rejected" && known.delete(macs[i]));
  changed();
  toast(`That did not work. ${failed[0].reason.message}`, "critical");
}

function changed() {
  showTable();
  if (showWindow) showWindow();
}

// ---------------------------------------------------------------------------
// One device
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

/** "Laptop, a guess from its name" */
const kindText = (c) => (c.kind ? `${kindLabel(c.kind)} (${KNOWN_BY[c.kind_source]})` : "");
/** Another name of the device, unless it is the one on top. */
const alsoNamed = (text, c) => (text && text !== c.name ? text : "");

function since(c) {
  const poll = live.state.freshness.last_good_poll;
  if (!has(c.connected_s) || !has(poll)) return "";
  return `${fmt.dateTime(poll - c.connected_s)} (${fmt.duration(c.connected_s)})`;
}

function firstSeen(c) {
  if (!has(c.first_seen)) return "";
  const year = new Date(c.first_seen * 1000).getFullYear();
  return fmt.dateTime(c.first_seen) + (year === new Date().getFullYear() ? "" : `, ${year}`);
}

function signalText(c) {
  const s = signal(c);
  return s ? `${SIGNAL_WORDS[s.level]} (${s.text})` : "";
}

const FACTS = [
  ["Type", kindText],
  ["Model", (c) => c.model || ""],
  ["Maker", (c) => c.maker || ""],
  ["Connected to", (c) => placeOf(c)],
  ["Link", linkText],
  ["Signal", signalText],
  ["Link speed to it", (c) => fmt.mbps(c.tx_mbps)],
  ["Link speed from it", (c) => fmt.mbps(c.rx_mbps)],
  ["Connected since", since],
  ["Data to it since then", (c) => fmt.bytes(c.tx_bytes)],
  ["Data from it since then", (c) => fmt.bytes(c.rx_bytes)],
  ["Address", (c) => c.ip || ""],
  ["MAC address", (c) => c.mac],
  ["First seen", firstSeen],
  ["Named by", (c) => NAMED_BY[c.name_source] || ""],
  ["Calls itself", (c) => alsoNamed(c.announced_name, c)],
  ["Name on the network", (c) => alsoNamed(c.hostname, c)],
];

function unreported(c) {
  const missing = [
    !has(c.tx_mbps) && !has(c.rx_mbps) && "speed",
    c.link === "wifi" && !signal(c) && "signal",
    !has(c.connected_s) && "connected since when",
    !c.ip && "address",
  ].filter(Boolean);
  return missing.length ? `Not reported: ${missing.join(", ")}.` : "";
}

/** Why the window does not show the present, or "". */
function outdated(c, here) {
  if (live.stale) return "The router cannot be asked. This is the last known picture.";
  if (here) return "";
  const s = live.state.satellites.find((x) => x.mac === c.satellite);
  const out = s && ["hung", "down"].includes(s.state);
  const why = out ? `${s.name} is out, and this device with it.` : "This device is no longer connected.";
  return `${why} Below is what was last known.`;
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

/** Refills the open window, if there is one. */
let showWindow = null;

/** A window with everything known about one connected device. It stays current while it is open. */
export function openDevice(mac) {
  const find = () => live.state && live.state.clients.find((x) => x.mac === mac);
  let c = find();
  if (!c) {
    toast("This device is no longer connected.");
    return;
  }
  const title = name(c.name);
  const note = el("p", "note");
  note.setAttribute("role", "status");
  const values = FACTS.map(() => el("bdi"));
  const list = facts(FACTS.map(([label], i) => [label, values[i]]));
  const missing = el("p", "soft");
  const isPrivate = el("p", "soft", `This is a private address. ${PRIVATE}`);
  const know = button("I know it", () => acknowledge([mac]));
  const edit = button("Change name or type", () => {
    const { form, field } = labelForm(c, () => {
      form.replaceWith(view);
      update();
      edit.focus();
    });
    view.replaceWith(form);
    field.focus();
    field.select();
  });
  const buttons = el("div", "buttons", edit, know);
  let control = null;
  let controlFor = null;

  const update = () => {
    const here = find();
    c = here || c;
    put(title, c.name);
    put(note, outdated(c, here));
    note.hidden = !note.textContent;
    list.classList.toggle("old", !note.hidden);
    FACTS.forEach(([, value], i) => {
      put(values[i], value(c));
      const cell = values[i].parentElement;
      cell.hidden = cell.previousElementSibling.hidden = !values[i].textContent;
    });
    put(missing, unreported(c));
    isPrivate.hidden = !c.private_mac;
    toggle(know, isNew(c), dialog.element.querySelector("button"));
    // What can be done depends on where the device is, so ask again if it moves.
    const place = here ? `${c.satellite} ${c.link}` : null;
    if (place !== controlFor) {
      const next = here ? controlButton("disconnect", c) : null;
      if (control) control.remove();
      if (next) buttons.append(next);
      [control, controlFor] = [next, place];
    }
  };
  const view = el("div", "device", note, list, missing, isPrivate, buttons);
  const dialog = openDialog({
    title,
    body: el("div", "", view),
    onClose: () => (showWindow = null),
  });
  showWindow = update;
  update();
}

// ---------------------------------------------------------------------------
// The table
// ---------------------------------------------------------------------------

/** Two scales, dBm and the satellites' score, can only be compared by their bars. */
function signalRank(c) {
  const s = signal(c);
  return s && s.level * 1000 + (has(c.signal_dbm) ? c.signal_dbm + 200 : c.signal_score);
}

/** `value` is what to sort by. `down`: the first press puts the highest on top. */
const COLUMNS = [
  { key: "name", title: "Name", value: (c) => (c.name_source === "mac" ? null : c.name) },
  { key: "place", title: "Connected to", value: (c) => placeOf(c) },
  { key: "link", title: "Link", value: linkText },
  { key: "speed", title: "Mbps to / from it", value: (c) => c.tx_mbps ?? c.rx_mbps, down: true },
  { key: "signal", title: "Signal", value: signalRank, down: true },
  { key: "time", title: "Connected for", value: (c) => c.connected_s },
];

/** What the owner chose. Kept for this visit only. */
const choice = { sort: "name", down: false, text: "", place: "", link: "", onlyNew: false };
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
  const { value } = COLUMNS.find((x) => x.key === choice.sort) || COLUMNS[0];
  const [x, y] = [value(a), value(b)];
  if (has(x) !== has(y)) return has(x) ? -1 : 1;
  const order = !has(x) ? 0 : typeof x === "string" ? compareText(x, y) : x - y;
  return (choice.down ? -order : order) || compareText(a.name, b.name) || (a.mac < b.mac ? -1 : 1);
}

function matches(c) {
  const text = [c.name, c.ip, c.mac, kindLabel(c.kind), c.model, c.maker, c.hostname, c.announced_name]
    .filter(Boolean).join("\n").toLowerCase();
  return choice.text.toLowerCase().split(/\s+/).every((word) => text.includes(word))
    && (!choice.place || (c.satellite || "router") === choice.place)
    && (!choice.link || c.link === choice.link)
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
    speed: el("span"),
    bars: signalBars(),
    signal: el("span"),
    time: el("span"),
  };
  r.isPrivate.title = PRIVATE;
  r.open = button(r.name, () => openDevice(mac), "open");
  const who = el("div", "who", el("div", "", r.open, r.isNew, r.isPrivate, r.about, r.explain), r.know);
  const speed = el("span", "", r.speed, el("span", "unit", " Mbps"));
  const contents = [who, r.place, r.link, speed, el("span", "strength", r.bars, r.signal), r.time];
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
  put(r.about, [c.name_source === "mac" && "No name known", about].filter(Boolean).join(" · "));
  put(r.place, placeOf(c));
  put(r.link, linkText(c));
  const speeds = [c.tx_mbps, c.rx_mbps];
  put(r.speed, speeds.some(has) ? speeds.map((n) => (has(n) ? fmt.number(n) : "–")).join(" / ") : "");
  const s = signal(c);
  r.bars.toggleAttribute("hidden", !s);
  r.bars.dataset.level = s ? s.level : 0;
  r.bars.setAttribute("aria-label", s ? SIGNAL_WORDS[s.level] : "");
  put(r.signal, s ? s.text : "");
  put(r.time, fmt.duration(c.connected_s));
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
  search.setAttribute("aria-label", "Search devices by name, address, type, model or maker");
  search.addEventListener("input", () => choose({ text: search.value.trim() }));
  const place = select("Connected to", [], (value) => choose({ place: value }));
  const link = select("Link", [["", "Any link"], ["wifi", "Wi-Fi"], ["wired", "Cable"]], (value) => choose({ link: value }));
  link.value = choice.link;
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
  tools.append(search, place, link, sort, onlyNewLabel, knowAll);

  const titles = COLUMNS.map((x) => {
    const th = el("th", x.key, button(x.title, () => sortBy(x.key)));
    th.scope = "col";
    th.setAttribute("role", "columnheader");
    return th;
  });
  titles[3].title = "What the link can carry, not what is in use now";
  const table = el("table", "", el("thead", "", el("tr", "", ...titles)), el("tbody"));
  const tbody = table.tBodies[0];
  table.setAttribute("aria-labelledby", heading.id);
  table.setAttribute("role", "table");
  tbody.setAttribute("role", "rowgroup");
  const nothing = el("p", "soft");
  const clear = button("Show all devices", () => {
    search.value = link.value = "";
    choose({ text: "", place: "", link: "", onlyNew: false });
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

  const showPlaces = (satellites) => {
    const options = [["", "Everywhere"], ["router", "Router"], ...satellites.map((s) => [s.mac, s.name])];
    if (choice.place && !options.some(([value]) => value === choice.place)) choice.place = "";
    if (JSON.stringify(options) !== place.dataset.options) {
      place.dataset.options = JSON.stringify(options);
      place.replaceChildren(...options.map(([value, text]) => new Option(text, value)));
    }
    place.value = choice.place;
  };

  showTable = (now = false) => {
    if (!live.state) return;
    const { clients, satellites, freshness } = live.state;
    for (const c of clients) {
      if (!c.is_new) known.delete(c.mac);
      if (!rows.has(c.mac)) rows.set(c.mac, newRow(c.mac));
      fillRow(rows.get(c.mac), c);
    }
    showPlaces(satellites);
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
  onState(changed);
}
