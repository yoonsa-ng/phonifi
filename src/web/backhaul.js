// The satellite's link: live numbers, speed test, and the history as charts
// or as a table.
import {
  ask, button, CHECKS, chip, el, fmt, has, live, onState, post, put as say, STATES, svg, whileOn,
} from "./core.js";
import {
  chart, crosshair, fillLegend, frame, LEFT, middle, minus, nextStart, rangeButtons, RANGES, RIGHT, scale, startOf,
  TIME_ROOM, timeTicks, TOP, trace, valueTicks,
} from "./chart.js";

const wait = (ms) => new Promise((done) => setTimeout(done, ms));
const whole = (n) => fmt.number(Math.round(n));

/** The time alone for today, otherwise with the day. */
function when(ts) {
  const today = new Date(ts * 1000).toDateString() === new Date().toDateString();
  return today ? fmt.time(ts) : fmt.dateTime(ts);
}

/** The same steps as the bars of signal() in core.js. */
const signalWord = (dbm) => (dbm >= -65 ? "good" : dbm >= -72 ? "fair" : "weak");

export function mountBackhaul({ body, tools }) {
  const now = nowPart();
  const test = testPart(() => load());
  const charts = chartsPart();
  const table = tablePart();
  const problem = el("p", "problem soft");
  const history = el("div", "history", problem, charts.element, table.element);

  let mac = null; // the satellite shown
  let state = null; // how it was, last time
  let range = RANGES[0];
  let asked = 0;

  const picker = el("select", "picker");
  picker.hidden = true;
  picker.setAttribute("aria-label", "Satellite");
  picker.addEventListener("change", () => {
    mac = picker.value;
    state = show();
    load();
  });
  tools.append(picker);

  const group = rangeButtons(RANGES, (r) => {
    range = r;
    load();
  });

  const asTable = button("Show as a table", () => showTable(table.element.hidden), "quiet");
  function showTable(on) {
    table.element.hidden = !on;
    charts.element.hidden = on;
    asTable.setAttribute("aria-pressed", on);
  }
  const choices = el("div", "choices", group, asTable);
  body.append(el("div", "first", now.element, test.element), choices, history);
  showTable(false);

  /** What is live. Returns the state of the satellite shown. */
  function show() {
    const { satellites, freshness } = live.state;
    if (!satellites.some((s) => s.mac === mac)) mac = satellites.length ? satellites[0].mac : null;
    fillPicker(picker, satellites, mac);
    const s = satellites.find((x) => x.mac === mac);
    now.show(s, freshness.now, live.stale);
    test.tick(freshness.now, live.stale);
    history.hidden = choices.hidden = !s;
    if (!s) test.element.hidden = true;
    return s ? s.state : null;
  }

  /** What is saved. */
  async function load() {
    if (!live.state || !mac) return;
    const [mine, satellite, { hours, row }] = [++asked, mac, range];
    history.classList.add("waiting");
    try {
      const [saved, { outages }, speed] = await Promise.all([
        ask(`/api/history/backhaul?satellite=${satellite}&hours=${hours}`),
        ask(`/api/outages?days=${hours / 24}`),
        ask(`/api/speedtest?hours=${hours}`),
      ]);
      // The last result may be older than the time shown.
      const further = speed.enabled && hours < 720 && !speed.tests.some((t) => has(t.mbps));
      const tests = further ? (await ask("/api/speedtest?hours=720")).tests : speed.tests;
      if (mine !== asked) return;
      const { satellites, freshness } = live.state;
      test.show(speed, tests, satellites[0], satellite);
      // Only the first satellite is ever tested, so to the others the limit
      // means nothing.
      const tested = speed.enabled && satellites[0] && satellites[0].mac === satellite;
      const limit = tested ? speed.wired_limit_mbps : null;
      const data = saved.points.length ? arrange(saved, outages, speed.tests, limit, hours, freshness.now) : null;
      say(problem, data ? "" : "Nothing is saved for this time yet. It fills up by itself, minute by minute.");
      charts.show(data);
      table.show(data, row);
    } catch (e) {
      if (mine === asked) say(problem, `The history could not be loaded. ${e.message}`);
    } finally {
      if (mine === asked) history.classList.remove("waiting");
    }
  }

  onState(() => {
    const was = [mac, state];
    state = show();
    // A satellite that just changed must not wait for the next minute.
    if (was[0] !== mac || was[1] !== state) load();
  });
  whileOn("overview", 60000, load);
}

function fillPicker(picker, satellites, mac) {
  const wanted = satellites.map((s) => `${s.mac} ${s.name}`).join("\n");
  if (picker.dataset.has !== wanted) {
    picker.dataset.has = wanted;
    picker.replaceChildren(...satellites.map((s) => {
      const option = el("option", "", s.name);
      option.value = s.mac;
      return option;
    }));
  }
  if (mac) picker.value = mac;
  picker.hidden = satellites.length < 2;
}

/** Everything the charts and the table show, for one satellite. */
function arrange({ satellite, points, step_s: step }, outages, tests, limit, hours, now) {
  const to = (Math.floor(now / 60) + 1) * 60;
  const from = to - hours * 3600;
  const spans = outages
    .filter((o) => o.satellite === satellite)
    .map((o) => ({ kind: o.kind, from: Math.max(o.started_at, from), to: Math.min(o.ended_at ?? to, to) }))
    .filter((s) => s.to > s.from);
  let unknown = null;
  for (const p of points) {
    if (p.state !== "unknown") {
      unknown = null;
    } else if (unknown && p.ts <= unknown.to) {
      unknown.to = p.ts + step;
    } else {
      // Merged minutes say that it happened, but not for how long.
      unknown = { kind: "unknown", from: p.ts, to: p.ts + step, rough: step > 60 };
      spans.push(unknown);
    }
  }
  spans.sort((a, b) => a.from - b.from);
  return { from, to, step, hours, points, spans, limit, tests: tests.filter((t) => t.satellite === satellite) };
}

// ---------------------------------------------------------------------------
// Now
// ---------------------------------------------------------------------------

function nowPart() {
  const mark = el("span", "mark");
  const words = el("span", "soft");
  const detail = el("p", "detail soft");
  const speed = el("strong", "number");
  const possible = el("p", "soft");
  const fill = el("div", "fill");
  const meter = el("div", "meter", fill);
  meter.setAttribute("role", "meter");
  meter.setAttribute("aria-label", "Link speed, compared with what is possible");
  const tiles = {};
  const list = el("dl", "tiles");
  for (const label of ["Signal", "Signal-to-noise", "Streams", "Channel", "Connected for", "Answers in"]) {
    const [value, note] = [el("span", "value"), el("span", "soft")];
    tiles[label] = { value, note };
    list.append(el("div", "tile", el("dt", "soft", label), el("dd", "", value, note)));
  }
  const title = el("p", "label soft", "Link speed, as the radios claim it");
  const numbers = el("div", "live", title, speed, possible, meter, list);
  const element = el("div", "now", el("p", "state", mark, words), detail, numbers);

  function put(label, value, note = "") {
    const { value: main, note: small } = tiles[label];
    say(main, has(value) ? String(value) : "not reported");
    main.classList.toggle("missing", !has(value));
    say(small, has(value) ? note : "");
  }

  function show(s, now, stale) {
    detail.hidden = numbers.hidden = true;
    if (!s) {
      mark.replaceChildren();
      const never = live.state.freshness.last_good_poll === null;
      say(words, never ? "Nothing is known about the satellite yet." : "The router knows no satellite.");
      return;
    }
    const { label, kind, text } = STATES[s.state];
    if (mark.textContent !== label) mark.replaceChildren(chip(label, kind));
    // Of a good state, `since` often is only when Phoniquiti started. And while
    // nothing new arrives, only the beginning is certain.
    const told = has(s.since) && s.state !== "up";
    const lasted = stale ? "Since" : `For ${fmt.duration(now - s.since)}, since`;
    say(words, told ? `${text}. ${lasted} ${when(s.since)}.` : `${text}.`);

    // Old numbers would look like present ones.
    const dark = s.state === "hung" || s.state === "down";
    if (dark) say(detail, "The devices connected to it are cut off. The link speed is shown again when it is back.");
    else if (s.state === "unknown") say(detail, "The link speed is shown again when the router answers.");
    else say(detail, s.failing.length ? sentence(s.failing.map((c) => CHECKS[c])) : "");
    detail.hidden = detail.textContent === "";
    if (dark || s.state === "unknown") return;
    numbers.hidden = false;

    const b = s.backhaul || {};
    say(speed, has(b.tx_mbps) ? fmt.mbps(b.tx_mbps) : "Not reported");
    say(possible, has(b.ceiling_mbps) ? `of ${fmt.mbps(b.ceiling_mbps)} possible` : "");
    meter.hidden = !has(b.tx_mbps) || !has(b.ceiling_mbps);
    if (!meter.hidden) {
      fill.style.width = `${Math.min(100, (b.tx_mbps / b.ceiling_mbps) * 100)}%`;
      meter.setAttribute("aria-valuemin", 0);
      meter.setAttribute("aria-valuemax", b.ceiling_mbps);
      meter.setAttribute("aria-valuenow", Math.min(b.tx_mbps, b.ceiling_mbps));
      meter.setAttribute("aria-valuetext", `${speed.textContent} ${possible.textContent}`);
    }
    put("Signal", has(b.rssi_dbm) ? `${minus(b.rssi_dbm)} dBm` : null, has(b.rssi_dbm) ? signalWord(b.rssi_dbm) : "");
    put("Signal-to-noise", has(b.snr_db) ? `${b.snr_db} dB` : null);
    const [out, back] = [b.streams_tx, b.streams_rx];
    if (has(out) && has(back) && out !== back) put("Streams", `${out} out, ${back} back`);
    else put("Streams", out ?? back, out === back ? "each way" : "");
    put("Channel", b.channel, has(b.width_mhz) ? `${b.width_mhz} MHz wide` : "");
    put("Connected for", has(b.connected_s) ? fmt.duration(b.connected_s) : null);
    const ms = has(s.ping_ms) ? `${s.ping_ms < 10 ? s.ping_ms.toFixed(1) : Math.round(s.ping_ms)} ms` : null;
    put("Answers in", s.failing.includes("ping") ? "no answer" : ms);
  }

  return { element, show };
}

/** "It does not answer the router, and ..." */
function sentence(parts) {
  const text = parts.join(", and ");
  return `${text[0].toUpperCase()}${text.slice(1)}.`;
}

// ---------------------------------------------------------------------------
// Speed test
// ---------------------------------------------------------------------------

function testPart(reload) {
  const key = el("span", "key dot");
  const value = el("strong", "number");
  const measured = el("p", "soft");
  const note = el("p", "note");
  const next = el("p", "soft");
  const run = button("Run a test now", start);
  const status = el("p", "status");
  status.setAttribute("role", "status");
  const title = el("p", "label soft", "What really got through");
  const own = el("div", "", title, el("p", "result", key, value), measured, note, next, el("p", "run", run), status);
  const other = el("p", "soft");
  const element = el("div", "test", el("h3", "", "Speed test"), own, other);
  element.hidden = true;

  let last = null; // the last result
  let nextAt = null;
  let running = false;

  function setRunning(on) {
    running = on;
    // Not `disabled`: that would take the focus away.
    run.setAttribute("aria-disabled", on);
    say(run, on ? "Test is running" : "Run a test now");
    if (on) say(status, "Sending data through the satellite link. This takes a few seconds.");
  }

  async function start() {
    if (running) return;
    setRunning(true);
    try {
      await post("/api/speedtest");
    } catch (e) {
      setRunning(false);
      const text = `No test was started. ${e.message}`;
      say(status, text);
      // The reason passes, and so should the sentence.
      setTimeout(() => status.textContent === text && say(status, ""), 60000);
      // If somebody else's test is the reason, it is followed from here on.
      reload();
      return;
    }
    follow();
  }

  /** Watches a running test to its end. */
  async function follow() {
    setRunning(true);
    let outcome = "The test takes unusually long. Its result will appear here.";
    for (let i = 0; i < 60; i++) {
      await wait(1000);
      const speed = await ask("/api/speedtest?hours=1").catch(() => null);
      if (!speed || speed.running) continue;
      const t = speed.tests[speed.tests.length - 1];
      if (t) outcome = has(t.mbps) ? `Done. ${fmt.mbps(t.mbps)} got through.` : `The test gave no result. ${t.skipped}`;
      break;
    }
    setRunning(false);
    say(status, outcome);
    reload();
  }

  /** `tests`: enough of them to have the last result, if there is one. */
  function show(speed, tests, first, mac) {
    element.hidden = !speed.enabled || !first;
    if (element.hidden) return;
    own.hidden = first.mac !== mac;
    other.hidden = !own.hidden;
    say(other, `The speed test runs through ${first.name} only.`);
    const newest = tests[tests.length - 1];
    const scheduled = tests.filter((t) => !t.requested).pop();
    last = tests.filter((t) => has(t.mbps)).pop();
    nextAt = speed.next_at;
    key.hidden = !last;
    say(value, last ? fmt.mbps(last.mbps) : "No result yet");
    if (newest && newest.requested && newest.skipped) {
      say(note, `The test at ${when(newest.at)} gave no result. ${newest.skipped}`);
    } else if (scheduled && scheduled.skipped) {
      say(note, `The last scheduled test, at ${when(scheduled.at)}, was skipped. ${scheduled.skipped}`);
    } else {
      say(note, "");
    }
    tick(live.state.freshness.now, live.stale);
    if (speed.running && !running) follow();
  }

  /** The words that change by themselves. */
  function tick(now, stale) {
    const ago = last && !stale ? `${fmt.duration(now - last.at)} ago, ` : "";
    say(measured, last ? `Measured ${ago}at ${when(last.at)}.` : "");
    if (!has(nextAt)) say(next, "A test runs only when you start one.");
    else say(next, nextAt > now ? `Next one at ${when(nextAt)}.` : "The next one is due now.");
  }

  return { element, show, tick };
}

// ---------------------------------------------------------------------------
// Charts
// ---------------------------------------------------------------------------

/** Room for one measured dot, in pixels. */
const DOT_ROOM = 10;

function chartsPart() {
  const speed = chart("Speed", "in Mbps");
  const signal = chart("Signal", "in dBm, closer to 0 is stronger");
  const both = [speed, signal];
  const legend = el("div", "legend");
  speed.top.append(legend);
  const hint = el("p", "hint soft");
  speed.element.append(hint);
  const element = el("div", "charts", speed.element, signal.element);
  const cross = crosshair(element, both, readout);

  let d = null;
  let x = null;
  let dots = [];

  function show(data) {
    d = data;
    element.classList.toggle("empty", !d);
    draw();
  }

  function draw() {
    const width = Math.floor(speed.plot.clientWidth);
    if (!d || !width) return;
    const inner = width - LEFT - RIGHT;
    const small = width < 560;
    x = scale(d, width);
    dots = asDots(d.tests.filter((t) => has(t.mbps)), d.hours, inner / DOT_ROOM);
    const times = timeTicks(d, inner / TIME_ROOM);

    const speeds = d.points.filter((p) => p.tx_mbps).map((p) => p.tx_mbps.max);
    const highest = Math.max(100, d.limit || 0, ...speeds, ...dots.map((t) => t.max));
    frame(speed, d, x, width, small ? 220 : 270, valueTicks(0, highest, 5), times, fmt.number);
    if (has(d.limit)) drawLimit(width);
    trace(speed, d, x, "tx_mbps", "one");
    for (const t of dots) {
      const [cx, cy] = [x(t.at), speed.y(t.avg)];
      const [y1, y2] = [speed.y(t.min), speed.y(t.max)];
      if (t.max > t.min) speed.data.append(svg("line", { class: "reach", x1: cx, x2: cx, y1, y2 }));
      speed.data.append(svg("circle", { class: "two", cx, cy, r: 4 }));
    }
    nameSpans(width);

    const levels = d.points.filter((p) => p.rssi_dbm).flatMap((p) => [p.rssi_dbm.min, p.rssi_dbm.max]);
    const [low, high] = levels.length ? [Math.min(...levels), Math.max(...levels)] : [-70, -50];
    frame(signal, d, x, width, small ? 140 : 160, valueTicks(low - 2, high + 2, 4), times, minus);
    trace(signal, d, x, "rssi_dbm", "three");

    fillLegend(legend, legendItems());
    hint.hidden = !has(d.limit);
    if (has(d.limit)) {
      const cable = d.limit > 900 && d.limit < 1000 ? "a 1 Gbit/s cable" : "a cable";
      const most = `it cannot show more than about ${fmt.mbps(d.limit)}`;
      say(hint, `A speed test runs over ${cable}, so ${most}, however fast the satellite link is.`);
    }
    cross.show(d, x);
  }

  function drawLimit(width) {
    const y = speed.y(d.limit);
    speed.data.append(svg("line", { class: "limit", x1: LEFT, x2: width - RIGHT, y1: y, y2: y }));
    const text = `Cable limit ${fmt.mbps(d.limit)}`;
    speed.front.append(svg("text", { class: "named", x: width - RIGHT, y: y - 9, "text-anchor": "end" }, text));
  }

  /** Names the shaded times, as far as there is room above the plot. */
  function nameSpans(width) {
    const names = (inFull) => {
      let taken = 0;
      return d.spans.flatMap((s) => {
        const state = STATES[s.kind].label;
        const text = inFull && !s.rough ? `${state} ${fmt.duration(s.to - s.from)}` : state;
        const half = text.length * 3.4;
        const at = Math.max(LEFT + half, Math.min(width - RIGHT - half, (x(s.from) + x(s.to)) / 2));
        if (at - half < taken) return [];
        taken = at + half + 8;
        return [{ at, text }];
      });
    };
    // Better all of them briefly than some of them in full.
    const [full, brief] = [names(true), names(false)];
    for (const { at, text } of full.length < brief.length ? brief : full) {
      speed.front.append(svg("text", { class: "named", x: at, y: TOP - 9, "text-anchor": "middle" }, text));
    }
  }

  function legendItems() {
    const items = [["line one", "Claimed by the radios"], ["band one", "Lowest to highest"]];
    if (dots.length) {
      const each = dots[0].covers;
      items.push(["dot", each ? `Measured, average of ${fmt.duration(each)}` : "Measured by the speed test"]);
    }
    if (d.spans.some((s) => s.kind !== "unknown")) items.push(["shade dark", "Satellite hung or down"]);
    if (d.spans.some((s) => s.kind === "unknown")) items.push(["shade unknown", "State unknown"]);
    return items;
  }

  /** The measured dot for a time: the nearest one, unless it is far off. */
  function dotAt(ts) {
    const reach = Math.max(dots.length ? dots[0].covers : 0, 3600, d.hours * 60) * 0.55;
    const off = (t) => Math.abs(t.at - ts);
    return dots.filter((t) => off(t) <= reach).sort((a, b) => off(a) - off(b))[0];
  }

  /** Everything known about one moment: a mark, a number and its meaning. */
  function readout(p) {
    const dot = dotAt(middle(d, p));
    const reach = (v) => (whole(v.min) === whole(v.max) ? "" : `, ${whole(v.min)} to ${whole(v.max)}`);
    const rows = [];
    if (p.state !== "up") {
      const key = p.state === "unknown" || p.state === "degraded" ? p.state : "dark";
      rows.push([`shade ${key}`, STATES[p.state].label, d.step > 60 ? "for a part of this time" : ""]);
    }
    if (p.tx_mbps) rows.push(["line one", fmt.mbps(p.tx_mbps.avg), `claimed${reach(p.tx_mbps)}`]);
    if (dot) {
      const many = `measured in ${dot.count} tests${reach(dot)}`;
      rows.push(["dot", fmt.mbps(dot.avg), dot.count > 1 ? many : `measured at ${fmt.time(dot.at)}`]);
    }
    if (has(d.limit)) rows.push(["limit", fmt.mbps(d.limit), "cable limit"]);
    if (p.rssi_dbm) {
      const dbm = Math.round(p.rssi_dbm.avg);
      rows.push(["line three", `${minus(dbm)} dBm`, `signal, ${signalWord(dbm)}`]);
    }
    const marks = [];
    if (p.tx_mbps) marks.push({ chart: speed, look: "one", y: speed.y(p.tx_mbps.avg) });
    if (p.rssi_dbm) marks.push({ chart: signal, look: "three", y: signal.y(p.rssi_dbm.avg) });
    if (dot) marks.push({ chart: speed, look: "two", x: x(dot.at), y: speed.y(dot.avg), r: 6 });
    return { rows, marks };
  }

  // Also draws them when they come back from being a table.
  new ResizeObserver(draw).observe(speed.plot);

  return { element, show };
}

/** Tests as dots. If they are too many, one dot stands for a few hours. */
function asDots(tests, hours, room) {
  const covers = tests.length <= room ? 0 : ([1, 2, 3, 4, 6, 8, 12].find((n) => hours / n <= room) || 24) * 3600;
  const groups = new Map();
  for (const t of tests) {
    const at = covers ? (Math.floor(t.at / covers) + 0.5) * covers : t.at;
    if (!groups.has(at)) groups.set(at, []);
    groups.get(at).push(t.mbps);
  }
  return [...groups].map(([at, all]) => {
    const avg = all.reduce((sum, v) => sum + v, 0) / all.length;
    return { at, avg, min: Math.min(...all), max: Math.max(...all), count: all.length, covers };
  });
}

// ---------------------------------------------------------------------------
// The same as a table
// ---------------------------------------------------------------------------

const HEADS = ["Time", "Claimed, Mbps", "Measured, Mbps", "Signal, dBm", "Satellite"];

function tablePart() {
  const headings = HEADS.map((text) => el("th", "", text));
  headings.forEach((th) => (th.scope = "col"));
  const rows = el("tbody");
  const caption = el("p", "soft");
  const box = el("div", "scroll", el("table", "numbers", el("thead", "", el("tr", "", ...headings)), rows));
  box.tabIndex = 0;
  box.setAttribute("role", "region");
  box.setAttribute("aria-label", "Speed and signal as a table");
  const element = el("div", "as-table", caption, box);
  const shown = new Map(); // the lines, by the time they begin
  let hours = 0;

  function show(d, row) {
    box.hidden = caption.hidden = !d;
    if (!d) return;
    if (row !== hours) box.scrollTop = 0;
    hours = row;
    const limit = has(d.limit) ? ` Cable limit: ${fmt.mbps(d.limit)}.` : "";
    say(caption, `Averages, with the lowest and highest below them.${limit}`);

    // New lines come in at the top. The one being read stays where it is.
    const held = box.scrollTop > 0 && [...rows.children].find((tr) => tr.offsetTop >= box.scrollTop);
    const offset = held ? held.offsetTop - box.scrollTop : 0;
    const starts = [];
    for (let ts = startOf(d.points[0].ts, row); ts < d.to; ts = nextStart(ts, row)) starts.unshift(ts);
    starts.forEach((ts, i) => {
      if (!shown.has(ts)) shown.set(ts, line());
      const { tr, cells } = shown.get(ts);
      if (rows.children[i] !== tr) rows.insertBefore(tr, rows.children[i] || null);
      describe(d, ts, nextStart(ts, row), row).forEach(([text, small], n) => {
        say(cells[n].main, text);
        say(cells[n].small, small || "");
      });
    });
    for (const [ts, { tr }] of shown) {
      if (starts.includes(ts)) continue;
      tr.remove();
      shown.delete(ts);
    }
    if (held && held.isConnected) box.scrollTop = held.offsetTop - offset;
  }

  function line() {
    const cells = HEADS.map((_, i) => ({ tag: i ? "td" : "th", main: el("span"), small: el("small", "soft") }));
    const tr = el("tr", "", ...cells.map((c) => el(c.tag, "", c.main, c.small)));
    tr.children[0].scope = "row";
    return { tr, cells };
  }

  return { element, show };
}

/** The cells of one line: each a text, and maybe a smaller one below it. */
function describe(d, from, to, hours) {
  const inside = (ts) => ts >= from && ts < to;
  const points = d.points.filter((p) => inside(p.ts));
  const tests = d.tests.filter((t) => inside(t.at));

  /** Average, lowest and highest of `{min, avg, max, weight}`. */
  const sum = (list, words) => {
    if (!list.length) return ["–", ""];
    const total = list.reduce((n, v) => n + v.weight, 0);
    const avg = list.reduce((n, v) => n + v.avg * v.weight, 0) / total;
    const low = words(Math.round(Math.min(...list.map((v) => v.min))));
    const high = words(Math.round(Math.max(...list.map((v) => v.max))));
    return [words(Math.round(avg)), low === high ? "" : `${low} to ${high}`];
  };
  const of = (field) => points.filter((p) => p[field]).map((p) => ({ ...p[field], weight: Math.max(1, p.samples) }));
  const results = tests.filter((t) => has(t.mbps)).map((t) => ({ min: t.mbps, avg: t.mbps, max: t.mbps, weight: 1 }));
  const [measured, reach] = sum(results, fmt.number);
  const skipped = tests.length > results.length ? `${tests.length - results.length} skipped` : "";

  const lasted = d.spans.filter((s) => s.from < to && s.to > from).map((s) =>
    `${STATES[s.kind].label} ${s.rough ? "at times" : fmt.duration(Math.min(s.to, to) - Math.max(s.from, from))}`);
  let state = "Up";
  if (!points.length) state = "No data";
  else if (lasted.length) state = lasted.join(", ");
  else if (points.some((p) => p.state === "degraded")) state = "Partly working";
  return [
    hours === 24 ? [fmt.day(from)] : [fmt.time(from), fmt.day(from)],
    sum(of("tx_mbps"), fmt.number),
    [measured, [reach, skipped].filter(Boolean).join(", ")],
    sum(of("rssi_dbm"), minus),
    [state],
  ];
}
