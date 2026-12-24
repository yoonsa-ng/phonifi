// Puts the page together. Each panel lives in its own file and only knows
// core.js, so a broken one leaves the rest standing.
import { panel, start } from "./core.js";
import { mountHeader } from "./header.js";
import { mountTopology } from "./topology.js";
import { mountBackhaul } from "./backhaul.js";
import { mountClients } from "./clients.js";
import { mountOutages } from "./outages.js";
import { mountActions } from "./controls.js";
import { mountExtras } from "./extras.js";

function mount(what, ...args) {
  try {
    what(...args);
  } catch (e) {
    console.error(e);
  }
}

mount(mountHeader, document.getElementById("top"));
mount(mountTopology, panel("topology", "Network", { wide: true }));
mount(mountBackhaul, panel("backhaul", "Satellite link", { wide: true }));
mount(mountOutages, panel("outages", "Outages"), panel("events", "What happened"));
mount(mountClients, panel("clients", "Devices", { wide: true }));
mount(mountExtras, panel("extras", "Beside the network", { wide: true }));
mount(mountActions, panel("actions", "Actions", { wide: true }));
start();
