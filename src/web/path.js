// The way from one device to the internet: every stop, and how good the link
// between two of them is.
import { arrange, el, FAULTS, fmt, has, live, name, signal, STATES, svg } from "./core.js";
import { kindDrawing } from "./kinds.js";

const ROUTER = "M2.5 11.5h15v5h-15zM5.5 14h.1M8.5 14h.1M6 11.5V4M14 11.5V4";
const SATELLITE = "M6 9.5h8v7.5H6zM10 14h.1M6.6 6.6a4.8 4.8 0 0 1 6.8 0M4.3 4.3a8 8 0 0 1 11.4 0";
const INTERNET = "M10 2.2a7.8 7.8 0 1 0 0 15.6 7.8 7.8 0 0 0 0-15.6zM2.2 10h15.6M10 2.2c4.6 4.6 4.6 11 0 15.6M10 2.2c-4.6 4.6-4.6 11 0 15.6";

const icon = (d) => svg("svg", { class: "stop-icon", viewBox: "0 0 20 20", width: 26, height: 26, "aria-hidden": "true" },
  svg("path", { d }));

/** "2.5 Gbps", "100 Mbps" */
const speed = (mbps) => (mbps >= 1000 ? `${mbps / 1000} Gbps` : `${mbps} Mbps`);

/** The first link: a cable or the air. `look` is good, warning or critical. */
function firstLink(c) {
  if (c.link === "wired") {
    const rate = c.tx_mbps ?? c.rx_mbps;
    return { look: "good", text: ["Cable", has(rate) && speed(rate), has(c.port) && `port ${c.port}`] };
  }
  const heard = signal(c);
  const weak = heard && heard.level <= 1;
  return {
    look: weak ? "warning" : "good", wifi: true,
    text: [c.band ? `${c.band} GHz` : "Wi-Fi", heard && heard.text.replace("-", "−"), weak && "weak signal"],
  };
}

/** The satellite's own link to the router. */
function satelliteLink(s) {
  if (["hung", "down"].includes(s.state)) return { look: "critical", text: [STATES[s.state].text] };
  const b = s.backhaul;
  const slow = b && has(b.tx_mbps) && has(b.ceiling_mbps) && b.tx_mbps < b.ceiling_mbps / 2;
  return {
    look: slow || s.state !== "up" ? "warning" : "good",
    text: [b && has(b.tx_mbps) ? fmt.mbps(b.tx_mbps) : "", has(s.ping_ms) && `${s.ping_ms.toFixed(1)} ms`,
      slow ? "slower than it could be" : s.state !== "up" && STATES[s.state].label],
  };
}

function internetLink(state) {
  const i = state.internet;
  const works = i ? i.answers : state.router.internet;
  if (!has(works)) return { look: "unknown", text: ["Not known"] };
  if (!works) return { look: "critical", text: [i ? FAULTS[i.fault].label : "No internet"] };
  return { look: "good", text: ["Works", i && has(i.ms) && `${Math.round(i.ms)} ms`] };
}

function stop(drawing, title, href) {
  const words = href ? el("a", "stop-name", name(title)) : el("span", "stop-name", name(title));
  if (href) words.href = href;
  return el("li", "stop", icon(drawing), words);
}

function link({ look, text, wifi }) {
  const words = text.filter(Boolean);
  return el("li", `hop ${look}${wifi ? " wireless" : ""}`, el("span", "hop-line"),
    el("span", "hop-words numbers", ...words.map((w) => el("span", "", w))));
}

export function newPath() {
  const element = el("ol", "path");
  element.setAttribute("aria-label", "Its way to the internet");
  let shown = "";
  return {
    element,
    /** `c` is a connected device, or null. */
    show(c) {
      element.hidden = !c;
      if (!c) return;
      const { state } = live;
      const s = c.satellite && state.satellites.find((x) => x.mac === c.satellite);
      const stops = [stop(kindDrawing(c.kind), c.name), link(firstLink(c))];
      if (s) stops.push(stop(SATELLITE, s.name), link(satelliteLink(s)));
      stops.push(stop(ROUTER, "Router", "#/router"), link(internetLink(state)), stop(INTERNET, "Internet", "#/internet"));
      // What did not change stays, so that a link keeps the focus.
      const now = `${c.mac} ${c.kind}|${stops.map((x) => x.className + x.textContent).join("|")}`;
      if (now === shown) return;
      shown = now;
      arrange(element, stops);
    },
  };
}
