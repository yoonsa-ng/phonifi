// The outage log and the list of events. LANE C.
import { ask, every, fmt } from "./core.js";

export function mountOutages(outages, events) {
  every(30000, async () => {
    try {
      const [o, e] = await Promise.all([ask("/api/outages?days=30"), ask("/api/events?limit=50")]);
      outages.body.textContent = fmt.plural(o.outages.length, "outage");
      events.body.textContent = fmt.plural(e.events.length, "event");
    } catch (error) {
      outages.body.textContent = events.body.textContent = error.message;
    }
  });
}
