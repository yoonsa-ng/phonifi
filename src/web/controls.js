// The buttons that act on the network, and the list of what they did. LANE E.

/**
 * A button for one action, or null if it makes no sense for this target.
 * `kind`: "disconnect" with a client, "reboot_satellite" with a satellite,
 * "reboot_router" with null. It asks before it does anything. While the
 * action is turned off in the settings the button is there but disabled, and
 * says why.
 */
export function controlButton(_kind, _target) {
  return null;
}

export function mountActions({ section }) {
  section.hidden = true;
}
