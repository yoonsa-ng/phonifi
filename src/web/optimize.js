// "Optimize channels": what the last scan says about the router's channels, and
// a button to move it there. Nothing changes before somebody presses Apply, and
// nothing here ever presses it by itself.
import { ask, button, el, fmt, has, openDialog, post, toast } from "./core.js";
import { minus } from "./chart.js";
import { follow, known, track, whyNoChannels } from "./controls.js";

const moves = (b) => has(b.present) && b.best !== b.present;

/** "2.4 GHz: 6 → 11 · 5 GHz: stay on 48" */
function headline(bands) {
  return bands.map((b) => {
    const what = moves(b) ? `${b.present} → ${b.best}` : has(b.present) ? `stay on ${b.present}` : `${b.best} is the quietest`;
    return `${b.band} GHz: ${what}`;
  }).join(" · ");
}

/** What it costs, which somebody has to know before pressing. */
function warnings(changes) {
  const which = changes.length > 1 ? "Wi-Fi" : `${changes[0].band} GHz Wi-Fi`;
  return [
    el("p", "warn", `Every device on the router’s ${which} drops out and rejoins once. That usually takes a few seconds, and `
      + "if you are using one of them, this page pauses too."),
    changes.some((b) => b.radar) && el("p", "warn", "On those 5 GHz channels the router first has to listen for radar, so 5 GHz is off "
      + "for about a minute. If it hears radar there, now or later, it leaves for another channel by itself."),
    el("p", "soft", "The satellites and their link stay as they are. After a restart the router chooses its channels again, "
      + "and PhoniFi does not change them back by itself."),
  ];
}

/** Every place that was compared. */
function comparison(bands) {
  const heads = ["Channel", "Other networks", "Loudest", "Your satellites", "Score"].map((text) => el("th", "", text));
  heads.forEach((th) => (th.scope = "col"));
  const rows = bands.flatMap((b) => b.places.map((p) => {
    const where = el("th", "", `${b.band} GHz: ${p.first === p.last ? p.channel : `${p.first} to ${p.last}`}`);
    where.scope = "row";
    const here = has(b.present) && b.present >= p.first && b.present <= p.last;
    if (here) where.append(el("span", "soft", " now"));
    const cells = [p.networks, has(p.loudest_dbm) ? `${minus(p.loudest_dbm)} dBm` : "–", p.satellites || "–", p.score.toFixed(2)];
    return el("tr", "", where, ...cells.map((text) => el("td", "", String(text))));
  }));
  const box = el("div", "scroll", el("table", "numbers", el("thead", "", el("tr", "", ...heads)), el("tbody", "", ...rows)));
  return el("details", "as-table", el("summary", "", "How they compare"), box,
    el("p", "soft", "A lower score is quieter. A network counts for more the louder it is and the more of the channel it covers. "
      + "PhoniFi proposes a change only if the score drops by a third or so."));
}

/** Asks for the proposal and shows it. `at` says when, in words. */
export async function openPlan(at) {
  const plan = await ask("/api/neighbours/plan");
  if (!plan.bands.length) throw new Error("The last scan says nothing about the router’s channels. Scan again first.");
  const changes = plan.bands.filter(moves);

  const problem = el("p", "problem");
  problem.setAttribute("role", "alert");
  const reason = el("p", "soft");
  reason.id = "plan-reason";
  const body = el("div", "confirm plan",
    el("p", "headline numbers", headline(plan.bands)),
    ...plan.bands.map((b) => el("p", "", b.text)),
    comparison(plan.bands),
    ...(changes.length ? warnings(changes) : []),
    changes.length > 0 && known && !known.tested.channels && el("p", "untested", "This has not been tried on a real router yet."),
    el("p", "soft", `From the scan at ${at(plan.at)}.${changes.length ? " Nothing changes until you press Apply." : ""}`),
    reason, problem);

  let pressed = false;
  const cancel = button(changes.length ? "Cancel" : "Close", () => dialog.close(), "quiet");
  const apply = button("Apply", async () => {
    if (pressed || apply.getAttribute("aria-disabled") === "true") return;
    pressed = true;
    apply.setAttribute("aria-disabled", "true");
    apply.textContent = "Sending";
    try {
      const says = changes.map((b) => ({ band: b.band, from: b.present, to: b.best }));
      const { ids } = await post("/api/actions/channels", { confirm: true, changes: says });
      track(ids);
      toast(`Asking the router: ${headline(changes)}.`);
      dialog.close();
    } catch (e) {
      // Without an answer nobody knows whether it was sent.
      const text = e.message + (e.silent ? " The request may have been sent. The list of actions will show it." : "");
      if (!dialog.element.open) toast(text, "critical");
      problem.textContent = text;
      cancel.textContent = "Close";
      cancel.focus();
      apply.remove();
      reason.remove();
    }
  });
  apply.setAttribute("aria-describedby", reason.id);
  const dialog = openDialog({ title: "Optimize channels", body, buttons: [cancel, apply] });
  cancel.focus();
  follow(reason, () => {
    if (pressed) return;
    const text = [!changes.length && "There is nothing to change right now.", whyNoChannels()].filter(Boolean).join(" ");
    apply.setAttribute("aria-disabled", String(Boolean(text)));
    if (reason.textContent !== text) reason.textContent = text;
    reason.hidden = !text;
  });
}
