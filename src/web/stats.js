// Statistics: the internet, every device and the air over the same time. One
// row of buttons rules all of it, and who points at one chart sees that moment
// in the others.
import { arrange, ask, button, el, fmt, has, live, name, onPage, onState, put, svg, whileOn } from "./core.js";
import {
  chart, crosshair, fillLegend, frame, LEFT, RANGES, rangeButtons, RIGHT, scale, TIME_ROOM, timeTicks, TOP, valueTicks,
} from "./chart.js";
import { throughput } from "./internet.js";
import { airCharts, measuredRadios } from "./wifi.js";

/** So many devices get a colour of their own. The rest is one grey part. */
const COLOURED = 5;
const LISTED = 10;
const TOO_WIDE = 26; // a column wider than this looks like a wall

export function mountStatistics(top, internet, devices, air) {
  const parts = [];
  let range = RANGES[0];
  const together = (part) => (ts) => parts.forEach((p) => p === part() || p.mark(ts));
  const join = (make) => {
    let part = null;
    part = make(together(() => part));
    parts.push(part);
    part.show(range);
    return part;
  };

  const tiles = newTiles();
  top.tools.append(rangeButtons(RANGES, (r) => {
    range = r;
    parts.forEach((p) => p.show(r));
  }));
  top.body.append(tiles.element);

  const line = join((onTime) => throughput({ page: "statistics", outside: true, onTime, onData: tiles.speeds }));
  internet.tools.append(line.tableButton);
  internet.body.append(line.element, el("p", "soft hint", "This is what your network used, not what the line could carry."));

  const use = join((onTime) => usagePart(onTime, tiles.totals));
  devices.tools.append(use.tableButton);
  devices.body.append(use.element);

  // The radios are known only once the router has answered.
  let charted = "";
  let radio = null;
  onState((state) => {
    const radios = measuredRadios(state);
    air.section.classList.toggle("off", !radios.length);
    const wanted = radios.map((r) => `${r.chip} ${r.band} ${r.channel}`).join("\n");
    if (!wanted || wanted === charted) return;
    charted = wanted;
    if (radio) parts.splice(parts.indexOf(radio), 1);
    radio = join((onTime) => airCharts(radios, { page: "statistics", outside: true, onTime }));
    air.tools.replaceChildren(radio.tableButton);
    air.body.replaceChildren(radio.element);
  });
}

// ---------------------------------------------------------------------------
// The numbers at the top
// ---------------------------------------------------------------------------

function newTiles() {
  const values = {};
  const list = el("dl", "tiles");
  for (const label of ["Downloaded", "Uploaded", "Fastest download", "Fastest upload", "Used the most"]) {
    values[label] = el("dd", "value");
    list.append(el("div", "tile", el("dt", "soft", label), values[label]));
    put(values[label], "–");
  }
  const fastest = (points, field) => {
    const all = points.map((p) => p[field]).filter(Boolean).map((v) => v.max);
    return all.length ? `${fmt.rate(Math.max(...all))} Mbps` : "–";
  };
  return {
    element: list,
    speeds(d) {
      put(values["Fastest download"], d ? fastest(d.points, "down") : "–");
      put(values["Fastest upload"], d ? fastest(d.points, "up") : "–");
    },
    totals({ internet, devices }) {
      const seen = internet.steps.some(Boolean);
      put(values.Downloaded, seen ? fmt.bytes(internet.down_bytes) : "–");
      put(values.Uploaded, seen ? fmt.bytes(internet.up_bytes) : "–");
      put(values["Used the most"], devices.length ? devices[0].name || devices[0].mac : "–");
    },
  };
}

// ---------------------------------------------------------------------------
// Data by device
// ---------------------------------------------------------------------------

const sumOf = (cell) => (cell ? cell[0] + cell[1] : 0);

/** The unit that keeps the numbers of an axis short. */
const unitFor = (bytes) => (bytes >= 1e12 ? [1e12, "TB"] : bytes >= 1e9 ? [1e9, "GB"] : bytes >= 1e6 ? [1e6, "MB"] : [1e3, "KB"]);

const stepWords = { 3600: "each hour", 21600: "each quarter of a day", 86400: "each day" };

function usagePart(onTime, onData) {
  const c = chart("Data by device", "");
  const unit = c.top.querySelector("h3 span");
  const legend = el("div", "legend");
  c.top.append(legend);
  const box = el("div", "charts", c.element);
  const problem = el("p", "problem soft", "Loading…");
  const ranking = newRanking();
  const table = newTable();
  const hint = el("p", "soft hint",
    "Satellites do not report traffic, so what a device moved while it was on one is missing here. Data that stayed at "
      + "home, such as a copy to a server, counts as well.");

  // A colour stays with its device while this page is open, whatever its rank.
  const colours = new Map(); // MAC address -> 1 to 5
  let range = RANGES[0];
  let d = null;
  let parts = []; // from the bottom of a column to its top: { key, title, of(i) }
  let asked = 0;

  const cross = crosshair(box, [c], (p) => {
    const rows = parts.map((x) => [`fill ${x.key}`, fmt.bytes(x.of(p.i)), x.title]).filter((_, i) => parts[i].of(p.i) > 0);
    rows.reverse(); // as they lie in the column
    if (!p.known) return { rows: [["shade unknown", "No data", ""]], marks: [] };
    if (!rows.length) return { rows: [["fill rest", "Nothing", ""]], marks: [] };
    return { rows: rows.length > 1 ? [["sum", fmt.bytes(p.sum), "in all"], ...rows] : rows, marks: [] };
  }, onTime);

  function colour() {
    const first = d.devices.slice(0, COLOURED);
    const wanted = new Set(first.map((x) => x.mac));
    for (const mac of colours.keys()) if (!wanted.has(mac)) colours.delete(mac);
    for (const { mac } of first) {
      if (colours.has(mac)) continue;
      const taken = new Set(colours.values());
      colours.set(mac, [1, 2, 3, 4, 5].find((n) => !taken.has(n)));
    }
    parts = first.map((x) => ({ key: `s${colours.get(x.mac)}`, title: x.name || x.mac, of: (i) => sumOf(x.steps[i]) }));
    const others = d.devices.slice(COLOURED);
    if (others.length) {
      const of = (i) => others.reduce((n, x) => n + sumOf(x.steps[i]), 0);
      parts.push({ key: "rest", title: fmt.plural(others.length, "other device"), of });
    }
  }

  function draw() {
    const width = Math.floor(box.clientWidth);
    if (!d || !width) return;
    const x = scale(d, width);
    const [size, word] = unitFor(Math.max(...d.points.map((p) => p.sum), 1));
    put(unit, ` in ${word}, ${stepWords[d.step]}`);
    const most = Math.max(...d.points.map((p) => p.sum), size / 10) / size;
    const height = width < 560 ? 210 : 250;
    frame(c, d, x, width, height, valueTicks(0, most, 4), timeTicks(d, (width - LEFT - RIGHT) / TIME_ROOM), String);
    const room = (width - LEFT - RIGHT) / d.points.length;
    const wide = Math.min(TOO_WIDE, Math.max(2, room - Math.max(2, room * 0.25)));
    for (const p of d.points) {
      const left = x(p.ts + d.step / 2) - wide / 2;
      let below = 0;
      const drawn = parts.map((part) => [part, part.of(p.i) / size]).filter(([, v]) => v > 0);
      drawn.forEach(([part, v], i) => {
        const [bottom, upper] = [c.y(below), c.y(below + v)];
        below += v;
        // Two pixels of the card between two parts, and never less than one of colour.
        const tall = Math.max(1, bottom - upper - (i ? 2 : 0));
        const last = i === drawn.length - 1;
        c.data.append(svg("path", { class: `fill ${part.key}`, d: column(left, upper, wide, tall, last ? 3 : 0) }));
      });
    }
    fillLegend(legend, parts.map((x) => [`fill ${x.key}`, x.title]));
    cross.show(d, x);
  }

  async function reload() {
    const [mine, wanted] = [++asked, range];
    element.classList.add("waiting");
    try {
      const offset = -new Date().getTimezoneOffset();
      const a = await ask(`/api/usage/history?hours=${wanted.hours}&utc_offset_min=${offset}`);
      if (mine !== asked) return;
      onData(a);
      const used = a.devices.filter((x) => x.tx_bytes + x.rx_bytes > 0);
      const points = Array.from({ length: a.count }, (_, i) => ({
        i, ts: a.from + i * a.step_s,
        known: Boolean(a.internet.steps[i]) || a.devices.some((x) => x.steps[i]),
        sum: used.reduce((n, x) => n + sumOf(x.steps[i]), 0),
      }));
      d = used.length
        ? { from: a.from, to: a.from + a.count * a.step_s, step: a.step_s, hours: wanted.hours, points, devices: used, spans: [] }
        : null;
      put(problem, d ? "" : "No traffic of single devices is saved for this time yet.");
    } catch (e) {
      if (mine === asked) put(problem, `This could not be loaded. ${e.message}`);
      return;
    } finally {
      if (mine === asked) element.classList.remove("waiting");
    }
    box.classList.toggle("empty", !d);
    asTable.hidden = !d;
    if (d) colour();
    draw();
    ranking.show(d, colours);
    table.show(d, parts);
  }

  const asTable = button("Show as a table", () => showTable(table.element.hidden), "quiet");
  function showTable(on) {
    table.element.hidden = !on;
    box.hidden = on;
    asTable.setAttribute("aria-pressed", on);
  }
  const element = el("div", "history", problem, box, table.element, ranking.element, hint);
  showTable(false);
  box.classList.add("empty");
  new ResizeObserver(draw).observe(box);
  whileOn("statistics", 60000, reload);
  return {
    element,
    tableButton: asTable,
    mark: cross.mark,
    show(r) {
      if (r === range) return;
      range = r;
      reload();
    },
  };
}

/** A column, or a part of one, with rounded upper corners. */
function column(x, y, width, height, round) {
  const r = Math.min(round, height, width / 2);
  return `M${x} ${y + height}V${y + r}q0 ${-r} ${r} ${-r}h${width - 2 * r}q${r} 0 ${r} ${r}V${y + height}z`;
}

/** All devices by what they moved, the most first. */
function newRanking() {
  const rows = el("tbody");
  const heads = ["Device", "To it", "From it", "Together"].map((text, i) => {
    const th = el("th", i ? "amount" : "", text);
    th.scope = "col";
    return th;
  });
  const table = el("table", "numbers ranking", el("thead", "", el("tr", "", ...heads)), rows);
  const more = button("", () => {
    all = !all;
    draw();
  }, "quiet");
  const element = el("div", "ranked", table, more);
  let all = false;
  let shown = null;
  let colours = new Map();

  function draw() {
    element.hidden = !shown;
    if (!shown) return;
    const { devices } = shown;
    const most = devices[0].tx_bytes + devices[0].rx_bytes;
    arrange(rows, devices.slice(0, all ? undefined : LISTED).map((x) => {
      const link = el("a", "", name(x.name || x.mac));
      link.href = `#/devices/${x.mac}`;
      const sum = x.tx_bytes + x.rx_bytes;
      const bar = el("i", `share fill ${colours.has(x.mac) ? `s${colours.get(x.mac)}` : "rest"}`);
      bar.style.width = `${(sum / most) * 100}%`;
      const who = el("th", "", link, el("span", "track", bar));
      who.scope = "row";
      return el("tr", "", who, ...[x.tx_bytes, x.rx_bytes, sum].map((n) => el("td", "amount", fmt.bytes(n))));
    }));
    more.hidden = devices.length <= LISTED;
    put(more, all ? `Show the first ${LISTED}` : `Show all ${devices.length}`);
  }
  return {
    element,
    show(d, given) {
      [shown, colours] = [d, given];
      if (!element.contains(document.activeElement)) draw();
    },
  };
}

/** The numbers of the chart, newest first. */
function newTable() {
  const head = el("tr");
  const rows = el("tbody");
  const box = el("div", "scroll", el("table", "numbers", el("thead", "", head), rows));
  box.tabIndex = 0;
  box.setAttribute("role", "region");
  box.setAttribute("aria-label", "Data by device as a table");
  const titled = (text) => {
    const th = el("th", "", text);
    th.scope = "col";
    return th;
  };
  return {
    element: el("div", "as-table", box),
    show(d, parts) {
      if (!d) return;
      const time = (ts) => (d.step >= 86400 ? fmt.day(ts) : fmt.dateTime(ts));
      head.replaceChildren(titled("From"), ...parts.map((p) => titled(name(p.title))), titled("Together"));
      const at = box.scrollTop;
      rows.replaceChildren(...d.points.slice().reverse().map((p) => {
        const when = el("th", "", time(p.ts));
        when.scope = "row";
        const cells = [...parts.map((x) => x.of(p.i)), p.sum].map((n) => el("td", "", !p.known ? "–" : n ? fmt.bytes(n) : "0"));
        return el("tr", "", when, ...cells);
      }));
      box.scrollTop = at;
    },
  };
}
