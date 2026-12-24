// The network as a picture. LANE A.
import { fmt, onState } from "./core.js";

export function mountTopology({ body }) {
  onState((state) => (body.textContent = fmt.plural(state.satellites.length, "satellite")));
}
