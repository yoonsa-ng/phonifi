// The bar at the top: one sentence that says how things are, the score with
// its reasons, and a few numbers about the router.
import {
  ask, button, CHECKS, chip, dataAge, el, every, fmt, has, live, name, onState, openDialog, refresh, setTheme, svg,
  theme,
} from "./core.js";

export function mountHeader(top) {
  const mark = el("img", "mark");
  mark.src = "/icon.svg";
  mark.alt = "";
  const version = el("span", "soft numbers");
  const demo = chip("Demo network");
  demo.hidden = true;
  const brand = el("div", "brand", mark, el("h1", "", "Phoniquiti"), el("p", "about", version, demo));

  const sentence = el("p", "sentence");
  sentence.setAttribute("role", "status");
  const age = el("p", "age soft numbers");
  const shape = el("div", "shape");
  const status = el("div", "status", shape, sentence, age);

  const facts = factList();
  const details = button("Details", () => {
    const open = facts.element.classList.toggle("open");
    details.setAttribute("aria-expanded", open);
  }, "quiet details");
  details.setAttribute("aria-expanded", "false");
  details.setAttribute("aria-controls", facts.element.id);

  const score = scoreButton();
  top.append(brand, status, score.element, el("div", "top-tools", details, lookButton()), facts.element);

  let shown = "";
  let heard = null; // the last answer, and when it came
  let heardAt = Date.now();

  function showStatus() {
    if (live.state !== heard) [heard, heardAt] = [live.state, Date.now()];
    // Stale although the last answer was fresh: nothing came since.
    const silent = heard && live.stale && (!heard.freshness.stale || Date.now() - heardAt > 12000);
    const { kind, words, title } = judge(heard, live.stale, silent);
    const text = `${kind} ${words.map((w) => w.textContent || w).join("")}`;
    if (text === shown) return; // or screen readers repeat it
    shown = text;
    shape.replaceChildren(statusShape(kind));
    sentence.replaceChildren(...words);
    // For when this page is one tab of many.
    document.title = title ? `${title} · Phoniquiti` : "Phoniquiti";
  }

  function showAge() {
    const last = live.state && live.state.freshness.last_good_poll;
    if (!has(last)) age.textContent = "";
    else if (live.stale) age.textContent = `Last data ${since(last)}`;
    else age.textContent = `Updated ${fmt.duration(dataAge())} ago`;
  }

  showStatus();
  onState((state, stale) => {
    version.textContent = state.version;
    demo.hidden = !state.demo;
    showStatus();
    showAge();
    facts.show(state);
    score.follow(state, stale);
  });
  every(1000, showAge);
  // core.js rests while the page is hidden, but the title must stay true.
  setInterval(() => document.hidden && refresh(), 60000);
}

// ---------------------------------------------------------------------------
// The sentence
// ---------------------------------------------------------------------------

/**
 * What matters most now, as { kind, words, title }. `words` are strings and
 * names; `title` is null while nothing is wrong.
 */
function judge(state, stale, silent) {
  const say = (kind, title, ...words) => ({ kind, title, words });
  if (!state) return say("unknown", null, "Waiting for the first answer.");
  if (silent) return say("critical", "No contact", "No contact with Phoniquiti.");
  if (stale) {
    const { last_good_poll: last, error } = state.freshness;
    return last === null && !error
      ? say("unknown", null, "Waiting for the router’s first answer.")
      : say("critical", "Router unreachable", "No contact with the router.");
  }

  const dark = state.satellites.filter((s) => s.state === "hung" || s.state === "down");
  // The router's word counts only if nobody checks.
  const checked = state.internet;
  const offline = checked ? !checked.answers : state.router.internet === false;
  if (offline || dark.length) {
    const clauses = dark.map((s) => [name(s.name), ...darkWords(s)]);
    if (offline) clauses.unshift([`The internet is out${checked ? FAULTS[checked.fault] : ""}`]);
    const title = offline
      ? "The internet is out"
      : dark.length > 1 ? `${dark.length} satellites are out` : `${dark[0].name} is ${dark[0].state}`;
    return say("critical", title, ...clauses.flatMap((c, i) => (i ? [", and ", ...c] : c)), ".");
  }

  const partly = state.satellites.filter((s) => s.state === "degraded");
  if (partly.length === 1) {
    const why = partly[0].failing.map((c) => CHECKS[c]).filter(Boolean).join(", and ");
    const title = `${partly[0].name} works only partly`;
    return say("warning", title, name(partly[0].name), " works only partly", why ? `: ${why}.` : ".");
  }
  if (partly.length) {
    return say("warning", `${partly.length} satellites work only partly`, ...list(partly), " work only partly.");
  }

  const { missing, router } = state;
  if (router.hot) {
    const now = has(router.temperature_c) ? ` (${Math.round(router.temperature_c)} °C)` : "";
    return say("warning", "The router is hot", `The router is hot${now}. Give it air, or a cooler place.`);
  }
  if (missing.length === 1) {
    const [{ name: who, since }] = missing;
    return say("warning", `${who} is not connected`, name(who), ` has not been connected since ${fmt.dateTime(since)}.`);
  }
  if (missing.length) {
    return say("warning", `${missing.length} watched devices are not connected`, ...list(missing), " are not connected.");
  }

  const unseen = state.satellites.filter((s) => s.state === "unknown");
  if (unseen.length) return say("unknown", null, "Nothing is known yet about ", ...list(unseen), ".");
  return !checked && state.router.internet === null
    ? say("good", null, "The home network works; the internet is not reported.")
    : say("good", null, "Everything works.");
}

/** Where it is broken. */
const FAULTS = {
  router: ": the router does not answer",
  cable: ": no signal on the cable to the modem",
  provider: " beyond your router: the modem or the provider",
};

function darkWords(s) {
  const when = has(s.since) ? ` since ${since(s.since).replace(/^at /, "")}` : "";
  if (s.state === "hung") return [when ? ` is hung: no answer${when}` : " is hung: it does not answer"];
  return [when ? ` has been down${when}` : " is down"];
}

/** "at 2:05 PM", or "Dec 23, 2:05 PM" if that was another day. */
function since(ts) {
  return fmt.day(ts) === fmt.day(Date.now() / 1000) ? `at ${fmt.time(ts)}` : fmt.dateTime(ts);
}

/** Attic, Garage and Upstairs */
const list = (satellites) =>
  satellites.flatMap((s, i) => [i === 0 ? "" : i === satellites.length - 1 ? " and " : ", ", name(s.name)]);

/** Each kind has its own shape, not only its colour. */
function statusShape(kind) {
  const [outline, sign] = {
    good: ["M12 2a10 10 0 1 0 0 20a10 10 0 1 0 0-20z", "M7.5 12.5l3 3l6-6.5"],
    warning: ["M12 2.5L22.5 21h-21z", "M12 9.5v5M12 17.6v.1"],
    critical: ["M8 2h8l6 6v8l-6 6h-8l-6-6v-8z", "M8.5 8.5l7 7M15.5 8.5l-7 7"],
    unknown: ["M12 2a10 10 0 1 0 0 20a10 10 0 1 0 0-20z", "M7.5 12v.1M12 12v.1M16.5 12v.1"],
  }[kind];
  return svg("svg", { viewBox: "0 0 24 24", class: kind, "aria-hidden": "true" },
    svg("path", { d: outline, class: "outline" }), svg("path", { d: sign }));
}

// ---------------------------------------------------------------------------
// The numbers
// ---------------------------------------------------------------------------

function factList() {
  const element = el("dl", "numbers");
  element.id = "top-facts";
  const fact = (label) => {
    const value = el("dd", "");
    const pair = el("div", "", el("dt", "", label), value);
    element.append(pair);
    return (text) => {
      value.textContent = text;
      pair.hidden = text === "";
    };
  };
  const internet = fact("Internet");
  const down = fact("Download now");
  const up = fact("Upload now");
  const devices = fact("Devices");
  const uptime = fact("Router up for");
  const cpu = fact("Processor load");
  const memory = fact("Memory in use");
  const heat = fact("Temperature");
  const percent = (n) => (has(n) ? `${Math.round(n)}%` : "");
  return {
    element,
    show({ router, clients, internet: checked }) {
      const answers = checked ? checked.answers : router.internet;
      const ms = checked && has(checked.ms) ? `, ${Math.round(checked.ms)} ms` : "";
      internet(has(answers) ? (answers ? `Works${ms}` : "Out") : "Not reported");
      down(has(router.down_mbps) ? `${fmt.rate(router.down_mbps)} Mbps` : "");
      up(has(router.up_mbps) ? `${fmt.rate(router.up_mbps)} Mbps` : "");
      devices(fmt.number(clients.length));
      uptime(fmt.duration(router.uptime_s));
      cpu(percent(router.cpu_pct));
      memory(percent(router.mem_pct));
      heat(has(router.temperature_c) ? `${Math.round(router.temperature_c)} °C` : "");
    },
  };
}

// ---------------------------------------------------------------------------
// The score
// ---------------------------------------------------------------------------

const RULES = [
  "Link rate, up to 30: a satellite links below 75% of what it could. From 25% down it costs all 30.",
  "Signal, up to 10: it is weaker than -65 dBm. From -75 dBm down it costs all 10.",
  "Outages in the last 7 days, up to 40 together: 5 for each, and 1 for every full 10 minutes out.",
  "Right now, 20: a satellite is hung or down.",
  "With several satellites, only the worst link and the worst signal count. Reboots you asked for cost nothing.",
];

function scoreButton() {
  let answer = null;
  let trouble = null;
  let askedAt = 0;
  let askedFor = "";

  const arc = svg("circle", { cx: 24, cy: 24, r: 21, pathLength: 100, class: "arc" });
  const ring = svg("svg", { viewBox: "0 0 48 48", "aria-hidden": "true" },
    svg("circle", { cx: 24, cy: 24, r: 21, class: "track" }), arc);
  const number = el("span", "number numbers");
  const element = button(el("span", "ring", ring, number), explain, "quiet score");
  element.append(el("span", "caption", el("span", "", "Score "), el("span", "soft of", "of 100")));

  const value = () => (live.stale || !answer ? null : answer.score);

  function show() {
    const v = value();
    number.textContent = has(v) ? v : "–";
    arc.setAttribute("stroke-dasharray", `${v || 0} 100`);
    ring.setAttribute("class", v >= 85 ? "good" : v >= 60 ? "warning" : "critical");
    element.setAttribute("aria-label",
      has(v) ? `Score: ${v} of 100. Show the reasons.` : "Score: not known right now. Show why.");
  }

  /** Asks at once if a satellite changed, but never twice in half a minute. */
  async function follow(state, stale) {
    show();
    const about = state.satellites.map((s) => `${s.mac} ${s.state}`).join();
    const wait = about === askedFor && has(value()) ? 60000 : 30000;
    if (stale || Date.now() - askedAt < wait) return;
    askedAt = Date.now();
    askedFor = about;
    try {
      answer = { ...(await ask("/api/score")), at: state.freshness.now };
      trouble = null;
    } catch (e) {
      trouble = e.message;
    }
    show();
  }

  function whyNot() {
    if (live.stale) return "The score needs live data, and right now there is none.";
    if (answer) return "Nothing is known about the satellites yet.";
    return trouble || "The score is being worked out.";
  }

  function explain() {
    const v = value();
    const body = el("div", "score-window");
    if (!has(v)) {
      body.append(el("p", "", whyNot()));
    } else {
      const row = (className, text, points) => el("tr", className, el("td", "", text), el("td", "numbers", points));
      const lost = answer.deductions.map((d) => row("", d.text, `−${d.points}`));
      if (!lost.length) lost.push(row("", "Nothing to deduct", "0"));
      body.append(
        el("table", "", el("tbody", "", row("soft", "Every network starts with", "100"), ...lost,
          row("sum", "Score", String(v)))),
        el("p", "soft", `As of ${fmt.time(answer.at)}`),
      );
    }
    body.append(el("h3", "", "What costs points"), el("ul", "", ...RULES.map((r) => el("li", "", r))));
    openDialog({ title: "Experience score", body });
  }

  show();
  return { element, follow };
}

// ---------------------------------------------------------------------------
// Dark or light
// ---------------------------------------------------------------------------

function lookButton() {
  const b = button("", () => {
    setTheme(theme() === "light" ? "dark" : "light");
    show();
  }, "quiet look");
  function show() {
    const other = theme() === "light" ? "dark" : "light";
    const d = other === "dark"
      ? "M20 14.5A8.5 8.5 0 0 1 9.5 4a8.5 8.5 0 1 0 10.5 10.5z"
      : "M12 7.5a4.5 4.5 0 1 0 0 9a4.5 4.5 0 1 0 0-9z" +
        "M12 2v2M12 20v2M2 12h2M20 12h2M5 5l1.4 1.4M17.6 17.6L19 19M19 5l-1.4 1.4M6.4 17.6L5 19";
    b.replaceChildren(svg("svg", { viewBox: "0 0 24 24", "aria-hidden": "true" }, svg("path", { d })));
    b.title = `Switch to the ${other} look`;
    b.setAttribute("aria-label", b.title);
  }
  show();
  return b;
}
