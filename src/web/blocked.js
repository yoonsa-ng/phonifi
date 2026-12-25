// Everybody who is kept out, here or not, with a way back in.
import { arrange, chip, el, fmt, has, live, name, onState, placeOf, put } from "./core.js";
import { controlButton } from "./controls.js";

export function mountBlocked({ section, body }) {
  const list = el("ul", "blocked");
  body.append(
    el("p", "soft", "The router lets nothing through for these devices. They may still reach others on the same satellite."),
    list,
  );
  section.hidden = true;
  const rows = new Map();

  onState((state) => {
    const { blocked } = state.router;
    section.hidden = !blocked.length;
    for (const mac of rows.keys()) if (!blocked.some((b) => b.mac === mac)) rows.delete(mac);
    arrange(list, blocked.map((b) => {
      if (!rows.has(b.mac)) rows.set(b.mac, newRow(b));
      const row = rows.get(b.mac);
      row.fill(b);
      return row.element;
    }));
  });
}

function newRow({ mac, name: called }) {
  const link = el("a", "");
  link.href = `#/devices/${mac}`;
  const mark = el("span", "");
  const about = el("p", "soft");
  return {
    element: el("li", "", el("div", "", el("p", "", link, " ", mark), about), controlButton("block", { mac, name: called })),
    fill(b) {
      if (link.textContent !== b.name) link.replaceChildren(name(b.name));
      const kept = b.in_place === false ? "Not in place" : "";
      if (mark.textContent !== kept) mark.replaceChildren(kept && chip(kept, "warning"));
      const client = live.state.clients.find((c) => c.mac === b.mac);
      put(about, [
        b.name !== b.mac && b.mac,
        has(b.since) ? `Since ${fmt.dateTime(b.since)}` : "Not blocked by this Phoniquiti",
        client && b.in_place && `Still on ${client.satellite ? placeOf(client) : "the router"}`,
      ].filter(Boolean).join(" · "));
    },
  };
}
