// The satellite's link: live numbers, history and speed test. LANE B.
import { fmt, onState } from "./core.js";

export function mountBackhaul({ body }) {
  onState((state) => {
    body.textContent = state.satellites.map((s) => `${s.name}: ${fmt.mbps(s.backhaul && s.backhaul.tx_mbps)}`).join(", ");
  });
}
