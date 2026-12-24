// Beside the network: the computer Phoniquiti runs on, and a 3D printer. The
// panel stays away unless the settings name one of them.
import { ask, chip, el, every, facts, fmt, has, name } from "./core.js";

const PRINTER = {
  standby: ["Ready", ""],
  ready: ["Ready", ""],
  printing: ["Printing", "good"],
  paused: ["Paused", "warning"],
  complete: ["Finished", "good"],
  cancelled: ["Cancelled", ""],
  error: ["Error", "critical"],
};

const percent = (n) => (has(n) ? `${Math.round(n)}%` : "");
const gigabytes = (n) => `${fmt.number(Math.round(n / 1e9))} GB`;

/** The worst thing about the computer. A Raspberry Pi slows itself down at 80 °C. */
function verdict({ temperature_c: heat, disk_free_bytes: free, disk_total_bytes: total }) {
  const left = has(free) && total ? free / total : 1;
  if (heat >= 80) return ["Too hot", "critical"];
  if (left < 0.03) return ["Disk almost full", "critical"];
  if (left < 0.1) return ["Little disk space", "warning"];
  if (heat >= 70) return ["Warm", "warning"];
  return ["Fine", "good"];
}

function computer(host) {
  const disk = has(host.disk_free_bytes) && has(host.disk_total_bytes);
  return el("div", "extra",
    el("h3", "", "Phoniquiti's computer ", chip(...verdict(host))),
    facts([
      ["Temperature", has(host.temperature_c) ? `${Math.round(host.temperature_c)} °C` : ""],
      ["Memory in use", percent(host.memory_pct)],
      ["Disk space left", disk ? `${gigabytes(host.disk_free_bytes)} of ${gigabytes(host.disk_total_bytes)}` : ""],
    ]));
}

function printer(p) {
  const heading = (...mark) => el("h3", "", "Printer ", chip(...mark));
  if (!p.answers) return el("div", "extra", heading("No answer"), el("p", "soft", "It is off, or not on the network."));
  const busy = p.state === "printing" || p.state === "paused";
  const bar = el("progress", "");
  bar.max = 100;
  bar.value = p.progress_pct || 0;
  bar.setAttribute("aria-label", "Print progress");
  return el("div", "extra",
    heading(...(PRINTER[p.state] || [p.state, ""])),
    busy && has(p.progress_pct) && bar,
    facts([
      ["Done", busy ? percent(p.progress_pct) : ""],
      ["Time left", busy && has(p.remaining_s) ? `about ${fmt.duration(p.remaining_s)}` : ""],
      ["File", p.file && name(p.file)],
    ]));
}

export function mountExtras({ section, body }) {
  section.hidden = true;
  every(30000, async () => {
    let seen;
    try {
      seen = await ask("/api/extras");
    } catch {
      seen = {}; // Old numbers would look live. The alert at the top says why.
    }
    const parts = [seen.host && computer(seen.host), seen.printer && printer(seen.printer)].filter(Boolean);
    body.replaceChildren(...parts);
    section.hidden = !parts.length;
  });
}
