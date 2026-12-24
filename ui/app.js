// Shows what the app says and tells it what was clicked. All rules live in the Rust part.
// Names, chat and movie texts come from other people: they are only ever set as text, never as HTML.
"use strict";

const $ = id => document.getElementById(id);
const send = (cmd, more) => window.ipc.postMessage(JSON.stringify({ cmd, ...more }));
const icon = { play: "\uE768", pause: "\uE769", more: "\uE712", close: "\uE8BB" };

let state = { settings: { flags: {}, rooms: [] }, party: null, video: null };
let time = { position: 0 };
let history = [];
let view = "home";
let scrubbing = false;

/** h("button.primary", {onclick}, "text", child…) */
function h(tag, props, ...children) {
  const [name, ...classes] = tag.split(".");
  const element = document.createElement(name);
  if (classes.length) element.className = classes.join(" ");
  for (const [key, value] of Object.entries(props || {})) {
    if (value == null || value === false) continue;
    if (key.startsWith("on") || key in element && typeof value !== "string") element[key] = value;
    else element.setAttribute(key, value === true ? "" : value);
  }
  element.append(...children.flat().filter(child => child != null && child !== false));
  return element;
}

/** Rebuilds a part of the page only when its data changed, and keeps the keyboard focus in it. */
const drawn = new Map();
function draw(id, data, build) {
  const text = JSON.stringify(data);
  if (drawn.get(id) === text) return;
  drawn.set(id, text);
  const target = $(id), focus = target.contains(document.activeElement) && document.activeElement.dataset.key;
  target.replaceChildren(...[build(data)].flat().filter(Boolean));
  if (focus) [...target.querySelectorAll("[data-key]")].find(e => e.dataset.key === focus)?.focus();
}

const clock = seconds => {
  const s = Math.max(0, Math.floor(seconds || 0)), two = n => String(n).padStart(2, "0");
  return s >= 3600 ? `${Math.floor(s / 3600)}:${two(Math.floor(s / 60) % 60)}:${two(s % 60)}` : `${Math.floor(s / 60)}:${two(s % 60)}`;
};
const now = () => new Date().toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
const size = bytes => bytes >= 1e9 ? (bytes / 1e9).toFixed(1) + " GB" : (bytes / 1e6).toFixed(bytes < 1e7 ? 1 : 0) + " MB";
const picture = (url, props) => h("img", { src: url, alt: "", loading: "lazy", onerror: e => e.target.remove(), ...props });
const facts = card => [card.year, card.runtime, card.rating && "\u2605 " + card.rating, (card.genres || []).join(", ")].filter(Boolean).join("  \u00b7  ");
const named = entry => entry.card?.name || entry.title || "Untitled video";
const show = (id, visible) => { $(id).hidden = !visible; };

// ---- messages from the app ----

window.receive = message => ({
  state: () => { state = message; render(); },
  time: () => { time = message; renderTime(); },
  history: () => { history = message.entries; renderHome(); },
  chat: () => addChat(message.who, message.text),
  joined: () => { $("chatLines").replaceChildren($("chatHint") || chatHint); go("party"); $("chatBox").focus(); },
  left: () => { go("home"); closeAll(); problem(message.reason); },
  problem: () => { go("home"); problem(message.text, message.field); },
  invite: () => { $("codeBox").value = message.code; if (message.server) toast(`This party is on ${message.server}.`); },
  toast: () => toast(message.text),
  found: () => showResults(message),
  link: () => linkAnswer(message),
  drop: () => show("drop", message.over),
}[message.type]?.());

// ---- rendering ----

const chatHint = $("chatHint");

function go(next) {
  if (next === "party" && !state.party) next = "home";
  if (view === "settings" && next !== "settings") saveServer();
  view = next;
  for (const id of ["home", "party", "settings"]) show(id, id === view);
  if (view === "settings") {
    $("serverBox").value = state.settings.server;
    $("passwordBox").value = "";
    $("passwordBox").placeholder = state.settings.hasPassword ? "Saved. Type to change it, or a space to remove it." : "";
  }
  render();
}

function render() {
  const { party, video, settings } = state;
  if (view === "party" && !party) view = "home", show("home", true), show("party", false);
  document.documentElement.dataset.theme = state.theme;
  document.body.toggleAttribute("data-party", !!party);
  document.body.toggleAttribute("data-video", !!video);
  document.body.toggleAttribute("data-mini", !!state.mini);
  show("mini", state.mini);
  show("homeButton", view !== "home");
  show("wordmark", view === "home" && !party || view === "settings");
  show("miniButton", !!video);
  $("fullButton").textContent = state.fullscreen ? "\uE73F" : "\uE740";

  renderHome();
  if (party) renderParty(party, video);
  renderSettings(settings);
  renderPlayer(party, video);
  renderDownload(state.download);
  renderTime();

  const image = view === "settings" ? "" : video?.card?.background || (view === "home" && featured()?.card?.background) || "";
  const backdrop = $("backdropImage");
  if (backdrop.dataset.url !== image) {
    backdrop.dataset.url = image;
    backdrop.hidden = true;
    if (image) backdrop.src = image; else backdrop.removeAttribute("src");
  }
}
$("backdropImage").onload = e => { e.target.hidden = false; };

const unfinished = () => history.filter(e => e.resume != null);
const featured = () => state.video ? null : unfinished()[0];

function renderHome() {
  const { party, settings } = state;
  if (document.activeElement !== $("nameBox")) $("nameBox").value = settings.name || "";
  show("joinPane", !party);
  show("partyCard", !!party);
  if (party) {
    const others = party.people.length - 1;
    $("partyCardTitle").textContent = state.video ? named(state.video) : "Your party";
    $("partyCardText").textContent = others > 0 ? party.status : "Nobody else is here yet.";
    draw("partyCardPeople", party.people, people => people.map(personRow));
  }
  draw("rooms", settings.rooms, rooms => rooms.length && [h("span.soft.small", {}, "Recent: "), ...rooms.map(code => h("button.quiet", { "data-key": code, onclick: () => join(code) }, code))]);

  const top = featured();
  show("feature", !!top);
  draw("feature", top && [top, !!party], () => top && [
    h("p.soft", {}, "Continue watching"),
    h("h1", {}, named(top)),
    h("p.facts", {}, top.card?.episode || (top.card ? facts(top.card) : `Stopped at ${clock(top.resume)}`)),
    top.card?.description && h("p.about", {}, top.card.description),
    h("div.row", {},
      h("button.big", { "data-key": "resume", onclick: () => send("watch", { key: top.key }) }, `Resume at ${clock(top.resume)}`),
      !party && h("button.big", { "data-key": "together", onclick: () => { if (join()) send("watch", { key: top.key }); } }, "Watch it with friends")),
  ]);
  const going = unfinished().slice(top ? 1 : 0, 12);
  show("continueRow", going.length > 0);
  draw("continueList", going, () => going.map(entry => tile(entry, entry.card?.background)));
  show("historyRow", history.length > 0);
  draw("historyList", history, () => history.map(entry => tile(entry, entry.card?.poster)));
}

function tile(entry, art) {
  const name = named(entry), done = entry.duration ? entry.resume / entry.duration : 0;
  const when = entry.last ? new Date(entry.last * 1000).toLocaleDateString([], { day: "numeric", month: "short", year: new Date(entry.last * 1000).getFullYear() === new Date().getFullYear() ? undefined : "numeric" }) : "";
  return h("div.tile", {},
    h("button.art", { "data-key": "play" + entry.key, title: name, "aria-label": entry.resume ? `Resume ${name} at ${clock(entry.resume)}` : `Play ${name}`, onclick: () => send("watch", { key: entry.key }) },
      h("span.plain", {}, name), art && picture(art),
      entry.watched && h("span.seen", {}, "Watched"),
      entry.resume != null && h("span.progress", {}, bar(done))),
    h("div.caption", {},
      h("div.grow", {}, h("strong.clip", { title: name }, name),
        entry.card?.episode && h("span.soft.small.clip", {}, entry.card.episode),
        h("span.soft.small.clip", {}, [entry.resume != null && `${clock(entry.duration - entry.resume)} left`, when].filter(Boolean).join("  \u00b7  "))),
      h("button.icon", { "data-key": "more" + entry.key, "aria-label": `More for ${name}`, onclick: e => openMenu(e.currentTarget, [
        [entry.watched ? "Mark as not watched" : "Mark as watched", () => send("mark", { key: entry.key, watched: !entry.watched })],
        entry.resume != null && ["Start from the beginning", () => send("watch", { key: entry.key, restart: true })],
        ["Remove from history", () => send("forget", { key: entry.key })]]) }, icon.more)));
}

function bar(share) {
  const fill = h("i");
  fill.style.width = Math.min(100, Math.max(0, share * 100)) + "%";
  return fill;
}

function renderParty(party, video) {
  const card = video?.card || (!video?.hidden && party.card);
  draw("titleCard", [card || null, !!video, video?.entry, state.settings.flags.onlineInfo, video?.share], () => {
    if (!card && !video) return null;
    const online = state.settings.flags.onlineInfo;
    return [card?.poster && picture(card.poster, { class: "poster" }), h("div.grow", {},
      h("h1", {}, card?.name || video.title),
      card && h("p.facts", {}, card.episode || facts(card)),
      card?.description && h("p.about", {}, card.description),
      video && h("div.row", {},
        online && h("button.quiet", { "data-key": "title", onclick: chooseTitle }, card ? "Wrong title?" : "Find title and poster"),
        h("button.quiet", { "data-key": "share", onclick: shareLink }, video.share ? "Download link shared" : "Share a download link")))];
  });
  draw("peopleList", party.people, people => people.map(personRow));
  const ready = party.people.filter(p => p.ready).length;
  $("readyCount").textContent = party.people.length > 1 ? `${ready} of ${party.people.length} ready` : "";
  show("alone", party.people.length === 1);
  $("readyButton").textContent = party.ready ? "I'm not ready" : "I'm ready";
  $("readyButton").className = party.ready ? "" : "primary";
  $("readyButton").disabled = !party.connected;
}

function personRow(person) {
  return h("li", {},
    h("span.initial", { "aria-hidden": "true" }, person.initial),
    h("div.grow", {}, h("strong.clip", {}, person.name + (person.me ? " (you)" : "")),
      h("span.small." + (person.different ? "warn" : "soft"), {}, person.detail)),
    person.link && !person.me && h("button", { "data-key": "get" + person.name, onclick: () => askDownload(person) }, "Get the file"),
    person.ready && h("span.check", { "aria-hidden": "true" }, "\uE73E"));
}

function renderPlayer(party, video) {
  show("player", view !== "settings" && (view === "party" || !!video));
  show("transport", !!video);
  $("videoTitle").textContent = video ? named(video) : "No video open";
  $("videoTitle").title = video?.title || "";
  $("openButton").textContent = video ? "\uE838" : "Open video";
  $("openButton").className = video ? "icon" : "primary";
  $("openButton").setAttribute("aria-label", "Open a video");
  for (const id of ["playButton", "miniPlay"]) {
    $(id).textContent = video && !state.paused ? icon.pause : icon.play;
    $(id).title = (state.paused ? "Play" : "Pause") + " (Alt+P)";
    $(id).setAttribute("aria-label", state.paused ? "Play" : "Pause");
  }
  show("offer", video?.offer != null);
  if (video?.offer != null) $("offerYes").textContent = `Continue at ${clock(video.offer)}` + (party?.people.length > 1 ? " with everyone" : "");
}

function renderTime() {
  const { party, video } = state, length = video?.duration || 1;
  const position = Math.min(time.position || 0, length);
  if (!scrubbing) setRange(position, length);
  $("durationText").textContent = clock(video?.duration);
  $("miniTime").textContent = `${clock(position)} / ${clock(video?.duration)}`;
  const ends = new Date(Date.now() + (length - position) * 1000).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
  $("videoState").textContent = !video ? (party ? "Open the same video as your friends, or drop it here" : "") : party?.countdown ? `Starting in ${party.countdown}` : state.paused ? "Paused" : `Ends at ${ends}`;
  if (!party) { $("miniDot").hidden = true; return; }
  $("miniDot").hidden = false;
  $("statusText").textContent = party.status;
  for (const id of ["dot", "miniDot"]) { $(id).dataset.tone = party.tone; $(id).title = party.status; }
  if (!$("status").matches(":popover-open")) return;
  const facts = { "Party code": party.code, Server: party.server, Connection: party.security,
    "Difference to the party": time.drift == null ? "\u2013" : `${Math.abs(time.drift)} ms ${time.drift < 0 ? "behind" : "ahead"}`,
    "Network delay": time.delay == null ? "\u2013" : `${time.delay} ms` };
  draw("statusList", facts, () => Object.entries(facts).flatMap(([k, v]) => [h("dt", {}, k), h("dd", {}, v)]));
  $("offsetText").textContent = (party.offset > 0 ? "+" : party.offset < 0 ? "\u2212" : "") + Math.abs(party.offset).toFixed(1) + " s";
  const delays = time.delays || [], top = Math.max(100, ...delays);
  $("delayLine").setAttribute("points", delays.map((d, i) => `${256 * i / Math.max(1, delays.length - 1)},${34 - d / top * 32}`).join(" "));
}

function setRange(position, length) {
  for (const id of ["timeline", "miniTimeline"]) {
    $(id).max = length;
    $(id).value = position;
    $(id).style.setProperty("--at", 100 * position / length + "%");
    $(id).setAttribute("aria-valuetext", clock(position));
  }
  $("timeText").textContent = clock(position);
}

function renderSettings(settings) {
  for (const box of document.querySelectorAll("[data-flag]")) box.checked = !!settings.flags[box.dataset.flag];
  for (const b of document.querySelectorAll("[data-theme-choice]")) b.setAttribute("aria-pressed", b.dataset.themeChoice === settings.theme);
  for (const b of document.querySelectorAll("[data-player]")) b.setAttribute("aria-pressed", b.dataset.player === settings.player);
  $("playerPath").textContent = settings.playerPath || "Not found on this PC";
  $("playerPath").title = settings.playerPath || "";
  $("playerNote").textContent = "Friends can use a different player than you." + (state.party ? " A change applies to the next party you join." : "");
  $("serverNote").textContent = "Where everyone meets. Friends in the same party need the same one." + (state.party ? " Changes apply to the next party you join." : "");
  $("version").textContent = "Watch Party " + (state.version || "");
}

function saveServer() {
  const password = $("passwordBox").value;
  send("server", { address: $("serverBox").value, password: password === "" ? null : password.trim() });
}

function renderDownload(job) {
  show("download", !!job);
  draw("download", job, () => job && [
    h("div.row", {}, h("strong.grow.clip", { title: job.name }, job.name), ["done", "failed"].includes(job.state) && h("button.icon", { "data-key": "close", "aria-label": "Close", onclick: () => send("download_close") }, icon.close)),
    ["running", "paused"].includes(job.state) && h("div.bar", { role: "progressbar", "aria-valuenow": Math.floor(100 * job.done / job.size) }, bar(job.done / job.size)),
    h("p.small." + (job.state === "failed" ? "warn" : "soft"), {}, { running: `${size(job.done)} of ${size(job.size)}`, paused: `Paused at ${size(job.done)} of ${size(job.size)}`, checking: "Checking that it is the same file\u2026",
      done: job.checked ? "Done. It is the same file as your friend's." : "Done. The size matches; your friend gave no checksum.", failed: job.error }[job.state]),
    h("div.row.end", {},
      job.state === "running" && h("button", { "data-key": "pause", onclick: () => send("download_pause") }, "Pause"),
      job.state === "paused" && h("button.primary", { "data-key": "pause", onclick: () => send("download_resume") }, "Go on"),
      job.state === "failed" && h("button", { "data-key": "pause", onclick: () => send("download_resume") }, "Try again"),
      ["running", "paused"].includes(job.state) && h("button.quiet", { "data-key": "cancel", onclick: () => send("download_cancel") }, "Cancel"),
      job.state === "done" && job.video && h("button.primary", { "data-key": "open", onclick: () => send("download_open") }, "Open video")),
  ]);
}

// ---- chat ----

let lastWho;
function addChat(who, text) {
  const lines = $("chatLines"), atEnd = lines.scrollTop >= lines.scrollHeight - lines.clientHeight - 8;
  if (chatHint.isConnected) { chatHint.remove(); lastWho = undefined; }
  if (who == null) lines.append(h("p.event", {}, text, h("time", {}, now())));
  else {
    if (who !== lastWho) lines.append(h("p.who", {}, who, h("time", {}, now())));
    lines.append(h("p", {}, withTimes(text)));
  }
  lastWho = who;
  while (lines.childElementCount > 400) lines.firstChild.remove();
  if (atEnd) lines.scrollTop = lines.scrollHeight;
}

/** Times such as 12:30 become buttons. */
function withTimes(text) {
  const parts = [];
  let done = 0;
  for (const match of text.matchAll(/(?<![\d:.])(?:\d{1,2}:[0-5]?\d|\d{1,3}):[0-5]\d(?![\d:])/g)) {
    parts.push(text.slice(done, match.index), h("button", { title: "Jump here with everyone", onclick: () => send("jump", { text: match[0] }) }, match[0]));
    done = match.index + match[0].length;
  }
  return [...parts, text.slice(done)];
}

function addMoment() {
  if (!state.video || !state.party) return;
  const box = $("chatBox");
  box.value = (box.value.trimEnd() + " " + clock(time.party ?? time.position)).trimStart() + " ";
  box.focus();
}

// ---- dialogs ----

const dialog = $("dialog");

/** answer: called for the main button; return false to keep the dialog open. */
function ask(title, content, button, answer) {
  $("dialogForm").replaceChildren(h("h2", { id: "dialogTitle" }, title), ...[content].flat().filter(Boolean),
    h("div.row.end", {}, h("button", { type: "button", onclick: () => dialog.close() }, button ? "Cancel" : "Close"), button && h("button.primary", { id: "dialogYes" }, button)));
  $("dialogForm").onsubmit = e => { e.preventDefault(); if (answer?.() !== false) dialog.close(); };
  if (!dialog.open) dialog.showModal();
}

function closeAll() {
  if (dialog.open) dialog.close();
  $("menu").hidePopover();
  $("status").hidePopover();
}

function askJump() {
  if (!state.video) return;
  const box = h("input", { "aria-label": "Time to jump to", placeholder: "1:02:30", maxlength: 8 });
  ask("Jump to a time", box, "Jump", () => { send("jump", { text: box.value }); });
  box.focus();
}

function askLeave() {
  if (!state.party) return;
  if (!state.settings.flags.confirmLeave) return send("leave");
  ask("Leave this party?", h("p.soft", {}, "The others can keep watching."), "Leave", () => send("leave"));
}

let search = 0, searchTimer;
function chooseTitle() {
  if (!state.video) return;
  const box = h("input", { "aria-label": "Film or show", placeholder: "Film or show", value: state.video.card?.name || state.video.guess || "" });
  const find = () => { clearTimeout(searchTimer); searchTimer = setTimeout(() => { if (box.value.trim()) send("find", { query: box.value.trim(), number: ++search }); }, 350); };
  box.oninput = find;
  box.onkeydown = e => { if (e.key === "Enter") e.preventDefault(); };
  ask("What is this?", [box, h("div.results.scroll", { id: "results" }, h("p.soft", {}, "Everyone in the party with this video sees the title you choose.")),
    state.video.card && h("button.quiet", { type: "button", onclick: () => { send("no_title"); dialog.close(); } }, "Show no title for this video")]);
  box.select();
  if (box.value) find();
}

function showResults({ number, results, error }) {
  if (number !== search || !$("results")) return;
  $("results").replaceChildren(...error ? [h("p.warn", {}, error)] : results.length ? results.map(card => h("button", { type: "button", onclick: () => pickTitle(card) },
    card.poster ? picture(card.poster, { onerror: e => e.target.replaceWith(h("i.blank")) }) : h("i.blank"), h("span", {}, h("strong", {}, card.name), h("small.soft", {}, [card.year, card.episode && "Series"].filter(Boolean).join("  \u00b7  "))))) : [h("p.soft", {}, "Nothing found.")]);
}

function pickTitle(card) {
  if (!card.episode) { send("title", { id: card.id }); return dialog.close(); }
  const [season, episode] = state.video.episode || [1, 1];
  const field = (label, value) => h("input", { type: "number", min: 0, max: 9999, value: String(value), "aria-label": label });
  const s = field("Season", season), e = field("Episode", episode);
  ask(card.name, h("div.row", {}, h("label.grow", {}, "Season", s), h("label.grow", {}, "Episode", e)), "Choose", () => {
    send("title", { id: `${card.id}:${Math.floor(s.value) || 0}:${Math.floor(e.value) || 0}` });
  });
}

function shareLink() {
  const { share } = state.video;
  if (share) {
    return ask("Download link shared", [h("p", {}, `Friends in this party can get ${share.name} (${size(share.size)}) from ${share.site}.`),
      h("p.soft", {}, share.checked ? "They can check that it is exactly your file." : "The checksum is still being worked out.")], "Stop sharing", () => send("unshare"));
  }
  const box = h("input", { "aria-label": "Direct link to the file", placeholder: "https://", maxlength: 1000 });
  ask("Share a download link", [
    h("p.soft", {}, "If your file is also on a server, friends can get it from there. It must be a direct link to the same file, not a web page."), box,
    h("p.soft.small", {}, "The link, the file's name and its size are shared with this party while you have the video open, and pass through the party's server. Only share what you may."),
    h("p.warn", { id: "linkProblem", hidden: true })], "Share", () => {
    if (box.value.trim()) { $("dialogYes").disabled = true; $("dialogYes").textContent = "Checking\u2026"; send("share", { url: box.value.trim() }); }
    return false;
  });
  box.focus();
}

function linkAnswer({ error }) {
  if (!$("linkProblem")) return;
  if (!error) { dialog.close(); return toast("Shared. Friends now see \u201cGet the file\u201d next to your name."); }
  show("linkProblem", true);
  $("linkProblem").textContent = error;
  $("dialogYes").disabled = false;
  $("dialogYes").textContent = "Share";
}

function askDownload(person) {
  const { link } = person;
  ask(`Get the file from ${person.name}?`, [
    h("p", {}, h("strong", {}, link.name), h("br"), size(link.size)),
    h("p", {}, "It will be downloaded from ", h("strong", {}, link.site), ". That site will see your IP address."),
    !link.secure && h("p.warn", {}, "The connection is not encrypted, so others on the way can see what you download."),
    h("p.soft", {}, link.checked ? `Afterwards it is checked to be exactly ${person.name}'s file.` : "There is no checksum yet, so only the size can be checked."),
    h("p.soft", {}, "Only continue if you trust this friend and the site.")],
    "Choose a folder and download", () => send("download", { who: person.name, url: link.url }));
}

function openMenu(anchor, items) {
  const menu = $("menu");
  menu.replaceChildren(...items.filter(Boolean).map(item => item === "-" ? h("hr") : h("button", { role: "menuitem", onclick: () => { menu.hidePopover(); item[1](); } }, h("span.clip", {}, item[0]), item[2] && h("span.soft", {}, item[2]))));
  place(menu, anchor);
  menu.querySelector("button")?.focus();
}

function place(popover, anchor) {
  popover.showPopover();
  const a = anchor.getBoundingClientRect(), p = popover.getBoundingClientRect();
  popover.style.left = Math.max(8, Math.min(innerWidth - p.width - 8, a.left)) + "px";
  popover.style.top = (a.bottom + p.height + 8 < innerHeight ? a.bottom + 6 : Math.max(8, a.top - p.height - 6)) + "px";
}

function openVideoMenu() {
  const recent = history.slice(0, 8);
  if (!recent.length) return send("open");
  openMenu($("openButton"), [["Choose a file\u2026", () => send("open"), "Ctrl+O"], "-", ...recent.map(e => [named(e) + (e.card?.episode ? ` \u2013 ${e.card.episode}` : ""), () => send("watch", { key: e.key })])]);
}

let toastTimer;
function toast(text) {
  $("toast").textContent = text;
  // On top of an open dialog too.
  (dialog.open ? dialog : document.body).append($("toast"));
  show("toast", true);
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => show("toast", false), 4000);
}

function problem(text, field) {
  $("startMessage").textContent = text || "";
  show("startMessage", !!text);
  if (field) $(field).focus();
}

// ---- commands ----

const nudge = by => send("nudge", { by });
const toggleReady = () => send("ready");
/** Without a code: starts a new party. */
function join(code) {
  problem("");
  const name = $("nameBox").value.trim();
  if (!name) { problem("Enter your name first.", "nameBox"); return false; }
  send("join", { name, code: code || "" });
  return true;
}

function commands() {
  const { party, video } = state;
  return [
    video && [state.paused ? "Play" : "Pause", () => send("play"), "Alt+P"],
    video && ["Back 10 seconds", () => nudge(-10), "Alt+Left"],
    video && ["Forward 10 seconds", () => nudge(10), "Alt+Right"],
    video && ["Back 30 seconds", () => nudge(-30)],
    video && ["Forward 30 seconds", () => nudge(30)],
    video && ["Jump to a time", askJump, "Ctrl+J"],
    party && [party.ready ? "Mark me as not ready" : "Mark me as ready", toggleReady, "Alt+R"],
    party && video && ["Add the current time to chat", () => { go("party"); addMoment(); }, "Ctrl+T"],
    party && ["Copy invite", () => send("invite"), "Alt+C"],
    !party && ["Start a party", () => { go("home"); join(); }],
    ["Open a video", () => send("open"), "Ctrl+O"],
    video && state.settings.flags.onlineInfo && ["Choose the title and poster", chooseTitle],
    party && video && ["Share a download link", shareLink],
    video && ["Mini player", () => send("mini"), "Alt+M"],
    video && ["Show the player", () => send("focus")],
    [state.fullscreen ? "Leave full screen" : "Full screen", () => send("fullscreen"), "F11"],
    party && view !== "party" && ["Back to the party", () => go("party")],
    view !== "home" && ["Home", () => go("home"), "Alt+H"],
    view !== "settings" && ["Settings", () => go("settings"), "Ctrl+,"],
    party && ["Leave the party", askLeave],
  ].filter(Boolean);
}

function showCommands() {
  const box = h("input", { "aria-label": "Search commands", placeholder: "Search commands" }), list = h("div.results.commands.scroll", { role: "listbox" });
  let chosen = 0, found = [];
  const run = item => { dialog.close(); item?.[1](); };
  const fill = () => {
    const words = box.value.toLowerCase().split(/\s+/);
    found = commands().filter(c => words.every(w => c[0].toLowerCase().includes(w)));
    chosen = Math.max(0, Math.min(found.length - 1, chosen));
    list.replaceChildren(...found.map((c, i) => h("button", { type: "button", role: "option", tabindex: -1, "aria-selected": String(i === chosen), onclick: () => run(c) }, h("span", {}, c[0]), c[2] && h("small.soft", {}, c[2]))));
    list.children[chosen]?.scrollIntoView({ block: "nearest" });
  };
  box.oninput = () => { chosen = 0; fill(); };
  box.onkeydown = e => {
    if (e.key === "ArrowDown" || e.key === "ArrowUp") { chosen += e.key === "ArrowDown" ? 1 : -1; fill(); e.preventDefault(); }
    if (e.key === "Enter") { e.preventDefault(); run(found[chosen]); }
  };
  ask("Commands", [box, list]);
  fill();
  box.focus();
}

const on = (id, action) => $(id).addEventListener("click", action);
on("homeButton", () => go("home"));
on("inviteButton", () => send("invite"));
on("statusButton", () => { drawn.delete("statusList"); if ($("status").matches(":popover-open")) return $("status").hidePopover(); place($("status"), $("statusButton")); renderTime(); });
on("miniButton", () => send("mini"));
on("miniExpand", () => send("mini"));
on("fullButton", () => send("fullscreen"));
on("settingsButton", () => go(view === "settings" ? (state.party ? "party" : "home") : "settings"));
on("leaveButton", askLeave);
on("startButton", () => join());
on("returnButton", () => go("party"));
on("clearHistory", () => ask("Clear your history?", h("p.soft", {}, "All resume points and watched marks on this PC are removed. Your videos are not touched."), "Clear history", () => send("clear_history")));
on("readyButton", toggleReady);
on("momentButton", addMoment);
on("playButton", () => send("play"));
on("miniPlay", () => send("play"));
on("backButton", () => nudge(-10));
on("forwardButton", () => nudge(10));
on("timeText", askJump);
on("focusButton", () => send("focus"));
on("openButton", openVideoMenu);
on("offerYes", () => send("continue"));
on("offerNo", () => send("no_offer"));
on("locateButton", () => send("locate"));
$("statusButton").addEventListener("pointerdown", e => { if ($("status").matches(":popover-open")) e.stopPropagation(); });
$("joinForm").onsubmit = e => {
  e.preventDefault();
  if ($("codeBox").value.trim()) join($("codeBox").value.trim()); else problem("Paste the party code your friend sent you.", "codeBox");
};
// A pasted invite has several lines, which the box would run together.
$("codeBox").onpaste = e => {
  const text = e.clipboardData.getData("text");
  if (!/party code:/i.test(text)) return;
  e.preventDefault();
  send("read_invite", { text });
};
$("chatForm").onsubmit = e => {
  e.preventDefault();
  if (!$("chatBox").value.trim()) return;
  if (!state.party.connected) return toast("Not connected. Your message was not sent.");
  send("chat", { text: $("chatBox").value });   // the server sends it back to everyone, us included
  $("chatBox").value = "";
};
for (const b of document.querySelectorAll("[data-offset]")) b.onclick = () => send("offset", { by: +b.dataset.offset });
for (const b of document.querySelectorAll("[data-theme-choice]")) b.onclick = () => send("theme", { theme: b.dataset.themeChoice });
for (const b of document.querySelectorAll("[data-player]")) b.onclick = () => send("player", { player: b.dataset.player });
for (const box of document.querySelectorAll("[data-flag]")) box.onchange = () => send("flag", { key: box.dataset.flag, on: box.checked });

for (const id of ["timeline", "miniTimeline"]) {
  const line = $(id);
  // Seeks once, when the mouse is released.
  line.addEventListener("pointerdown", () => { scrubbing = true; });
  line.addEventListener("input", () => { if (scrubbing) setRange(+line.value, +line.max); });
  line.addEventListener("change", () => { if (scrubbing) send("seek", { to: +line.value }); });
  for (const end of ["pointerup", "pointercancel"]) line.addEventListener(end, () => setTimeout(() => { scrubbing = false; }));
  line.addEventListener("keydown", e => {
    const by = { ArrowLeft: -10, ArrowRight: 10, PageDown: -60, PageUp: 60 }[e.key];
    if (e.altKey || !by) return;
    nudge(by);
    e.preventDefault();
    e.stopPropagation();
  });
}
$("track").onpointermove = e => {
  const box = $("timeline").getBoundingClientRect(), x = Math.max(0, Math.min(box.width, e.clientX - box.left));
  $("hover").textContent = clock(x / box.width * (state.video?.duration || 0));
  $("hover").style.left = x + "px";
  show("hover", !!state.video);
};
$("track").onpointerleave = () => show("hover", false);
$("mini").onpointerdown = e => { if (!e.target.closest("button, input")) send("drag"); };

const shortcuts = {
  "ctrl+k": () => dialog.open ? dialog.close() : showCommands(), "ctrl+,": () => $("settingsButton").click(), "ctrl+o": () => send("open"), "ctrl+j": askJump, "ctrl+t": addMoment,
  "alt+p": () => send("play"), "alt+arrowleft": () => nudge(-10), "alt+arrowright": () => nudge(10), "alt+r": toggleReady, "alt+c": () => send("invite"),
  "alt+m": () => send("mini"), "alt+h": () => go("home"), f11: () => send("fullscreen"),
};
const inParty = ["alt+r", "alt+c", "ctrl+t"];

addEventListener("keydown", e => {
  const key = (e.ctrlKey ? "ctrl+" : "") + (e.altKey ? "alt+" : "") + e.key.toLowerCase();
  if (shortcuts[key]) {
    e.preventDefault();
    if (state.mini && !["alt+m", "alt+p", "alt+arrowleft", "alt+arrowright"].includes(key)) return;
    if (dialog.open && key !== "ctrl+k") return;
    if (!inParty.includes(key) || state.party) shortcuts[key]();
    return;
  }
  // Browser keys such as reload, print and find make no sense here.
  if (["f5", "f3", "f7", "ctrl+r", "ctrl+p", "ctrl+f", "ctrl+g", "ctrl+u", "ctrl+s", "ctrl+shift+r"].includes(key)) return e.preventDefault();
  if (key === "escape" && !dialog.open && !document.querySelector(":popover-open")) {
    if (view === "settings") $("settingsButton").click(); else if (state.fullscreen) send("fullscreen");
  }
  if (key.startsWith("arrow")) moveFocus(key.slice(5), e);
});

/** Arrow keys go to the nearest button in that direction, for a remote or a keyboard on the couch. */
function moveFocus(direction, event) {
  const from = document.activeElement;
  if (from?.matches("input:not([type=checkbox])") && (direction === "left" || direction === "right" || from.type === "range")) return;
  const root = dialog.open ? dialog : document.querySelector(":popover-open") || document;
  const horizontal = direction === "left" || direction === "right", forward = direction === "right" || direction === "down" ? 1 : -1;
  const at = from && from !== document.body && root.contains(from) ? from.getBoundingClientRect() : null;
  let best, bestScore = Infinity;
  for (const element of root.querySelectorAll("button:not(:disabled), input:not(:disabled)")) {
    if (element === from || element.tabIndex < 0 || !element.checkVisibility()) continue;
    const box = element.getBoundingClientRect();
    if (!at) { best = element; break; }
    const ahead = horizontal ? (forward > 0 ? box.left - at.right : at.left - box.right) : (forward > 0 ? box.top - at.bottom : at.top - box.bottom);
    if (ahead < -4) continue;
    const aside = horizontal ? Math.max(0, box.top - at.bottom, at.top - box.bottom) : Math.max(0, box.left - at.right, at.left - box.right);
    const score = Math.max(0, ahead) + aside * 3 + (horizontal ? Math.abs(box.top - at.top) : Math.abs(box.left - at.left)) * .1;
    if (score < bestScore) { best = element; bestScore = score; }
  }
  if (!best) return;
  event.preventDefault();
  best.focus({ focusVisible: true });
  best.scrollIntoView({ block: "nearest" });
}

addEventListener("contextmenu", e => { if (!e.target.closest("input")) e.preventDefault(); });
send("loaded");
