// The router itself: its jacks as a picture, how it is doing, and how warm.
import { arrange, ask, chip, el, fmt, has, live, name, onState, put, svg, whileOn } from "./core.js";
import { askRouter, historyPart, lanes, NEEDS_SCRIPT, rangeButtons, single } from "./chart.js";
import { buttonsKnown, controlButton, onButtons, switchedOff, whyNoSwitch } from "./controls.js";

const degrees = (v) => `${Math.round(v)} °C`;
const mbps = (v) => `${fmt.rate(v)} Mbps`;

/** "2.5 Gbps", and how the jack is lit for it. */
function speedOf(link) {
  if (!link) return ["Nothing plugged in", "empty"];
  if (link >= 1000) return [`${link / 1000} Gbps`, link > 1000 ? "fast" : "full"];
  return [`${link} Mbps`, "slow"];
}

export function mountRouter(ports, before, now, heat) {
  mountPorts(ports);
  mountPortsBefore(before);

  const values = {};
  const list = el("dl", "tiles");
  for (const label of ["Running for", "Temperature", "Processor load", "Memory in use", "Download now", "Upload now"]) {
    values[label] = el("dd", "value");
    list.append(el("div", "tile", el("dt", "soft", label), values[label]));
  }
  now.body.append(list, el("div", "buttons", controlButton("lights", null), controlButton("reboot_router", null)));
  onState(({ router: r }) => {
    const show = (label, value, words) => put(values[label], has(value) ? words(value) : "–");
    show("Running for", r.uptime_s, fmt.duration);
    show("Temperature", r.temperature_c, degrees);
    show("Processor load", r.cpu_pct, (v) => `${Math.round(v)}%`);
    show("Memory in use", r.mem_pct, (v) => `${Math.round(v)}%`);
    show("Download now", r.down_mbps, mbps);
    show("Upload now", r.up_mbps, mbps);
  });

  heat.body.append(historyPart({
    page: "router",
    label: "The temperature of the router",
    empty: "Nothing is saved for this time yet.",
    specs: [{
      title: "Temperature", unit: "in °C, inside the router", height: 200,
      series: [{ field: "heat", look: "two", label: "Temperature", words: degrees }],
      range: (low, high) => [Math.min(low - 2, high - 8), high + 2], words: fmt.number,
    }],
    async load(hours) {
      const { from, to, step_s: step, points } = await askRouter(hours);
      const all = points.map((p) => ({ ts: p.ts, heat: single(p.temperature_c) }));
      return all.some((p) => p.heat) ? { from, to, step, points: all } : null;
    },
  }).element);
}

function mountPorts({ body }) {
  const units = el("div", "units");
  const none = el("p", "soft", NEEDS_SCRIPT);
  const lamps = [
    ["fast", "Faster than 1 Gbps"], ["full", "1 Gbps"], ["slow", "Slower: an old cable or an old device"], ["empty", "Empty"],
  ];
  const key = el("div", "legend", ...lamps.map(([look, text]) => el("span", "item", el("span", `lamp ${look}`), text)));
  const about = el("p", "soft hint", "A satellite reports only the ports that a device is on.");
  const switching = el("p", "soft hint");
  body.append(none, units, key, about, switching);
  const kept = new Map();

  const draw = (state) => {
    const { ports } = state.router;
    none.hidden = ports.length > 0;
    const plugged = (satellite, port) =>
      state.clients.filter((c) => c.link === "wired" && (c.satellite || null) === satellite && c.port === port);
    const all = ports.length ? [{
      key: "router", title: "Router",
      jacks: ports.map((p) => ({ ...p, own: !p.internet, devices: p.internet ? [] : plugged(null, p.port) })),
    }] : [];
    for (const s of state.satellites) {
      const cabled = state.clients.filter((c) => c.link === "wired" && c.satellite === s.mac && has(c.port));
      const used = [...new Set(cabled.map((c) => c.port))].sort((a, b) => a - b);
      if (!used.length) continue;
      all.push({
        key: s.mac, title: s.name,
        jacks: used.map((port) => {
          const devices = plugged(s.mac, port);
          return { port, internet: false, link_mbps: devices[0].tx_mbps ?? devices[0].rx_mbps, devices };
        }),
      });
    }
    key.hidden = !all.length;
    about.hidden = !all.some((u) => u.key !== "router");
    const why = whyNoSwitch("ports");
    put(switching, why && `Ports cannot be switched off from here. ${why}`);
    switching.hidden = !ports.length || !why || !buttonsKnown();
    arrange(units, all.map((u) => {
      if (!kept.has(u.key)) kept.set(u.key, newUnit());
      const unit = kept.get(u.key);
      unit.fill(u);
      return unit.element;
    }));
  };
  onState(draw);
  onButtons(() => live.state && draw(live.state));
}

const DAYS = [{ hours: 24, label: "24 hours" }, { hours: 72, label: "3 days" }, { hours: 168, label: "7 days" }];
/** Devices that take turns in one jack need colours of their own. */
const TURNS = ["on-router", "on-other", "on-satellite"];

/** One lane for each jack: which devices were on it, and when. */
function mountPortsBefore({ tools, body }) {
  const picture = lanes("Which devices were on each port");
  const note = el("p", "soft", "Loading…");
  let range = DAYS[0];
  let asked = 0;
  tools.append(rangeButtons(DAYS, (r) => {
    range = r;
    load();
  }));
  body.append(note, picture.element);
  picture.element.hidden = true;

  async function load() {
    const [mine, hours] = [++asked, range.hours];
    try {
      const t = await ask(`/api/timeline?hours=${hours}`);
      if (mine !== asked) return;
      const jacks = new Map();
      for (const d of t.devices) {
        for (const j of d.jacks) {
          const key = `${j.satellite || ""} ${j.port}`;
          if (!jacks.has(key)) jacks.set(key, { ...j, key, devices: new Map() });
          const { devices } = jacks.get(key);
          if (!devices.has(d.mac)) devices.set(d.mac, { name: d.name || d.mac, spans: [] });
          devices.get(d.mac).spans.push(j);
        }
      }
      const unit = (mac) => (mac ? (t.satellites.find((s) => s.mac === mac) || { name: "A satellite" }).name : "Router");
      const place = (mac) => (mac ? 1 + t.satellites.findIndex((s) => s.mac === mac) : 0);
      const rows = [...jacks.values()].sort((a, b) => place(a.satellite) - place(b.satellite) || a.port - b.port);
      picture.show(rows.length ? {
        from: t.from, to: t.to, hours,
        rows: rows.map((r, i) => {
          const devices = [...r.devices.values()];
          return {
            key: r.key, title: `${unit(r.satellite)} ${r.port}: ${devices.map((d) => d.name).join(", ")}`, gaps: t.unwatched.jacks, off: "Nothing on it",
            apart: i > 0 && rows[i - 1].satellite !== r.satellite,
            spans: devices.flatMap((d, n) => d.spans.map((s) => ({ ...s, text: d.name, look: TURNS[n % TURNS.length] }))),
          };
        }),
      } : null);
      put(note, rows.length ? "The number is that of the port. Point at a line to see who was on it, and when." : "Nothing is saved about the ports yet.");
    } catch (e) {
      if (mine === asked) put(note, `This could not be loaded. ${e.message}`);
    }
  }
  whileOn("router", 60000, load);
}

function newUnit() {
  const title = el("h3", "name");
  const row = el("ul", "jacks");
  const jacks = new Map();
  return {
    element: el("section", "unit", title, row),
    fill(u) {
      put(title, u.title);
      arrange(row, u.jacks.map((j) => {
        if (!jacks.has(j.port)) jacks.set(j.port, newJack());
        const jack = jacks.get(j.port);
        jack.fill(j);
        return jack.element;
      }));
    },
  };
}

/** A socket for a network cable: the opening with its notch, the contacts, and a lamp. */
function newJack() {
  const contacts = Array.from({ length: 8 }, (_, i) => `M${13 + i * 3.15} 11v6`).join("");
  const picture = svg("svg", { viewBox: "0 0 48 48", width: 56, height: 56, "aria-hidden": "true" },
    svg("rect", { class: "face", x: 1, y: 1, width: 46, height: 46, rx: 5 }),
    svg("path", { class: "hole", d: "M9 9h30v22h-5v4h-5v4H19v-4h-5v-4H9z" }),
    svg("path", { class: "contacts", d: contacts }),
    svg("path", { class: "plugged", d: "M12 19h24v9h-5v4h-5v4h-4v-4h-5v-4h-5z" }),
    svg("circle", { class: "lamp-light", cx: 7.5, cy: 41.5, r: 3 }));
  const label = el("p", "jack-name");
  const speed = el("p", "jack-speed");
  const who = el("div", "jack-who");
  const flow = el("p", "soft numbers");
  const texts = el("div", "", label, speed, who, flow);
  const element = el("li", "jack", picture, texts);
  let shown = "";
  let control = null;
  return {
    element,
    fill(j) {
      // Only the router's own can be switched, and not the one to the internet.
      const { off, wanted } = j.own ? switchedOff("ports", j) : {};
      const [text, look] = off ? ["Switched off", "empty"] : speedOf(j.link_mbps);
      element.className = `jack ${look}`;
      put(label, j.internet ? "Internet" : `Port ${j.port}`);
      const mark = look === "slow" || off;
      if (speed.textContent !== text || Boolean(speed.querySelector(".chip")) !== Boolean(mark)) {
        speed.replaceChildren(mark ? chip(text, "warning") : text);
      }
      // What is off can always be switched on again.
      const useful = j.own && (off || wanted || !whyNoSwitch("ports"));
      if (useful && !control) texts.append(control = controlButton("ports", { port: j.port }));
      if (!useful && control) control = control.remove() || null;
      const list = j.devices.map((c) => `${c.mac} ${c.name}`).join("\n");
      if (list !== shown) {
        shown = list;
        who.replaceChildren(...j.devices.map((c) => {
          const link = el("a", "", name(c.name));
          link.href = `#/devices/${c.mac}`;
          return link;
        }));
      }
      // From the port's side: "to" goes out through it. On the internet's
      // port that is the upload.
      const known = !off && j.link_mbps && has(j.to_mbps) && has(j.from_mbps) && !live.stale;
      // It breaks between the two, not inside them.
      const flowing = (mbps, way) => `${fmt.rate(mbps)} Mbps ${way}`.replaceAll(" ", "\u00a0");
      const [out, back] = j.internet ? ["up", "down"] : ["to it", "from it"];
      put(flow, known ? `${flowing(j.to_mbps, out)}, ${flowing(j.from_mbps, back)}` : "");
      flow.hidden = !known;
    },
  };
}
