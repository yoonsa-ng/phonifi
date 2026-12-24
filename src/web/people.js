// Whose the devices are. The owner says so; nothing is ever guessed. A person
// is a name on some devices, nothing more, so there is nothing else to save.
import {
  arrange, ask, button, el, fmt, live, name, onState, openDialog, post, put, refresh, svg, toast, whileOn,
} from "./core.js";
import { kindDrawing, kindLabel } from "./kinds.js";

const compare = new Intl.Collator([], { numeric: true, sensitivity: "base" }).compare;
const icon = (kind) => svg("svg", { class: "kind-icon", viewBox: "0 0 20 20", width: 18, height: 18, "aria-hidden": "true" },
  svg("path", { d: kindDrawing(kind) }));

/** Everybody of the last 30 days, with what is known now about those here. */
function everyone(known) {
  const all = new Map(known.map((d) => [d.mac, { ...d, here: false }]));
  for (const c of live.state ? live.state.clients : []) {
    all.set(c.mac, { mac: c.mac, name: c.name, kind: c.kind, owner: c.owner, here: true });
  }
  return [...all.values()].sort((a, b) => compare(a.name || a.mac, b.name || b.mac));
}

/** All names of people in use, for a list to pick from. */
export const peopleNow = () =>
  [...new Set((live.state ? live.state.clients : []).map((c) => c.owner).filter(Boolean))].sort(compare);

export function mountPeople({ tools, body }) {
  const note = el("p", "soft", "Loading…");
  const list = el("ul", "people");
  body.append(note, list);
  let known = null;

  const load = async () => {
    try {
      known = (await ask("/api/devices?days=30")).devices;
      draw();
    } catch (e) {
      put(note, e.message);
      note.hidden = false;
    }
  };
  tools.append(button("Add a person", () => edit(null), "quiet"));

  function draw() {
    if (!known || !live.state) return;
    const devices = everyone(known);
    const people = new Map();
    for (const d of devices) if (d.owner) people.set(d.owner, [...(people.get(d.owner) || []), d]);
    put(note, people.size ? "" : "Say whose a device is, and it can be found by its person here, in the table and on the map.");
    note.hidden = !note.textContent;
    const wanted = JSON.stringify([...people]);
    if (list.dataset.has === wanted) return;
    list.dataset.has = wanted;
    list.replaceChildren(...[...people].sort((a, b) => compare(a[0], b[0])).map(([person, theirs]) => {
      const here = theirs.filter((d) => d.here).length;
      const change = button("Change", () => edit(person), "quiet");
      change.setAttribute("aria-label", `Change ${person}`);
      const lines = theirs.map((d) => {
        const link = el("a", "", name(d.name || d.mac));
        link.href = `#/devices/${d.mac}`;
        return el("li", d.here ? "" : "away", icon(d.kind), link, el("span", "soft", d.here ? "" : "not here"));
      });
      return el("li", "person",
        el("div", "person-top", el("h3", "", name(person)), change),
        el("p", "soft", `${here} of ${fmt.plural(theirs.length, "device")} here`),
        el("ul", "", ...lines));
    }));
  }

  function edit(person) {
    const devices = everyone(known || []);
    const field = el("input");
    field.type = "text";
    field.maxLength = 64;
    field.autocomplete = "off";
    field.required = true;
    field.value = person || "";
    const boxes = devices.map((d) => {
      const box = el("input");
      box.type = "checkbox";
      box.checked = Boolean(person) && d.owner === person;
      const about = [kindLabel(d.kind), d.owner && d.owner !== person && `now ${d.owner}’s`].filter(Boolean).join(" · ");
      return { d, box, row: el("label", "check", box, icon(d.kind), el("span", "", name(d.name || d.mac), el("span", "soft", about))) };
    });
    const save = button("Save", () => form.requestSubmit());
    const none = button("Remove this person", () => submit(null, []), "quiet");
    const form = el("form", "person-form",
      el("label", "", "Name", field),
      el("fieldset", "", el("legend", "", "Devices"), ...boxes.map((b) => b.row)));
    const dialog = openDialog({
      title: person ? "Change a person" : "Add a person", body: form,
      buttons: person ? [none, save] : [save],
    });
    form.addEventListener("submit", (e) => {
      e.preventDefault();
      const chosen = boxes.filter((b) => b.box.checked).map((b) => b.d);
      const title = field.value.trim();
      if (!title) return field.focus();
      if (!chosen.length && !person) return toast("Choose at least one device.");
      submit(title, chosen);
    });
    field.focus();

    /** Only what changes is sent, one after the other. */
    async function submit(title, chosen) {
      if (save.disabled) return;
      save.disabled = none.disabled = true;
      const picked = new Set(chosen.map((d) => d.mac));
      const changes = devices.flatMap((d) => {
        if (picked.has(d.mac)) return d.owner === title ? [] : [[d.mac, title]];
        return person && d.owner === person ? [[d.mac, null]] : [];
      });
      try {
        for (const [mac, owner] of changes) await post(`/api/devices/${mac}/label`, { owner });
        dialog.close();
      } catch (e) {
        save.disabled = none.disabled = false;
        toast(`Not everything was saved. ${e.message}`, "critical");
      }
      await refresh();
      await load();
    }
  }

  whileOn("devices", 60000, load);
  onState(draw);
}
