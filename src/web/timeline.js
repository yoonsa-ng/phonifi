// Everything over one line of time: the internet, the router, the satellites
// and every device. What happened as words is in the list below it.
import { ask, el, FAULTS, onState, put, STATES, whileOn } from "./core.js";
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
  let checked = false; // whether Phoniquiti checks the internet itself
  tools.append(rangeButtons(RANGES, (r) => {
    range = r;
    load();
  }));
  body.append(legend, note, picture.element);
  picture.element.hidden = true;
  onState((state) => (checked = Boolean(state.internet)));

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

  function draw({ from, to, internet, router, satellites, devices, unwatched: gaps }, hours) {
    const watched = without(from, to, gaps);
    const fine = (text) => watched.map((s) => ({ ...s, look: "good", text }));
    const none = "No data for this time.";
    const rows = [];
    if (checked) {
      const out = internet.map((s) => ({ ...s, look: "dark", text: `Out: ${FAULTS[s.fault].label.toLowerCase()}` }));
      rows.push({ key: "internet", title: "Internet", href: "#/internet", none, spans: [...fine("Answered"), ...out] });
    }
    const silent = router.map((s) => ({ ...s, look: "dark", text: "Did not answer" }));
    rows.push({ key: "router", title: "Router", href: "#/router", none, spans: [...fine("Answered"), ...silent] });
    for (const s of satellites) {
      const spans = s.spans.map((x) => ({ ...x, look: LOOKS[x.state], text: STATES[x.state].label }));
      rows.push({ key: s.mac, title: s.name, none, off: "No data", spans });
    }
    devices.forEach((d, i) => rows.push({
      key: d.mac, title: d.name || d.mac, href: `#/devices/${d.mac}`, apart: i === 0,
      spans: d.spans.map((s) => ({ ...s, ...placeLook(s.satellite, satellites) })),
    }));
    picture.show({ from, to, hours, gaps, rows });
    note.hidden = true;

    const items = [["good", "Works"], ["out", "Out"], ["on-router", "Device on the router"]];
    satellites.slice(0, 1).forEach((s) => items.push(["on-satellite", `Device on ${s.name}`]));
    if (satellites.length > 1) items.push(["on-other", "Device on another satellite"]);
    if (gaps.length) items.push(["gap", "Phoniquiti was not watching"]);
    fillLegend(legend, items);
  }

  whileOn("timeline", 60000, load);
}
