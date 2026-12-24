// What a device can be: the word for it, and a drawing on 20 by 20 units.
// The keys are those of `Kind` in src/model.rs.

const BOX = "M5.5 3h9A2.5 2.5 0 0 1 17 5.5v9a2.5 2.5 0 0 1-2.5 2.5h-9A2.5 2.5 0 0 1 3 14.5v-9A2.5 2.5 0 0 1 5.5 3z";
const ROUND = "M10 2.5a7.5 7.5 0 1 0 0 15 7.5 7.5 0 0 0 0-15z";

const KINDS = {
  phone: ["Phone",
    "M7 2.5h6a1.5 1.5 0 0 1 1.5 1.5v12a1.5 1.5 0 0 1-1.5 1.5H7A1.5 1.5 0 0 1 5.5 16V4A1.5 1.5 0 0 1 7 2.5zM9 15h2"],
  tablet: ["Tablet",
    "M4.5 2.5h11A1.5 1.5 0 0 1 17 4v12a1.5 1.5 0 0 1-1.5 1.5h-11A1.5 1.5 0 0 1 3 16V4a1.5 1.5 0 0 1 1.5-1.5zM8.5 15h3"],
  watch: ["Watch",
    "M7 6h6a1.5 1.5 0 0 1 1.5 1.5v5A1.5 1.5 0 0 1 13 14H7a1.5 1.5 0 0 1-1.5-1.5v-5A1.5 1.5 0 0 1 7 6z"
      + "M7.2 6l.7-3.5h4.2l.7 3.5M7.2 14l.7 3.5h4.2l.7-3.5M10 8.3V10l1.2.9"],
  laptop: ["Laptop", "M4.5 4h11v8.5h-11zM1.5 15.5h17"],
  desktop: ["Desktop computer", "M6 2.5h8v15H6zM8.5 5.5h3M8.5 8h3M10 14h.1"],
  computer: ["Computer", "M2.5 3.5h15v10h-15zM10 13.5v3M6.5 16.5h7"],
  server: ["Server", "M3 2.5h14v4.4H3zM3 7.8h14v4.4H3zM3 13.1h14v4.4H3zM6 4.7h.1M6 10h.1M6 15.3h.1"],
  storage: ["Network storage",
    "M4 5c0-1.4 2.7-2.5 6-2.5S16 3.6 16 5s-2.7 2.5-6 2.5S4 6.4 4 5zM4 5v10c0 1.4 2.7 2.5 6 2.5s6-1.1 6-2.5V5"
      + "M4 10c0 1.4 2.7 2.5 6 2.5s6-1.1 6-2.5"],
  tv: ["TV", "M2 6h16v10.5H2zM6.5 2.5 10 6l3.5-3.5"],
  display: ["Smart display", "M2.5 3.5h15v10h-15zM6 13.5l-1.5 3.5h11L14 13.5"],
  speaker: ["Speaker", "M5 2.5h10v15H5zM10 5.7h.1M10 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6z"],
  streamer: ["Streaming box", "M2.5 4.5h15v11h-15zM8.5 7.3v5.4l4.3-2.7z"],
  console: ["Game console",
    "M6 5.5h8a4 4 0 0 1 4 4c0 3-1 5-2.5 5S13 12 12 12H8c-1 0-2 2.5-3.5 2.5S2 12.5 2 9.5a4 4 0 0 1 4-4z"
      + "M6.5 7.5v3M5 9h3M13.5 9h.1"],
  camera: ["Camera", "M2.5 5.5h10v9h-10zM12.5 9l5-2.7v7.4l-5-2.7"],
  doorbell: ["Doorbell",
    "M7 2.5h6A1.5 1.5 0 0 1 14.5 4v12a1.5 1.5 0 0 1-1.5 1.5H7A1.5 1.5 0 0 1 5.5 16V4A1.5 1.5 0 0 1 7 2.5z"
      + "M10 5.5h.1M10 9.5a2.2 2.2 0 1 0 0 4.4 2.2 2.2 0 0 0 0-4.4z"],
  printer: ["Printer", "M6 7V2.5h8V7M6 14H2.5V7h15v7H14M6 11.5h8v6H6z"],
  "3d_printer": ["3D printer", "M3 2.5h14v15H3zM3 6h14M8.7 6v2.5L10 10l1.3-1.5V6M6.5 17.5V13h7v4.5"],
  vacuum: ["Robot vacuum", `${ROUND}M2.9 7.5h14.2M10 10.2a1.8 1.8 0 1 0 0 3.6 1.8 1.8 0 0 0 0-3.6z`],
  light: ["Light",
    "M7.8 13.5c0-1-.3-1.6-.8-2.1a5 5 0 1 1 6 0c-.5.5-.8 1.1-.8 2.1zM8 15.5h4M9 17.5h2"],
  plug: ["Smart plug", `${BOX}M7.5 7v3.5M12.5 7v3.5M10 13.5h.1`],
  thermostat: ["Thermostat", `${ROUND}M10 10l2.8-2.8M6 13.8h.1M14 13.8h.1M10 5.2v.1`],
  appliance: ["Appliance", "M3.5 2.5h13v15h-13zM3.5 6h13M6 4.2h.1M10 8a3.6 3.6 0 1 0 0 7.2A3.6 3.6 0 0 0 10 8z"],
  hub: ["Smart home hub",
    "M10 8.2a1.8 1.8 0 1 0 0 3.6 1.8 1.8 0 0 0 0-3.6zM6 6a5.6 5.6 0 0 0 0 8M14 6a5.6 5.6 0 0 1 0 8"
      + "M3.5 3.5a9.2 9.2 0 0 0 0 13M16.5 3.5a9.2 9.2 0 0 1 0 13"],
  smart_home: ["Smart home device", "M2.5 9.5 10 3l7.5 6.5M4.7 8v9h10.6V8M10 14.5h.1M7.8 12.1a3.2 3.2 0 0 1 4.4 0"],
  network: ["Network device", "M3 11h14v5.5H3zM6 11V4M14 11V4M6 13.8h.1M9 13.8h.1"],
};

/** The word for a device's `kind`, or "". */
export const kindLabel = (kind) => (KINDS[kind] ? KINDS[kind][0] : "");

/** The drawing for it. A plain box if nobody knows what it is. */
export const kindDrawing = (kind) => (KINDS[kind] ? KINDS[kind][1] : `${BOX}M7 13h.1M10 13h3`);

/** All of them as [kind, word], in the order of the alphabet. */
export const allKinds = () =>
  Object.keys(KINDS).map((kind) => [kind, kindLabel(kind)]).sort((a, b) => a[1].localeCompare(b[1]));
