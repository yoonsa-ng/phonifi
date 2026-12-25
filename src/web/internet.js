// The internet: whether it answers, how fast, and whose fault it was if not.
import { ask, button, chip, el, FAULTS, fmt, has, live, onState, put, whileOn } from "./core.js";
import { askRouter, historyPart, newStrip, stripLegend } from "./chart.js";

const DAYS = 30;
/** The strip of the day: this many cells of half an hour. */
const CELLS = 48;
const CELL_S = 1800;
/** Lines of the outage log before "Show all". */
const LISTED = 10;

const ms = (v) => `${v < 10 ? v.toFixed(1) : Math.round(v)} ms`;
const mbps = (v) => `${fmt.rate(v)} Mbps`;
const lasting = (o, now) => (o.ended_at ?? now) - o.started_at;
/** Seconds of an outage between two moments. */
const part = (o, from, to, now) => Math.max(0, Math.min(o.ended_at ?? now, to) - Math.max(o.started_at, from));

export function mountInternet(now, time, speed, log) {
  const strips = mountNow(now);
  const list = mountLog(log);
  let on = null;
  whileOn("internet", 60000, async () => {
    try {
      const [day, month] = await Promise.all([ask("/api/internet?hours=24"), ask(`/api/internet?hours=${DAYS * 24}`)]);
      strips.show(day, month);
      list.show(month);
      if (on !== day.enabled) for (const p of [time, log]) p.section.classList.toggle("off", !day.enabled);
      on = day.enabled;
    } catch (e) {
      strips.fail(e.message);
    }
  });

  time.body.append(historyPart({
    page: "internet",
    label: "The answers from the internet",
    empty: "Nothing is saved for this time yet. It fills up by itself, minute by minute.",
    spanHead: "Outages",
    specs: [{
      title: "Time to an answer", unit: "in ms, less is better", height: 230,
      series: [{ field: "ms", look: "one", label: "Time to an answer", words: ms }],
      range: (_, high) => [0, Math.max(20, high)], words: fmt.number,
    }],
    async load(hours) {
      const { from, to, step_s: step, points, outages } = await ask(`/api/internet?hours=${hours}`);
      const spans = outages.map((o) => ({
        kind: "dark", from: Math.max(from, o.started_at), to: Math.min(to, o.ended_at ?? to),
        text: `Out: ${FAULTS[o.fault].label.toLowerCase()}`, legend: "The internet was out",
      }));
      return points.length ? { from, to, step, points, spans: spans.filter((s) => s.to > s.from).reverse() } : null;
    },
  }).element);

  speed.body.append(throughput({ page: "internet" }).element,
    el("p", "soft hint", "This is what your network used, not what the line could carry."));
}

/** The chart of what went through the internet jack. `options` as in historyPart. */
export function throughput(options) {
  return historyPart({
    ...options,
    label: "The internet speed in use",
    empty: "Nothing is saved for this time yet.",
    specs: [{
      title: "Speed in use", unit: "in Mbps", height: 230,
      series: [
        { field: "down", look: "one", label: "Download", words: mbps },
        { field: "up", look: "two", label: "Upload", words: mbps },
      ],
      range: (_, high) => [0, Math.max(5, high)], words: fmt.number,
    }],
    async load(hours) {
      const { from, to, step_s: step, points } = await askRouter(hours);
      return points.some((p) => p.down || p.up) ? { from, to, step, points } : null;
    },
  });
}

// ---------------------------------------------------------------------------
// Now, and the strips
// ---------------------------------------------------------------------------

function mountNow({ body }) {
  const mark = el("span");
  const words = el("span", "soft");
  const tiles = {};
  const list = el("dl", "tiles");
  for (const label of ["Answers in", "Download now", "Upload now", "Out in the last 24 hours", `Out in the last ${DAYS} days`]) {
    tiles[label] = el("dd", "value");
    list.append(el("div", "tile", el("dt", "soft", label), tiles[label]));
  }
  const day = newStrip(CELLS, "Now");
  const month = newStrip(DAYS);
  const key = stripLegend(
    ["Every check answered", "fine"],
    ["Some checks failed", "shaky"],
    ["Out for up to 1 min, 10 min, 1 h, or longer", "dark-1", "dark-2", "dark-3", "dark-4"],
    ["No data", "none"],
  );
  const about = el("p", "soft");
  const strips = el("div", "strips", day.element, month.element, key);
  strips.hidden = true;
  body.append(el("p", "state", mark, words), list, strips, about);

  onState((state, stale) => {
    const i = state.internet;
    const answers = i ? i.answers : state.router.internet;
    const [label, kind] = !has(answers) ? ["Not known", ""] : answers ? ["Works", "good"] : ["Out", "critical"];
    if (mark.textContent !== label) mark.replaceChildren(chip(label, kind));
    const since = i && has(i.since) ? `since ${fmt.dateTime(i.since)}` : "";
    if (!i) put(words, "This is what the router says. Phoniquiti's own check is off or has not started yet.");
    else if (i.answers) put(words, since ? `It answers, without a break ${since}.` : "It answers.");
    else put(words, `${FAULTS[i.fault].text} It has been out ${since}.`);
    put(tiles["Answers in"], i && has(i.ms) ? ms(i.ms) : "–");
    const { down_mbps: down, up_mbps: up } = state.router;
    put(tiles["Download now"], has(down) && !stale ? mbps(down) : "–");
    put(tiles["Upload now"], has(up) && !stale ? mbps(up) : "–");
  });

  const cell = (title, from, to, { points, outages, step_s: step }, now) => {
    const here = points.filter((p) => p.ts >= from && p.ts < to);
    const lost = outages.map((o) => [o, part(o, from, to, now)]).filter(([, s]) => s > 0);
    const out = lost.reduce((n, [, s]) => n + s, 0);
    const [tries, failed] = ["tries", "failed"].map((f) => here.reduce((n, p) => n + p[f], 0));
    if (!tries && !out) return { look: "none", lines: [title, "No data."] };
    const lines = [title];
    if (out) {
      lines.push(`Out for ${fmt.duration(out)}.`);
      for (const [o] of lost.slice(0, 4)) {
        lines.push(`${fmt.time(o.started_at)}: ${FAULTS[o.fault].label}, ${fmt.duration(lasting(o, now))}.`);
      }
      if (lost.length > 4) lines.push(`And ${lost.length - 4} more.`);
    } else {
      const some = `${failed} of ${fmt.number(tries)} checks failed, never long enough to count as an outage.`;
      lines.push(failed ? some : "Every check answered.");
    }
    const times = here.filter((p) => p.ms).map((p) => p.ms.avg);
    if (times.length) lines.push(`${ms(times.reduce((a, b) => a + b, 0) / times.length)} on average.`);
    const missing = Math.min(to, now) - from - here.length * step;
    if (missing > (to - from) / 10 && missing > 600) lines.push(`No data for about ${fmt.duration(missing)} of it.`);
    // A few lost checks in a day are nothing; in half an hour they show.
    const shaky = failed > Math.max(1, tries * 0.01);
    const height = 1 + [60, 600, 3600].filter((limit) => out > limit).length;
    return { look: out ? `dark-${height}` : shaky ? "shaky" : "fine", lines };
  };

  return {
    fail(text) {
      put(about, text);
    },
    show(today, all) {
      strips.hidden = !today.enabled;
      put(about, today.enabled
        ? `Checked every ${today.every_s} s from the computer that Phoniquiti runs on. If that one is on the router by `
          + "cable, no satellite can be to blame for what is red here."
        : "Phoniquiti's own check is off: check under [internet] in its settings.");
      const out = (d) => (d.summary.watched_s ? (d.summary.out_s ? fmt.duration(d.summary.out_s) : "never") : "–");
      put(tiles["Out in the last 24 hours"], out(today));
      put(tiles[`Out in the last ${DAYS} days`], out(all));
      const now = live.state ? live.state.freshness.now : Date.now() / 1000;
      const end = (Math.floor(now / CELL_S) + 1) * CELL_S;
      const halves = Array.from({ length: CELLS }, (_, i) => {
        const from = end - (CELLS - i) * CELL_S;
        return cell(`${fmt.dateTime(from)} to ${fmt.time(from + CELL_S)}`, from, from + CELL_S, today, now);
      });
      day.fill("Last 24 hours", "The last 24 hours by half hours. The arrow keys move between them.",
        fmt.dateTime(end - CELLS * CELL_S), halves);
      const midnight = (i) => {
        const d = new Date(now * 1000);
        d.setHours(0, 0, 0, 0);
        d.setDate(d.getDate() - DAYS + 1 + i);
        return d.getTime() / 1000;
      };
      const days = Array.from({ length: DAYS }, (_, i) =>
        cell(i === DAYS - 1 ? "Today" : fmt.day(midnight(i)), midnight(i), midnight(i + 1), all, now));
      month.fill(`Last ${DAYS} days`, `The last ${DAYS} days. The arrow keys move between them.`, fmt.day(midnight(0)), days);
    },
  };
}

// ---------------------------------------------------------------------------
// The outages
// ---------------------------------------------------------------------------

function mountLog({ body }) {
  const total = el("p", "total", "Loading…");
  const list = el("ol", "log");
  let known = null;
  let showAll = false;
  const more = button("", () => {
    showAll = !showAll;
    draw();
  }, "quiet");
  more.hidden = true;
  const why = el("dl", "facts", ...Object.values(FAULTS).flatMap(({ label, text }) => [el("dt", "", label), el("dd", "", text)]));
  body.append(total, list, more, el("h3", "", "Whose fault"), why);

  /** When it came back, and how fast it answered before and after. */
  const around = ({ started_at: from, ended_at: to, ms_before: before, ms_after: after }) => {
    const back = has(to) ? `Back at ${fmt.day(from) === fmt.day(to) ? fmt.time(to) : fmt.dateTime(to)}.` : "Not back yet.";
    const times = [has(before) && `${ms(before)} before`, has(after) && `${ms(after)} after`].filter(Boolean);
    return times.length ? `${back} It answered in ${times.join(" and ")}.` : back;
  };

  function draw() {
    const newest = known.outages.slice().sort((a, b) => b.started_at - a.started_at);
    const now = live.state ? live.state.freshness.now : Date.now() / 1000;
    list.replaceChildren(...newest.slice(0, showAll ? undefined : LISTED).map((o) => el(
      "li", "",
      el("span", "when numbers", fmt.dateTime(o.started_at)),
      el("span", "did", el("span", "name", "The internet"), ` was out: ${FAULTS[o.fault].label.toLowerCase()}`),
      el("span", "end", has(o.ended_at) ? null : chip("Now", "critical"), el("span", "lasted numbers", fmt.duration(lasting(o, now)))),
      el("span", "more", around(o)),
    )));
    more.hidden = newest.length <= LISTED;
    put(more, showAll ? `Show the newest ${LISTED}` : `Show all ${newest.length}`);
  }
  return {
    show({ outages, summary }) {
      known = { outages };
      draw();
      put(total, !summary.watched_s ? "There is no history yet."
        : outages.length ? `${fmt.plural(outages.length, "outage")} in the last ${DAYS} days, ${fmt.duration(summary.out_s)} in all.`
          : `No outages in the last ${DAYS} days.`);
    },
  };
}
