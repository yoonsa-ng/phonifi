// The bar at the top. LANE D.
import { el, onState } from "./core.js";

export function mountHeader(top) {
  const version = el("span", "soft");
  top.append(el("h1", "", "Phoniquiti"), version);
  onState((state) => (version.textContent = state.version));
}
