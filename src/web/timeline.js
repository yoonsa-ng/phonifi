// Everything over one line of time: the internet, the router, the satellites
// and every device. What happened as words is in the list below it.
import { ask, el, FAULTS, here, live, onState, put, STATES, whileOn } from "./core.js";
import { fillLegend, lanes, rangeButtons } from "./chart.js";
import { placeLook } from "./device.js";

const RANGES = [
  { hours: 24, label: "24 hours" },
  { hours: 72, label: "3 days" },
  { hours: 168, label: "7 days" },
];

const LOOKS = { up: "good", degraded: "degraded", hung: "dark", down: "dark", unknown: "unknown" };

/** What is left of a time without these spans. */
function without(from, to, spans) {
  const left = [];
  let at = from;
  for (const s of spans.slice().sort((a, b) => a.from - b.from)) {
    if (s.from > at) left.push({ from: at, to: s.from });
    at = Math.max(at, s.to);
  }
  if (to > at) left.push({ from: at, to });
  return left;
}

export function mountTimeline({ tools, body }) {
  const legend = el("div", "legend");
  const picture = lanes("Who was connected, and what was out");
  const note = el("p", "soft", "Loading…");
  let range = RANGES[0];
  let asked = 0;
  // Its choice is in the address, so the list below follows, and it can be kept as a bookmark.
  const pick = el("select");
  pick.setAttribute("aria-label", "Whose timeline");
  pick.addEventListener("change", () => (location.hash = pick.value ? `#/timeline/${pick.value}` : "#/timeline"));
  tools.append(pick, rangeButtons(RANGES, (r) => {
    range = r;
    load();
  }));
  let away = []; // devices that are not here now, but were
  function offer() {
    if (!live.state) return;
    const { arg } = here();
    const all = new Map([...away, ...live.state.clients].map((c) => [c.mac, c.name || c.mac]));
    if (arg && !all.has(arg)) all.set(arg, arg);
    const options = [...all].sort((a, b) => a[1].localeCompare(b[1], [], { numeric: true, sensitivity: "base" }));
    const wanted = JSON.stringify(options);
    // An open list must not change under the pointer.
    if (pick.dataset.has !== wanted && document.activeElement !== pick) {
      pick.dataset.has = wanted;
      pick.replaceChildren(new Option("Every device", ""), ...options.map(([mac, title]) => new Option(title, mac)));
    }
    pick.value = arg || "";
  }
  onState(offer);
  whileOn("timeline", 300000, async () => {
    offer();
    away = (await ask("/api/devices?days=30").catch(() => ({ devices: away }))).devices;
    offer();
  });
  body.append(legend, note, picture.element);
  picture.element.hidden = true;

  async function load() {
    const [mine, hours] = [++asked, range.hours];
    body.classList.add("waiting");
    try {
      const t = await ask(`/api/timeline?hours=${hours}`);
      if (mine === asked) draw(t, hours);
    } catch (e) {
      if (mine === asked) put(note, `This could not be loaded. ${e.message}`);
      note.hidden = false;
    } finally {
      if (mine === asked) body.classList.remove("waiting");
    }
  }

  function draw({ from, to, internet, router, satellites, devices, unwatched }, hours) {
    const fine = (gaps) => without(from, to, gaps).map((s) => ({ ...s, look: "good", text: "Answered" }));
    const none = "No data for this time.";
    const rows = [];
    if (internet) {
      const out = internet.map((s) => ({ ...s, look: "dark", text: `Out: ${FAULTS[s.fault].label.toLowerCase()}` }));
      const gaps = unwatched.internet;
      rows.push({ key: "internet", title: "Internet", href: "#/internet", none, gaps, spans: [...fine(gaps), ...out] });
    }
    const silent = router.map((s) => ({ ...s, look: "dark", text: "Did not answer" }));
    const asked = unwatched.router;
    rows.push({ key: "router", title: "Router", href: "#/router", none, gaps: asked, spans: [...fine(asked), ...silent] });
    for (const s of satellites) {
      const spans = s.spans.map((x) => ({ ...x, look: LOOKS[x.state], text: STATES[x.state].label }));
      rows.push({ key: s.mac, title: s.name, none, off: "No data", gaps: asked, spans });
    }
    const { arg } = here();
    const chosen = arg ? devices.filter((d) => d.mac === arg) : devices;
    if (arg && !chosen.length) {
      const [{ textContent: title } = {}] = pick.selectedOptions;
      chosen.push({ mac: arg, name: title, spans: [] });
    }
    chosen.forEach((d, i) => rows.push({
      key: d.mac, title: d.name || d.mac, href: `#/devices/${d.mac}`, apart: i === 0, gaps: unwatched.devices,
      spans: d.spans.map((s) => ({ ...s, ...placeLook(s.satellite, satellites) })),
    }));
    picture.show({ from, to, hours, rows });
    note.hidden = true;

    const items = [["good", "Works"], ["out", "Out"], ["on-router", "Device on the router"]];
    satellites.slice(0, 1).forEach((s) => items.push(["on-satellite", `Device on ${s.name}`]));
    if (satellites.length > 1) items.push(["on-other", "Device on another satellite"]);
    if (rows.some((r) => r.gaps.length)) items.push(["gap", "No data"]);
    fillLegend(legend, items);
  }

  whileOn("timeline", 60000, load);
}
