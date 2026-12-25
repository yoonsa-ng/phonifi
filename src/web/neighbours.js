// Which Wi-Fi networks are around: a picture of the channels for each band, and
// all of them in a table. The names come from strangers.
import { ask, button, chip, el, fmt, has, live, name, onState, post, put, svg, whileOn } from "./core.js";
import { fillLegend, minus } from "./chart.js";
import { openPlan } from "./optimize.js";

const wait = (ms) => new Promise((done) => setTimeout(done, ms));
const dbm = (v) => `${minus(v)} dBm`;
const steps = (from, to, by) => Array.from({ length: Math.floor((to - from) / by) + 1 }, (_, i) => from + i * by);

/**
 * `parts`: channels that lie side by side. Between the parts of a band is a
 * gap, and on a narrow screen each has its own line. `rare`: channels from here
 * on are left out while nobody is there. `base`: MHz of channel 0.
 */
const BANDS = [
  { band: "2.4", base: 2407, half: 2.5, parts: [steps(1, 13, 1)], numbered: () => true },
  {
    band: "5", base: 5000, half: 10, rare: 169, parts: [steps(36, 64, 4), [...steps(100, 144, 4), ...steps(149, 177, 4)]],
    numbered: (c) => [36, 44, 52, 60, 100, 108, 116, 124, 132, 140, 149, 157, 165, 173].includes(c),
  },
  { band: "6", base: 5950, half: 10, parts: [steps(1, 93, 4), steps(97, 233, 4)], numbered: (c) => c % 16 === 1 },
];

/** The signal axis: from hardly there to in the same room. */
const [QUIET, LOUD] = [-95, -20];
const [LEFT, RIGHT, TOP, PLOT, BOTTOM, GAP] = [46, 10, 10, 150, 44, 22];
const LINE = TOP + PLOT + BOTTOM;

function when(ts) {
  const today = new Date(ts * 1000).toDateString() === new Date().toDateString();
  return today ? fmt.time(ts) : fmt.dateTime(ts);
}

export function mountNeighbours({ section, body }) {
  section.classList.add("off");
  const advice = el("p", "said");
  const heard = el("p", "soft");
  const next = el("p", "soft");
  const note = el("p", "note");
  const run = button("Scan now", start);
  const optimize = button("Optimize channels", propose, "quiet");
  const status = el("p", "status");
  status.setAttribute("role", "status");
  const pictures = BANDS.map(newPicture);
  const table = newTable();
  body.append(
    el("div", "probe-top", el("div", "", advice, heard), el("div", "probe-run", el("div", "both", run, optimize), next, status)),
    note, ...pictures.map((p) => p.element), table.element,
    el("p", "soft hint", "This is heard from where the computer stands that Phoniquiti runs on. In another room it can look "
      + "different, and a network that is too far away for it is missing. The names stay here: they are not saved in the history."));

  let scan = null;
  let running = false;

  function setRunning(on) {
    running = on;
    run.setAttribute("aria-disabled", on);
    put(run, on ? "Scanning" : "Scan now");
    if (on) put(status, "Listening on every channel. This takes a few seconds.");
    judge();
  }

  /** Without a scan there is nothing to go by. */
  function judge() {
    optimize.setAttribute("aria-disabled", String(running || !scan || !has(scan.at)));
  }

  /** Only shows what would be better. */
  async function propose() {
    if (optimize.getAttribute("aria-disabled") === "true") return;
    try {
      await openPlan(when);
    } catch (e) {
      put(status, e.message);
    }
  }

  async function start() {
    if (running) return;
    setRunning(true);
    try {
      await post("/api/neighbours");
    } catch (e) {
      setRunning(false);
      const text = `No scan was started. ${e.message}`;
      put(status, text);
      setTimeout(() => status.textContent === text && put(status, ""), 60000);
      reload();
      return;
    }
    follow();
  }

  /** Watches a running scan to its end. */
  async function follow() {
    setRunning(true);
    let outcome = "The scan takes unusually long. Its result will appear here.";
    for (let i = 0; i < 90; i++) {
      await wait(1000);
      const now = await ask("/api/neighbours").catch(() => null);
      if (!now || now.running) continue;
      outcome = now.skipped ? "The scan gave no result." : `Done. ${fmt.plural(now.networks.length, "network")} heard.`;
      break;
    }
    setRunning(false);
    put(status, outcome);
    reload();
  }

  async function reload() {
    try {
      scan = await ask("/api/neighbours");
    } catch (e) {
      put(note, `This could not be loaded. ${e.message}`);
      return;
    }
    section.classList.toggle("off", !scan.enabled);
    if (!scan.enabled) return;
    const own = scan.networks.filter((n) => n.own).length;
    const others = scan.networks.length - own;
    put(advice, scan.advice ? scan.advice.text : "");
    advice.classList.toggle("better", Boolean(scan.advice) && scan.advice.best !== scan.advice.present);
    put(heard, has(scan.at)
      ? `At ${when(scan.at)}: ${fmt.plural(others, "network")} of other people, and ${own} of your own. One router can send out several.`
      : "Nothing has been scanned yet.");
    put(note, scan.skipped ? `The scan at ${when(scan.skipped.at)} gave no result. ${scan.skipped.why}` : "");
    table.show(scan.networks);
    judge();
    draw();
    tick();
    if (scan.running && !running) follow();
  }

  function draw() {
    if (!scan || !scan.enabled || !live.state) return;
    const radios = live.state.router.radios;
    const first = pictures.find((_, i) => scan.networks.some((n) => n.band === BANDS[i].band));
    for (const p of pictures) p.show(scan.networks, radios, p === first);
  }

  function tick() {
    if (!scan || !live.state) return;
    const now = live.state.freshness.now;
    if (!has(scan.next_at)) put(next, "A scan runs only when you start one.");
    else put(next, scan.next_at > now ? `Next one at ${when(scan.next_at)}.` : "The next one is due now.");
  }

  let shown = "";
  onState((state) => {
    tick();
    const channels = state.router.radios.map((r) => `${r.band} ${r.channel}`).join();
    if (channels !== shown) {
      draw();
      // The advice depends on where the router is.
      if (shown) reload();
    }
    shown = channels;
  });
  whileOn("wifi", 60000, reload);
}

// ---------------------------------------------------------------------------
// The picture of one band
// ---------------------------------------------------------------------------

/** Each network is a bar as wide as the channels it takes, at the height of its signal. */
function newPicture({ band, base, half, rare = Infinity, parts: all, numbered }) {
  const [back, bars, front] = ["back", "data", "front"].map(() => svg("g"));
  const picture = svg("svg", { "aria-hidden": "true" }, back, bars, front);
  const plot = el("div", "plot", picture);
  plot.tabIndex = 0;
  plot.setAttribute("role", "slider");
  plot.setAttribute("aria-label", `The channels of ${band} GHz. The left and right arrow keys move between them.`);
  const legend = el("div", "legend");
  const tip = el("div", "tip");
  tip.hidden = true;
  const top = el("div", "chart-top", el("h3", "", `${band} GHz`, el("span", "soft", " signal in dBm, louder is higher")), legend);
  const element = el("div", "charts air-map", top, plot, tip);
  element.hidden = true;

  let parts = all;
  let networks = [];
  let present = new Set();
  let slots = []; // { channel, x, width, y: where its line begins }
  let at = null; // the channel pointed at

  const mhz = (channel) => base + 5 * channel;
  const covers = (n, channel) => Math.abs(mhz(channel) - n.middle_mhz) <= n.width_mhz / 2;
  const on = (channel) => networks.filter((n) => covers(n, channel));
  const height = (signal) => TOP + ((LOUD - Math.max(QUIET, Math.min(LOUD, signal))) / (LOUD - QUIET)) * PLOT;

  /** Lines of parts, and where each channel lies in them. */
  function place(width) {
    const lines = width < 620 ? parts.map((p) => [p]) : [parts];
    slots = [];
    lines.forEach((line, i) => {
      // In MHz, so that what lies between two channels stays between them.
      const spans = line.map((p) => [mhz(p[0]) - 2 * half, mhz(p[p.length - 1]) + 2 * half]);
      const room = width - LEFT - RIGHT - GAP * (line.length - 1);
      const scale = room / spans.reduce((n, [from, to]) => n + to - from, 0);
      let left = LEFT;
      line.forEach((part, k) => {
        const [from, to] = spans[k];
        const x = (f) => left0 + (Math.max(from, Math.min(to, f)) - from) * scale;
        const left0 = left;
        for (const channel of part) {
          slots.push({ channel, x: x(mhz(channel)), width: 2 * half * scale, y: i * LINE, part: `${i} ${k}`, from, to, place: x });
        }
        left += (to - from) * scale + GAP;
      });
    });
    return lines.length * LINE;
  }

  function draw() {
    const width = Math.floor(plot.clientWidth);
    if (!width || element.hidden) return;
    const high = place(width);
    picture.setAttribute("width", width);
    picture.setAttribute("height", high);
    for (const layer of [back, bars, front]) layer.replaceChildren();
    for (const y of new Set(slots.map((s) => s.y))) {
      for (const v of [-90, -70, -50, -30]) {
        const line = Math.round(y + height(v)) + 0.5;
        back.append(
          svg("line", { class: "grid", x1: LEFT, x2: width - RIGHT, y1: line, y2: line }),
          svg("text", { x: LEFT - 8, y: line + 4, "text-anchor": "end" }, minus(v)));
      }
      const floor = y + TOP + PLOT + 0.5;
      back.append(svg("line", { class: "axis", x1: LEFT, x2: width - RIGHT, y1: floor, y2: floor }));
    }
    for (const s of slots) {
      const here = present.has(s.channel);
      const floor = s.y + TOP + PLOT;
      const count = on(s.channel).filter((n) => !n.own).length;
      // Narrow ones show every other number, but always the router's.
      if (here || s.width > 22 || (numbered(s.channel) && !slots.some((o) => present.has(o.channel) && o.y === s.y && Math.abs(o.x - s.x) < 26))) {
        if (here) back.append(svg("rect", { class: "here", x: s.x - 14, y: floor + 5, width: 28, height: 17, rx: 8.5 }));
        back.append(svg("text", { class: here ? "here" : null, x: s.x, y: floor + 18, "text-anchor": "middle" }, s.channel));
      }
      back.append(svg("text", { class: "count", x: s.x, y: floor + 37, "text-anchor": "middle" }, count || "·"));
    }
    // The loudest last, and the own ones over all.
    const order = networks.slice().sort((a, b) => a.own - b.own || a.signal_dbm - b.signal_dbm);
    for (const n of order) {
      const [from, to] = [n.middle_mhz - n.width_mhz / 2, n.middle_mhz + n.width_mhz / 2];
      const seen = new Set();
      for (const s of slots) {
        if (seen.has(s.part) || to <= s.from || from >= s.to) continue;
        seen.add(s.part);
        const [x1, x2] = [s.place(from) + 1, s.place(to) - 1];
        bars.append(svg("rect", {
          class: n.own ? "one" : "two", x: x1, y: s.y + height(n.signal_dbm) - 3, width: Math.max(3, x2 - x1), height: 6, rx: 3,
        }));
      }
    }
    point();
  }

  function point() {
    front.replaceChildren();
    const s = slots.find((o) => o.channel === at) || slots.find((o) => present.has(o.channel)) || slots[0];
    if (!s) return;
    const here = on(s.channel);
    const others = here.filter((n) => !n.own);
    const own = here.filter((n) => n.own);
    const title = `Channel ${s.channel}${present.has(s.channel) ? ", where the router is" : ""}`;
    const loudest = (list) => list.slice().sort((a, b) => b.signal_dbm - a.signal_dbm)[0];
    const lines = [];
    if (others.length) {
      const l = loudest(others);
      lines.push(["key on-other", others.length === 1 ? "1 other network" : `${others.length} other networks`,
        `${others.length > 1 ? "the loudest" : "at"} ${dbm(l.signal_dbm)}: `, l]);
    } else {
      lines.push(["key on-other", "No other network", "", null]);
    }
    if (own.length) {
      const l = loudest(own);
      lines.push(["key on-router", own.length === 1 ? "1 of your own" : `${own.length} of your own`, `at up to ${dbm(l.signal_dbm)}`, null]);
    }
    const titleOf = (n) => n.name || "no name";
    const words = lines.map(([, a, b, n]) => `${a}${b ? `, ${b}` : ""}${n ? titleOf(n) : ""}`);
    plot.setAttribute("aria-valuemin", 0);
    plot.setAttribute("aria-valuemax", slots.length - 1);
    plot.setAttribute("aria-valuenow", slots.indexOf(s));
    plot.setAttribute("aria-valuetext", `${title}: ${words.join("; ")}`);
    tip.hidden = at === null;
    if (tip.hidden) return;
    front.append(svg("rect", { class: "slot", x: s.x - s.width / 2, y: s.y + TOP, width: s.width, height: PLOT }));
    tip.replaceChildren(el("p", "", el("strong", "", title)), ...lines.map(([key, a, b, n]) =>
      el("p", "row", el("span", key), el("span", "", el("strong", "", a), b ? `, ${b}` : null, n ? name(titleOf(n)) : null))));
    const room = element.clientWidth - tip.offsetWidth;
    const beside = s.x + s.width / 2 + 10;
    const left = beside <= room ? beside : s.x - s.width / 2 - 10 - tip.offsetWidth;
    tip.style.left = `${Math.max(0, Math.min(room, left))}px`;
    // Where there is no room beside it, it goes below, not over the bars.
    const over = left < 0 || left > room;
    tip.style.top = `${plot.offsetTop + s.y + (over ? TOP + PLOT + BOTTOM : TOP)}px`;
  }

  const hide = () => {
    if (at === null) return;
    at = null;
    point();
  };
  const follow = (e) => {
    const box = plot.getBoundingClientRect();
    const [x, y] = [e.clientX - box.left, e.clientY - box.top];
    const row = slots.filter((s) => y >= s.y && y < s.y + LINE);
    if (!row.length) return;
    at = row.reduce((a, b) => (Math.abs(b.x - x) < Math.abs(a.x - x) ? b : a)).channel;
    point();
  };
  plot.addEventListener("pointermove", follow);
  plot.addEventListener("pointerdown", follow);
  plot.addEventListener("pointerleave", (e) => e.pointerType !== "touch" && hide());
  plot.addEventListener("blur", hide);
  plot.addEventListener("keydown", (e) => {
    if (e.key === "Escape") hide();
    const i = Number(plot.getAttribute("aria-valuenow"));
    const to = { ArrowLeft: i - 1, ArrowRight: i + 1, Home: 0, End: slots.length - 1 }[e.key];
    if (to === undefined || !slots.length) return;
    e.preventDefault();
    at = slots[at === null ? i : Math.max(0, Math.min(slots.length - 1, to))].channel;
    point();
  });
  document.addEventListener("pointerdown", (e) => plot.contains(e.target) || hide());
  new ResizeObserver(draw).observe(plot);

  return {
    element,
    show(heard, radios, first) {
      networks = heard.filter((n) => n.band === band);
      present = new Set(radios.filter((r) => r.band === band && has(r.channel)).map((r) => r.channel));
      const used = (c) => c < rare || present.has(c) || on(c).length;
      parts = all.map((part) => part.filter(used));
      // A band that this computer cannot hear would only look empty.
      element.hidden = !networks.length;
      // The marks are explained once for all bands.
      fillLegend(legend, !first ? [] : [
        ["on-other", "Other networks"], ["on-router", "Your own"], ["here", "Your router is here"],
        ["count", "Others that reach the channel"],
      ]);
      draw();
    },
  };
}

// ---------------------------------------------------------------------------
// The table
// ---------------------------------------------------------------------------

function newTable() {
  const heads = ["Name", "Band", "Channel", "Width", "Signal", "Security", "Devices"].map((text) => el("th", "", text));
  heads.forEach((th) => (th.scope = "col"));
  const rows = el("tbody");
  const box = el("div", "scroll", el("table", "numbers", el("thead", "", el("tr", "", ...heads)), rows));
  box.tabIndex = 0;
  box.setAttribute("role", "region");
  box.setAttribute("aria-label", "All networks heard");
  const element = el("div", "as-table networks", el("h3", "", "All networks"), box);
  element.hidden = true;
  return {
    element,
    show(networks) {
      element.hidden = !networks.length;
      const order = networks.slice().sort((a, b) => b.own - a.own || b.signal_dbm - a.signal_dbm);
      const at = box.scrollTop;
      rows.replaceChildren(...order.map((n) => {
        const who = n.name ? name(n.name) : el("span", "soft", "No name");
        const title = el("th", "", el("span", "whose", who, n.own ? chip("Yours", "good") : null));
        title.scope = "row";
        const cells = [`${n.band} GHz`, n.channel, `${n.width_mhz} MHz`, dbm(n.signal_dbm), n.security, n.stations ?? "–"];
        return el("tr", "", title, ...cells.map((text) => el("td", "", String(text))));
      }));
      box.scrollTop = at;
    },
  };
}
