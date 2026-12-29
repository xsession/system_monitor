"use strict";
// Sticks to start a PC from. They are made by the partition manager, with its checks and its progress.

let stImage = null;
const stKeep = {};

/** Choose an image on the PC. Gives its path, or null. */
function ptBrowse(heading) {
  return new Promise((done) => {
    const list = el("div", { class: "shelf" }), place = el("input", { type: "text", "aria-label": "Folder or file", spellcheck: "false" }), note = el("p", { class: "note", role: "status" });
    const row = (text, more, run) => el("button", { type: "button", onclick: run }, el("span", {}, text), el("span", {}, more));
    const open = async (path) => {
      try {
        const s = await api(`api/partitions/files?${new URLSearchParams({ path })}`), at = (n) => `${s.path === "/" ? "" : s.path}/${n}`;
        store.set("image-folder", place.value = s.path);
        note.textContent = s.images.length ? "" : "There is no image in this folder. Images end in .iso, .img, .raw or .wic, also packed.";
        list.replaceChildren(...(s.above ? [row("↑ One up", "", () => open(s.above))] : []), ...s.images.map(([n, size]) => row(n, format("data", size), () => end(at(n)))), ...s.folders.map((n) => row(`${n}/`, "", () => open(at(n)))));
      } catch (e) { note.textContent = e.message; if (path) list.childElementCount || open(""); }
    };
    let result = null;
    const end = (path) => { result = path; dialog.close(); };
    // A whole path of a file can be typed too.
    const form = el("form", { onsubmit: (e) => { e.preventDefault(); if (/\.\w+$/.test(place.value)) end(place.value.trim()); else open(place.value.trim()); } }, el("b", {}, heading), el("div", { class: "bar" }, place, el("button", {}, "Go")), list, note,
      el("div", { class: "bar" }, el("span", { class: "spacer" }), el("button", { type: "button", onclick: () => dialog.close() }, "Cancel")));
    const dialog = el("dialog", { class: "ask", "aria-label": heading }, form);
    place.style.flex = "1";
    dialog.addEventListener("close", () => { dialog.remove(); done(result); });
    document.body.append(dialog);
    dialog.showModal();
    open(store.get("image-folder", ""));
  });
}

async function loadStick() {
  ptState = await api("api/partitions");
  stRender();
  ptFollow();
}
const stTargets = () => [...ptState.drives.filter((d) => d.stick).map((d) => [d.path, `${d.path.slice(5)} · ${d.model} · ${ptSize(d.size)}`]), ...ptImages.map((p) => [p, `Image: ${p}`])];
/** Byte by byte, or its files? */
const stHow = () => (!stImage ? "" : stKeep.how && stKeep.how !== "auto" ? stKeep.how : stImage.hybrid || stImage.packed ? "image" : stImage.disc ? "files" : "");

function stRender() {
  const targets = stTargets(), how = stHow();
  if (!targets.some(([p]) => p === stKeep.path)) stKeep.path = targets[0]?.[0];
  const field = (text, input, about) => el("label", { class: "pt-field", title: about ?? null }, el("span", {}, text), input);
  const keep = (name, input) => { if (input.type === "checkbox") input.checked = stKeep[name] ?? ["verify"].includes(name); else input.value = stKeep[name] ?? ""; input.onchange = () => { stKeep[name] = input.type === "checkbox" ? input.checked : input.value; if (["how", "path"].includes(name)) stRender(); }; return input; };
  const choose = (name, options) => keep(name, el("select", {}, ...options.map(([v, t]) => el("option", { value: v }, t))));
  const tick = (name) => keep(name, el("input", { type: "checkbox" }));
  stKeep.how ??= "auto";
  const i = stImage, said = !i ? "Choose the image of a system first, such as the .iso of Ubuntu or Windows."
    : `${format("data", i.size)}${i.label ? `, “${i.label}”` : ""}${i.packed ? `, packed with ${i.packed}` : ""}. ${{ image: "It is written byte by byte, as its makers intend.", files: "Its files are copied onto a new file system, as for Windows. The PC must start with UEFI." }[how] ?? "Nothing in it tells that a PC can start from it."}`;
  $("st-form").replaceChildren(
    field("Stick", targets.length ? choose("path", targets) : el("span", { class: "muted" }, "None is plugged in. Drives inside of the PC and USB hard disks are never offered.")),
    el("div", { class: "pt-field" }, el("span", {}, "Image"), el("div", { class: "bar" }, el("input", { id: "st-image", readonly: "", value: i?.path ?? "", placeholder: "none chosen", "aria-label": "Image" }), el("button", { type: "button", onclick: stChoose }, "Choose…"))),
    el("p", { class: "note" }, said),
    ...(i ? [
      field("Way", choose("how", [["auto", "Automatic"], ["image", "Byte by byte"], ...(i.disc ? [["files", "Copy the files (UEFI)"]] : [])])),
      field("SHA-256 to compare", keep("sha256", el("input", { type: "text", spellcheck: "false", placeholder: "from the download page, optional" }))),
      field("Read back and compare", tick("verify"), "Finds broken sticks. Takes about as long as the writing"),
      field("Test all of the stick first", tick("probe"), "Fills it completely and reads it back. Finds sticks that hold less than they say. Takes long"),
      ...(how === "files" ? [field("Label", keep("label", el("input", { type: "text", maxlength: 11, placeholder: i.label ?? "" }))), el("h3", {}, "If it installs Windows"),
        field("Install without TPM, Secure Boot and 4 GB", tick("any_pc"), "For PCs that Windows 11 refuses. Microsoft does not support them"), field("Allow a local account", tick("local_account"), "Setup can go on without internet and a Microsoft account"), field("Answer no to sending data", tick("no_tracking"))] : []),
      el("div", { class: "bar" }, el("span", { class: "spacer" }), el("button", { type: "button", class: "danger", disabled: !how || !targets.length || ptBusy() || !ptState.may, title: ptState.may ? null : ptState.why, onclick: stMake }, "Make the stick…"))] : []));
}
const stChoose = act(async () => {
  const path = await ptBrowse("Choose an image");
  if (!path) return;
  stImage = await api("api/partitions/inspect", "POST", { path });
  [stKeep.how, stKeep.label, stKeep.sha256] = ["auto", "", ""];
  stRender();
});
const stMake = act(async () => {
  const boot = { do: "boot", image: stImage.path, how: stHow(), sha256: stKeep.sha256?.trim() || null, label: stKeep.label?.trim() || null, verify: stKeep.verify ?? true,
    windows: { any_pc: Boolean(stKeep.any_pc), local_account: Boolean(stKeep.local_account), no_tracking: Boolean(stKeep.no_tracking) } };
  const ops = [...(stKeep.probe ? [{ do: "probe" }] : []), boot], path = stKeep.path;
  const v = await api("api/partitions/preview", "POST", { path, ops });
  if (v.problem) throw new Error(`That is not possible: ${v.problem}.`);
  if (!await ptSure(v, path)) return;
  await api("api/partitions/apply", "POST", { path, stamp: v.stamp, ops });
  await loadStick();
});
menuFor("#stick-view", () => ({ heading: "Boot stick", items: [{ text: "Choose an image…", run: stChoose }, { text: "Look for sticks again", run: () => loadStick() }] }));
showDiskView(store.get("disks-view", "space"));
