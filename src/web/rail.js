// The time machine: a rail over the last hours, with a mark wherever something
// happened. Whoever pulls its handle sees the map as it was at that moment.
import { arrange, ask, button, el, FAULTS, fmt, live, name, onPage, put, STATES, svg, whileOn } from "./core.js";
import { rangeButtons, timeTicks } from "./chart.js";
import { eventParts } from "./outages.js";

const RANGES = [
  { hours: 24, label: "24 hours" },
  { hours: 72, label: "3 days" },
  { hours: 168, label: "7 days" },
];
/** Devices' places are saved every five minutes. */
const SLOT_S = 300;
/** What is worth a tall mark. The rest is somebody coming or going. */
const TROUBLE = ["satellite_state", "router_unreachable", "router_restarted", "router_hot", "internet_out"];
/** So many events are listed for one moment. */
const FEW = 6;

const percent = (part) => `${(Math.max(0, Math.min(1, part)) * 100).toFixed(3)}%`;

/**
 * `show(picture)` gets what /api/moment said, or null to go back to the
 * present. `fail(text)` says why there is nothing to show.
 */
export function mountRail({ show, fail }) {
  const picture = svg("svg", { class: "rail-picture", width: "100%", height: 34, "aria-hidden": "true" });
  const times = svg("svg", { class: "rail-times", height: 16, "aria-hidden": "true" });
  const handle = el("input", "rail-handle");
  handle.type = "range";
  handle.min = 0;
  handle.step = 1;
  handle.setAttribute("aria-label", "The moment that the map shows");
  const flag = el("span", "rail-flag", "Live");
  flag.setAttribute("aria-hidden", "true");
  const tip = el("div", "tip");
  tip.setAttribute("aria-hidden", "true"); // the list below says the same
  tip.hidden = true;
  const track = el("div", "rail-track", picture, handle, flag, tip);

  const step = (label, sign, way) => {
    const b = button(sign, () => jump(way), "quiet rail-step");
    b.title = label;
    b.setAttribute("aria-label", label);
    return b;
  };
  const back = step("To the change before", "‹", -1);
  const forth = step("To the next change", "›", 1);
  const toLive = button("Back to now", () => pick(null), "rail-live");
  const said = el("p", "rail-said");
  said.setAttribute("role", "status");
  const list = el("ul", "rail-events");
  const past = el("div", "rail-past", el("div", "", said, list), toLive);
  past.hidden = true;
  let range = RANGES[0];
  const ranges = rangeButtons(RANGES, (r) => {
    range = r;
    pick(null);
    load();
  });
  const top = el("div", "rail-top", el("h3", "", "Time machine ",
    el("span", "soft hint", "Pull the handle to see the network as it was.")), ranges);
  const element = el("div", "rail feed", top, el("div", "rail-row", back, track, forth), times, past);

  let d = null; // { from, to, events (oldest first), spans, gaps }
  let at = null; // the start of the five minutes shown, or null for the present
  let asked = 0;

  // --- What happened ---------------------------------------------------------

  async function load() {
    const [mine, hours] = [++asked, range.hours];
    try {
      const t = await ask(`/api/timeline?hours=${hours}`);
      const { events } = await ask(`/api/events?from=${t.from}&limit=2000`);
      if (mine !== asked) return;
      const to = t.from + hours * 3600;
      const out = (spans, text) => spans.map((s) => ({ ...s, text: text(s) }));
      d = {
        from: t.from, to, hours,
        events: events.filter((e) => e.kind !== "action").reverse(),
        spans: [
          ...out(t.internet || [], (s) => `No internet: ${FAULTS[s.fault].label.toLowerCase()}`),
          ...out(t.router, () => "The router did not answer"),
          ...t.satellites.flatMap((x) => out(x.spans.filter((s) => s.state === "hung" || s.state === "down"),
            (s) => `${x.name}: ${STATES[s.state].label.toLowerCase()}`)),
        ],
        gaps: t.unwatched.devices,
      };
      draw();
    } catch (e) {
      if (mine === asked && !d) put(said, e.message);
    }
  }

  const count = () => range.hours * 12;
  const place = (ts) => (ts - d.from) / (d.to - d.from);

  function draw() {
    if (!d) return;
    // The handle's place is that of its moment, also after time went on.
    handle.max = count();
    handle.value = at === null ? count() : Math.round((at - d.from) / SLOT_S);
    if (at !== null && at < d.from) return pick(null);
    const rect = (s, look, y, height) => {
      const r = svg("rect", { class: look, x: percent(place(s.from)), y, height, rx: 1.5 });
      r.style.width = `max(3px, ${((Math.min(1, place(s.to)) - Math.max(0, place(s.from))) * 100).toFixed(3)}%)`;
      return r;
    };
    const mark = (e) => {
      const tall = TROUBLE.includes(e.kind);
      const x = percent(place(e.at));
      const look = tall ? "trouble" : e.kind === "new_device" ? "newcomer" : "routine";
      return svg("line", { class: look, x1: x, x2: x, y1: tall ? 3 : 11, y2: tall ? 31 : 23 });
    };
    picture.replaceChildren(
      svg("rect", { class: "base", x: 0, y: 15.5, width: "100%", height: 3, rx: 1.5 }),
      ...d.gaps.map((g) => rect(g, "gap", 11, 12)),
      ...d.spans.map((s) => rect(s, "out", 8, 18)),
      ...d.events.map(mark),
    );
    const width = times.clientWidth;
    if (width) {
      times.replaceChildren(...timeTicks(d, width / 62).map((t) => {
        const part = place(t.ts);
        const anchor = part * width < 28 ? "start" : (1 - part) * width < 28 ? "end" : "middle";
        return svg("text", { x: percent(part), y: 12, "text-anchor": anchor }, t.text);
      }));
    }
    say();
  }

  /** What happened in these minutes, oldest first. */
  const during = (from, to) => (d ? d.events.filter((e) => e.at >= from && e.at < to) : []);
  const lasting = (from, to) => (d ? d.spans.filter((s) => s.from < to && s.to > from) : []);
  const when = (ts) => (fmt.day(ts) === fmt.day(Date.now() / 1000) ? fmt.time(ts) : fmt.dateTime(ts));

  function say() {
    const now = at === null;
    const words = now ? "Live" : when(at);
    put(flag, words);
    flag.classList.toggle("then", !now);
    const part = Number(handle.value) / Number(handle.max || 1);
    // The middle of the handle runs from half its width to half of it before the end.
    flag.style.left = `calc(${(part * 100).toFixed(3)}% + ${(8 - part * 16).toFixed(2)}px)`;
    flag.classList.toggle("at-end", part > 0.94);
    flag.classList.toggle("at-start", part < 0.06);
    handle.setAttribute("aria-valuetext", now ? "Now" : words);
    past.hidden = now;
    forth.disabled = now;
    if (now) return;
    const [here, out] = [during(at, at + SLOT_S), lasting(at, at + SLOT_S)];
    put(said, `This is how it was from ${when(at)} to ${fmt.time(at + SLOT_S)}.${
      out.length ? ` ${[...new Set(out.map((s) => s.text))].join(". ")}.` : ""}${here.length ? "" : " Nobody came or went."}`);
    arrange(list, [
      ...here.slice(0, FEW).map((e) => el("li", "line", ...eventParts(fmt.time(e.at), e.kind, name(e.text)))),
      ...(here.length > FEW ? [el("li", "soft", `and ${here.length - FEW} more`)] : []),
    ]);
  }

  // --- Going there -----------------------------------------------------------

  const seen = new Map(); // the past does not change, so each moment is asked for once
  let wanted = null;
  let busy = false;

  function pick(ts) {
    at = ts;
    if (d) handle.value = ts === null ? count() : Math.round((ts - d.from) / SLOT_S);
    say();
    if (ts === null) {
      wanted = null;
      return show(null);
    }
    wanted = ts;
    if (seen.has(ts)) return show(seen.get(ts));
    if (!busy) fetchWanted();
  }

  /** One question at a time. Whoever pulls fast skips what is in between. */
  async function fetchWanted() {
    busy = true;
    while (wanted !== null && !seen.has(wanted)) {
      const ts = wanted;
      try {
        const answer = await ask(`/api/moment?at=${ts}`);
        // The newest five minutes may not all be saved yet.
        if (ts < Date.now() / 1000 - 3 * SLOT_S) seen.set(ts, answer);
        if (seen.size > 600) seen.delete(seen.keys().next().value);
        if (wanted === ts) {
          wanted = null;
          show(answer);
        } else if (wanted !== null && seen.has(wanted)) {
          show(seen.get(wanted));
          wanted = null;
        }
      } catch (e) {
        if (wanted === ts) {
          wanted = null;
          fail(e.message);
        }
      }
    }
    busy = false;
  }

  /** To the next or the last five minutes in which something happened. */
  function jump(way) {
    if (!d) return;
    const now = at === null ? d.to : at;
    const slots = [...new Set([...d.events.map((e) => e.at), ...d.spans.map((s) => Math.max(s.from, d.from))]
      .map((ts) => Math.floor(ts / SLOT_S) * SLOT_S))].filter((ts) => ts >= d.from && ts < d.to).sort((a, b) => a - b);
    const to = way < 0 ? slots.filter((ts) => ts < now).pop() : slots.find((ts) => ts > now);
    if (to === undefined) return way > 0 ? pick(null) : undefined;
    pick(to);
  }

  handle.addEventListener("input", () => {
    if (!d) return;
    const n = Number(handle.value);
    pick(n >= count() ? null : d.from + n * SLOT_S);
  });

  track.addEventListener("pointermove", (e) => {
    if (!d || e.pointerType === "touch") return;
    const box = picture.getBoundingClientRect();
    const part = (e.clientX - box.left) / box.width;
    // As wide as a finger's breadth of the mouse: marks are thin.
    const slack = ((d.to - d.from) * 4) / box.width;
    const ts = d.from + part * (d.to - d.from);
    const here = during(ts - slack, ts + slack);
    const out = lasting(ts - slack, ts + slack);
    const gap = d.gaps.some((g) => g.from <= ts && g.to >= ts);
    tip.hidden = part < 0 || part > 1 || (!here.length && !out.length && !gap);
    if (tip.hidden) return;
    tip.replaceChildren(
      el("p", "soft", when(ts)),
      ...out.map((s) => el("p", "", el("strong", "", s.text))),
      ...here.slice(0, FEW).map((x) => el("p", "", name(x.text))),
      ...(here.length > FEW ? [el("p", "soft", `and ${here.length - FEW} more`)] : []),
      ...(gap && !here.length ? [el("p", "", "Devices were not saved then.")] : []),
    );
    const left = e.clientX - track.getBoundingClientRect().left - tip.offsetWidth / 2;
    tip.style.left = `${Math.max(0, Math.min(track.clientWidth - tip.offsetWidth, left))}px`;
  });
  track.addEventListener("pointerleave", () => (tip.hidden = true));

  whileOn("overview", 60000, load);
  onPage(({ page }) => page !== "overview" && at !== null && pick(null));
  new ResizeObserver(draw).observe(times);
  say();
  return { element, now: () => pick(null), isLive: () => at === null && live.state !== null };
}
