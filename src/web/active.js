// Two small panels of the overview: who moves the most data, and what is
// worth a look.
import { arrange, ask, el, fmt, has, live, name, onState, put, signal, svg, whileOn } from "./core.js";
import { rangeButtons } from "./chart.js";
import { kindDrawing } from "./kinds.js";

const icon = (kind) => svg("svg", { class: "kind-icon", viewBox: "0 0 20 20", width: 18, height: 18, "aria-hidden": "true" },
  svg("path", { d: kindDrawing(kind) }));
function toDevice(d) {
  const link = el("a", "", name(d.name));
  link.href = `#/devices/${d.mac}`;
  return link;
}

// ---------------------------------------------------------------------------
// Who moves the most data
// ---------------------------------------------------------------------------

/** 0 hours: at this moment. */
const RANGES = [{ hours: 0, label: "Now" }, { hours: 24, label: "24 hours" }, { hours: 168, label: "7 days" }, { hours: 720, label: "30 days" }];
const MOST = 6;

export function mountActive({ tools, body }) {
  const list = el("ol", "active");
  const note = el("p", "soft", "Loading…");
  const key = el("div", "legend",
    el("span", "item", el("span", "key on-router"), "To it"), el("span", "item", el("span", "key on-other"), "From it"));
  const hint = el("p", "soft hint", "Satellites do not report traffic, so what a device moved while it was on one is missing here.");
  body.append(key, list, note, hint);
  let range = RANGES[0];
  let asked = 0;
  let used = null;
  tools.append(rangeButtons(RANGES, (r) => {
    range = r;
    load();
  }));

  /** What each device moves right now, in Mbps, the busiest first. */
  const busiest = () => live.state.clients
    .map((c) => ({ mac: c.mac, name: c.name, kind: c.kind, to: c.to_mbps ?? 0, from: c.from_mbps ?? 0 }))
    .filter((d) => d.to + d.from >= 0.05)
    .sort((a, b) => b.to + b.from - (a.to + a.from)).slice(0, MOST);

  async function load() {
    const mine = ++asked;
    if (!range.hours) {
      if (live.state) draw();
      return;
    }
    try {
      const { devices } = await ask(`/api/usage?hours=${range.hours}`);
      if (mine !== asked) return;
      used = devices.filter((d) => d.tx_bytes + d.rx_bytes > 0).slice(0, MOST)
        .map((d) => ({ ...d, to: d.tx_bytes, from: d.rx_bytes }));
      put(note, used.length ? "" : "No traffic of single devices is saved for this time yet.");
      draw();
    } catch (e) {
      if (mine === asked) put(note, e.message);
    }
    note.hidden = !note.textContent;
    key.hidden = !(used && used.length);
  }

  function draw() {
    const instant = !range.hours;
    if (!live.state || (!instant && !used)) return;
    const shown = instant ? busiest() : used;
    if (instant) {
      put(note, shown.length ? "" : "Nobody is moving much right now.");
      note.hidden = shown.length > 0;
      key.hidden = !shown.length;
    }
    hint.hidden = !live.state.satellites.length;
    const words = instant ? (n) => `${fmt.rate(n)} Mbps` : fmt.bytes;
    const most = Math.max(...shown.map((d) => d.to + d.from));
    arrange(list, shown.map((d) => {
      const [to, from] = [el("i", "to"), el("i", "from")];
      to.style.width = `${(d.to / most) * 100}%`;
      from.style.width = `${(d.from / most) * 100}%`;
      const c = live.state.clients.find((x) => x.mac === d.mac);
      const flows = c && !live.stale && has(c.to_mbps) && c.to_mbps + c.from_mbps >= 0.05;
      const flow = flows ? `↓ ${fmt.rate(c.to_mbps)}  ↑ ${fmt.rate(c.from_mbps)}` : "";
      const now = instant ? flow : !c ? "not here now" : flows ? `now ${flow} Mbps` : "";
      const row = el("li", "", icon(d.kind),
        el("div", "active-top", toDevice(d), el("span", "soft numbers", now),
          el("strong", "numbers", words(d.to + d.from))),
        el("div", "active-bar", to, from));
      row.title = `${words(d.to)} to it, ${words(d.from)} from it`;
      return row;
    }));
  }
  whileOn("overview", 60000, load);
  onState(() => list.contains(document.activeElement) || draw());
}

// ---------------------------------------------------------------------------
// What is worth a look
// ---------------------------------------------------------------------------

/** These have a fast jack of their own, so a slow link means a bad cable. */
const FAST = ["desktop", "laptop", "computer", "server", "storage", "console"];
const MOST_ADVICE = 5;

/** What could be better, as { key, mark, words, href }. The worst comes first. */
function advise({ router, satellites, clients }) {
  const found = [];
  const say = (key, href, ...words) => found.push({ key, href, words });
  for (const p of router.ports) {
    if (p.internet && has(p.link_mbps) && p.link_mbps < 1000) {
      say("internet", "#/router", el("strong", "", "The cable to the modem"),
        ` runs at only ${p.link_mbps} Mbps. Another cable may bring 1 Gbps.`);
    }
  }
  for (const s of satellites) {
    const b = s.backhaul;
    if (b && has(b.tx_mbps) && has(b.ceiling_mbps) && b.tx_mbps < b.ceiling_mbps / 2) {
      say(`link ${s.mac}`, null, el("strong", "", name(s.name)), ` links at ${fmt.mbps(b.tx_mbps)} of ${fmt.mbps(b.ceiling_mbps)} `
        + "possible. It may stand too far from the router, or something is between them.");
    }
  }
  for (const c of clients) {
    const speed = c.tx_mbps ?? c.rx_mbps;
    if (c.link === "wired" && has(speed) && speed <= 100 && FAST.includes(c.kind)) {
      say(`cable ${c.mac}`, `#/devices/${c.mac}`, el("strong", "", name(c.name)),
        ` is connected at only ${speed} Mbps. Its cable may be old or damaged.`);
    }
  }
  const weak = clients.filter((c) => signal(c) && signal(c).level <= 1);
  if (weak.length === 1) {
    say("weak", `#/devices/${weak[0].mac}`, el("strong", "", name(weak[0].name)),
      ` has a weak signal (${signal(weak[0]).text.replace("-", "−")}).`);
  } else if (weak.length) {
    say("weak", "#/devices", el("strong", "", `${weak.length} devices`), " have a weak signal: ",
      ...weak.slice(0, 3).flatMap((c, i) => (i ? [", ", name(c.name)] : [name(c.name)])),
      weak.length > 3 ? ` and ${weak.length - 3} more.` : ".");
  }
  for (const r of router.radios) {
    if (r.for_devices && has(r.others_pct) && r.others_pct > 50) {
      say(`air ${r.chip}`, "#/wifi", el("strong", "", r.band ? `${r.band} GHz` : "The Wi-Fi"),
        ` is crowded: others use ${has(r.channel) ? `channel ${r.channel}` : "the channel"} ${Math.round(r.others_pct)}% of the time.`);
    }
  }
  return found.slice(0, MOST_ADVICE);
}

export function mountAdvice({ section, body }, beside) {
  const list = el("ul", "advice");
  body.append(list);
  onState((state, stale) => {
    if (stale) return; // what was said stays, greyed out with the rest
    const found = advise(state);
    section.hidden = !found.length;
    beside.classList.toggle("wide", !found.length);
    const wanted = found.map((f) => f.key + f.words.map((w) => w.textContent ?? w).join("")).join("\n");
    if (list.dataset.has === wanted) return;
    list.dataset.has = wanted;
    list.replaceChildren(...found.map(({ href, words }) => {
      const more = href && el("a", "", "Show");
      if (more) {
        more.href = href;
        more.setAttribute("aria-label", `Show ${words[0].textContent}`);
      }
      return el("li", "", el("span", "", ...words), more);
    }));
  });
}
