// The outage log and the list of events.
import { ask, button, chip, el, every, fmt, has, live, name, onState, svg } from "./core.js";
import { arrange } from "./clients.js";

const LISTS_EVERY_MS = 30000;
/** Which days there is data for hardly changes, and is a large answer. */
const COVERAGE_EVERY_MS = 3600 * 1000;
const DAYS = 30;
/** The model's SLACK_S: a drop this soon after a return belongs to the same outage. */
const PAUSE_S = 120;

const isDark = (s) => s.state === "hung" || s.state === "down";

export function mountOutages(outages, events) {
  const reload = [mountLog(outages), mountEvents(events)];
  let before = null;
  onState((state) => {
    const now = state.satellites.map((s) => s.mac + s.state).join();
    if (now !== before) reload.forEach((load) => load());
    before = now;
  });
}

/**
 * Calls `load` every 30 s, and when the returned function is called, but never
 * twice at a time. If it fails, `body` says why and keeps what it had.
 */
function keepLoading(body, load) {
  const trouble = el("p", "trouble");
  trouble.hidden = true;
  body.prepend(trouble);
  let busy = false;
  let again = false;
  let loadedAt = null;
  const run = async () => {
    again = true;
    if (busy) return;
    busy = true;
    while (again) {
      again = false;
      try {
        await load();
        loadedAt = Date.now() / 1000;
        trouble.hidden = true;
      } catch (e) {
        trouble.textContent = e.message + (loadedAt ? ` Below is what was known at ${fmt.time(loadedAt)}.` : "");
        trouble.hidden = false;
      }
    }
    busy = false;
  };
  every(LISTS_EVERY_MS, run);
  return run;
}

/** Elements by key, so that a list can be drawn again without making new ones. */
function keeper() {
  let old = new Map();
  let kept = new Map();
  return {
    start: () => ([old, kept] = [kept, new Map()]),
    get(key, make) {
      kept.set(key, old.get(key) || make());
      return kept.get(key);
    },
  };
}

function put(node, text) {
  if (node.textContent !== text) node.textContent = text;
}

// ---------------------------------------------------------------------------
// Outages
// ---------------------------------------------------------------------------

/** The present, or the last moment anything is known about. */
const lastKnown = () => (live.stale && live.state.freshness.last_good_poll) || live.state.freshness.now;

const endOf = (o) => o.ended_at ?? lastKnown();

/** Seconds dark. `dark_s` of one that goes on is up to a minute old. */
const darkness = (o) => (has(o.ended_at) || o.aftershocks ? o.dark_s : Math.max(0, lastKnown() - o.started_at));

/** Somebody watched all of it: what is not dark are the short breaks. */
const watchedAll = (o) => endOf(o) - o.started_at - darkness(o) <= PAUSE_S * (o.aftershocks + 1);

/** The part of the darkness between two moments. Only the total is known, so it is spread evenly. */
function darkBetween(o, from, to) {
  const span = endOf(o) - o.started_at;
  const part = Math.min(endOf(o), to) - Math.max(o.started_at, from);
  return part <= 0 ? 0 : part >= span ? darkness(o) : (darkness(o) * part) / span;
}

const sum = (list) => list.reduce((a, b) => a + b, 0);
const length = (seconds, exact) => (exact ? "" : "at least ") + fmt.duration(seconds);

/** Midnights by this device's clock: the first of 30 days up to tomorrow's. */
function midnights() {
  return Array.from({ length: DAYS + 1 }, (_, i) => {
    const d = new Date(live.state.freshness.now * 1000);
    d.setHours(0, 0, 0, 0);
    d.setDate(d.getDate() - DAYS + 1 + i);
    return d.getTime() / 1000;
  });
}

function mountLog({ section, body }) {
  let list = null; // outages, newest first
  let showAll = false;
  let onScreen = false;
  let coverageAt = 0;
  const coverage = new Map(); // satellite -> { step, times }: when it was watched

  const now = el("div", "now");
  const total = el("p", "total", "Loading…");
  const strips = el("div", "strips");
  const key = legend();
  const log = el("ol", "log");
  const more = button("", () => {
    showAll = !showAll;
    draw();
  }, "quiet");
  body.append(now, total, strips, key, log, more);

  /** Every minute of 30 days is read for this. There is no smaller answer that tells days without data. */
  const loadCoverage = async () => {
    const macs = live.state ? live.state.satellites.map((s) => s.mac) : [];
    const known = macs.every((mac) => coverage.has(mac)) && [...coverage.values()].some((c) => c.times.length);
    if (!onScreen || !macs.length || (known && Date.now() - coverageAt < COVERAGE_EVERY_MS)) return;
    for (const mac of macs) {
      const answer = await ask(`/api/history/backhaul?satellite=${mac}&hours=${DAYS * 24}`);
      const times = answer.points.filter((p) => p.samples > 0).map((p) => p.ts);
      coverage.set(mac, { step: answer.step_s, times });
    }
    coverageAt = Date.now();
  };

  const load = keepLoading(body, async () => {
    list = (await ask(`/api/outages?days=${DAYS}`)).outages;
    draw();
    await loadCoverage();
    draw();
  });

  const items = keeper();
  const rows = keeper();
  const draw = () => {
    if (!live.state) return;
    const days = midnights();
    const recent = (list || []).filter((o) => endOf(o) >= days[0]);
    drawNow(now, recent);
    if (!list) return;

    const firsts = [...coverage.values()].filter((c) => c.times.length).map((c) => c.times[0]);
    const watched = coverage.size > 0 || !live.state.satellites.length;
    put(total, watched ? summary(recent, days, firsts.length ? Math.min(...firsts) : null) : "Loading…");

    strips.hidden = key.hidden = !firsts.length;
    if (firsts.length) {
      rows.start();
      arrange(strips, live.state.satellites.map((s) => {
        const strip = rows.get(s.mac, newStrip);
        strip.fill(s, days, recent.filter((o) => o.satellite === s.mac), coverage.get(s.mac));
        return strip.element;
      }));
    }

    items.start();
    arrange(log, recent.slice(0, showAll ? undefined : 10).map((o) => {
      const item = items.get(o.id, newItem);
      item.fill(o);
      return item.element;
    }));
    more.hidden = recent.length <= 10;
    put(more, showAll ? "Show the newest 10" : `Show all ${recent.length}`);
  };
  onState(draw);

  // The large answer can wait until somebody comes near.
  new IntersectionObserver((entries) => {
    const was = onScreen;
    onScreen = entries.some((e) => e.isIntersecting);
    if (onScreen && !was) load();
  }, { rootMargin: "300px" }).observe(section);
  return load;
}

/** Without the day if it was today. */
const moment = (ts) => (dayTitle(ts) === "Today" ? fmt.time(ts) : fmt.dateTime(ts));

/** In red, what is dark at this moment. */
function drawNow(box, list) {
  const lines = live.state.satellites.flatMap((s) => {
    const o = list.find((x) => x.satellite === s.mac && !has(x.ended_at));
    // Out of the router's reach nobody knows, but it was dark before that.
    if (!isDark(s) && !(o && s.state === "unknown")) return [];
    const since = Math.min(o ? o.started_at : Infinity, isDark(s) && has(s.since) ? s.since : Infinity);
    const known = Number.isFinite(since);
    if (live.stale || !isDark(s)) {
      return [[s.name, ` was out when the router last answered${known ? `, since ${moment(since)}` : ""}.`]];
    }
    const when = known ? `, since ${moment(since)} (${fmt.duration(lastKnown() - since)})` : "";
    return [[s.name, ` is out now${when}. Everything behind it is cut off.`]];
  });
  const text = lines.flat().join("");
  if (text !== box.textContent) box.replaceChildren(...lines.map(([who, what]) => el("p", "", name(who), what)));
}

function summary(list, days, watched) {
  // The router's own log can tell of an outage from before the watching began.
  const first = watched === null ? null : Math.min(watched, ...list.map((o) => o.started_at));
  const late = first !== null && first >= days[1];
  const period = late ? `since ${fmt.day(first)}, when the history began` : `in the last ${DAYS} days`;
  if (!list.length) return first === null ? "There is no history yet." : `No outages ${period}.`;
  const dark = sum(list.map((o) => darkBetween(o, days[0], days[DAYS])));
  const asked = list.filter((o) => o.requested).length;
  const requested = asked ? ` You asked for ${asked === 1 ? "one restart" : `${asked} restarts`} among them.` : "";
  return `${fmt.plural(list.length, "outage")} ${period}, ${length(dark, list.every(watchedAll))} dark in all.${requested}`;
}

const what = (o) => (o.kind === "hung" ? "stopped answering" : "lost its link");

function newItem() {
  const when = el("span", "when numbers");
  const who = el("bdi", "name");
  const did = el("span");
  const lasted = el("span", "lasted numbers");
  const going = chip("Now", "critical");
  const more = el("span", "more");
  const element = el("li", "", when, el("span", "did", who, " ", did), el("span", "end", going, lasted), more);
  return {
    element,
    fill(o) {
      const s = live.state.satellites.find((x) => x.mac === o.satellite);
      put(when, fmt.dateTime(o.started_at));
      put(who, s ? s.name : `Satellite ${o.satellite}`);
      put(did, what(o));
      going.hidden = has(o.ended_at) || live.stale;
      put(lasted, length(darkness(o), watchedAll(o)));
      put(more, [
        o.requested && "You asked for this restart.",
        o.kind === "hung" && "Its radio link was still there, but nothing behind it answered.",
        o.aftershocks > 0 && `${fmt.plural(o.aftershocks, "more short drop")} included.`,
      ].filter(Boolean).join(" "));
      more.hidden = !more.textContent;
    },
  };
}

// ---------------------------------------------------------------------------
// The strip of days
// ---------------------------------------------------------------------------

/** How tall a dark day's mark is, 1 to 4. */
const height = (seconds) => 1 + [60, 600, 3600].filter((limit) => seconds > limit).length;

function legend() {
  const marks = (...classes) => el("span", "marks", ...classes.map((c) => el("i", c)));
  const entry = (text, ...classes) => el("li", "", marks(...classes), text);
  return el(
    "ul", "legend soft",
    entry("No outage", "fine"),
    entry("Dark for up to 1 min, 10 min, 1 h, or longer", "dark-1", "dark-2", "dark-3", "dark-4"),
    entry("No data", "none"),
  );
}

/** One day of one satellite: how it looks, and what to say about it, line by line. */
function describe(from, to, list, coverage) {
  const today = to > live.state.freshness.now;
  const title = today ? "Today" : fmt.day(from);
  const here = list.filter((o) => o.started_at < to && endOf(o) >= from);
  const dark = sum(here.map((o) => darkBetween(o, from, to)));
  const seconds = coverage ? coverage.times.filter((t) => t >= from && t < to).length * coverage.step : 0;
  const missing = (today ? live.state.freshness.now : to) - from - seconds;
  const gap = missing > 3600 ? [`No data for about ${fmt.duration(Math.round(missing / 3600) * 3600)} of it.`] : [];

  if (!here.length && !seconds) return { look: "none", lines: [title, "No data."] };
  if (!here.length) return { look: "fine", lines: [title, today ? "No outage so far." : "No outage.", ...gap] };
  const each = here.slice().reverse().map((o) => {
    const whole = o.started_at >= from && endOf(o) <= to;
    const start = o.started_at < from ? "Since the day before" : fmt.time(o.started_at);
    const part = darkBetween(o, from, to);
    return `${start}: ${what(o)}, ${whole ? length(part, watchedAll(o)) : `about ${fmt.duration(part)}`}.`;
  });
  // The list below the strip has them all.
  if (each.length > 5) each.splice(4, each.length, `And ${each.length - 4} more.`);
  return { look: `dark-${height(dark)}`, lines: [title, `Dark for ${length(dark, here.every(watchedAll))}.`, ...each, ...gap] };
}

function newStrip() {
  const who = el("bdi", "name");
  const tip = el("div", "tip");
  tip.hidden = true;
  tip.setAttribute("aria-hidden", "true"); // the days carry the same words
  const cells = Array.from({ length: DAYS }, () => button("", () => {}, "day"));
  const row = el("div", "days", ...cells.map((c) => (c.append(el("i")), c)));
  row.setAttribute("role", "group");
  const element = el("div", "strip", who, row, el("div", "ends soft", el("span"), el("span", "", "Today")), tip);
  let days = [];
  let shown = null;

  const show = (i) => {
    shown = i;
    tip.hidden = i === null;
    if (i === null) return;
    const [title, ...lines] = days[i].lines;
    tip.replaceChildren(el("strong", "", title), ...lines.map((line) => el("div", "", line)));
    const middle = cells[i].offsetLeft + cells[i].offsetWidth / 2;
    const left = Math.min(middle - tip.offsetWidth / 2, element.clientWidth - tip.offsetWidth);
    tip.style.left = `${Math.max(0, left)}px`;
  };
  // Days are narrow, so the nearest one counts, and a finger can slide along.
  const point = (e) => {
    const box = row.getBoundingClientRect();
    const i = Math.floor(((e.clientX - box.left) / box.width) * DAYS);
    show(Math.max(0, Math.min(DAYS - 1, i)));
  };
  row.addEventListener("pointermove", point);
  row.addEventListener("pointerdown", point);
  row.addEventListener("pointerleave", (e) => e.pointerType === "mouse" && show(null));
  document.addEventListener("pointerdown", (e) => row.contains(e.target) || show(null));

  // One stop for the Tab key; the arrows move between days.
  const stop = (i) => cells.forEach((c, k) => (c.tabIndex = k === i ? 0 : -1));
  stop(DAYS - 1);
  row.addEventListener("focusin", (e) => {
    const i = cells.indexOf(e.target);
    stop(i);
    if (e.target.matches(":focus-visible")) show(i);
  });
  row.addEventListener("focusout", () => show(null));
  row.addEventListener("keydown", (e) => {
    const i = cells.indexOf(e.target);
    const to = { ArrowLeft: i - 1, ArrowRight: i + 1, Home: 0, End: DAYS - 1 }[e.key];
    if (e.key === "Escape") show(null);
    if (to === undefined) return;
    e.preventDefault();
    if (cells[to]) cells[to].focus();
  });

  return {
    element,
    fill(satellite, bounds, list, coverage) {
      put(who, satellite.name);
      row.setAttribute("aria-label", `${satellite.name}, the last ${DAYS} days. The arrow keys move between them.`);
      put(element.querySelector(".ends span"), fmt.day(bounds[0]));
      days = cells.map((_, i) => describe(bounds[i], bounds[i + 1], list, coverage));
      days.forEach((day, i) => {
        cells[i].firstChild.className = day.look;
        cells[i].setAttribute("aria-label", day.lines.join(" "));
      });
      if (shown !== null) show(shown);
    },
  };
}

// ---------------------------------------------------------------------------
// What happened
// ---------------------------------------------------------------------------

const ICONS = {
  joined: "M2 8h7M6.5 5l3 3-3 3M13 3v10",
  left: "M7 8h7M11 5l3 3-3 3M3 3v10",
  moved: "M3 5.5h9.5M10 3l2.5 2.5L10 8M13 10.5H3.5M6 8l-2.5 2.5L6 13",
  new_device: "M8 2a6 6 0 1 0 .01 0M8 5.2v5.6M5.2 8h5.6",
  satellite_state: "M8 1.8 14.2 8 8 14.2 1.8 8z",
  router_unreachable: "M8 2l6.5 11.5h-13zM8 6.5v3.2M8 11.6v.1",
  router_back: "M8 2a6 6 0 1 0 .01 0M5.3 8.2l2 2 3.4-4",
};
const icon = (kind) =>
  svg("svg", { class: `icon ${kind}`, viewBox: "0 0 16 16", width: 16, height: 16, "aria-hidden": "true" },
    svg("path", { d: ICONS[kind] || "M8 7.9v.2" }));

/** Everyday life: may be folded together. */
const ROUTINE = ["joined", "left", "moved"];
const ofUnits = (e) => ["satellite_state", "router_unreachable", "router_back"].includes(e.kind);
const FILTERS = {
  all: { label: "Everything", keep: () => true, none: "Nothing has happened yet." },
  units: { label: "Satellites and router", keep: ofUnits, none: "Nothing from the satellites or the router." },
  devices: { label: "Devices", keep: (e) => !ofUnits(e), none: "Nothing from the devices." },
};

function dayTitle(ts) {
  const midnight = (date) => date.setHours(0, 0, 0, 0);
  // Rounded, because a day can have 23 or 25 hours.
  const ago = Math.round((midnight(new Date(live.state.freshness.now * 1000)) - midnight(new Date(ts * 1000))) / 864e5);
  return ago === 0 ? "Today" : ago === 1 ? "Yesterday" : fmt.day(ts);
}

/**
 * Days with their lines, newest first. A line is a list of events: usually
 * one, but three or more comings and goings in a row become one line, or they
 * would bury what matters.
 */
function group(events, fold) {
  const days = [];
  for (const e of events) {
    const title = dayTitle(e.at);
    let day = days[days.length - 1];
    if (!day || day.title !== title) days.push((day = { title, runs: [] }));
    const run = day.runs[day.runs.length - 1];
    if (fold && run && ROUTINE.includes(e.kind) && ROUTINE.includes(run[0].kind)) run.push(e);
    else day.runs.push([e]);
  }
  return days.map(({ title, runs }) => ({
    title,
    lines: runs.flatMap((run) => (run.length < 3 ? run.map((e) => [e]) : [run])),
  }));
}

const parts = (time, kind, ...text) => [el("span", "when numbers", time), icon(kind), el("span", "", ...text)];
const keyOf = (e) => `${e.at} ${e.kind} ${e.mac} ${e.text}`;

function mountEvents({ tools, body }) {
  let all = null; // events, newest first
  let filter = "all";
  let limit = 100;
  let lines = 15;

  const pick = el("select", "", ...Object.entries(FILTERS).map(([value, f]) => new Option(f.label, value)));
  pick.setAttribute("aria-label", "Show");
  tools.append(pick);
  const list = el("div", "events");
  const note = el("p", "soft", "Loading…");
  const more = button("Show more", () => {
    lines += 30;
    getMore();
  }, "quiet");
  body.append(list, note, more);

  const load = keepLoading(body, async () => {
    all = (await ask(`/api/events?limit=${limit}`)).events;
    draw();
  });
  /** Most visits need only the newest. The rest comes when somebody asks. */
  const getMore = () => {
    const first = limit < 500;
    limit = 500;
    draw();
    if (first) load();
  };
  pick.addEventListener("change", () => {
    filter = pick.value;
    lines = 15;
    getMore();
  });

  const kept = keeper();
  const single = (e) => {
    const looks = ROUTINE.includes(e.kind) ? "line routine" : "line";
    return kept.get(keyOf(e), () => el("li", looks, ...parts(fmt.time(e.at), e.kind, name(e.text))));
  };

  const folded = (run) => {
    const oldest = run[run.length - 1];
    // New ones are added at the top, so the oldest names the fold.
    const item = kept.get(`fold ${keyOf(oldest)}`, () =>
      el("li", "", el("details", "", el("summary", "line routine", ...parts("", "moved")), el("ul", ""))));
    const [when, , text] = item.querySelector("summary").children;
    put(when, fmt.time(run[0].at));
    const counts = ROUTINE.map((kind) => [run.filter((e) => e.kind === kind).length, kind]).filter(([n]) => n);
    put(text, `Devices: ${counts.map(([n, kind]) => `${n} ${kind}`).join(", ")}`);
    arrange(item.querySelector("ul"), run.map(single));
    return item;
  };

  const draw = () => {
    if (!all || !live.state) return;
    let room = lines;
    let hidden = 0;
    kept.start();
    const sections = [];
    for (const day of group(all.filter(FILTERS[filter].keep), filter === "all")) {
      const shown = day.lines.slice(0, room);
      room -= shown.length;
      hidden += day.lines.length - shown.length;
      if (!shown.length) continue;
      const section = kept.get(`day ${day.title}`, () => el("section", "", el("h3", "", day.title), el("ul")));
      arrange(section.lastChild, shown.map((run) => (run.length > 1 ? folded(run) : single(run[0]))));
      sections.push(section);
    }
    arrange(list, sections);
    const cut = all.length >= limit;
    more.hidden = !hidden && !(cut && limit < 500);
    put(note, !sections.length && !(cut && limit < 500) ? FILTERS[filter].none
      : !hidden && cut ? `These are the newest ${fmt.number(limit)}. Older ones are not listed.` : "");
    note.hidden = !note.textContent;
  };
  onState(draw);
  return load;
}
