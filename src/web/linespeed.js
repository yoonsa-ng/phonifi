// How fast the internet line is: the last test, a button for another one, and
// the history. Not to be confused with the speed in use, in internet.js.
import { ask, button, el, fmt, has, live, onState, post, put, whileOn } from "./core.js";
import { historyPart, single } from "./chart.js";

const wait = (ms) => new Promise((done) => setTimeout(done, ms));
const mbps = (v) => `${fmt.rate(v)} Mbps`;
const ms = (v) => `${v < 10 ? v.toFixed(1) : Math.round(v)} ms`;

/** The time alone for today, otherwise with the day. */
function when(ts) {
  const today = new Date(ts * 1000).toDateString() === new Date().toDateString();
  return today ? fmt.time(ts) : fmt.dateTime(ts);
}

export function mountLineSpeed({ section, body }) {
  // There until the server says that it is off, or it would not be asked again.
  section.classList.add("off");
  const values = {};
  const result = (field, key, label) => {
    values[field] = el("strong", "number", "–");
    return el("div", "", el("dt", "label soft", key ? el("span", `key line ${key}`) : null, label), el("dd", "", values[field]));
  };
  const results = el("dl", "results",
    result("down_mbps", "one", "Download"), result("up_mbps", "two", "Upload"), result("ms", null, "Time to an answer"));
  const measured = el("p", "soft");
  const next = el("p", "soft");
  const note = el("p", "note");
  const run = button("Run a test now", start);
  const status = el("p", "status");
  status.setAttribute("role", "status");
  const about = el("p", "soft hint");
  const cable = el("p", "soft hint");
  body.append(
    el("div", "probe-top", el("div", "", results, measured), el("div", "probe-run", run, next, status)),
    note);

  let last = null; // the last test with a result
  let speed = null; // the last answer
  let running = false;

  function setRunning(on) {
    running = on;
    // Not `disabled`: that would take the focus away.
    run.setAttribute("aria-disabled", on);
    put(run, on ? "Test is running" : "Run a test now");
    if (on) put(status, `Filling the line, first down, then up. This takes about ${fmt.duration(2 * (speed ? speed.seconds : 5) + 5)}.`);
  }

  async function start() {
    if (running) return;
    setRunning(true);
    try {
      await post("/api/internet-speed");
    } catch (e) {
      setRunning(false);
      const text = `No test was started. ${e.message}`;
      put(status, text);
      // The reason passes, and so should the sentence.
      setTimeout(() => status.textContent === text && put(status, ""), 60000);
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
    for (let i = 0; i < 150; i++) {
      await wait(1000);
      const now = await ask("/api/internet-speed?hours=1").catch(() => null);
      if (!now || now.running) continue;
      const t = now.tests[now.tests.length - 1];
      if (t) outcome = has(t.down_mbps) ? `Done. ${mbps(t.down_mbps)} down, ${mbps(t.up_mbps)} up.` : `The test gave no result. ${t.skipped}`;
      break;
    }
    setRunning(false);
    put(status, outcome);
    reload();
    history.reload();
  }

  async function reload() {
    try {
      speed = await ask("/api/internet-speed?hours=720");
    } catch {
      return; // the chart below says so
    }
    section.classList.toggle("off", !speed.enabled);
    if (!speed.enabled) return;
    const { tests, seconds, every_hours: every, wired_limit_mbps: limit } = speed;
    last = tests.filter((t) => has(t.down_mbps)).pop();
    put(values.down_mbps, last ? mbps(last.down_mbps) : "–");
    put(values.up_mbps, last ? mbps(last.up_mbps) : "–");
    put(values.ms, last && has(last.ms) ? ms(last.ms) : "–");
    const newest = tests[tests.length - 1];
    const what = newest && (newest.requested ? "The test" : "The scheduled test");
    put(note, newest && newest.skipped ? `${what} at ${when(newest.at)} gave no result. ${newest.skipped}` : "");
    // At 1 Gbit/s, a second is 125 MB.
    const most = `A test uses the whole line for ${seconds} s each way. At 1 Gbit/s that is about ${fmt.bytes(seconds * 125e6)} each way.`;
    const used = last && has(last.bytes) ? ` The last one used ${fmt.bytes(last.bytes)}` : "";
    const month = used && every ? `, which comes to about ${fmt.bytes((last.bytes * 720) / every)} in 30 days` : "";
    put(about, `${most}${used}${used ? `${month}.` : ""} It shows in the chart of the speed in use as well.`);
    put(cable, `The computer that Phoniquiti runs on measures this with Cloudflare's public speed test. Its own cable carries about ${
      mbps(limit)}, so a faster line shows as that.`);
    tick();
    if (speed.running && !running) follow();
  }

  /** The words that change by themselves. */
  function tick() {
    if (!speed || !speed.enabled || !live.state) return;
    const now = live.state.freshness.now;
    const ago = last && !live.stale ? `${fmt.duration(now - last.at)} ago, ` : "";
    put(measured, last ? `Measured ${ago}at ${when(last.at)}.` : "There is no result yet.");
    if (!has(speed.next_at)) put(next, "A test runs only when you start one.");
    else put(next, speed.next_at > now ? `Next one at ${when(speed.next_at)}.` : "The next one is due now.");
  }
  onState(tick);

  let limit = null; // the cable's, for the axis
  const history = historyPart({
    page: "internet",
    label: "The speed tests of the internet",
    empty: "There is no test in this time.",
    spanHead: "No result",
    dots: true,
    specs: [{
      title: "What the line carried", unit: "in Mbps", height: 230,
      series: [
        { field: "down", look: "one", label: "Download", words: mbps },
        { field: "up", look: "two", label: "Upload", words: mbps },
      ],
      // The limit only matters to a line that comes near it.
      range: (_, high) => [0, Math.max(10, high, high > limit / 2 ? limit : 0)], words: fmt.number,
    }],
    extra: [
      { field: "ms", label: "Time to an answer", words: ms, last: true },
      { field: "bytes", label: "Data used", words: fmt.bytes, last: true },
    ],
    async load(hours) {
      const { tests, every_hours: every, wired_limit_mbps: most } = await ask(`/api/internet-speed?hours=${hours}`);
      if (!tests.length) return null;
      limit = most;
      const to = Math.max(live.state ? live.state.freshness.now : Date.now() / 1000, tests[tests.length - 1].at + 60);
      const points = tests.map((t) => ({
        ts: t.at, down: single(t.down_mbps), up: single(t.up_mbps), ms: single(t.ms), bytes: single(t.bytes), note: t.skipped,
      }));
      // Tests by hand alone may be weeks apart, and a line would claim to know the time between.
      const joins = every * 3600 * 1.5;
      return { from: to - hours * 3600, to, step: 60, joins, points, limit: { value: most, text: `This computer's cable: ${mbps(most)}` } };
    },
  });
  body.append(history.element, about, cable);
  whileOn("internet", 60000, reload);
}
