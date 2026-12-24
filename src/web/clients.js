// The devices: the table, and one device's details. LANE C.
import { el, facts, fmt, live, name, onState, openDialog, placeOf } from "./core.js";

/** A window with everything known about one connected device. */
export function openDevice(mac) {
  const c = live.state && live.state.clients.find((x) => x.mac === mac);
  if (!c) return;
  openDialog({ title: name(c.name), body: facts([["Connected to", placeOf(c)], ["Address", c.ip]]) });
}

export function mountClients({ body }) {
  const count = el("p");
  body.append(count);
  onState((state) => (count.textContent = fmt.plural(state.clients.length, "device")));
}
