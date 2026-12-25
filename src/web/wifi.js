// The air: how busy the channel of each radio is, and how much of that is the
// router itself.
import { arrange, chip, el, fmt, has, onState, put } from "./core.js";
import { askRouter, historyPart, NEEDS_SCRIPT } from "./chart.js";

const pct = (v) => `${Math.round(v)}%`;

/** What a busy channel feels like. */
function verdict(busy) {
  if (busy >= 75) return ["Crowded", "critical", "Everybody waits for a turn. Another channel may help."];
  if (busy >= 50) return ["Busy", "warning", "There is room, but large transfers slow each other down."];
  return ["Room to spare", "good", "The channel is free most of the time."];
}

function useOf(r) {
  const uses = [r.for_devices && "your devices", r.for_satellites && "the link to the satellites"].filter(Boolean);
  return uses.length ? `For ${uses.join(" and ")}` : "Not in use";
}

const where = (r) => (has(r.channel) ? `channel ${r.channel}` : r.chip);
const titleOf = (r) => `${r.band ? `${r.band} GHz` : "Wi-Fi"}${has(r.channel) ? `, channel ${r.channel}` : ""}`;

export function mountWifi(now, past) {
  const grid = el("div", "radios");
  const none = el("p", "soft", NEEDS_SCRIPT);
  const about = el("p", "soft hint",
    "A channel carries one sender at a time. The router's part is what it sent and received itself. The others are "
      + "neighbours, your own satellites if their channel overlaps, and anything else on that frequency, such as a "
      + "microwave oven.");
  now.body.append(none, grid, about);
  const cards = new Map();
  let charted = "";

  onState((state) => {
    const radios = state.router.radios.filter((r) => has(r.own_pct) || has(r.others_pct) || has(r.channel));
    const measured = measuredRadios(state);
    none.hidden = measured.length > 0;
    about.hidden = past.section.dataset.off = !measured.length;
    arrange(grid, radios.map((r) => {
      if (!cards.has(r.chip)) cards.set(r.chip, newCard());
      const card = cards.get(r.chip);
      card.fill(r);
      return card.element;
    }));
    // The charts stay as they are for as long as there are the same radios.
    const wanted = measured.map((r) => `${r.chip} ${titleOf(r)} ${useOf(r)}`).join("\n");
    if (!wanted || wanted === charted) return;
    charted = wanted;
    past.body.replaceChildren(airCharts(measured, { page: "wifi" }).element);
  });
}

function newCard() {
  const title = el("h3");
  const mark = el("span");
  const use = el("p", "soft");
  const busy = el("strong", "number");
  const words = el("p", "soft");
  const own = el("i", "own");
  const others = el("i", "others");
  const meter = el("div", "air", own, others);
  meter.setAttribute("role", "img");
  const mine = el("span");
  const theirs = el("span");
  const legend = el("div", "legend",
    el("span", "item", el("span", "key on-router"), mine), el("span", "item", el("span", "key on-other"), theirs));
  const networks = el("p", "soft");
  const element = el("section", "radio", el("div", "radio-top", title, mark), use, busy, meter, legend, words, networks);
  return {
    element,
    fill(r) {
      put(title, titleOf(r));
      put(use, `${useOf(r)}${has(r.client_count) && r.for_devices ? `, ${fmt.plural(r.client_count, "device")} now` : ""}`);
      const known = has(r.own_pct) && has(r.others_pct);
      for (const node of [busy, meter, legend, words, mark]) node.hidden = !known;
      if (known) {
        const all = Math.min(100, r.own_pct + r.others_pct);
        const [label, kind, text] = verdict(all);
        if (mark.textContent !== label) mark.replaceChildren(chip(label, kind));
        put(busy, `${pct(all)} in use`);
        own.style.width = pct(r.own_pct);
        others.style.width = pct(Math.min(100 - r.own_pct, r.others_pct));
        meter.setAttribute("aria-label", `${pct(r.own_pct)} the router, ${pct(r.others_pct)} others`);
        put(mine, `Router ${pct(r.own_pct)}`);
        put(theirs, `Others ${pct(r.others_pct)}`);
        put(words, text);
      }
      put(networks, !has(r.networks) ? "" : r.networks
        ? `${fmt.plural(r.networks, "other network")} heard on this channel.` : "No other network heard on this channel.");
      networks.hidden = !networks.textContent;
    },
  };
}

/** The radios that say how busy their channel is. */
export const measuredRadios = (state) => state.router.radios.filter((r) => has(r.own_pct) && has(r.others_pct));

/** A chart for each of these radios. `options` as in historyPart. */
export function airCharts(radios, options) {
  return historyPart({
    ...options,
    label: "How busy the channels were",
    empty: "Nothing is saved for this time yet.",
    specs: radios.map((r) => ({
      title: titleOf(r), unit: `in % of the time. ${useOf(r)}`, height: 190,
      series: [
        { field: `${r.chip} own`, look: "one", label: "Router", head: `${titleOf(r)}: router`, tip: `router, ${where(r)}`, words: pct },
        { field: `${r.chip} others`, look: "two", label: "Others", tip: `others, ${where(r)}`, words: pct },
      ],
      range: () => [0, 100], words: fmt.number,
    })),
    async load(hours) {
      const { from, to, air_step_s: step, air } = await askRouter(hours);
      const points = new Map();
      for (const { chip: name, points: list } of air) {
        for (const p of list) {
          if (!points.has(p.ts)) points.set(p.ts, { ts: p.ts });
          Object.assign(points.get(p.ts), { [`${name} own`]: p.own, [`${name} others`]: p.others });
        }
      }
      const all = [...points.values()].sort((a, b) => a.ts - b.ts);
      return all.length ? { from, to, step, points: all } : null;
    },
  });
}
