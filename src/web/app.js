// Puts the page together. Each panel lives in its own file and only knows
// core.js, so a broken one leaves the rest standing.
import { panel, start, startPages } from "./core.js";
import { mountHeader } from "./header.js";
import { mountTopology } from "./topology.js";
import { mountActive, mountAdvice } from "./active.js";
import { mountPeople } from "./people.js";
import { mountBlocked } from "./blocked.js";
import { mountBackhaul } from "./backhaul.js";
import { mountAbsent, mountClients } from "./clients.js";
import { mountDevice } from "./device.js";
import { mountInternet } from "./internet.js";
import { mountLineSpeed } from "./linespeed.js";
import { mountWifi } from "./wifi.js";
import { mountNeighbours } from "./neighbours.js";
import { mountRouter } from "./router.js";
import { mountTimeline } from "./timeline.js";
import { mountOutages } from "./outages.js";
import { mountActions } from "./controls.js";
import { mountExtras } from "./extras.js";
import { mountStatistics } from "./stats.js";
import { mountAlerts } from "./alerts.js";

function mount(what, ...args) {
  try {
    what(...args);
  } catch (e) {
    console.error(e);
  }
}

mount(mountHeader, document.getElementById("top"));
mount(mountTopology, panel("topology", "Network", { wide: true }));
const active = panel("active", "Most active devices");
mount(mountActive, active);
mount(mountAdvice, panel("advice", "Worth a look"), active.section);
mount(mountBackhaul, panel("backhaul", "Satellite link", { wide: true }));
const outages = panel("outages", "Outages");
const events = panel("events", "What happened");
mount(mountExtras, panel("extras", "Beside the network", { wide: true }));
mount(mountActions, panel("actions", "Actions", { wide: true }));

mount(mountClients, panel("clients", "Devices", { wide: true, page: "devices" }));
mount(mountBlocked, panel("blocked", "Blocked devices", { wide: true, page: "devices" }));
mount(mountPeople, panel("people", "People", { wide: true, page: "devices" }));
mount(mountAbsent, panel("absent", "Not connected now", { wide: true, page: "devices" }));
mount(mountDevice,
  panel("device", "Device", { page: "device" }),
  panel("device-past", "Its history", { wide: true, page: "device" }),
  panel("device-events", "What happened with it", { page: "device" }));
// Beside the facts, but its history needs to be there first.
document.getElementById("device").after(document.getElementById("device-events"));

mount(mountInternet,
  panel("internet-now", "Internet", { wide: true, page: "internet" }),
  panel("internet-time", "Response time", { wide: true, page: "internet" }),
  panel("internet-speed", "Traffic", { wide: true, page: "internet" }),
  panel("internet-log", "Outages of the internet", { wide: true, page: "internet" }));
// How fast it is belongs to how it is now.
const test = panel("internet-test", "Speed test", { wide: true, page: "internet" });
mount(mountLineSpeed, test);
document.getElementById("internet-now").after(test.section);
mount(mountWifi,
  panel("wifi-now", "How busy the air is", { wide: true, page: "wifi" }),
  panel("wifi-past", "How busy it was", { wide: true, page: "wifi" }));
const around = panel("neighbours", "Networks around you", { wide: true, page: "wifi" });
mount(mountNeighbours, around);
document.getElementById("wifi-now").after(around.section);
mount(mountRouter,
  panel("router-ports", "Ports", { wide: true, page: "router" }),
  panel("router-before", "What was on each port", { wide: true, page: "router" }),
  panel("router-now", "Router", { wide: true, page: "router" }),
  panel("router-heat", "Temperature", { wide: true, page: "router" }));
mount(mountStatistics,
  panel("stats-top", "Statistics", { wide: true, page: "statistics" }),
  panel("stats-internet", "Internet", { wide: true, page: "statistics" }),
  panel("stats-devices", "Devices", { wide: true, page: "statistics" }),
  panel("stats-air", "Use of each radio", { wide: true, page: "statistics" }));
mount(mountTimeline, panel("timeline", "Timeline", { wide: true, page: "timeline" }));
mount(mountOutages, outages,
  { panel: events, page: "overview", lines: 15 },
  { panel: panel("timeline-events", "What happened", { wide: true, page: "timeline" }), page: "timeline", lines: 40 });
mount(mountAlerts, panel("alerts", "Alerts", { wide: true, page: "alerts" }));
startPages(document.getElementById("pages"));
start();
