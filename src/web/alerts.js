// Alerts: what the owner would want to have been told, newest first, and how
// many of them came since the last look, beside the page's name in the bar.
import { arrange, ask, badge, button, chip, el, every, fmt, has, here, live, name, onPage, onState, put } from "./core.js";
import { dayTitle, icon } from "./outages.js";

const DAYS = 30;
const EVERY_MS = 60000;
const LISTED = 40;
const KEPT = "alerts-seen";

const ICONS = {
  satellite_out: "satellite_state",
  internet_out: "internet_out",
  router_unreachable: "router_unreachable",
  router_restarted: "router_restarted",
  router_hot: "router_hot",
  watched_gone: "left",
  new_device: "new_device",
  channel_changed: "channel_changed",
};
/** Told, but nothing is wrong. */
const HARMLESS = ["new_device", "channel_changed"];
const FILTERS = {
  all: { label: "Everything", keep: () => true, none: `Nothing in the last ${DAYS} days.` },
  trouble: { label: "Problems", keep: (a) => !HARMLESS.includes(a.kind), none: `No problems in the last ${DAYS} days.` },
  devices: { label: "New devices", keep: (a) => a.kind === "new_device", none: `No new device in the last ${DAYS} days.` },
};
const LEVELS = { critical: "Critical", warning: "Warning", info: "For your information" };

/** The newest alert that was on the screen. A new browser starts with the last day. */
function lastSeen() {
  try {
    return Number(localStorage.getItem(KEPT)) || Date.now() / 1000 - 86400;
  } catch {
    return Date.now() / 1000 - 86400; // private windows may refuse
  }
}

function remember(at) {
  try {
    localStorage.setItem(KEPT, at);
  } catch {
    // As above. Then the number comes back with the next visit.
  }
}

export function mountAlerts({ tools, body }) {
  let all = null;
  let seen = lastSeen();
  let marked = seen; // what was new when the page was opened stays marked
  let filter = "all";
  let limit = LISTED;

  const pick = el("select", "", ...Object.entries(FILTERS).map(([value, f]) => new Option(f.label, value)));
  pick.setAttribute("aria-label", "Show");
  pick.addEventListener("change", () => {
    filter = pick.value;
    limit = LISTED;
    draw();
  });
  tools.append(pick);
  const list = el("div", "alert-days");
  const note = el("p", "soft", "Loading…");
  const more = button("Show more", () => {
    limit += LISTED;
    draw();
  }, "quiet");
  body.append(note, list, more);

  function draw() {
    if (!all || !live.state) return;
    const wanted = all.filter(FILTERS[filter].keep);
    const days = [];
    for (const a of wanted.slice(0, limit)) {
      const title = dayTitle(a.at);
      if (!days.length || days[days.length - 1].title !== title) days.push({ title, alerts: [] });
      days[days.length - 1].alerts.push(a);
    }
    if (!list.contains(document.activeElement)) {
      arrange(list, days.map(({ title, alerts }) =>
        el("section", "", el("h3", "", title), el("ul", "", ...alerts.map((a) => item(a, a.at > marked))))));
    }
    more.hidden = wanted.length <= limit;
    put(note, wanted.length ? "" : FILTERS[filter].none);
    note.hidden = !note.textContent;
  }

  function count() {
    if (all && here().page === "alerts" && !document.hidden && all.length) {
      seen = Math.max(seen, all[0].at);
      remember(seen);
    }
    badge("alerts", all ? all.filter((a) => a.at > seen).length : 0, "new");
  }

  async function load() {
    try {
      all = (await ask(`/api/alerts?days=${DAYS}`)).alerts;
      draw();
      count();
    } catch (e) {
      if (!all) put(note, e.message);
    }
  }

  every(EVERY_MS, load);
  onPage(({ page }) => {
    if (page !== "alerts") return;
    marked = seen;
    draw();
    load();
  });
  // Another tab may have shown them.
  addEventListener("storage", (e) => {
    if (e.key !== KEPT) return;
    seen = lastSeen();
    count();
  });
  let before = null;
  onState((state) => {
    const { freshness, internet, router, satellites, missing } = state;
    const now = [freshness.stale, internet && internet.answers, router.hot, missing.length,
      ...satellites.map((s) => s.mac + s.state)].join();
    if (before !== null && now !== before) load();
    else if (before === null) draw();
    before = now;
  });
}

function item(a, isNew) {
  const about = a.mac && a.kind !== "satellite_out" ? el("a", "", name(a.text)) : name(a.text);
  if (about.tagName === "A") about.href = `#/devices/${a.mac}`;
  const now = live.state.freshness.now;
  const length = a.ongoing ? now - a.at : has(a.ended_at) ? a.ended_at - a.at : null;
  const lasted = has(length) ? fmt.duration(length) : "";
  const until = a.ongoing ? "" : has(a.ended_at) ? `Over at ${end(a)}.` : LASTING.includes(a.kind) ? "Nobody saw when it ended." : "";
  const drawing = icon(ICONS[a.kind]);
  drawing.removeAttribute("aria-hidden");
  drawing.setAttribute("role", "img");
  drawing.setAttribute("aria-label", LEVELS[a.level]);
  return el("li", `alert ${a.level}${isNew ? " fresh" : ""}`,
    el("span", "when numbers", fmt.time(a.at)), drawing,
    el("div", "what", el("p", "", about, isNew && chip("New", "new")), el("p", "soft more", [until, a.more].filter(Boolean).join(" "))),
    el("span", "end", a.ongoing && chip("Now", "critical"), el("span", "numbers", lasted)));
}

/** These have an end, even if nobody saw it. */
const LASTING = ["satellite_out", "internet_out", "router_unreachable", "router_hot", "watched_gone"];

const end = (a) => (dayTitle(a.at) === dayTitle(a.ended_at) ? fmt.time(a.ended_at) : fmt.dateTime(a.ended_at));
