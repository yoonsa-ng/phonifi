// Charts over time, the strip of coloured cells, and the lanes of the
// timeline. All of them take the pointer, a finger and the keyboard.
import { ask, button, el, fmt, has, put, svg, whileOn } from "./core.js";

/** Space around the plots. All share the left and right, so their times line up. */
export const LEFT = 46;
export const RIGHT = 10;
export const TOP = 24;
const BOTTOM = 22;
/** Room for one time below the axis, in pixels. */
export const TIME_ROOM = 62;

/** `row`: hours that one line of the table covers. */
export const RANGES = [
  { hours: 24, row: 1, label: "24 hours" },
  { hours: 168, row: 6, label: "7 days" },
  { hours: 720, row: 24, label: "30 days" },
];

export const minus = (n) => String(n).replace("-", "−");

// ---------------------------------------------------------------------------
// The parts of a chart
// ---------------------------------------------------------------------------

/** One chart: a heading, and a plot that takes the pointer and the keys. */
export function chart(title, unit) {
  const layers = ["back", "data", "front", "cursor"].map(() => svg("g"));
  const [back, data, front, cursor] = layers;
  const picture = svg("svg", { "aria-hidden": "true" }, ...layers);
  const plot = el("div", "plot", picture);
  plot.tabIndex = 0;
  plot.setAttribute("role", "slider");
  plot.setAttribute("aria-label", `${title} over time. The left and right arrow keys move through it.`);
  const top = el("div", "chart-top", el("h3", "", title, el("span", "soft", ` ${unit}`)));
  return { element: el("div", "chart", top, plot), top, plot, picture, back, data, front, cursor, bottom: 0, y: null };
}

/** Where a time is, in a plot this wide. */
export const scale = (d, width) => (ts) => LEFT + ((ts - d.from) / (d.to - d.from)) * (width - LEFT - RIGHT);

/** The empty plot: size, shaded times, grid and axes. `d.spans`: { kind, from, to }. */
export function frame(c, d, x, width, height, values, times, words) {
  const [low, high] = [values[0], values[values.length - 1]];
  c.bottom = height - BOTTOM;
  c.y = (v) => c.bottom - ((v - low) / (high - low)) * (c.bottom - TOP);
  c.picture.setAttribute("width", width);
  c.picture.setAttribute("height", height);
  for (const layer of [c.back, c.data, c.front]) layer.replaceChildren();
  for (const s of d.spans) {
    const kind = s.kind === "unknown" ? "unknown" : "dark";
    // Minutes in a month would be thinner than a hair.
    const [left, wide] = [x(s.from), Math.max(3, x(s.to) - x(s.from))];
    c.back.append(
      svg("rect", { class: `shade ${kind}`, x: left, y: TOP, width: wide, height: c.bottom - TOP }),
      svg("rect", { class: kind, x: left, y: TOP - 3, width: wide, height: 3 }),
    );
  }
  for (const v of values) {
    const y = Math.round(c.y(v)) + 0.5;
    c.back.append(
      svg("line", { class: v === low ? "axis" : "grid", x1: LEFT, x2: width - RIGHT, y1: y, y2: y }),
      svg("text", { x: LEFT - 8, y: y + 4, "text-anchor": "end" }, words(v)),
    );
  }
  for (const t of times) {
    const at = Math.round(x(t.ts)) + 0.5;
    const edge = at > width - 30;
    c.back.append(
      svg("line", { class: "grid", x1: at, x2: at, y1: t.midnight ? TOP : c.bottom, y2: c.bottom + 4 }),
      svg("text", { x: edge ? width : at, y: c.bottom + 17, "text-anchor": edge ? "end" : "middle" }, t.text),
    );
  }
}

/** The middle of the time that a point covers. */
export const middle = (d, p) => p.ts + d.step / 2;

/**
 * A line of averages in a band from lowest to highest. It breaks where data is
 * missing: after `d.joins` seconds, if the points are not one `d.step` apart.
 */
export function trace(c, d, x, field, series) {
  const pieces = [];
  let before = null;
  for (const p of d.points) {
    if (!p[field]) {
      before = null;
      continue;
    }
    if (!before || p.ts - before.ts > (d.joins ?? d.step * 1.5)) pieces.push([]);
    pieces[pieces.length - 1].push(p);
    before = p;
  }
  const at = (p, which) => `${x(middle(d, p)).toFixed(1)},${c.y(p[field][which]).toFixed(1)}`;
  const along = (piece, which) => piece.map((p) => at(p, which));
  const band = pieces.map((p) => `M${[...along(p, "max"), ...along(p, "min").reverse()].join("L")}Z`);
  // One minute alone between two gaps still leaves a dot.
  const line = pieces.map((p) => `M${along(p, "avg").join("L")}${p.length === 1 ? "h.01" : ""}`);
  c.data.append(
    svg("path", { class: `band ${series}`, d: band.join("") }),
    svg("path", { class: `line ${series}`, d: line.join("") }),
  );
}

/** Fills a legend with [key, text] pairs, if they changed. */
export function fillLegend(legend, items) {
  const wanted = items.map((i) => i.join()).join("\n");
  if (legend.dataset.has === wanted) return;
  legend.dataset.has = wanted;
  legend.replaceChildren(...items.map(([key, text]) => el("span", "item", el("span", `key ${key}`), text)));
}

/**
 * The crosshair over charts that share their times, with the box of numbers.
 * `readout(p)` gives { rows: [[key, number, words]], marks: [{ chart, look, x, y, r }] }.
 * Call `show(d, x)` after every drawing.
 */
export function crosshair(element, charts, readout, onTime = null) {
  const tip = el("div", "tip");
  tip.hidden = true;
  element.append(tip);
  let d = null;
  let x = null;
  // It stands at a time, not at a place, so new data does not move it.
  let cursor = null;
  let over = charts[0]; // the chart pointed at
  let silent = false; // somebody points at the lane above, which has its own words

  /** Which point it is at: the one nearest in time. */
  function nearest() {
    if (cursor === null) return d.points.length - 1;
    let best = 0;
    d.points.forEach((p, i) => {
      if (Math.abs(middle(d, p) - cursor) < Math.abs(middle(d, d.points[best]) - cursor)) best = i;
    });
    return best;
  }

  /**
   * Brings crosshair, box and the words for screen readers up to date. Who was
   * told the time by somebody else does not pass it on, or two charts would
   * tell each other for ever.
   */
  function point(told = false) {
    for (const c of charts) c.cursor.replaceChildren();
    tip.hidden = cursor === null || silent || !d || !d.points.length;
    if (!d || !d.points.length) return;
    const i = nearest();
    const p = d.points[i];
    const { rows, marks } = readout(p);
    const time = d.step >= 86400 ? fmt.day(p.ts) : fmt.dateTime(p.ts) + (d.step > 60 ? ` to ${fmt.time(p.ts + d.step)}` : "");
    for (const { plot } of charts) {
      plot.setAttribute("aria-valuemin", 0);
      plot.setAttribute("aria-valuemax", d.points.length - 1);
      plot.setAttribute("aria-valuenow", i);
      plot.setAttribute("aria-valuetext", `${time}: ${rows.map((r) => `${r[1]} ${r[2]}`.trim()).join("; ")}`);
    }
    if (onTime && !silent && !told) onTime(cursor === null ? null : middle(d, p));
    if (cursor === null) return;

    const at = x(middle(d, p));
    for (const c of charts) c.cursor.append(svg("line", { class: "cross", x1: at, x2: at, y1: TOP, y2: c.bottom }));
    for (const m of marks) m.chart.cursor.append(svg("circle", { class: m.look, cx: m.x ?? at, cy: m.y, r: m.r || 4 }));

    if (silent) return;

    const line = ([key, value, words]) =>
      el("p", "row", el("span", `key ${key}`), el("span", "", el("strong", "", value), ` ${words}`));
    tip.replaceChildren(el("p", "soft", time), ...rows.map(line));
    const [wide, high] = [tip.offsetWidth, tip.offsetHeight];
    const room = element.clientWidth - wide;
    const plotTop = over.plot.offsetTop + TOP;
    // Beside the crosshair, or above the plot where that would hide it.
    const narrow = room < wide;
    const left = narrow ? at - wide / 2 : at + 14 <= room ? at + 14 : at - 14 - wide;
    tip.style.left = `${Math.max(0, Math.min(room, left))}px`;
    tip.style.top = `${narrow ? plotTop - high - 6 : plotTop}px`;
  }

  function hide() {
    if (cursor === null) return;
    silent = false;
    cursor = null;
    point();
  }

  for (const c of charts) {
    const follow = (e) => {
      if (!d || !x) return;
      silent = false;
      const inside = e.clientX - c.plot.getBoundingClientRect().left - LEFT;
      cursor = d.from + (inside / (c.plot.clientWidth - LEFT - RIGHT)) * (d.to - d.from);
      over = c;
      point();
    };
    c.plot.addEventListener("pointerdown", follow);
    c.plot.addEventListener("pointermove", follow);
    // A finger hides what it points at, so after it the answer stays.
    c.plot.addEventListener("pointerleave", (e) => e.pointerType !== "touch" && hide());
    c.plot.addEventListener("blur", hide);
    c.plot.addEventListener("keydown", (e) => {
      if (!d || !d.points.length) return;
      if (e.key === "Escape") hide();
      const [i, last] = [nearest(), d.points.length - 1];
      const steps = { ArrowLeft: i - 1, ArrowRight: i + 1, PageUp: i - 60, PageDown: i + 60, Home: 0, End: last };
      if (!(e.key in steps)) return;
      e.preventDefault();
      silent = false;
      cursor = middle(d, d.points[Math.max(0, Math.min(last, steps[e.key]))]);
      over = c;
      point();
    });
  }
  document.addEventListener("pointerdown", (e) => element.contains(e.target) || hide());
  return {
    show(data, place) {
      [d, x] = [data, place];
      point();
    },
    /** Marks a time, or none, without words. */
    mark(ts) {
      [cursor, silent] = [ts, ts !== null];
      if (d && x) point(true);
    },
  };
}

// ---------------------------------------------------------------------------
// Ticks
// ---------------------------------------------------------------------------

/** Round numbers, from below `low` to above `high`, in about `count` steps. */
export function valueTicks(low, high, count) {
  const rough = (high - low) / count;
  const size = 10 ** Math.floor(Math.log10(rough));
  const step = [1, 2, 5, 10].map((n) => n * size).find((s) => s >= rough);
  const digits = Math.max(0, -Math.floor(Math.log10(step)));
  const tidy = (v) => Number(v.toFixed(digits));
  const ticks = [tidy(Math.floor(low / step) * step)];
  while (ticks[ticks.length - 1] < high) ticks.push(tidy(ticks[ticks.length - 1] + step));
  return ticks;
}

/** Full hours of a day, or midnights, in the reader's time zone. At most about `most`. */
export function timeTicks({ from, to, hours }, most) {
  const ticks = [];
  if (hours <= 24) {
    const each = [1, 2, 3, 4, 6].find((n) => 24 / n <= most) || 12;
    for (let ts = startOf(from, 1) + 3600; ts <= to; ts += 3600) {
      const hour = new Date(ts * 1000).getHours();
      if (hour % each === 0) ticks.push({ ts, midnight: hour === 0, text: hour ? fmt.time(ts) : fmt.day(ts) });
    }
    return ticks;
  }
  for (let ts = nextStart(from, 24); ts <= to; ts = nextStart(ts, 24)) {
    ticks.push({ ts, midnight: true, text: fmt.day(ts) });
  }
  const each = [1, 2, 3, 5, 7, 10].find((n) => ticks.length / n <= most) || 14;
  return ticks.filter((_, i) => (ticks.length - 1 - i) % each === 0);
}

/** The beginning of the local hour, quarter of a day or day that `ts` is in. */
export function startOf(ts, hours) {
  const d = new Date(ts * 1000);
  // Not by setting the hour: in autumn one of them comes twice.
  if (hours === 1) return ts - d.getMinutes() * 60 - d.getSeconds();
  d.setHours(Math.floor(d.getHours() / hours) * hours, 0, 0, 0);
  return d.getTime() / 1000;
}

/** The beginning of the one after. A day has 23 to 25 hours. */
export function nextStart(ts, hours) {
  const start = startOf(ts, hours);
  return hours === 1 ? start + 3600 : startOf(start + hours * 3600 + 5400, hours);
}

// ---------------------------------------------------------------------------
// A plain history: some charts, and the same as a table
// ---------------------------------------------------------------------------

/** The buttons for the time shown. `choose(range)` is called on a press. */
export function rangeButtons(ranges, choose) {
  const buttons = ranges.map((r) => button(r.label, () => press(r), "quiet"));
  const press = (r, tell = true) => {
    buttons.forEach((b, i) => b.setAttribute("aria-pressed", ranges[i] === r));
    if (tell) choose(r);
  };
  const group = el("div", "ranges", ...buttons);
  group.setAttribute("role", "group");
  group.setAttribute("aria-label", "Time shown");
  press(ranges[0], false);
  return group;
}

/**
 * Charts one below the other, with a choice of time and a table. It loads
 * while `page` is open, and again every minute.
 *
 * `specs`: { title, unit, height, series: [{ field, look, label, words,
 *   head: the title in the table, tip: the words beside the crosshair }],
 *   range(low, high): [low, high] of the axis, words(v): a number on the axis,
 *   optional: leave the chart out while there is nothing in it }
 * `extra`: series for the table only. `above`: an element over the charts.
 * `load(hours, arg)` gives { from, to, step, points, spans } or null if there
 * is nothing. A point has `ts` and, for each field, null or { min, avg, max }.
 * A span has { kind, from, to, text }. `outside`: the buttons for the time are
 * somewhere else and call `show(range)`; then `tableButton` needs a place too.
 * `onData` gets what was loaded.
 *
 * Single measurements instead of averages: `dots: true` puts a dot at each
 * and gives each its own row in the table. With them, `load` also gives
 * `joins`, see `trace`. A point's `note` says why it has no numbers. `limit`
 * is { value, text }, a line across the first chart. An `extra` with `last`
 * stands behind the other columns.
 */
export function historyPart({ page, label, specs, load, empty, ranges = RANGES, spanHead = "", extra = [], above = null, onTime = null, outside = false, onData = null, dots = false }) {
  const charts = specs.map((s) => chart(s.title, s.unit));
  const legends = charts.map((c) => {
    const legend = el("div", "legend");
    c.top.append(legend);
    return legend;
  });
  const box = el("div", "charts", ...charts.map((c) => c.element));
  const columns = [...extra.filter((s) => !s.last), ...specs.flatMap((s) => s.series), ...extra.filter((s) => s.last)];
  const table = tableOf(label, columns, spanHead, dots);
  const problem = el("p", "problem soft");
  let range = ranges[0];
  let d = null;
  let asked = 0;

  const cross = crosshair(box, charts, (p) => {
    const rows = [];
    const marks = [];
    const near = (s) => s.from < p.ts + d.step && s.to > p.ts;
    for (const s of d.spans.filter(near)) rows.push([`shade ${s.kind === "unknown" ? s.kind : "dark"}`, s.text, ""]);
    specs.forEach((spec, i) => spec.series.forEach((s) => {
      const v = p[s.field];
      if (!v) return;
      const [low, high, text] = [s.words(v.min), s.words(v.max), s.tip || s.label];
      rows.push([`line ${s.look}`, s.words(v.avg), low === high ? text : `${text}, ${low} to ${high}`]);
      marks.push({ chart: charts[i], look: s.look, y: charts[i].y(v.avg) });
    }));
    if (!rows.length) rows.push(["shade unknown", p.note ? "No result." : "No data", p.note || ""]);
    return { rows, marks };
  }, onTime);

  function draw() {
    const width = Math.floor(box.clientWidth);
    if (!d || !width) return;
    const x = scale(d, width);
    const times = timeTicks(d, (width - LEFT - RIGHT) / TIME_ROOM);
    let explained = false; // the shades, once for all charts
    specs.forEach((spec, i) => {
      const c = charts[i];
      const all = spec.series.flatMap((s) => d.points.map((p) => p[s.field]).filter(Boolean));
      c.element.hidden = Boolean(spec.optional) && !all.length;
      if (c.element.hidden) return;
      const low = all.length ? Math.min(...all.map((v) => v.min)) : 0;
      const high = all.length ? Math.max(...all.map((v) => v.max)) : 1;
      const [from, to] = spec.range(low, high);
      const height = (spec.height || 200) - (width < 560 ? 30 : 0);
      frame(c, d, x, width, height, valueTicks(from, to, height > 180 ? 5 : 4), times, spec.words);
      const items = spec.series.length > 1 ? spec.series.map((s) => [`line ${s.look}`, s.label]) : [];
      if (d.limit && !i && d.limit.value <= to) {
        const y = c.y(d.limit.value);
        c.data.append(svg("line", { class: "limit", x1: LEFT, x2: width - RIGHT, y1: y, y2: y }));
        items.push(["limit", d.limit.text]);
      }
      for (const s of spec.series) trace(c, d, x, s.field, s.look);
      // Closer together, the dots would only be a thicker line.
      if (dots && d.points.length < width / 16) {
        for (const s of spec.series) {
          for (const p of d.points.filter((q) => q[s.field])) {
            c.data.append(svg("circle", { class: s.look, cx: x(middle(d, p)), cy: c.y(p[s.field].avg), r: 4 }));
          }
        }
      }
      if (all.some((v) => v.max > v.min)) items.push([`band ${spec.series.length > 1 ? "" : spec.series[0].look}`, "Lowest to highest"]);
      if (!explained) {
        explained = true;
        const kinds = new Map(d.spans.map((s) => [s.kind === "unknown" ? "unknown" : "dark", s.legend || s.text]));
        for (const [kind, text] of kinds) items.push([`shade ${kind}`, text]);
      }
      fillLegend(legends[i], items);
    });
    cross.show(d, x);
  }

  async function reload(arg) {
    const [mine, wanted] = [++asked, range];
    element.classList.add("waiting");
    try {
      const data = await load(wanted.hours, arg ?? last);
      if (mine !== asked) return;
      d = data && { spans: [], ...data, hours: wanted.hours };
      put(problem, d ? "" : empty);
    } catch (e) {
      if (mine === asked) put(problem, `This could not be loaded. ${e.message}`);
      return;
    } finally {
      if (mine === asked) element.classList.remove("waiting");
    }
    box.classList.toggle("empty", !d);
    draw();
    table.show(d, wanted.row);
    if (onData) onData(d);
  }

  const asTable = button("Show as a table", () => showTable(table.element.hidden), "quiet");
  function showTable(on) {
    table.element.hidden = !on;
    box.hidden = on;
    asTable.setAttribute("aria-pressed", on);
  }
  const show = (r) => {
    if (r === range) return;
    range = r;
    reload();
  };
  const choices = outside ? null : el("div", "choices", rangeButtons(ranges, show), asTable);
  const element = el("div", "history", choices, problem, above, box, table.element);
  showTable(false);
  box.classList.add("empty");
  new ResizeObserver(draw).observe(box);

  let last = null; // what the page is about
  whileOn(page, 60000, (arg) => {
    if (arg !== last) {
      d = null;
      box.classList.add("empty");
      table.show(null);
      put(problem, "Loading…");
    }
    last = arg;
    reload(arg);
  });
  return { element, reload, show, mark: cross.mark, tableButton: asTable };
}

/** The same numbers as a table, newest first. */
function tableOf(label, series, spanHead, dots) {
  const heads = ["Time", ...series.map((s) => s.head || s.label), ...(spanHead ? [spanHead] : [])];
  const headings = heads.map((text) => el("th", "", text));
  headings.forEach((th) => (th.scope = "col"));
  const rows = el("tbody");
  const caption = el("p", "soft", dots ? "One line for each test." : "Averages, with the lowest and highest below them.");
  const box = el("div", "scroll", el("table", "numbers", el("thead", "", el("tr", "", ...headings)), rows));
  box.tabIndex = 0;
  box.setAttribute("role", "region");
  box.setAttribute("aria-label", `${label} as a table`);
  const element = el("div", "as-table", caption, box);

  const cell = (points, s) => {
    const all = points.map((p) => p[s.field]).filter(Boolean);
    if (!all.length) return ["–", ""];
    const [low, high] = [Math.min(...all.map((v) => v.min)), Math.max(...all.map((v) => v.max))].map(s.words);
    return [s.words(all.reduce((n, v) => n + v.avg, 0) / all.length), low === high ? "" : `${low} to ${high}`];
  };
  function show(d, row) {
    box.hidden = caption.hidden = !d || !d.points.length;
    if (box.hidden) return;
    const lines = [];
    const line = (cells) => {
      const tr = el("tr", "", ...cells.map(([text, small], i) => el(i ? "td" : "th", "", text, el("small", "soft", small))));
      tr.children[0].scope = "row";
      lines.unshift(tr);
    };
    for (const p of dots ? d.points : []) {
      line([[fmt.time(p.ts), fmt.day(p.ts)], ...series.map((s) => cell([p], s)), ...(spanHead ? [[p.note || "–", ""]] : [])]);
    }
    for (let ts = startOf(d.points[0].ts, row); !dots && ts < d.to; ts = nextStart(ts, row)) {
      const end = nextStart(ts, row);
      const points = d.points.filter((p) => p.ts >= ts && p.ts < end);
      const lasted = d.spans.filter((s) => s.from < end && s.to > ts)
        .map((s) => `${s.text} (${fmt.duration(Math.min(s.to, end) - Math.max(s.from, ts))})`);
      const time = row >= 24 ? [fmt.day(ts), ""] : [fmt.time(ts), fmt.day(ts)];
      line([time, ...series.map((s) => cell(points, s)), ...(spanHead ? [[lasted.join(", ") || "–", ""]] : [])]);
    }
    const at = box.scrollTop;
    rows.replaceChildren(...lines);
    box.scrollTop = at;
  }
  return { element, show };
}

// ---------------------------------------------------------------------------
// The strip
// ---------------------------------------------------------------------------

/** What the marks of a strip mean: [text, look, look, ...]. */
export function stripLegend(...entries) {
  const marks = (...looks) => el("span", "marks", ...looks.map((c) => el("i", c)));
  return el("ul", "strip-legend soft", ...entries.map(([text, ...looks]) => el("li", "", marks(...looks), text)));
}

/**
 * A row of `count` cells, each with a mark. `fill` takes the title, the words
 * for screen readers, the text at the left end, and for each cell { look, lines }.
 */
export function newStrip(count, endText = "Today") {
  const who = el("bdi", "name");
  const tip = el("div", "tip");
  tip.hidden = true;
  tip.setAttribute("aria-hidden", "true"); // the cells carry the same words
  const cells = Array.from({ length: count }, () => button("", () => {}, "day"));
  const row = el("div", "days", ...cells.map((c) => (c.append(el("i")), c)));
  row.style.gridTemplateColumns = `repeat(${count}, minmax(0, 1fr))`;
  row.setAttribute("role", "group");
  const start = el("span");
  const element = el("div", "strip", who, row, el("div", "ends soft", start, el("span", "", endText)), tip);
  let items = [];
  let shown = null;

  const show = (i) => {
    shown = i;
    tip.hidden = i === null || !items[i];
    if (tip.hidden) return;
    const [title, ...lines] = items[i].lines;
    tip.replaceChildren(el("strong", "", title), ...lines.map((line) => el("div", "", line)));
    const at = cells[i].offsetLeft + cells[i].offsetWidth / 2;
    const left = Math.min(at - tip.offsetWidth / 2, element.clientWidth - tip.offsetWidth);
    tip.style.left = `${Math.max(0, left)}px`;
  };
  // Cells are narrow, so the nearest one counts, and a finger can slide along.
  const point = (e) => {
    const box = row.getBoundingClientRect();
    const i = Math.floor(((e.clientX - box.left) / box.width) * count);
    show(Math.max(0, Math.min(count - 1, i)));
  };
  row.addEventListener("pointermove", point);
  row.addEventListener("pointerdown", point);
  row.addEventListener("pointerleave", (e) => e.pointerType === "mouse" && show(null));
  document.addEventListener("pointerdown", (e) => row.contains(e.target) || show(null));

  // One stop for the Tab key; the arrows move between cells.
  const stop = (i) => cells.forEach((c, k) => (c.tabIndex = k === i ? 0 : -1));
  stop(count - 1);
  row.addEventListener("focusin", (e) => {
    const i = cells.indexOf(e.target);
    stop(i);
    if (e.target.matches(":focus-visible")) show(i);
  });
  row.addEventListener("focusout", () => show(null));
  row.addEventListener("keydown", (e) => {
    const i = cells.indexOf(e.target);
    const to = { ArrowLeft: i - 1, ArrowRight: i + 1, Home: 0, End: count - 1 }[e.key];
    if (e.key === "Escape") show(null);
    if (to === undefined) return;
    e.preventDefault();
    if (cells[to]) cells[to].focus();
  });

  return {
    element,
    fill(title, label, startText, list) {
      put(who, title);
      row.setAttribute("aria-label", label);
      put(start, startText);
      items = list;
      items.forEach((item, i) => {
        cells[i].firstChild.className = item.look;
        cells[i].setAttribute("aria-label", item.lines.join(" "));
      });
      if (shown !== null) show(shown);
    },
  };
}

// ---------------------------------------------------------------------------
// Lanes
// ---------------------------------------------------------------------------

const percent = (part) => `${(part * 100).toFixed(3)}%`;

/**
 * Bars over a common time, one row for each thing. `show` takes { from, to,
 * hours, rows: [{ key, title, href, spans, gaps: [{ from, to }] }] }, a span
 * being { from, to, look, text }. Gaps are times without data. What neither
 * covers was "offline".
 */
export function lanes(label, onTime = () => {}) {
  const axis = el("div", "lane-axis");
  const rows = el("div", "lane-rows");
  rows.setAttribute("role", "list");
  rows.setAttribute("aria-label", label);
  const line = el("div", "lane-cross");
  const tip = el("div", "tip");
  tip.setAttribute("aria-hidden", "true"); // each row says the same in words
  line.hidden = tip.hidden = true;
  const element = el("div", "lanes", axis, rows, line, tip);
  const kept = new Map();
  let d = null;

  const place = (ts) => (ts - d.from) / (d.to - d.from);
  const when = (s) => {
    const day = d.hours > 24 ? fmt.dateTime : fmt.time;
    return `${s.from <= d.from ? "before " : ""}${day(Math.max(s.from, d.from))} to ${s.to >= d.to ? "now" : day(s.to)}`;
  };

  function newRow() {
    const title = el("div", "lane-title");
    const bar = svg("svg", { class: "lane-bar", width: "100%", height: 14, "aria-hidden": "true" });
    const words = el("span", "unseen");
    const row = el("div", "lane", title, el("div", "lane-track", bar), words);
    row.setAttribute("role", "listitem");
    return { row, title, bar, words, item: null };
  }

  function draw() {
    if (!d) return;
    const width = axis.clientWidth;
    if (width) {
      const picture = svg("svg", { width: "100%", height: 18, "aria-hidden": "true" });
      for (const t of timeTicks(d, width / TIME_ROOM)) {
        const at = place(t.ts);
        const anchor = at * width < 28 ? "start" : (1 - at) * width < 28 ? "end" : "middle";
        picture.append(svg("text", { x: percent(at), y: 13, "text-anchor": anchor }, t.text));
      }
      axis.replaceChildren(picture);
    }
  }

  function show(data) {
    d = data;
    element.hidden = !d;
    if (!d) return;
    const wanted = new Set(d.rows.map((r) => r.key));
    for (const [key, r] of kept) if (!wanted.has(key)) (r.row.remove(), kept.delete(key));
    d.rows.forEach((item, i) => {
      if (!kept.has(item.key)) kept.set(item.key, newRow());
      const r = kept.get(item.key);
      r.item = item;
      if (rows.children[i] !== r.row) rows.insertBefore(r.row, rows.children[i] || null);
      const text = el("bdi", "name", item.title);
      if (r.title.textContent !== item.title || Boolean(r.title.querySelector("a")) !== Boolean(item.href)) {
        r.title.replaceChildren(text);
        if (item.href) {
          const link = el("a", "", text);
          link.href = item.href;
          r.title.replaceChildren(link);
        }
      }
      r.row.classList.toggle("first-of-group", Boolean(item.apart));
      const rect = (s, look, y, height) => svg("rect", {
        class: look, x: percent(Math.max(0, place(s.from))), y, height, rx: 2,
        // A minute in a week would be thinner than a hair.
        width: `max(2px, ${percent(Math.min(1, place(s.to)) - Math.max(0, place(s.from)))})`,
      });
      r.bar.replaceChildren(
        svg("rect", { class: "base", x: 0, y: 6.5, width: "100%", height: 1 }),
        ...item.gaps.map((g) => rect(g, "gap", 0, 14)),
        // What is wrong stands taller, so that it does not depend on colour.
        ...item.spans.map((s) => (s.look === "dark" ? rect(s, s.look, 0, 14) : rect(s, s.look, 3, 8))),
      );
      // `max()` in an attribute is not understood everywhere.
      for (const node of r.bar.children) {
        const value = node.getAttribute("width");
        if (value.startsWith("max")) {
          node.removeAttribute("width");
          node.style.width = value;
        }
      }
      const said = item.spans.slice(-12).map((s) => `${s.text} ${when(s)}`);
      put(r.words, said.length ? `${said.join("; ")}.` : item.none || "Not connected in this time.");
    });
    draw();
  }

  function hide() {
    if (!tip.hidden) onTime(null);
    line.hidden = tip.hidden = true;
  }
  /** Marks a time that somebody points at elsewhere. */
  function mark(ts) {
    tip.hidden = true;
    const first = [...kept.values()][0];
    line.hidden = ts === null || !d || !first;
    if (line.hidden) return;
    const track = first.row.querySelector(".lane-track").getBoundingClientRect();
    line.style.left = `${track.left - element.getBoundingClientRect().left + place(ts) * track.width}px`;
  }
  function point(e) {
    if (!d) return;
    const target = [...kept.values()].find((r) => r.row.contains(e.target));
    const track = target && target.row.querySelector(".lane-track").getBoundingClientRect();
    if (!target || e.clientX < track.left - 4 || e.clientX > track.right + 4) return hide();
    const part = Math.max(0, Math.min(1, (e.clientX - track.left) / track.width));
    const ts = d.from + part * (d.to - d.from);
    const slack = (d.to - d.from) * (3 / track.width);
    const at = (s) => s.from - slack <= ts && s.to + slack >= ts;
    // The tall ones come last and lie on top.
    const s = target.item.spans.filter(at).sort((a, b) => (b.look === "dark") - (a.look === "dark"))[0];
    const gap = target.item.gaps.find(at);
    const said = s ? [s.text, when(s)] : gap ? ["No data", when(gap)] : [target.item.off || "Not connected"];
    const time = d.hours > 24 ? fmt.dateTime(ts) : fmt.time(ts);
    tip.replaceChildren(
      el("p", "soft", time), el("strong", "name", target.item.title), ...said.map((text) => el("p", "", text)),
    );
    line.hidden = tip.hidden = false;
    onTime(ts);
    const box = element.getBoundingClientRect();
    const x = track.left - box.left + part * track.width;
    line.style.left = `${x}px`;
    const room = element.clientWidth - tip.offsetWidth;
    tip.style.left = `${Math.max(0, x + 12 <= room ? x + 12 : x - 12 - tip.offsetWidth)}px`;
    const y = track.top - box.top;
    tip.style.top = `${y + 24 + tip.offsetHeight > element.clientHeight ? y - tip.offsetHeight - 8 : y + 24}px`;
  }
  rows.addEventListener("pointermove", point);
  rows.addEventListener("pointerdown", point);
  rows.addEventListener("pointerleave", (e) => e.pointerType !== "touch" && hide());
  document.addEventListener("pointerdown", (e) => element.contains(e.target) || hide());
  new ResizeObserver(draw).observe(axis);
  return { element, show, mark };
}

// ---------------------------------------------------------------------------
// What several pages load
// ---------------------------------------------------------------------------

/** Numbers of one series as a point has them. */
export const single = (v) => (has(v) ? { min: v, avg: v, max: v } : null);

const heard = new Map(); // hours -> { at, answer }

/** The router's traffic, temperature and air. Charts that ask together share one answer. */
export function askRouter(hours) {
  const last = heard.get(hours);
  if (last && Date.now() - last.at < 20000) return last.answer;
  const answer = ask(`/api/router?hours=${hours}`);
  heard.set(hours, { at: Date.now(), answer });
  answer.catch(() => heard.delete(hours));
  return answer;
}

export const NEEDS_SCRIPT = "The router does not send this yet. It needs the router script that came with 0.0.0.6.";
