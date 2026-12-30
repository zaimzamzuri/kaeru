"use strict";
const $ = (id) => document.getElementById(id);
const ICONS = {
  folder: "M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z", clock: "M12 21a9 9 0 1 0-9-9M3 5v5h5M12 7v5l3 2", file: "M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8zM14 3v5h5",
  image: "M5 4h14a1 1 0 0 1 1 1v14a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1zM4 16l4.5-4.5L16 19M14 14l2-2 4 4M15 8.5h.01", film: "M4 5h16v14H4zM10 9l5 3-5 3z", music: "M9 18V6l11-2v12M9 18a3 3 0 1 1-6 0 3 3 0 0 1 6 0zM20 16a3 3 0 1 1-6 0 3 3 0 0 1 6 0z",
  right: "m9 6 6 6-6 6", left: "m15 6-6 6 6 6", check: "m5 12 5 5 9-10", down: "M12 4v11m-5-5 5 5 5-5M5 20h14", up: "M12 20V8m-5 5 5-5 5 5M5 4h14", plus: "M12 8v8m-4-4h8M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z",
  pen: "m4 20 1-5L16 4l4 4L9 19zM14 6l4 4", move: "M5 12h13m-5-5 5 5-5 5", copy: "M9 9h11v11H9zM5 15H4V4h11v1", bin: "M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13M10 11v5m4-5v5", close: "M6 6l12 12M18 6 6 18", pause: "M8 5v14M16 5v14", play: "m7 5 11 7-11 7z", out: "M14 4h5v16h-5M4 12h11m-4-4 4 4-4 4",
};
const NS = "http://www.w3.org/2000/svg";
function icon(name) {
  const svg = document.createElementNS(NS, "svg"), path = document.createElementNS(NS, "path");
  svg.setAttribute("viewBox", "0 0 24 24"); svg.setAttribute("aria-hidden", "true"); path.setAttribute("d", ICONS[name]); svg.append(path);
  return svg;
}
/** Everything from the computer goes in as text and never as HTML, so a file cannot be named in a way that does something. */
function el(tag, props = {}, ...inside) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(props)) {
    if (v === undefined || v === false || v === null) continue;
    if (k.startsWith("on")) e.addEventListener(k.slice(2), v); else if (k in e && k !== "form") e[k] = v; else e.setAttribute(k, v === true ? "" : v);
  }
  e.append(...inside.flat().filter((x) => x !== null && x !== undefined && x !== false));
  return e;
}
const button = (name, text, onclick, more = {}) => el("button", { type: "button", onclick, ...more }, name && icon(name), text);

const RANK = { look: 0, add: 1, change: 2 };
const now = { state: null, share: null, path: "", entries: [], more: false, chosen: new Set(), sort: localStorage.getItem("sort") || "name", find: "", run: 0 };
const may = (what) => now.share && RANK[now.share.may] >= RANK[what];

function size(n) {
  if (n < 1000) return n === 1 ? "1 byte" : `${n} bytes`;
  const units = ["KB", "MB", "GB", "TB"]; let i = -1;
  do { n /= 1000; i++; } while (n >= 999.5 && i < 3);
  return `${n < 10 ? n.toFixed(1) : Math.round(n)} ${units[i]}`;
}
const day = new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeStyle: "short" });
/** The dates of a backup, before one of them is opened. */
const dates = () => now.share?.backup && !now.path;
const joined = (folder, name) => [folder, name].filter(Boolean).join("/");
const query = (all) => new URLSearchParams(all).toString();
const kind = (name) => {
  const e = name.includes(".") ? name.split(".").pop().toLowerCase() : "";
  if (/^(jpe?g|png|gif|webp|avif|heic|bmp)$/.test(e)) return "image";
  if (/^(mp4|m4v|mov|webm)$/.test(e)) return "film";
  if (/^(mp3|m4a|aac|wav|ogg|oga|opus|flac)$/.test(e)) return "music";
  if (/^(txt|md|log|csv|json|ini|srt|ya?ml|toml)$/.test(e)) return "text";
  return e === "pdf" ? "pdf" : "file";
};

class Wrong extends Error { constructor(code, said) { super(said.error || "Something went wrong."); this.code = code; this.said = said; } }
async function ask(path, what, body) {
  let answer;
  try {
    answer = await fetch(path, what === undefined && body === undefined ? {} : { method: "POST", body: body ?? JSON.stringify(what) });
  } catch { throw new Wrong(0, { error: "The computer does not answer. Is it on, and is this device in the same network?" }); }
  const said = await answer.json().catch(() => ({}));
  if (answer.status === 401 && path !== "/api/enter") { now.state = null; showEnter(); }
  if (!answer.ok) throw new Wrong(answer.status, said ?? {});
  return said;
}
let quiet;
function say(text) { clearTimeout(quiet); $("says").replaceChildren(el("p", {}, text)); quiet = setTimeout(() => $("says").replaceChildren(), 4500); }
async function attempt(work) { try { await work(); return true; } catch (e) { if (e.code !== 401) say(e.message); return false; } }

// Coming in

const CODE = /^#?([a-z0-9]{4}-?[a-z0-9]{4}-?[a-z0-9]{4})$/i;
function device() {
  const a = navigator.userAgent;
  const what = /iPhone/.test(a) ? "iPhone" : /iPad/.test(a) || (/Macintosh/.test(a) && navigator.maxTouchPoints > 1) ? "iPad" : /Android/.test(a) ? (/Mobile/.test(a) ? "Android phone" : "Android tablet") : /Windows/.test(a) ? "Windows computer" : /Macintosh/.test(a) ? "Mac" : /Linux/.test(a) ? "Linux computer" : "Device";
  const by = /Edg/.test(a) ? "Edge" : /SamsungBrowser/.test(a) ? "Samsung Internet" : /Firefox|FxiOS/.test(a) ? "Firefox" : /Chrome|CriOS/.test(a) ? "Chrome" : /Safari/.test(a) ? "Safari" : "";
  return by ? `${what}, ${by}` : what;
}
function showEnter(wrong = "") {
  $("top").replaceChildren(); $("bar").hidden = true;
  const code = el("input", { type: "text", className: "code", id: "code", autocomplete: "one-time-code", autocapitalize: "characters", spellcheck: false, maxLength: 20, placeholder: "K7QF-2M9X-TR4H", required: true });
  const name = el("input", { type: "text", id: "name", value: device(), maxLength: 60 });
  const form = el("form", { onsubmit: (e) => { e.preventDefault(); enter(code.value, name.value); } },
    el("label", { htmlFor: "code" }, "Code"), code, el("label", { htmlFor: "name" }, "Name of this device"), name, el("button", { className: "main" }, "Come in"));
  $("view").replaceChildren(el("div", { className: "enter" }, el("img", { src: "/frog.svg", alt: "" }), el("h1", {}, "Kaeru"), el("p", { className: "soft" }, "Open Phone in Kaeru on your computer and choose “Let a device in”. Point your camera at the picture there, or type the code."), wrong && el("p", { className: "wrong", role: "alert" }, wrong), form));
}
async function enter(code, name) {
  history.replaceState(null, "", "/");
  try { await ask("/api/enter", { code, name: name || device() }); await begin(); } catch (e) { showEnter(e.message); }
}
async function begin() {
  const code = CODE.exec(location.hash);
  if (code) return enter(code[1]);
  try { now.state = await ask("/api/state"); } catch (e) { if (e.code !== 401) showEnter(e.message); return; }
  await go(true);
}

// Where one is: `#/3/Photos/2026`, so that the back button of the phone works

function where() {
  const [, share, ...path] = location.hash.split("/");
  let told; try { told = path.map(decodeURIComponent).join("/"); } catch { told = ""; }
  return { share: now.state?.shared.find((s) => String(s.id) === share) ?? null, path: told };
}
function to(share, path = "") { location.hash = share ? `/${share.id}${path && "/"}${path.split("/").map(encodeURIComponent).join("/")}` : "/"; }
async function go() {
  if (!now.state) return;
  const { share, path } = where();
  Object.assign(now, { share, path, find: "", entries: [], chosen: new Set() });
  if (!share) {
    // Drawn again only when something is different: otherwise a tap in that moment would be lost.
    attempt(async () => { const before = JSON.stringify(now.state); now.state = await ask("/api/state"); if (!now.share && JSON.stringify(now.state) !== before) home(); });
    return home();
  }
  await load();
  scrollTo(0, 0);
}
async function load() {
  const run = ++now.run, { share, path, find } = now;
  head();
  const late = setTimeout(() => run === now.run && $("view").replaceChildren(el("p", { className: "empty" }, "Looking…")), 300);
  try {
    const said = await ask(`/api/list?${query(find ? { share: share.id, path, find } : { share: share.id, path })}`);
    if (run !== now.run) return;
    now.entries = said.entries; now.more = said.more; now.chosen.clear();
    list();
  } catch (e) {
    if (run === now.run && e.code !== 401) $("view").replaceChildren(el("div", { className: "empty" }, el("p", {}, e.message), button(null, "Try again", load)));
  } finally { clearTimeout(late); }
}

function name() {
  return el("div", { className: "name" }, el("img", { src: "/frog.svg", alt: "" }), el("b", {}, now.state.computer), button("out", "", leave, { className: "bare", "aria-label": "Leave: this device is not let in any more", title: "Leave" }));
}
function home() {
  $("top").replaceChildren(name()); $("bar").hidden = true;
  const all = now.state.shared;
  const says = (s) => (s.backup ? "Backup, to look at and fetch" : { look: "To look at and fetch", add: "You can also bring files", change: "You can change everything" }[s.may]);
  $("view").replaceChildren(all.length ? el("ul", { className: "shares" }, all.map((s) => el("li", {}, el("button", { type: "button", onclick: () => to(s) }, icon(s.backup ? "clock" : "folder"), el("span", {}, el("b", {}, s.name), el("small", {}, says(s))))))) : el("div", { className: "empty" }, el("img", { src: "/frog.svg", alt: "" }), el("p", {}, "No folder is shared yet. Choose one in Kaeru on the computer.")));
}
function head() {
  const parts = now.path ? now.path.split("/") : [];
  const way = el("nav", { className: "way", "aria-label": "Where you are" }, button(null, "Start", () => to(null)), icon("right"), button(null, now.share.name, () => to(now.share)),
    parts.flatMap((p, i) => [icon("right"), button(null, p, () => to(now.share, parts.slice(0, i + 1).join("/")))]));
  let wait;
  const search = el("input", { type: "search", className: "search", placeholder: "Find in here", "aria-label": "Find in here", value: now.find, oninput: () => { clearTimeout(wait); wait = setTimeout(() => { now.find = search.value.trim(); load2(); }, 350); } });
  const sort = el("select", { "aria-label": "Order", onchange: () => { now.sort = sort.value; localStorage.setItem("sort", now.sort); list(); } }, [["name", "Name"], ["new", "Newest"], ["large", "Largest"]].map(([v, t]) => el("option", { value: v, selected: now.sort === v }, t)));
  $("top").replaceChildren(name(), way, ...(dates() ? [] : [el("div", { className: "tools" }, search, sort)]));
  way.scrollLeft = way.scrollWidth;
}
/** The field in which somebody is typing stays as it is. */
async function load2() { const keep = $("top"), before = [...keep.children]; const done = load(); keep.replaceChildren(...before); before.at(-1).querySelector("input").focus(); await done; }

const byName = new Intl.Collator(undefined, { numeric: true, sensitivity: "base" });
function ordered() {
  if (dates()) return [...now.entries].sort((a, b) => b.modified - a.modified);
  const by = { name: () => 0, new: (a, b) => b.modified - a.modified, large: (a, b) => b.size - a.size }[now.sort];
  return [...now.entries].sort((a, b) => b.folder - a.folder || by(a, b) || byName.compare(a.name, b.name));
}
const pathOf = (e) => joined(joined(now.path, e.within || ""), e.name);
function list() {
  const all = ordered();
  const rows = all.map((e) => {
    const path = pathOf(e);
    const row = el("li", {});
    const k = kind(e.name);
    const open = el("button", { type: "button", className: "open", "data-folder": e.folder, onclick: () => (now.chosen.size ? pick() : e.folder ? to(now.share, path) : view(e, all)) },
      icon(dates() ? "clock" : e.folder ? "folder" : { image: "image", film: "film", music: "music" }[k] || "file"),
      el("span", {}, el("b", {}, dates() ? day.format(e.modified) : e.name), el("small", {}, [e.within, e.note, e.folder && !e.size ? "" : size(e.size), e.modified > 0 && !dates() ? day.format(e.modified) : "", e.online ? "only online" : ""].filter(Boolean).join(" · "))));
    const box = el("button", { type: "button", className: "pick", "aria-pressed": "false", "aria-label": `Choose ${e.name}`, onclick: pick }, el("i", {}, icon("check")));
    function pick() {
      const on = !now.chosen.has(path);
      if (on) now.chosen.add(path); else now.chosen.delete(path);
      box.setAttribute("aria-pressed", on); row.toggleAttribute("data-on", on); bar();
    }
    row.append(open, box);
    return row;
  });
  const none = now.find ? "Nothing has this name." : dates() ? "There is no backup yet." : "Nothing is in here.";
  $("view").replaceChildren(rows.length ? el("ul", { className: "files" }, rows) : el("div", { className: "empty" }, el("img", { src: "/frog.svg", alt: "" }), el("p", {}, none)), now.more ? el("p", { className: "soft" }, "There are more than are shown here. Find the one you need by its name.") : "");
  bar();
}

function bar() {
  const n = now.chosen.size, all = [...now.chosen], one = n === 1 ? now.entries.find((e) => pathOf(e) === all[0]) : null, b = $("bar");
  const change = may("change") && !now.share.backup;
  if (n) {
    b.replaceChildren(button("down", one && !one.folder ? "Save" : "Save ZIP", () => save(all, one)), ...(change ? [one && button("pen", "Rename", () => rename(one)), button("move", "Move", () => place("move", all)), now.state.copies && button("copy", "Copy", () => place("copy", all)), button("bin", "Remove", () => remove(all), { className: "bad" })].filter(Boolean) : []), button("close", `${n} chosen`, list2));
  } else if (may("add") && !now.share.backup && !now.find) {
    const input = el("input", { type: "file", multiple: true, hidden: true, onchange: () => { bring([...input.files].map((file) => ({ file, within: "" }))); input.value = ""; } });
    b.replaceChildren(input, button("up", "Bring files", () => input.click(), { className: "main" }), button("plus", "New folder", folder));
  } else b.replaceChildren();
  b.hidden = !b.children.length;
}
function list2() { now.chosen.clear(); list(); }

function save(all, one) {
  const from = one && !one.folder ? `/file?${query({ share: now.share.id, path: all[0] })}` : `/pack?${query([["share", now.share.id], ...all.map((p) => ["path", p])])}`;
  const a = el("a", { href: from, download: "" }); document.body.append(a); a.click(); a.remove();
  list2();
}

// Questions

function question(title, inside, does, more = {}) {
  const d = $("ask");
  return new Promise((done) => {
    const end = (v) => { d.oncancel = null; d.close(); done(v); };
    const form = el("form", { onsubmit: (e) => { e.preventDefault(); end(true); } }, el("h2", {}, title), inside, el("div", { className: "row" }, (more.others || []).map(([t, v]) => button(null, t, () => end(v))), button(null, "Cancel", () => end(false)), does && el("button", { className: more.bad ? "bad" : "main" }, does)));
    d.oncancel = () => done(false); d.replaceChildren(form); d.showModal();
  });
}
async function folder() {
  const input = el("input", { type: "text", "aria-label": "Name", required: true, maxLength: 200, autofocus: true });
  if (await question("New folder", input, "Make it")) await attempt(async () => { await ask("/api/folder", { share: now.share.id, path: joined(now.path, input.value.trim()) }); await load(); });
}
async function rename(e) {
  const input = el("input", { type: "text", "aria-label": "New name", required: true, maxLength: 200, value: e.name, autofocus: true });
  const asked = question("Rename", input, "Rename");
  input.setSelectionRange(0, e.folder || !e.name.includes(".") ? e.name.length : e.name.lastIndexOf("."));
  if (await asked) await attempt(async () => { await ask("/api/rename", { share: now.share.id, path: pathOf(e), name: input.value.trim() }); await load(); });
}
const things = (n) => (n === 1 ? "this one" : `these ${n}`);
function missed(said, done) { const all = Object.entries(said.missed || {}); say(all.length ? `${all[0][0]}: ${all[0][1]}${all.length > 1 ? ` And ${all.length - 1} more.` : ""}` : done); }
async function remove(all) {
  if (await question(`Remove ${things(all.length)}?`, el("p", {}, now.state.bin ? "It goes to the Recycle Bin of the computer." : "The computer keeps it for 30 days, in the hidden folder .kaeru\\old."), "Remove", { bad: true })) await attempt(async () => { const said = await ask("/api/remove", { share: now.share.id, paths: all }); await load(); missed(said, said.kept && now.state.bin ? "Removed. The Recycle Bin could not take it, so Kaeru keeps it for 30 days in .kaeru\\old." : "Removed."); });
}
async function place(how, all) {
  let share = now.share, path = now.path;
  const spots = el("ul", { className: "places" }), title = el("p", { className: "soft" });
  const shares = now.state.shared.filter((s) => !s.backup && RANK[s.may] >= 1);
  async function fill() {
    title.textContent = share ? [share.name, ...path.split("/").filter(Boolean)].join(" › ") : "Which folder?";
    const row = (i, t, f) => el("li", {}, button(i, t, f));
    if (!share) return spots.replaceChildren(...shares.map((s) => row("folder", s.name, () => { share = s; path = ""; fill(); })));
    const said = await ask(`/api/list?${query({ share: share.id, path })}`).catch((e) => { say(e.message); return { entries: [] }; });
    const up = () => { if (path) path = path.split("/").slice(0, -1).join("/"); else share = null; fill(); };
    spots.replaceChildren(row("left", "Back", up), ...said.entries.filter((e) => e.folder).sort((a, b) => byName.compare(a.name, b.name)).map((e) => row("folder", e.name, () => { path = joined(path, e.name); fill(); })));
  }
  fill();
  if (await question(how === "move" ? `Move ${things(all.length)} to` : `Copy ${things(all.length)} to`, el("div", {}, title, spots), how === "move" ? "Move here" : "Copy here")) {
    if (!share) return say("Choose a folder first.");
    await attempt(async () => { const said = await ask(`/api/${how}`, { share: now.share.id, paths: all, to: share.id, folder: path }); await load(); missed(said, said.jobs ? "The computer is copying it now." : "Moved."); });
  }
}
async function leave() {
  if (await question("Leave?", el("p", {}, "This device is not let in any more. To come back it needs a new code."), "Leave", { bad: true })) await attempt(async () => { await ask("/api/leave", {}); now.state = null; history.replaceState(null, "", "/"); showEnter(); });
}

// Looking at one

function view(e, all) {
  const list = all.filter((x) => !x.folder), d = $("show");
  let at = list.indexOf(e);
  function draw() {
    const e = list[at], path = pathOf(e), k = kind(e.name), from = `/file?${query({ share: now.share.id, path, show: 1 })}`;
    const stage = el("div", { className: "stage" });
    const none = (why) => stage.replaceChildren(el("div", { className: "empty" }, icon("file"), el("p", {}, why)));
    if (k === "image") stage.append(el("img", { src: from, alt: e.name, onerror: () => none("This browser cannot show it. Save it instead.") }));
    else if (k === "film") stage.append(el("video", { src: from, controls: true, autoplay: true, playsInline: true, onerror: () => none("This browser cannot play it. Save it instead.") }));
    else if (k === "music") stage.append(el("audio", { src: from, controls: true, autoplay: true }));
    else if (k === "text" && e.size < 2e6) fetch(from).then((r) => r.text()).then((t) => stage.replaceChildren(el("pre", {}, t))).catch(() => none("It cannot be read right now."));
    else if (k === "pdf") none("A PDF opens in a page of its own."), stage.firstChild.append(button("file", "Open", () => window.open(from, "_blank", "noopener")));
    else none("There is no picture of this kind of file.");
    d.replaceChildren(el("div", { className: "name" }, el("b", {}, e.name), button("down", "Save", () => save([path], e)), button("close", "", () => d.close(), { "aria-label": "Close" })), stage,
      el("div", { className: "row" }, button("left", "Before", () => { at--; draw(); }, { disabled: at === 0 }), el("small", {}, size(e.size)), button("right", "Next", () => { at++; draw(); }, { disabled: at === list.length - 1 })));
  }
  d.onclose = () => d.replaceChildren();
  d.onkeydown = (k) => { if (k.key === "ArrowLeft" && at > 0) { at--; draw(); } if (k.key === "ArrowRight" && at < list.length - 1) { at++; draw(); } };
  draw(); d.showModal();
}

// Bringing files. Each goes in pieces, and after a break it goes on where it was

const ups = { all: [], on: false, stop: false, awake: null, open: false };
const hex = (b) => [...new Uint8Array(b)].map((x) => x.toString(16).padStart(2, "0")).join("");
const rest = (ms) => new Promise((r) => setTimeout(r, ms));
function bring(files) {
  for (const { file, within } of files) ups.all.push({ file, within, share: now.share.id, path: now.path, at: 0, taken: "ask", state: "waits", why: "" });
  drawUps(); run();
}
async function run() {
  if (ups.on) return;
  ups.on = true; ups.awake = await navigator.wakeLock?.request("screen").catch(() => null);
  const made = new Set();
  for (let u; (u = ups.all.find((x) => x.state === "waits")) && !ups.stop; ) { u.state = "goes"; await one(u, made); drawUps(); }
  ups.on = false; ups.awake?.release().catch(() => {}); ups.awake = null; drawUps();
  if (now.share && !now.chosen.size && !now.find) load();
}
async function one(u, made) {
  const into = joined(u.path, u.within);
  for (let tries = 0; ; ) {
    try {
      for (let i = 1; u.within && i <= u.within.split("/").length; i++) {
        const path = joined(u.path, u.within.split("/").slice(0, i).join("/"));
        if (!made.has(path)) { await ask("/api/folder", { share: u.share, path }).catch((e) => { if (e.code !== 409) throw e; }); made.add(path); }
      }
      const said = await ask("/api/put", { share: u.share, path: into, name: u.file.name, size: u.file.size, modified: u.file.lastModified, taken: u.taken });
      u.id = said.id; u.at = said.at; drawUps();
      while (u.at < u.file.size) {
        if (u.state === "gone") { await ask("/api/put/stop", { share: u.share, id: u.id }).catch(() => {}); return; }
        if (ups.stop) { u.state = "waits"; return; }
        const piece = await u.file.slice(u.at, u.at + said.piece).arrayBuffer();
        const sum = crypto.subtle ? hex(await crypto.subtle.digest("SHA-256", piece)) : "";
        const began = performance.now(), before = u.at;
        try { u.at = (await ask(`/api/put/add?${query({ share: u.share, id: u.id, at: u.at, sum })}`, undefined, piece)).at; } catch (e) { if (e.said?.at === undefined || ++tries > 8) throw e; u.at = e.said.at; }
        u.speed = (u.at - before) / Math.max(1, performance.now() - began) * 1000; drawUps();
        if (u.at > before) tries = 0;
      }
      await ask("/api/put/end", { share: u.share, id: u.id });
      u.state = "here"; return;
    } catch (e) {
      if (u.state === "gone") return;
      if (e.said?.taken) {
        const how = await taken(u, e.said.taken);
        if (how) { u.taken = how; continue; }
        u.state = "left"; return;
      }
      // Without an answer the network is away, or the phone was asleep. A file that cannot be read any more ends here.
      if (e.code === 0 || e.code >= 500 || e.code === 408) { u.why = "Waits for the computer…"; drawUps(); await rest(Math.min(15000, 1000 * 2 ** Math.min(tries++, 4))); u.why = ""; if (ups.stop) { u.state = "waits"; return; } continue; }
      u.state = "bad"; u.why = e instanceof Wrong ? e.message : "This device does not give the file any more. Choose it again."; return;
    }
  }
}
let same = null;
async function taken(u, there) {
  if (same) return same;
  const mine = `${size(u.file.size)}, ${day.format(u.file.lastModified)}`, other = `${size(there.size)}, ${day.format(there.modified)}`;
  const all = el("input", { type: "checkbox", id: "all" });
  const others = [["Keep both", "both"]];
  if (now.state?.shared.find((s) => s.id === u.share)?.may === "change") others.push(["Replace", "replace"]);
  const how = await question(`“${u.file.name}” is there already`, el("div", {}, el("p", {}, `There: ${other}`, el("br"), `Yours: ${mine}`), el("label", {}, all, " The same for all others")), null, { others });
  if (how && all.checked) { same = how; setTimeout(() => (same = null), 600000); }
  return how;
}
function drawUps() {
  const all = ups.all, s = $("ups");
  s.hidden = !all.length;
  if (!all.length) return s.replaceChildren();
  const left = all.filter((u) => u.state === "waits" || u.state === "goes"), bad = all.filter((u) => u.state === "bad"), going = all.find((u) => u.state === "goes");
  const total = all.reduce((n, u) => n + u.file.size, 0), at = all.reduce((n, u) => n + (u.state === "here" || u.state === "left" ? u.file.size : u.at), 0);
  const says = left.length ? `${left.length} on the way${going?.speed && !going.why ? `, ${size(going.speed)}/s` : ""}` : bad.length ? `${bad.length} did not work` : "Everything is there";
  const more = going?.why || `${size(at)} of ${size(total)}${going ? ` · ${going.file.name}` : ""}`;
  // The buttons stay the same ones while only the numbers change. Otherwise a tap on one of them could miss.
  const shape = JSON.stringify([left.length > 0, ups.stop, bad.map((u) => u.file.name)]);
  if (s.dataset.shape === shape && s.firstChild) {
    s.querySelector("b").textContent = says;
    if (left.length) { Object.assign(s.querySelector("progress"), { max: Math.max(1, total), value: at }); s.querySelector("small").textContent = more; }
    return;
  }
  s.dataset.shape = shape;
  s.replaceChildren(el("div", {}, el("header", {}, el("b", {}, says), left.length > 0 && button(ups.stop ? "play" : "pause", ups.stop ? "Go on" : "Pause", () => { ups.stop = !ups.stop; drawUps(); if (!ups.stop) run(); }), left.length ? button("close", "", () => { for (const u of ups.all) u.state = "gone"; ups.stop = false; ups.all = []; drawUps(); }, { className: "bare", "aria-label": "Stop all of them" }) : button("check", "Good", () => { ups.all = []; drawUps(); })),
    left.length > 0 && el("progress", { max: Math.max(1, total), value: at, "aria-label": "How far" }), left.length > 0 && el("small", {}, more),
    bad.length > 0 && el("ul", {}, bad.map((u) => el("li", {}, el("span", {}, u.file.name), el("small", { "data-bad": true }, u.why))))));
}

// Files dropped on the page of a computer, with their folders

async function dropped(items) {
  const out = [];
  async function walk(entry, within) {
    if (entry.isFile) { const file = await new Promise((ok, no) => entry.file(ok, no)); out.push({ file, within }); return; }
    const reader = entry.createReader();
    for (let some; (some = await new Promise((ok, no) => reader.readEntries(ok, no))).length; ) for (const e of some) await walk(e, joined(within, entry.name));
  }
  for (const entry of [...items].map((i) => i.webkitGetAsEntry?.()).filter(Boolean)) await walk(entry, "");
  return out;
}
const takes = (e) => may("add") && !now.share.backup && [...(e.dataTransfer?.types || [])].includes("Files");
addEventListener("dragover", (e) => { if (takes(e)) { e.preventDefault(); document.body.toggleAttribute("data-over", true); } });
addEventListener("dragleave", (e) => { if (!e.relatedTarget) document.body.removeAttribute("data-over"); });
addEventListener("drop", (e) => { document.body.removeAttribute("data-over"); if (takes(e)) { e.preventDefault(); attempt(async () => bring(await dropped(e.dataTransfer.items))); } });
addEventListener("beforeunload", (e) => { if (ups.on) e.preventDefault(); });
addEventListener("hashchange", () => (CODE.test(location.hash) ? begin() : go()));
begin();
