"use strict";

// ---------- Translations ----------
// Populated from GET /i18n on startup and after each WS reconnect (the
// server might be a different one — config vs play — but both expose the
// same dictionary). Falls back to the English text in the HTML / JS source.
const i18n = {
  locale: "en",
  strings: {},
  languages: [],
};

// Translate a key, optionally substituting `%{name}` placeholders. Falls
// back to the key itself when not found.
function t(key, params) {
  const tmpl = i18n.strings[key] || key;
  if (!params) return tmpl;
  return tmpl.replace(/%\{(\w+)\}/g, (_, name) =>
    params[name] !== undefined ? String(params[name]) : `%{${name}}`,
  );
}

// Apply translations to every element in the DOM that has a `data-i18n` (or
// `data-i18n-placeholder` / `data-i18n-title`) attribute. Called once after
// `/i18n` is fetched, and again whenever translations change.
function applyStaticTranslations() {
  document.querySelectorAll("[data-i18n]").forEach((el) => {
    const key = el.getAttribute("data-i18n");
    if (key) el.textContent = t(key);
  });
  document.querySelectorAll("[data-i18n-placeholder]").forEach((el) => {
    const key = el.getAttribute("data-i18n-placeholder");
    if (key) el.placeholder = t(key);
  });
  document.querySelectorAll("[data-i18n-title]").forEach((el) => {
    const key = el.getAttribute("data-i18n-title");
    if (key) el.title = t(key);
  });
  document.documentElement.lang = i18n.locale;
}

async function loadTranslations() {
  try {
    const resp = await fetch("/i18n", { cache: "no-store" });
    if (!resp.ok) return;
    const data = await resp.json();
    i18n.locale = data.locale || "en";
    i18n.strings = data.strings || {};
    i18n.languages = data.languages || [];
    applyStaticTranslations();
    populateLanguageSelector();
  } catch (_) {
    // Keep the source-language defaults in the HTML.
  }
}

function populateLanguageSelector() {
  const sel = document.getElementById("config-language");
  if (!sel) return;
  sel.innerHTML = "";
  i18n.languages.forEach((lang) => {
    const opt = document.createElement("option");
    opt.value = lang.code;
    opt.textContent = `${lang.flag} ${lang.native_name}`;
    sel.appendChild(opt);
  });
  // Match the active locale to one of the listed options. Compare
  // case-insensitively and fall back to the language prefix so that
  // system locales like "en-US" or "de-DE" resolve to "en" / "de".
  const code = (i18n.locale || "en").toLowerCase();
  let match = i18n.languages.find((l) => l.code.toLowerCase() === code);
  if (!match) {
    const prefix = code.split("-")[0];
    match = i18n.languages.find((l) => l.code.toLowerCase() === prefix);
  }
  if (match) sel.value = match.code;
}

// ---------- API client ----------
const api = {
  async json(method, path, body) {
    // cache: "no-store" prevents the browser from returning a stale REST
    // response after an organ switch (the server port is the same but the
    // content behind it isn't). signal aborts in-flight requests when the
    // server signals a restart, so stale replies can't overwrite fresh
    // data loaded from the new server.
    const opts = {
      method,
      headers: {},
      cache: "no-store",
      signal: wsCtrl.abortController?.signal,
    };
    if (body !== undefined) {
      opts.headers["Content-Type"] = "application/json";
      opts.body = JSON.stringify(body);
    }
    const resp = await fetch(path, opts);
    if (!resp.ok) {
      const text = await resp.text().catch(() => "");
      throw new Error(`${method} ${path} → ${resp.status} ${text}`);
    }
    const ct = resp.headers.get("content-type") || "";
    return ct.includes("json") ? resp.json() : resp.text();
  },
  // Mode discovery (works in both config and play servers)
  mode: () => api.json("GET", "/mode"),
  // Play-mode endpoints
  organ: () => api.json("GET", "/organ"),
  stops: () => api.json("GET", "/stops"),
  setStopChannel: (stopId, ch, active) =>
    api.json("POST", `/stops/${stopId}/channels/${ch}`, { active }),
  presets: () => api.json("GET", "/presets"),
  loadPreset: (slot) => api.json("POST", `/presets/${slot}/load`),
  savePreset: (slot, name) =>
    api.json("POST", `/presets/${slot}/save`, { name }),
  panic: () => api.json("POST", "/panic"),
  audioSettings: () => api.json("GET", "/audio/settings"),
  setGain: (value) => api.json("POST", "/audio/gain", { value }),
  setPolyphony: (value) => api.json("POST", "/audio/polyphony", { value }),
  reverbs: () => api.json("GET", "/audio/reverbs"),
  selectReverb: (index) => api.json("POST", "/audio/reverbs/select", { index }),
  setReverbMix: (mix) => api.json("POST", "/audio/reverbs/mix", { mix }),
  recordMidi: (active) => api.json("POST", "/record/midi", { active }),
  recordAudio: (active) => api.json("POST", "/record/audio", { active }),
  console: () => api.json("GET", "/console"),
  consoleAction: (action) => api.json("POST", "/console/action", action),
  consoleMode: (organMode) => api.json("POST", "/console/mode", { organ_mode: organMode }),
  consoleReload: () => api.json("POST", "/console/reload"),
  consolePanels: () => api.json("GET", "/console/panels"),
  consoleKey: (manual, note, on) => api.json("POST", "/console/key", { manual, note, on }),
  tremulants: () => api.json("GET", "/tremulants"),
  setTremulant: (id, active) =>
    api.json("POST", `/tremulants/${encodeURIComponent(id)}`, { active }),
  midiLearnStart: (body) => api.json("POST", "/midi-learn/start", body),
  midiLearnStatus: () => api.json("GET", "/midi-learn"),
  midiLearnCancel: () => api.json("POST", "/midi-learn/cancel"),
  clearStopBinding: (stopId, ch) =>
    api.json("DELETE", `/midi-bindings/stop/${stopId}/${ch}`),
  clearTremulantBinding: (id) =>
    api.json("DELETE", `/midi-bindings/tremulant/${encodeURIComponent(id)}`),
  clearPresetBinding: (slot) =>
    api.json("DELETE", `/midi-bindings/preset/${slot}`),
  organs: () => api.json("GET", "/organs"),
  loadOrgan: (path) => api.json("POST", "/organs/load", { path }),
  // Config-mode endpoints
  configState: () => api.json("GET", "/config"),
  cfgSetAudioDevice: (name) =>
    api.json("POST", "/config/audio-device", { name }),
  cfgSetSampleRate: (rate) =>
    api.json("POST", "/config/sample-rate", { rate }),
  cfgSetIrFile: (path) => api.json("POST", "/config/ir-file", { path }),
  cfgSetOrgan: (path) => api.json("POST", "/config/organ", { path }),
  cfgSetAudioSettings: (body) =>
    api.json("POST", "/config/audio-settings", body),
  cfgUpdateMidiDevice: (body) =>
    api.json("POST", "/config/midi-device", body),
  cfgRescanMidi: () => api.json("POST", "/config/midi/rescan"),
  cfgStart: () => api.json("POST", "/config/start"),
  cfgQuit: () => api.json("POST", "/config/quit"),
  cfgSetLocale: (locale) => api.json("POST", "/config/locale", { locale }),
  cfgBrowse: (path, exts) => {
    const params = new URLSearchParams();
    if (path) params.set("path", path);
    if (exts) params.set("exts", exts);
    const qs = params.toString();
    return api.json("GET", "/config/browse" + (qs ? `?${qs}` : ""));
  },
  cfgAddOrgan: (path, name) =>
    api.json("POST", "/config/library/add-organ", { path, name }),
  cfgRemoveOrgan: (path) =>
    api.json("POST", "/config/library/remove-organ", { path }),
};

// ---------- Toasts ----------
const toastContainer = document.getElementById("toast-container");
function toast(msg, opts = {}) {
  const el = document.createElement("div");
  el.className = "toast" + (opts.error ? " error" : "");
  el.textContent = msg;
  toastContainer.appendChild(el);
  setTimeout(() => el.remove(), opts.duration ?? 2600);
}

// ---------- State ----------
const state = {
  mode: "unknown", // "config" | "play"
  channel: 0,
  stops: [],
  presets: [],
  tremulants: [],
  reverbs: [],
  audio: null,
  config: null, // ConfigStateResponse from /config
};

const wsCtrl = {
  ws: null,
  reconnectTimer: null,
  reconnectDelay: 500,
  openedAt: 0,
  abortController: null,
  modeProbeTimer: null,
};
const WS_DELAY_MAX = 3000;
const WS_DELAY_MIN = 500;
const WS_STABLE_MS = 3000;

// ---------- Mode handling ----------
// Mode discovery deliberately bypasses the shared abort controller. After a
// WS reconnect we *must* learn whether we landed on the config or play
// server before doing anything else; if a stale abort signal cancelled this
// fetch, the page would stay frozen in "unknown" mode and never recover.
async function detectMode() {
  try {
    const resp = await fetch("/mode", { cache: "no-store" });
    if (!resp.ok) return "unknown";
    const m = await resp.json();
    setMode(m.mode);
    return m.mode;
  } catch (_) {
    return "unknown";
  }
}

function setMode(mode) {
  const changed = state.mode !== mode;
  state.mode = mode;
  // Always write the body attribute, even on no-op transitions. The CSS
  // selectors that hide/show the play and config views key off
  // `body[data-mode="…"]`, so any drift between `state.mode` and the
  // attribute would leave the wrong view visible. With the long-lived
  // server it's particularly important that a stale "config" attribute
  // can't survive a transition into play mode.
  document.body.dataset.mode = mode;
  if (changed) {
    // Mode `play` is the authoritative end-of-load: hide the modal even
    // if a final LoadingComplete didn't arrive. Mode `idle` is the
    // transitional state between organs — show the modal eagerly so the
    // user isn't staring at a blank page while the loader spins up.
    if (mode === "play") hideLoadingModal();
    else if (mode === "idle") showLoadingModalPlaceholder();
  }
}

// ---------- Loading progress modal ----------
let loadingModalActive = false;
// On `LoadingComplete` we don't immediately hide the modal — we wait
// briefly so the upcoming play-mode Refetch has a chance to materialize
// the play view, avoiding a flash of blank page. If a new LoadingProgress
// arrives in the meantime (rapid back-to-back reloads), the timer is
// cleared so the modal stays open seamlessly.
const LOADING_HIDE_GRACE_MS = 800;
let loadingHideTimer = null;

function clearLoadingHideTimer() {
  if (loadingHideTimer) {
    clearTimeout(loadingHideTimer);
    loadingHideTimer = null;
  }
}

function handleLoadingProgress(msg) {
  clearLoadingHideTimer();
  const bar = document.getElementById("loading-progress-bar");
  const text = document.getElementById("loading-progress-message");
  const percent = typeof msg.percent === "number" ? msg.percent : 0;
  bar.value = Math.max(0, Math.min(1, percent));
  text.textContent = msg.message || "";
  if (!loadingModalActive) {
    loadingModalActive = true;
    openModal("modal-loading");
  }
}

function showLoadingModalPlaceholder() {
  // Open the modal with empty progress; the next LoadingProgress event
  // will fill in real values.
  if (loadingModalActive) return;
  clearLoadingHideTimer();
  const bar = document.getElementById("loading-progress-bar");
  const text = document.getElementById("loading-progress-message");
  if (bar) bar.value = 0;
  if (text) text.textContent = "";
  loadingModalActive = true;
  openModal("modal-loading");
}

function scheduleLoadingHide() {
  // Called on LoadingComplete — defer the hide so a subsequent mode flip
  // to "play" can take over (which calls hideLoadingModal directly).
  clearLoadingHideTimer();
  loadingHideTimer = setTimeout(() => {
    loadingHideTimer = null;
    hideLoadingModal();
  }, LOADING_HIDE_GRACE_MS);
}

function hideLoadingModal() {
  clearLoadingHideTimer();
  if (!loadingModalActive) return;
  loadingModalActive = false;
  closeModal("modal-loading");
}

// ---------- Tabs (play view) ----------
function setupTabs() {
  const tabs = document.querySelectorAll(".tab[data-tab]");
  const panels = document.querySelectorAll("#play-view .tab-panel");
  tabs.forEach((tab) => {
    tab.addEventListener("click", () => {
      const target = tab.dataset.tab;
      tabs.forEach((t) => t.setAttribute("aria-selected", t === tab));
      panels.forEach((p) =>
        p.classList.toggle("active", p.id === `tab-${target}`)
      );
      if (target === "organs") loadOrgans().catch(() => {});
    });
  });
  // Deep link, e.g. /ui/#console opens the Organ tab.
  const wanted = window.location.hash.replace("#", "");
  const initial = Array.from(tabs).find((t) => t.dataset.tab === wanted);
  if (initial) initial.click();
}

// ---------- Tabs (config view) ----------
function setupConfigTabs() {
  const tabs = document.querySelectorAll(".config-tab[data-config-tab]");
  const panels = document.querySelectorAll("#config-view .config-panel");
  tabs.forEach((tab) => {
    tab.addEventListener("click", () => {
      const target = tab.dataset.configTab;
      tabs.forEach((t) => t.setAttribute("aria-selected", t === tab));
      panels.forEach((p) =>
        p.classList.toggle("active", p.id === `config-tab-${target}`)
      );
    });
  });
}

// ---------- Channel selector ----------
function setupChannelSelect() {
  const sel = document.getElementById("stop-channel-select");
  for (let i = 0; i < 16; i++) {
    const opt = document.createElement("option");
    opt.value = String(i);
    opt.textContent = t("channel_fmt", { num: i + 1 });
    sel.appendChild(opt);
  }
  sel.addEventListener("change", () => {
    state.channel = Number(sel.value);
    renderStops();
  });
}

// ---------- Long-press / right-click helper ----------
function bindActivation(el, { onTap, onLong }) {
  let timer = null;
  let longFired = false;
  let startX = 0;
  let startY = 0;

  const cleanup = () => {
    if (timer) {
      clearTimeout(timer);
      timer = null;
    }
  };

  el.addEventListener("contextmenu", (e) => {
    e.preventDefault();
    if (onLong) onLong(e);
  });

  el.addEventListener("pointerdown", (e) => {
    if (e.pointerType === "mouse" && e.button !== 0) return;
    longFired = false;
    startX = e.clientX;
    startY = e.clientY;
    cleanup();
    timer = setTimeout(() => {
      longFired = true;
      if (onLong) onLong(e);
    }, 500);
  });

  el.addEventListener("pointermove", (e) => {
    if (!timer) return;
    if (Math.abs(e.clientX - startX) > 8 || Math.abs(e.clientY - startY) > 8) {
      cleanup();
    }
  });

  el.addEventListener("pointerup", (e) => {
    if (e.pointerType === "mouse" && e.button !== 0) return;
    cleanup();
    if (!longFired && onTap) onTap(e);
  });

  el.addEventListener("pointercancel", cleanup);
  el.addEventListener("pointerleave", cleanup);
}

// ---------- Modals ----------
function openModal(id) {
  document.getElementById(id).classList.remove("hidden");
}
function closeModal(id) {
  document.getElementById(id).classList.add("hidden");
}
document.querySelectorAll("[data-modal-close]").forEach((btn) => {
  btn.addEventListener("click", () => {
    btn.closest(".modal").classList.add("hidden");
  });
});

// ---------- Organ info (play mode) ----------
async function refreshOrgan() {
  try {
    const o = await api.organ();
    document.getElementById("organ-name").textContent = o.name || "Rusty Pipes";
  } catch (_) {}
}

// ---------- Stops ----------
async function loadStops() {
  state.stops = await api.stops();
  renderStops();
}

const DIVISION_LABELS = {
  HW: "Hauptwerk",
  SW: "Swell",
  Pos: "Positiv",
  BW: "Brustwerk",
  OW: "Oberwerk",
  So: "Solo",
  P: "Pedal",
  Ped: "Pedal",
  GO: "Grand'Organo",
  PT: "Positivo Tergale",
  Gt: "Great",
  Ch: "Choir",
};

function divisionLabel(id) {
  if (!id) return t("default_division_heading");
  const friendly = DIVISION_LABELS[id];
  return friendly ? `${friendly} (${id})` : id;
}

function stopDisplayName(stop) {
  const div = stop.division;
  const name = stop.name || "";
  if (!div) return name;
  const trimmed = name.trimStart();
  if (trimmed.startsWith(div)) {
    const rest = trimmed.slice(div.length);
    if (rest.length === 0) return name;
    const sep = rest.charCodeAt(0);
    if (sep === 32 || sep === 9 || rest[0] === "." || rest[0] === ":") {
      return rest.replace(/^[\s.:]+/, "");
    }
  }
  return name;
}

function renderStops() {
  const container = document.getElementById("stops-container");
  container.innerHTML = "";
  const groups = new Map();
  state.stops.forEach((s) => {
    const key = s.division || "";
    if (!groups.has(key)) groups.set(key, []);
    groups.get(key).push(s);
  });

  for (const [division, stops] of groups) {
    const section = document.createElement("section");
    section.className = "division";
    const h = document.createElement("h3");
    h.textContent = divisionLabel(division);
    section.appendChild(h);

    const grid = document.createElement("div");
    grid.className = "stop-grid";

    stops.forEach((stop) => {
      const tile = document.createElement("div");
      tile.className = "stop-tile";
      const isActive = stop.active_channels.includes(state.channel);
      if (isActive) tile.classList.add("active");
      tile.textContent = stopDisplayName(stop);
      tile.title = `${stop.name} (idx ${stop.index}, ${stop.division || "?"})`;

      bindActivation(tile, {
        onTap: () => toggleStop(stop, !isActive),
        onLong: () => openStopActions(stop),
      });

      grid.appendChild(tile);
    });

    section.appendChild(grid);
    container.appendChild(section);
  }
}

async function toggleStop(stop, active) {
  try {
    await api.setStopChannel(stop.index, state.channel, active);
    const set = new Set(stop.active_channels);
    if (active) set.add(state.channel);
    else set.delete(state.channel);
    stop.active_channels = [...set].sort();
    renderStops();
  } catch (e) {
    toast(t("err_stop_toggle_fmt", { err: e.message }), { error: true });
  }
}

function openStopActions(stop) {
  document.getElementById("stop-actions-title").textContent = stop.name;
  document.getElementById("stop-actions-subtitle").textContent = t(
    "stop_actions_channel_fmt",
    { num: state.channel + 1 },
  );
  const enableBtn = document.getElementById("stop-action-learn-enable");
  const disableBtn = document.getElementById("stop-action-learn-disable");
  const clearBtn = document.getElementById("stop-action-clear");
  enableBtn.onclick = () => {
    closeModal("modal-stop-actions");
    startLearn({
      target: "stop",
      stop_index: stop.index,
      channel: state.channel,
      is_enable: true,
    });
  };
  disableBtn.onclick = () => {
    closeModal("modal-stop-actions");
    startLearn({
      target: "stop",
      stop_index: stop.index,
      channel: state.channel,
      is_enable: false,
    });
  };
  clearBtn.onclick = async () => {
    closeModal("modal-stop-actions");
    try {
      await api.clearStopBinding(stop.index, state.channel);
      toast(
        t("toast_cleared_stop_fmt", {
          name: stop.name,
          num: state.channel + 1,
        }),
      );
    } catch (e) {
      toast(t("err_clear_fmt", { err: e.message }), { error: true });
    }
  };
  openModal("modal-stop-actions");
}

// ---------- Presets ----------
async function loadPresets() {
  state.presets = await api.presets();
  renderPresets();
}

function renderPresets() {
  const grid = document.getElementById("preset-grid");
  grid.innerHTML = "";
  state.presets.forEach((preset) => {
    const tile = document.createElement("div");
    tile.className = "preset-tile";
    if (!preset.occupied) tile.classList.add("empty");
    if (preset.is_last_loaded) tile.classList.add("active");

    const slot = document.createElement("div");
    slot.className = "slot";
    slot.textContent = `F${preset.slot}`;
    const name = document.createElement("div");
    name.className = "name";
    name.textContent = preset.name || t("preset_empty");
    tile.appendChild(slot);
    tile.appendChild(name);

    bindActivation(tile, {
      onTap: () => recallPreset(preset),
      onLong: () => openPresetActions(preset),
    });
    grid.appendChild(tile);
  });
}

async function recallPreset(preset) {
  if (!preset.occupied) {
    openPresetActions(preset);
    return;
  }
  try {
    await api.loadPreset(preset.slot);
    toast(t("toast_loaded_fmt", { name: preset.name || `F${preset.slot}` }));
    await loadStops();
  } catch (e) {
    toast(t("err_load_fmt", { err: e.message }), { error: true });
  }
}

function openPresetActions(preset) {
  document.getElementById("preset-actions-title").textContent = preset.name
    ? t("modal_preset_title_named_fmt", { num: preset.slot, name: preset.name })
    : t("modal_preset_title_fmt", { num: preset.slot });
  const loadBtn = document.getElementById("preset-action-load");
  const saveBtn = document.getElementById("preset-action-save");
  const learnBtn = document.getElementById("preset-action-learn");
  const clearBtn = document.getElementById("preset-action-clear");
  loadBtn.disabled = !preset.occupied;
  loadBtn.onclick = () => {
    closeModal("modal-preset-actions");
    recallPreset(preset);
  };
  saveBtn.onclick = () => {
    closeModal("modal-preset-actions");
    openSavePresetDialog(preset);
  };
  learnBtn.onclick = () => {
    closeModal("modal-preset-actions");
    startLearn({ target: "preset", preset_slot: preset.slot });
  };
  clearBtn.onclick = async () => {
    closeModal("modal-preset-actions");
    try {
      await api.clearPresetBinding(preset.slot);
      toast(t("toast_cleared_preset_fmt", { num: preset.slot }));
    } catch (e) {
      toast(t("err_clear_fmt", { err: e.message }), { error: true });
    }
  };
  openModal("modal-preset-actions");
}

function openSavePresetDialog(preset) {
  document.getElementById("save-preset-slot").textContent = `F${preset.slot}`;
  const input = document.getElementById("save-preset-name");
  input.value = preset.name || "";
  openModal("modal-save-preset");
  setTimeout(() => input.focus(), 50);
  document.getElementById("save-preset-confirm").onclick = async () => {
    const name = input.value.trim();
    if (!name) return;
    try {
      await api.savePreset(preset.slot, name);
      toast(t("toast_saved_fmt", { name }));
      closeModal("modal-save-preset");
      loadPresets();
    } catch (e) {
      toast(t("err_save_fmt", { err: e.message }), { error: true });
    }
  };
}

// ---------- Tremulants ----------
// =============================================================================
// Organ mode (console)
// =============================================================================
async function loadConsole() {
  state.console = await api.console();
  renderConsole();
}

async function consoleAction(action) {
  try {
    state.console = await api.consoleAction(action);
    renderConsole();
  } catch (e) {
    toast(t("console_err_fmt", { err: e.message }), { error: true });
  }
}

async function setConsoleMode(organMode) {
  try {
    state.console = await api.consoleMode(organMode);
    renderConsole();
  } catch (e) {
    toast(t("console_err_fmt", { err: e.message }), { error: true });
  }
}

function consoleButton(label, active, onTap, extraClass) {
  const b = document.createElement("button");
  b.className = "console-item" + (extraClass ? " " + extraClass : "");
  if (active) b.classList.add("active");
  b.textContent = label;
  b.addEventListener("click", onTap);
  return b;
}

// A console button that can have a MIDI event bound to it: tap acts,
// long-press or right-click opens the MIDI-learn menu.
function consoleLearnable(kind, item, active, onTap, extraClass) {
  const b = document.createElement("button");
  b.className = "console-item" + (extraClass ? " " + extraClass : "");
  if (active) b.classList.add("active");
  b.textContent = item.binding ? item.name + " ♪" : item.name;
  if (item.binding) b.title = "MIDI: " + item.binding;
  bindActivation(b, { onTap, onLong: () => openConsoleLearnMenu(kind, item) });
  b.addEventListener("contextmenu", (e) => {
    e.preventDefault();
    openConsoleLearnMenu(kind, item);
  });
  return b;
}

function closeConsoleLearnMenu() {
  const old = document.getElementById("console-learn-menu");
  if (old) old.remove();
}

function openConsoleLearnMenu(kind, item) {
  closeConsoleLearnMenu();
  const overlay = document.createElement("div");
  overlay.id = "console-learn-menu";
  overlay.className = "console-menu-overlay";
  overlay.addEventListener("click", (e) => {
    if (e.target === overlay) closeConsoleLearnMenu();
  });
  const box = document.createElement("div");
  box.className = "console-menu";
  const title = document.createElement("h3");
  title.textContent = item.name;
  box.appendChild(title);
  if (item.binding) {
    const p = document.createElement("p");
    p.className = "muted";
    p.textContent = "MIDI: " + item.binding;
    box.appendChild(p);
  }
  const add = (label, action) => {
    const b = document.createElement("button");
    b.className = "console-item";
    b.textContent = label;
    b.addEventListener("click", () => {
      closeConsoleLearnMenu();
      if (action) consoleAction(action);
    });
    box.appendChild(b);
  };
  const learn = (enable) => ({ action: "learn", target: kind, index: item.index, enable });
  if (kind === "combination") {
    add(t("console_learn_trigger"), learn(true));
  } else {
    add(t("console_learn_on"), learn(true));
    add(t("console_learn_off"), learn(false));
  }
  if (item.binding) {
    add(t("console_learn_clear"), { action: "clear_binding", target: kind, index: item.index });
  }
  add(t("console_learn_cancel"), null);
  overlay.appendChild(box);
  document.body.appendChild(overlay);
}

function consoleGroup(parent, title, items) {
  if (items.length === 0) return;
  const h = document.createElement("h4");
  h.textContent = title;
  parent.appendChild(h);
  const box = document.createElement("div");
  box.className = "console-items";
  items.forEach((el) => box.appendChild(el));
  parent.appendChild(box);
}

function consoleSlider(label, value, max, onInput, suffix) {
  const row = document.createElement("div");
  row.className = "slider-row";
  const name = document.createElement("span");
  name.className = "console-slider-label";
  name.textContent = label;
  const input = document.createElement("input");
  input.type = "range";
  input.min = "0";
  input.max = String(max);
  input.step = "0.01";
  input.value = String(value);
  const out = document.createElement("span");
  out.className = "slider-value";
  out.textContent = Math.round(value * 100) + "%";
  input.addEventListener("input", () => {
    out.textContent = Math.round(parseFloat(input.value) * 100) + "%";
  });
  input.addEventListener("change", () => onInput(parseFloat(input.value)));
  row.appendChild(name);
  row.appendChild(input);
  row.appendChild(out);
  if (suffix) row.appendChild(suffix);
  return row;
}

function renderConsole() {
  const view = state.console;
  const body = document.getElementById("console-body");
  if (!view || !body) return;
  const direct = document.getElementById("console-mode-direct");
  const organ = document.getElementById("console-mode-organ");
  direct.classList.toggle("active", !view.organ_mode);
  organ.classList.toggle("active", view.organ_mode);
  organ.disabled = !view.available;

  // The graphical console, if the organ draws one and it is chosen.
  const hasPanels = !!(view.available && view.organ_mode && panelUi.data && panelUi.data.available);
  const viewSwitch = document.getElementById("console-view");
  if (viewSwitch) {
    viewSwitch.hidden = !hasPanels;
    document.getElementById("console-view-controls").classList.toggle("active", panelUi.view !== "console");
    document.getElementById("console-view-console").classList.toggle("active", panelUi.view === "console");
  }
  if (hasPanels && panelUi.view === "console") {
    renderPanels(body, view);
    return;
  }
  panelUi.root = null;
  body.classList.remove("console-graphic");
  body.innerHTML = "";

  if (!view.available) {
    const p = document.createElement("p");
    p.className = "muted";
    p.textContent = t("console_unavailable");
    body.appendChild(p);
    return;
  }
  body.classList.toggle("console-inactive", !view.organ_mode);

  // Generals, Set and Cancel
  const top = document.createElement("div");
  top.className = "console-top";
  if (view.learning) {
    const banner = document.createElement("div");
    banner.className = "console-learning";
    const text = document.createElement("span");
    text.textContent = t("console_learn_waiting", { name: view.learning.name });
    banner.appendChild(text);
    banner.appendChild(
      consoleButton(t("console_learn_cancel"), false, () => consoleAction({ action: "cancel_learn" }))
    );
    body.appendChild(banner);
  }
  const generalItems = view.generals.map((g) =>
    consoleLearnable("combination", g, false, () => consoleAction({ action: "combination", index: g.index }), "combination")
  );
  const hasCombinations =
    view.has_stepper || view.generals.length > 0 || view.manuals.some((m) => m.divisionals.length > 0);
  if (hasCombinations) {
    generalItems.push(
      consoleButton(t("console_set"), view.capture_armed, () =>
        consoleAction({ action: "set_capture", on: !view.capture_armed }), "set")
    );
  }
  generalItems.push(
    consoleButton(t("console_cancel"), false, () => consoleAction({ action: "cancel" }), "cancel")
  );
  view.switches.forEach((s) => generalItems.push(
    consoleButton(s.name, s.active, () => consoleAction({ action: "set_switch", index: s.index, on: !s.active }))
  ));
  consoleGroup(top, t("console_generals"), generalItems);
  if (view.capture_armed) {
    const hint = document.createElement("p");
    hint.className = "muted";
    hint.textContent = t("console_set_hint");
    top.appendChild(hint);
  }
  body.appendChild(top);

  // One column per manual
  const manuals = document.createElement("div");
  manuals.className = "console-manuals";
  view.manuals.forEach((m) => {
    const col = document.createElement("div");
    col.className = "console-manual";
    const head = document.createElement("div");
    head.className = "console-manual-head";
    const h = document.createElement("h3");
    h.textContent = m.name;
    if (m.held_keys.length > 0) h.classList.add("playing");
    head.appendChild(h);
    const sel = document.createElement("select");
    sel.title = t("console_channel");
    const none = document.createElement("option");
    none.value = "";
    none.textContent = t("console_channel") + ": " + t("console_channel_none");
    sel.appendChild(none);
    for (let c = 0; c < 16; c++) {
      const o = document.createElement("option");
      o.value = String(c);
      o.textContent = t("console_channel") + " " + (c + 1);
      sel.appendChild(o);
    }
    sel.value = m.channel === null || m.channel === undefined ? "" : String(m.channel);
    sel.addEventListener("change", () =>
      consoleAction({
        action: "set_manual_channel",
        index: m.index,
        channel: sel.value === "" ? null : parseInt(sel.value, 10),
      })
    );
    head.appendChild(sel);
    col.appendChild(head);

    consoleGroup(
      col,
      t("console_stops"),
      m.stops.map((s) =>
        consoleLearnable("stop", s, s.active, () => consoleAction({ action: "toggle_stop", index: s.index }))
      )
    );
    consoleGroup(
      col,
      t("console_couplers"),
      m.couplers.map((c) =>
        consoleLearnable("coupler", c, c.active, () => consoleAction({ action: "toggle_coupler", index: c.index }), "coupler")
      )
    );
    consoleGroup(
      col,
      t("console_tremulants"),
      m.tremulants.map((tr) =>
        consoleButton(tr.name, tr.active, () => consoleAction({ action: "toggle_tremulant", id: tr.id }), "coupler")
      )
    );
    consoleGroup(
      col,
      t("console_combinations"),
      m.divisionals.map((d) =>
        consoleLearnable("combination", d, false, () => consoleAction({ action: "combination", index: d.index }), "combination")
      )
    );
    manuals.appendChild(col);
  });
  body.appendChild(manuals);

  // Swell boxes and perspectives
  const extras = document.createElement("div");
  extras.className = "console-extras";
  const listedEnclosures = view.enclosures.filter((e) => !e.unlisted);
  if (listedEnclosures.length > 0) {
    const box = document.createElement("div");
    box.className = "card";
    const h = document.createElement("h3");
    h.textContent = t("console_enclosures");
    box.appendChild(h);
    listedEnclosures.forEach((e) =>
      box.appendChild(
        consoleSlider(e.name, e.position, 1, (v) =>
          consoleAction({ action: "set_enclosure", index: e.index, position: v })
        )
      )
    );
    extras.appendChild(box);
  }
  if (view.perspectives.length > 0) {
    const box = document.createElement("div");
    box.className = "card";
    const h = document.createElement("h3");
    h.textContent = t("console_perspectives");
    box.appendChild(h);
    const hint = document.createElement("p");
    hint.className = "muted";
    hint.textContent = t("console_perspective_hint");
    box.appendChild(hint);
    view.perspectives.forEach((p) => {
      const check = document.createElement("input");
      check.type = "checkbox";
      check.checked = p.enabled;
      check.title = p.loaded ? "" : t("console_not_loaded");
      check.addEventListener("change", () =>
        consoleAction({ action: "set_perspective_enabled", index: p.index, on: check.checked })
      );
      const label = p.loaded ? p.name : p.name + " (" + t("console_not_loaded") + ")";
      box.appendChild(
        consoleSlider(label, p.level, 2, (v) =>
          consoleAction({ action: "set_perspective_level", index: p.index, level: v }), check)
      );
    });
    if (view.needs_reload) {
      const hint2 = document.createElement("p");
      hint2.className = "muted";
      hint2.textContent = t("console_reload_hint");
      box.appendChild(hint2);
      box.appendChild(
        consoleButton(t("console_reload"), false, () => {
          api.consoleReload().catch((e) => toast(t("console_err_fmt", { err: e.message }), { error: true }));
        }, "set")
      );
    }
    extras.appendChild(box);
  }
  body.appendChild(extras);

  const learnHint = document.createElement("p");
  learnHint.className = "muted";
  learnHint.textContent = t("console_learn_hint");
  body.appendChild(learnHint);
}

function setupConsoleControls() {
  const direct = document.getElementById("console-mode-direct");
  const organ = document.getElementById("console-mode-organ");
  if (direct) direct.addEventListener("click", () => setConsoleMode(false));
  if (organ) organ.addEventListener("click", () => setConsoleMode(true));
  const choose = (which) => () => {
    panelUi.view = which;
    try {
      localStorage.setItem("rp-console-view", which);
    } catch (e) {
      // Private browsing: the choice just is not remembered.
    }
    renderConsole();
  };
  const controls = document.getElementById("console-view-controls");
  const graphic = document.getElementById("console-view-console");
  if (controls) controls.addEventListener("click", choose("controls"));
  if (graphic) graphic.addEventListener("click", choose("console"));
  window.addEventListener("resize", fitPanel);
  bindPanelKeyTracking();
}

// =============================================================================
// Graphical console: the panels of the organ definition
// =============================================================================
const panelUi = {
  // Answer of /console/panels for the loaded organ.
  data: null,
  // "controls" (lists) or "console" (panels).
  view: (() => {
    try {
      return localStorage.getItem("rp-console-view") || "controls";
    } catch (e) {
      return "controls";
    }
  })(),
  // Panel shown; null until the default is taken.
  index: null,
  // Root element of the built panel view, while it is on the page.
  root: null,
  // Functions that bring one element in line with the console state.
  updaters: [],
  // Keys held down here: pointer id -> { manual, note }.
  pointers: new Map(),
  // Keys held down here: "manual:note" -> number of pointers on it.
  held: new Map(),
};

async function loadConsolePanels() {
  try {
    panelUi.data = await api.consolePanels();
  } catch (e) {
    panelUi.data = null;
  }
  panelUi.index = null;
  panelUi.root = null;
  if (state.console) renderConsole();
}

function panelImageUrl(number) {
  return `/console/panels/image/${number}?o=${encodeURIComponent(panelUi.data.organ_id || "")}`;
}

function placeAt(el, rect) {
  el.style.left = rect[0] + "px";
  el.style.top = rect[1] + "px";
  el.style.width = rect[2] + "px";
  el.style.height = rect[3] + "px";
}

function panelBox(className, rect) {
  const el = document.createElement("div");
  el.className = className;
  placeAt(el, rect);
  return el;
}

function panelPicture(number, className) {
  const img = document.createElement("img");
  img.className = className;
  img.src = panelImageUrl(number);
  img.alt = "";
  img.draggable = false;
  return img;
}

function panelText(text, origin) {
  const el = panelBox("pg-text", [
    text.rect[0] - origin[0],
    text.rect[1] - origin[1],
    text.rect[2],
    text.rect[3],
  ]);
  el.style.color = `rgb(${text.color.join(",")})`;
  el.style.fontSize = text.size + "px";
  const span = document.createElement("span");
  span.style.maxWidth = text.wrap + "px";
  span.textContent = text.text;
  el.appendChild(span);
  return el;
}

// What the panels need from the console state.
function panelStateOf(view) {
  const st = { stops: new Set(), couplers: new Set(), tremulants: new Set(), switches: new Set(view.engaged_switches), armed: view.capture_armed, held: [], enclosures: [] };
  view.manuals.forEach((m) => {
    m.stops.forEach((s) => s.active && st.stops.add(s.index));
    m.couplers.forEach((c) => c.active && st.couplers.add(c.index));
    m.tremulants.forEach((tr) => tr.active && st.tremulants.add(tr.id));
    st.held[m.index] = new Set(m.held_keys || []);
  });
  (state.tremulants || []).forEach((tr) => tr.active && st.tremulants.add(tr.id));
  view.enclosures.forEach((e) => (st.enclosures[e.index] = e.position));
  return st;
}

function panelElementOn(element, st) {
  if (element.stop !== undefined) return st.stops.has(element.stop);
  if (element.coupler !== undefined) return st.couplers.has(element.coupler);
  if (element.switch !== undefined) return st.switches.has(element.switch);
  return st.tremulants.has(element.tremulant);
}

function panelTargetOn(target, st) {
  switch (target.kind) {
    case "elements":
      return target.elements.length > 0 && target.elements.every((e) => panelElementOn(e, st));
    case "set":
      return st.armed;
    case "fixed":
      return target.on;
    default:
      return false;
  }
}

// Sends console actions one after the other and shows the result without
// rebuilding the panel.
async function panelActions(actions) {
  try {
    for (const action of actions) {
      state.console = await api.consoleAction(action);
    }
    applyPanelState();
  } catch (e) {
    toast(t("console_err_fmt", { err: e.message }), { error: true });
  }
}

function panelButtonTap(button) {
  const target = button.target;
  const st = panelStateOf(state.console);
  switch (target.kind) {
    case "elements": {
      const on = !panelTargetOn(target, st);
      const actions = [];
      target.elements.forEach((e) => {
        if (e.stop !== undefined) actions.push({ action: "set_stop", index: e.stop, on });
        else if (e.coupler !== undefined) actions.push({ action: "set_coupler", index: e.coupler, on });
        else if (e.switch !== undefined) actions.push({ action: "set_switch", index: e.switch, on });
        else if (st.tremulants.has(e.tremulant) !== on) actions.push({ action: "toggle_tremulant", id: e.tremulant });
      });
      return panelActions(actions);
    }
    case "combination":
      return panelActions([{ action: "combination", index: target.index }]);
    case "set":
      return panelActions([{ action: "set_capture", on: !st.armed }]);
    case "cancel":
      return panelActions([{ action: "cancel" }]);
    default:
      return undefined;
  }
}

// Opens the MIDI-learn menu for a button that stands for one stop, coupler
// or combination.
function panelButtonLearn(button) {
  const target = button.target;
  const view = state.console;
  let kind = null;
  let item = null;
  if (target.kind === "combination") {
    kind = "combination";
    const all = view.generals.concat(...view.manuals.map((m) => m.divisionals));
    item = all.find((c) => c.index === target.index);
  } else if (target.kind === "elements" && target.elements.length === 1) {
    const e = target.elements[0];
    if (e.stop !== undefined) {
      kind = "stop";
      item = [].concat(...view.manuals.map((m) => m.stops)).find((s) => s.index === e.stop);
    } else if (e.coupler !== undefined) {
      kind = "coupler";
      item = [].concat(...view.manuals.map((m) => m.couplers)).find((c) => c.index === e.coupler);
    }
  }
  if (kind && item) openConsoleLearnMenu(kind, item);
}

function panelKeyChange(manual, note, on) {
  const id = manual + ":" + note;
  const count = (panelUi.held.get(id) || 0) + (on ? 1 : -1);
  if (count > 0) panelUi.held.set(id, count);
  else panelUi.held.delete(id);
  // Only the first finger on a key presses it and only the last releases it.
  if ((on && count === 1) || (!on && count === 0)) {
    api.consoleKey(manual, note, on).catch(() => {});
  }
  applyPanelState();
}

function panelKeyAt(x, y) {
  const el = document.elementFromPoint(x, y);
  const hit = el && el.closest ? el.closest(".pg-key-hit") : null;
  return hit ? { manual: Number(hit.dataset.manual), note: Number(hit.dataset.note) } : null;
}

function panelReleasePointer(pointerId) {
  const key = panelUi.pointers.get(pointerId);
  if (key) {
    panelUi.pointers.delete(pointerId);
    panelKeyChange(key.manual, key.note, false);
  }
}

function panelReleaseAllKeys() {
  Array.from(panelUi.pointers.keys()).forEach(panelReleasePointer);
}

// A press on a key sounds it; sliding moves on to the next one (see
// bindPanelKeyTracking).
function bindPanelKeys(layer) {
  layer.addEventListener("pointerdown", (e) => {
    if (e.pointerType === "mouse" && e.button !== 0) return;
    const key = panelKeyAt(e.clientX, e.clientY);
    if (!key) return;
    e.preventDefault();
    panelUi.pointers.set(e.pointerId, key);
    panelKeyChange(key.manual, key.note, true);
  });
}

// Follows the pointers that hold keys, wherever they go. Set up once.
function bindPanelKeyTracking() {
  window.addEventListener("pointermove", (e) => {
    const held = panelUi.pointers.get(e.pointerId);
    if (!held) return;
    const key = panelKeyAt(e.clientX, e.clientY);
    if (key && (key.manual !== held.manual || key.note !== held.note)) {
      panelUi.pointers.set(e.pointerId, key);
      panelKeyChange(held.manual, held.note, false);
      panelKeyChange(key.manual, key.note, true);
    }
  });
  const release = (e) => panelReleasePointer(e.pointerId);
  window.addEventListener("pointerup", release);
  window.addEventListener("pointercancel", release);
  window.addEventListener("blur", panelReleaseAllKeys);
}

// A swell pedal: dragging up opens, dragging down closes. A slider that is
// wider than high goes from left to right.
function bindPanelEnclosure(hit, index) {
  let dragging = false;
  let wanted = null;
  let busy = false;
  const send = async () => {
    if (busy || wanted === null) return;
    busy = true;
    const position = wanted;
    wanted = null;
    try {
      state.console = await api.consoleAction({ action: "set_enclosure", index, position });
      applyPanelState();
    } catch (e) {
      // The next movement tries again.
    }
    busy = false;
    send();
  };
  const move = (e) => {
    const box = hit.getBoundingClientRect();
    const along = box.width > 2 * box.height
      ? (e.clientX - box.left) / Math.max(1, box.width)
      : 1 - (e.clientY - box.top) / Math.max(1, box.height);
    wanted = Math.min(1, Math.max(0, along));
    send();
  };
  hit.addEventListener("pointerdown", (e) => {
    if (e.pointerType === "mouse" && e.button !== 0) return;
    dragging = true;
    hit.setPointerCapture(e.pointerId);
    e.preventDefault();
    move(e);
  });
  hit.addEventListener("pointermove", (e) => dragging && move(e));
  const stop = () => (dragging = false);
  hit.addEventListener("pointerup", stop);
  hit.addEventListener("pointercancel", stop);
}

function buildPanel(panel) {
  panelUi.updaters = [];
  const canvas = document.createElement("div");
  canvas.className = "pg-canvas";
  canvas.style.width = panel.width + "px";
  canvas.style.height = panel.height + "px";
  // What reacts to the pointer lies above everything that is drawn.
  const hits = document.createElement("div");
  hits.className = "pg-hits";
  const sharpHits = [];

  panel.elements.forEach((el) => {
    switch (el.type) {
      case "fill": {
        const box = panelBox("pg-fill", el.rect);
        box.style.background = `rgb(${el.color.join(",")})`;
        canvas.appendChild(box);
        break;
      }
      case "image": {
        // As a background the picture repeats when the area is larger.
        const box = panelBox("pg-image", el.rect);
        box.style.backgroundImage = `url("${panelImageUrl(el.image)}")`;
        box.style.backgroundPosition = `${-el.offset[0]}px ${-el.offset[1]}px`;
        canvas.appendChild(box);
        break;
      }
      case "button": {
        const box = panelBox("pg-button", el.rect);
        const offImage = el.off !== null ? el.off : el.on;
        const onImage = el.on !== null ? el.on : el.off;
        if (offImage !== null) {
          box.appendChild(panelPicture(offImage, "pg-off"));
          box.appendChild(panelPicture(onImage, "pg-on"));
        } else {
          box.classList.add(el.piston ? "pg-piston" : "pg-knob");
        }
        if (el.text) box.appendChild(panelText(el.text, el.rect));
        canvas.appendChild(box);
        panelUi.updaters.push((st) => box.classList.toggle("on", panelTargetOn(el.target, st)));
        if (el.target.kind !== "fixed") {
          const rect = el.radius > 0 ? [el.hit[0], el.hit[1], 2 * el.radius, 2 * el.radius] : el.hit;
          const hit = panelBox("pg-hit", rect);
          if (el.radius > 0) hit.style.borderRadius = "50%";
          hit.title = el.name;
          bindActivation(hit, {
            onTap: () => panelButtonTap(el),
            onLong: () => panelButtonLearn(el),
          });
          hits.appendChild(hit);
        }
        break;
      }
      case "enclosure": {
        const box = panelBox("pg-enclosure", el.rect);
        let level = null;
        const frames = el.frames.map((number) => box.appendChild(panelPicture(number, "pg-frame")));
        if (frames.length === 0) {
          box.classList.add("pg-shoe");
          level = box.appendChild(document.createElement("div"));
          level.className = "pg-level";
        }
        if (el.text) box.appendChild(panelText(el.text, el.rect));
        canvas.appendChild(box);
        panelUi.updaters.push((st) => {
          const position = el.enclosure === null ? 0 : st.enclosures[el.enclosure] || 0;
          const shown = Math.round(position * (frames.length - 1));
          frames.forEach((frame, i) => frame.classList.toggle("shown", i === shown));
          if (level) level.style.height = position * 100 + "%";
        });
        if (el.enclosure !== null) {
          const hit = panelBox("pg-hit pg-drag", el.hit);
          hit.title = el.name;
          bindPanelEnclosure(hit, el.enclosure);
          hits.appendChild(hit);
        }
        break;
      }
      case "keyboard": {
        // Keys with pictures are shaped to fit each other and are drawn in
        // their order; plain ones need the sharps on top.
        const plain = el.keys.every((k) => k.off === null && k.on === null);
        const order = plain ? el.keys.filter((k) => !k.sharp).concat(el.keys.filter((k) => k.sharp)) : el.keys;
        order.forEach((key) => {
          const box = panelBox("pg-key", key.rect);
          const offImage = key.off !== null ? key.off : key.on;
          const onImage = key.on !== null ? key.on : key.off;
          if (offImage !== null) {
            box.appendChild(panelPicture(offImage, "pg-off"));
            box.appendChild(panelPicture(onImage, "pg-on"));
          } else {
            box.classList.add(key.sharp ? "pg-sharp" : "pg-natural");
          }
          canvas.appendChild(box);
          const id = el.manual + ":" + key.note;
          panelUi.updaters.push((st) =>
            box.classList.toggle("on", panelUi.held.has(id) || !!(st.held[el.manual] && st.held[el.manual].has(key.note)))
          );
          // Some sets leave gaps between the sensitive areas of their keys;
          // the whole width of the key is used instead.
          const hit = panelBox("pg-hit pg-key-hit", [key.rect[0], key.hit[1], key.rect[2], key.hit[3]]);
          hit.dataset.manual = el.manual;
          hit.dataset.note = key.note;
          if (key.sharp) sharpHits.push(hit);
          else hits.appendChild(hit);
        });
        break;
      }
      case "label": {
        const box = panelBox("pg-label", el.rect);
        if (el.image !== null) box.appendChild(panelPicture(el.image, "pg-off"));
        else if (el.plate) box.classList.add("pg-plate");
        if (el.text) box.appendChild(panelText(el.text, el.rect));
        canvas.appendChild(box);
        break;
      }
      default:
        break;
    }
  });
  // Sharps lie on top of the naturals.
  sharpHits.forEach((hit) => hits.appendChild(hit));
  canvas.appendChild(hits);
  bindPanelKeys(hits);
  return canvas;
}

// Scales the panel to the width of the page and the height of the window.
function fitPanel() {
  const root = panelUi.root;
  if (!root || !panelUi.data) return;
  const panel = panelUi.data.panels[panelUi.index];
  const stage = root.querySelector(".pg-stage");
  const canvas = root.querySelector(".pg-canvas");
  if (!panel || !stage || !canvas) return;
  const width = stage.clientWidth;
  const room = Math.max(240, window.innerHeight - stage.getBoundingClientRect().top - 16);
  const scale = Math.min(width / panel.width, room / panel.height);
  stage.style.height = panel.height * scale + "px";
  canvas.style.transform = `translate(${(width - panel.width * scale) / 2}px, 0) scale(${scale})`;
}

function applyPanelState() {
  if (!panelUi.root || !state.console) return;
  const st = panelStateOf(state.console);
  panelUi.updaters.forEach((update) => update(st));
  const banner = panelUi.root.querySelector(".pg-learning");
  if (banner) {
    const learning = state.console.learning;
    banner.hidden = !learning;
    if (learning) banner.firstChild.textContent = t("console_learn_waiting", { name: learning.name });
  }
}

function renderPanels(body, view) {
  const panels = panelUi.data.panels;
  if (panelUi.index === null || panelUi.index >= panels.length) {
    panelUi.index = Math.min(panelUi.data.default_panel, panels.length - 1);
  }
  if (!panelUi.root || !body.contains(panelUi.root)) {
    panelReleaseAllKeys();
    body.innerHTML = "";
    body.classList.add("console-graphic");
    body.classList.remove("console-inactive");
    const root = document.createElement("div");
    root.className = "pg-root";

    if (panels.length > 1) {
      const tabs = document.createElement("div");
      tabs.className = "console-mode pg-tabs";
      panels.forEach((panel, index) => {
        const tab = document.createElement("button");
        tab.className = "segmented" + (index === panelUi.index ? " active" : "");
        tab.textContent = panel.name;
        tab.addEventListener("click", () => {
          panelUi.index = index;
          panelUi.root = null;
          renderConsole();
        });
        tabs.appendChild(tab);
      });
      root.appendChild(tabs);
    }

    const banner = document.createElement("div");
    banner.className = "console-learning pg-learning";
    banner.hidden = true;
    banner.appendChild(document.createElement("span"));
    banner.appendChild(
      consoleButton(t("console_learn_cancel"), false, () => consoleAction({ action: "cancel_learn" }))
    );
    root.appendChild(banner);

    const stage = document.createElement("div");
    stage.className = "pg-stage";
    stage.appendChild(buildPanel(panels[panelUi.index]));
    root.appendChild(stage);
    body.appendChild(root);
    panelUi.root = root;
    fitPanel();
  }
  applyPanelState();
}

async function loadTremulants() {
  state.tremulants = await api.tremulants();
  renderTremulants();
}

function renderTremulants() {
  const grid = document.getElementById("tremulant-grid");
  grid.innerHTML = "";
  if (state.tremulants.length === 0) {
    const p = document.createElement("p");
    p.className = "muted";
    p.textContent = t("no_tremulants");
    grid.appendChild(p);
    return;
  }
  state.tremulants.forEach((trem) => {
    const tile = document.createElement("div");
    tile.className = "tremulant-tile";
    if (trem.active) tile.classList.add("active");
    tile.textContent = trem.name || trem.id;

    bindActivation(tile, {
      onTap: () => toggleTremulant(trem, !trem.active),
      onLong: () => openTremulantActions(trem),
    });
    grid.appendChild(tile);
  });
}

async function toggleTremulant(trem, active) {
  try {
    await api.setTremulant(trem.id, active);
    trem.active = active;
    renderTremulants();
  } catch (e) {
    toast(t("err_tremulant_fmt", { err: e.message }), { error: true });
  }
}

function openTremulantActions(trem) {
  document.getElementById("tremulant-actions-title").textContent =
    trem.name || trem.id;
  document.getElementById("trem-action-learn-enable").onclick = () => {
    closeModal("modal-tremulant-actions");
    startLearn({
      target: "tremulant",
      tremulant_id: trem.id,
      is_enable: true,
    });
  };
  document.getElementById("trem-action-learn-disable").onclick = () => {
    closeModal("modal-tremulant-actions");
    startLearn({
      target: "tremulant",
      tremulant_id: trem.id,
      is_enable: false,
    });
  };
  document.getElementById("trem-action-clear").onclick = async () => {
    closeModal("modal-tremulant-actions");
    try {
      await api.clearTremulantBinding(trem.id);
      toast(
        t("toast_cleared_tremulant_fmt", { name: trem.name || trem.id }),
      );
    } catch (e) {
      toast(t("err_clear_fmt", { err: e.message }), { error: true });
    }
  };
  openModal("modal-tremulant-actions");
}

// ---------- Organs library (play mode) ----------
async function loadOrgans() {
  const list = await api.organs();
  renderOrgans(list);
}

function renderOrgans(list) {
  const container = document.getElementById("organ-list");
  container.innerHTML = "";
  if (!list || list.length === 0) {
    const p = document.createElement("p");
    p.className = "muted";
    p.textContent = t("organs_none");
    container.appendChild(p);
    return;
  }
  list.forEach((entry) => {
    const item = document.createElement("div");
    item.className = "organ-item";
    if (entry.is_current) item.classList.add("current");

    const meta = document.createElement("div");
    meta.className = "organ-meta";
    const name = document.createElement("div");
    name.className = "name";
    name.textContent = entry.name;
    const path = document.createElement("div");
    path.className = "path";
    path.textContent = entry.path;
    meta.appendChild(name);
    meta.appendChild(path);
    item.appendChild(meta);

    if (entry.is_current) {
      const badge = document.createElement("span");
      badge.className = "badge";
      badge.textContent = t("organ_badge_current");
      item.appendChild(badge);
    }

    item.addEventListener("click", () => requestLoadOrgan(entry));
    container.appendChild(item);
  });
}

// Used in play and in config mode. The server tells all clients to refresh.
async function addOrganToLibrary() {
  const picked = await openFileBrowser({
    title: t("file_browser_title_organ"),
    exts: "organ,orgue,Organ_Hauptwerk_xml,xml",
  });
  if (!picked) return;
  try {
    await api.cfgAddOrgan(picked, null);
    toast(t("config_added_organ_fmt", { path: picked }));
  } catch (e) {
    toast(t("err_update_fmt", { err: e.message }), { error: true });
  }
}

async function requestLoadOrgan(entry) {
  if (entry.is_current) {
    toast(t("organ_already_loaded_fmt", { name: entry.name }));
    return;
  }
  if (!confirm(t("organ_load_confirm_fmt", { name: entry.name }))) return;
  try {
    await api.loadOrgan(entry.path);
    toast(t("organ_loading_fmt", { name: entry.name }));
  } catch (e) {
    toast(t("err_load_fmt", { err: e.message }), { error: true });
  }
}

// ---------- Audio settings (play mode) ----------
async function loadAudio() {
  state.audio = await api.audioSettings();
  state.reverbs = await api.reverbs();
  renderAudio();
  renderRecording();
}

function renderAudio() {
  if (!state.audio) return;
  const a = state.audio;

  const gain = document.getElementById("gain-slider");
  const gainVal = document.getElementById("gain-value");
  gain.value = a.gain;
  gainVal.textContent = a.gain.toFixed(2);

  const poly = document.getElementById("polyphony-slider");
  const polyVal = document.getElementById("polyphony-value");
  if (a.polyphony > Number(poly.max)) poly.max = String(a.polyphony);
  poly.value = a.polyphony;
  polyVal.textContent = String(a.polyphony);

  const reverbSel = document.getElementById("reverb-select");
  reverbSel.innerHTML = "";
  const noneOpt = document.createElement("option");
  noneOpt.value = "-1";
  noneOpt.textContent = t("reverb_disabled");
  reverbSel.appendChild(noneOpt);
  state.reverbs.forEach((r) => {
    const opt = document.createElement("option");
    opt.value = String(r.index);
    opt.textContent = r.name;
    reverbSel.appendChild(opt);
  });
  reverbSel.value = String(a.active_reverb_index ?? -1);

  const mix = document.getElementById("reverb-mix-slider");
  const mixVal = document.getElementById("reverb-mix-value");
  mix.value = a.reverb_mix;
  mixVal.textContent = a.reverb_mix.toFixed(2);
}

function setupAudioControls() {
  const gain = document.getElementById("gain-slider");
  const gainVal = document.getElementById("gain-value");
  gain.addEventListener("input", () => {
    gainVal.textContent = Number(gain.value).toFixed(2);
  });
  gain.addEventListener("change", () => {
    api.setGain(Number(gain.value)).catch((e) =>
      toast(t("err_gain_fmt", { err: e.message }), { error: true }),
    );
  });

  const poly = document.getElementById("polyphony-slider");
  const polyVal = document.getElementById("polyphony-value");
  poly.addEventListener("input", () => {
    polyVal.textContent = String(poly.value);
  });
  poly.addEventListener("change", () => {
    api.setPolyphony(Number(poly.value)).catch((e) =>
      toast(t("err_polyphony_fmt", { err: e.message }), { error: true }),
    );
  });

  const reverbSel = document.getElementById("reverb-select");
  reverbSel.addEventListener("change", () => {
    api.selectReverb(Number(reverbSel.value)).catch((e) =>
      toast(t("err_reverb_fmt", { err: e.message }), { error: true }),
    );
  });

  const mix = document.getElementById("reverb-mix-slider");
  const mixVal = document.getElementById("reverb-mix-value");
  mix.addEventListener("input", () => {
    mixVal.textContent = Number(mix.value).toFixed(2);
  });
  mix.addEventListener("change", () => {
    api.setReverbMix(Number(mix.value)).catch((e) =>
      toast(t("err_mix_fmt", { err: e.message }), { error: true }),
    );
  });
}

// ---------- Recording ----------
function renderRecording() {
  const midiBtn = document.getElementById("record-midi-btn");
  const audioBtn = document.getElementById("record-audio-btn");
  const a = state.audio;
  if (!a) return;
  midiBtn.classList.toggle("on", a.is_recording_midi);
  midiBtn.textContent = a.is_recording_midi
    ? t("rec_midi_stop")
    : t("rec_midi_start");
  audioBtn.classList.toggle("on", a.is_recording_audio);
  audioBtn.textContent = a.is_recording_audio
    ? t("rec_audio_stop")
    : t("rec_audio_start");
}

function setupRecordingControls() {
  document
    .getElementById("record-midi-btn")
    .addEventListener("click", async () => {
      const newState = !state.audio?.is_recording_midi;
      try {
        await api.recordMidi(newState);
        state.audio.is_recording_midi = newState;
        renderRecording();
        toast(
          newState
            ? t("toast_rec_midi_started")
            : t("toast_rec_midi_saved"),
        );
      } catch (e) {
        toast(t("err_recording_fmt", { err: e.message }), { error: true });
      }
    });
  document
    .getElementById("record-audio-btn")
    .addEventListener("click", async () => {
      const newState = !state.audio?.is_recording_audio;
      try {
        await api.recordAudio(newState);
        state.audio.is_recording_audio = newState;
        renderRecording();
        toast(
          newState
            ? t("toast_rec_audio_started")
            : t("toast_rec_audio_saved"),
        );
      } catch (e) {
        toast(t("err_recording_fmt", { err: e.message }), { error: true });
      }
    });
}

// ---------- Panic ----------
document.getElementById("panic-btn").addEventListener("click", async () => {
  try {
    await api.panic();
    toast(t("toast_panic"));
  } catch (e) {
    toast(t("err_panic_fmt", { err: e.message }), { error: true });
  }
});

// ---------- MIDI Learn ----------
let learnAutoCloseHandle = null;
let learnActive = false;

async function startLearn(targetBody) {
  try {
    const resp = await api.midiLearnStart(targetBody);
    document.getElementById("learn-target-label").textContent =
      resp.target_name || "(target)";
    document.getElementById("learn-state-label").textContent = t("learn_waiting");
    document.getElementById("learn-result").textContent = "";
    if (learnAutoCloseHandle) {
      clearTimeout(learnAutoCloseHandle);
      learnAutoCloseHandle = null;
    }
    learnActive = true;
    openModal("modal-learn");
  } catch (e) {
    toast(t("err_learn_fmt", { err: e.message }), { error: true });
  }
}

function handleLearnUpdate(msg) {
  if (!learnActive) return;
  if (msg.state === "captured") {
    document.getElementById("learn-state-label").textContent = t("learn_done");
    document.getElementById("learn-result").textContent =
      msg.event_description || "";
    toast(t("toast_learned_fmt", { event: msg.event_description || "event" }));
    learnActive = false;
    learnAutoCloseHandle = setTimeout(() => closeModal("modal-learn"), 1100);
  } else if (msg.state === "timed_out") {
    document.getElementById("learn-state-label").textContent = t("learn_timed_out");
    learnActive = false;
    learnAutoCloseHandle = setTimeout(() => closeModal("modal-learn"), 1500);
  } else if (msg.state === "idle") {
    learnActive = false;
    closeModal("modal-learn");
  }
}

document.getElementById("learn-cancel").addEventListener("click", async () => {
  learnActive = false;
  if (learnAutoCloseHandle) {
    clearTimeout(learnAutoCloseHandle);
    learnAutoCloseHandle = null;
  }
  try {
    await api.midiLearnCancel();
  } catch (_) {}
  closeModal("modal-learn");
});

// =============================================================================
// CONFIG VIEW
// =============================================================================

async function loadConfigState() {
  state.config = await api.configState();
  renderConfig();
}

function renderConfig() {
  if (!state.config) return;
  const c = state.config;

  // --- Topbar title: always "Configuration" while in config mode ---
  document.getElementById("organ-name").textContent = t("topbar_config");

  // --- Organ list ---
  renderConfigOrgans();

  // --- Audio device combo ---
  const adev = document.getElementById("config-audio-device");
  adev.innerHTML = "";
  const defaultOpt = document.createElement("option");
  defaultOpt.value = "";
  defaultOpt.textContent = t("config_audio_device_default");
  adev.appendChild(defaultOpt);
  c.available_audio_devices.forEach((name) => {
    const opt = document.createElement("option");
    opt.value = name;
    opt.textContent = name;
    adev.appendChild(opt);
  });
  adev.value = c.selected_audio_device_name || "";

  // --- Sample rate combo ---
  const sr = document.getElementById("config-sample-rate");
  sr.innerHTML = "";
  c.available_sample_rates.forEach((rate) => {
    const opt = document.createElement("option");
    opt.value = String(rate);
    opt.textContent = `${rate} Hz`;
    sr.appendChild(opt);
  });
  sr.value = String(c.settings.sample_rate);

  // --- IR file combo ---
  const ir = document.getElementById("config-ir-file");
  ir.innerHTML = "";
  const noneOpt = document.createElement("option");
  noneOpt.value = "";
  noneOpt.textContent = t("config_reverb_none");
  ir.appendChild(noneOpt);
  c.available_ir_files.forEach((entry) => {
    const opt = document.createElement("option");
    opt.value = entry.path;
    opt.textContent = entry.name;
    ir.appendChild(opt);
  });
  ir.value = c.settings.ir_file || "";

  // --- Sliders / toggles ---
  setSliderValue("config-gain", "config-gain-value", c.settings.gain, 2);
  const polySlider = document.getElementById("config-polyphony");
  if (c.settings.polyphony > Number(polySlider.max)) {
    polySlider.max = String(c.settings.polyphony);
  }
  polySlider.value = c.settings.polyphony;
  document.getElementById("config-polyphony-value").textContent = String(
    c.settings.polyphony,
  );
  setSliderValue(
    "config-reverb-mix",
    "config-reverb-mix-value",
    c.settings.reverb_mix,
    2,
  );

  document.getElementById("config-buffer").value =
    c.settings.audio_buffer_frames;
  setSliderValue(
    "config-max-ram",
    "config-max-ram-value",
    c.settings.max_ram_gb,
    1,
  );
  document.getElementById("config-max-ram").disabled = c.settings.precache;

  document.getElementById("config-precache").checked = c.settings.precache;
  const compress = document.getElementById("config-compress-precache");
  compress.checked = c.settings.compress_precache;
  compress.disabled = !c.settings.precache;
  document.getElementById("config-convert-16bit").checked =
    c.settings.convert_to_16bit;
  document.getElementById("config-original-tuning").checked =
    c.settings.original_tuning;

  // --- MIDI device list ---
  renderConfigMidiList();

  // --- Start button ---
  const startBtn = document.getElementById("config-start-btn");
  const warning = document.getElementById("config-start-warning");
  const hasOrgan = !!c.settings.organ_file;
  startBtn.disabled = !hasOrgan;
  warning.style.display = hasOrgan ? "none" : "";
}

function setSliderValue(sliderId, valueId, value, decimals) {
  const slider = document.getElementById(sliderId);
  const label = document.getElementById(valueId);
  slider.value = value;
  if (label) label.textContent = Number(value).toFixed(decimals);
}

// ---------- File browser ----------
// Single shared instance — only one browser modal can be open at a time.
const fileBrowser = {
  exts: null, // comma-separated extensions or null for all files
  parentPath: null,
  // Resolve callback set by openFileBrowser; called with the chosen path
  // (or null if the user cancels by closing the modal).
  resolve: null,
};

async function openFileBrowser({ title, exts, initialPath }) {
  fileBrowser.exts = exts || null;
  document.getElementById("file-browser-title").textContent =
    title || t("file_browser_title");
  await navigateFileBrowser(initialPath || null);
  openModal("modal-file-browser");
  return new Promise((resolve) => {
    fileBrowser.resolve = resolve;
  });
}

async function navigateFileBrowser(path) {
  try {
    const data = await api.cfgBrowse(path, fileBrowser.exts);
    fileBrowser.parentPath = data.parent_path;
    // Show a localized "Drives" label for the synthetic Windows drives
    // view; the underlying current_path is just an internal sentinel.
    const label = data.is_drives_view
      ? t("file_browser_drives_label")
      : data.current_path;
    document.getElementById("file-browser-current-path").value = label;
    renderFileBrowserEntries(data.entries);
  } catch (e) {
    toast(t("err_browse_fmt", { err: e.message }), { error: true });
  }
}

function renderFileBrowserEntries(entries) {
  const container = document.getElementById("file-browser-entries");
  container.innerHTML = "";
  const empty = document.getElementById("file-browser-empty");
  if (!entries || entries.length === 0) {
    empty.classList.remove("hidden");
    return;
  }
  empty.classList.add("hidden");
  entries.forEach((entry) => {
    const row = document.createElement("div");
    row.className = "file-entry " + (entry.is_dir ? "dir" : "file");
    const icon = document.createElement("span");
    icon.className = "icon";
    icon.textContent = entry.is_dir ? "📁" : "📄";
    const name = document.createElement("span");
    name.className = "name";
    name.textContent = entry.name;
    row.appendChild(icon);
    row.appendChild(name);
    if (!entry.is_dir && entry.size != null) {
      const size = document.createElement("span");
      size.className = "size";
      size.textContent = formatFileSize(entry.size);
      row.appendChild(size);
    }
    row.addEventListener("click", () => {
      if (entry.is_dir) {
        navigateFileBrowser(entry.path);
      } else {
        const resolve = fileBrowser.resolve;
        fileBrowser.resolve = null;
        closeModal("modal-file-browser");
        if (resolve) resolve(entry.path);
      }
    });
    container.appendChild(row);
  });
}

function formatFileSize(bytes) {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
}

// Wire the browser's static controls once at startup.
function setupFileBrowser() {
  document.getElementById("file-browser-up").addEventListener("click", () => {
    if (fileBrowser.parentPath) navigateFileBrowser(fileBrowser.parentPath);
  });
  // Cancel resolves with null so callers can distinguish cancellation from
  // a chosen file.
  document
    .querySelectorAll("#modal-file-browser [data-modal-close]")
    .forEach((btn) => {
      btn.addEventListener("click", () => {
        const resolve = fileBrowser.resolve;
        fileBrowser.resolve = null;
        if (resolve) resolve(null);
      });
    });
}

function renderConfigOrgans() {
  const c = state.config;
  const container = document.getElementById("config-organ-list");
  container.innerHTML = "";
  if (!c.organ_library || c.organ_library.length === 0) {
    const p = document.createElement("p");
    p.className = "muted";
    p.textContent = t("config_organs_empty");
    container.appendChild(p);
    return;
  }
  c.organ_library.forEach((entry) => {
    const item = document.createElement("div");
    item.className = "organ-item";
    const isCurrent = entry.path === c.settings.organ_file;
    if (isCurrent) item.classList.add("current");

    const meta = document.createElement("div");
    meta.className = "organ-meta";
    const name = document.createElement("div");
    name.className = "name";
    name.textContent = entry.name;
    const path = document.createElement("div");
    path.className = "path";
    path.textContent = entry.path;
    meta.appendChild(name);
    meta.appendChild(path);
    item.appendChild(meta);

    if (isCurrent) {
      const badge = document.createElement("span");
      badge.className = "badge";
      badge.textContent = t("config_organ_badge_selected");
      item.appendChild(badge);
    }

    // Selecting and removing share the same row, so the remove button
    // stops propagation to avoid also firing the row's selection click.
    const removeBtn = document.createElement("button");
    removeBtn.className = "ghost small organ-remove";
    removeBtn.textContent = "×";
    removeBtn.title = t("config_btn_remove_organ");
    removeBtn.addEventListener("click", async (ev) => {
      ev.stopPropagation();
      if (!confirm(t("config_remove_organ_confirm_fmt", { name: entry.name })))
        return;
      try {
        await api.cfgRemoveOrgan(entry.path);
        toast(t("config_removed_organ_fmt", { name: entry.name }));
      } catch (e) {
        toast(t("err_update_fmt", { err: e.message }), { error: true });
      }
    });
    item.appendChild(removeBtn);

    item.addEventListener("click", async () => {
      try {
        await api.cfgSetOrgan(entry.path);
        // Optimistic local update so the "Selected" badge moves
        // immediately, without waiting for the WS Refetch round-trip.
        if (state.config) {
          state.config.settings.organ_file = entry.path;
          renderConfig();
        }
        toast(t("config_selected_fmt", { name: entry.name }));
      } catch (e) {
        toast(t("err_selection_fmt", { err: e.message }), { error: true });
      }
    });
    container.appendChild(item);
  });
}

function renderConfigMidiList() {
  const c = state.config;
  const container = document.getElementById("config-midi-list");
  container.innerHTML = "";
  if (!c.system_midi_ports || c.system_midi_ports.length === 0) {
    const p = document.createElement("p");
    p.className = "muted";
    p.textContent = t("config_midi_none");
    container.appendChild(p);
    return;
  }
  c.system_midi_ports.forEach((port) => {
    const cfg = c.settings.midi_devices.find((d) => d.name === port.name) || {
      name: port.name,
      enabled: false,
      mapping_mode: "Simple",
      simple_target_channel: 0,
      complex_mapping: Array.from({ length: 16 }, (_, i) => i),
    };

    const wrap = document.createElement("div");
    wrap.className = "config-midi-device";
    if (!cfg.enabled) wrap.classList.add("disabled");

    const header = document.createElement("div");
    header.className = "header";

    const cb = document.createElement("input");
    cb.type = "checkbox";
    cb.checked = !!cfg.enabled;
    cb.addEventListener("change", async () => {
      try {
        await api.cfgUpdateMidiDevice({
          name: port.name,
          enabled: cb.checked,
        });
      } catch (e) {
        toast(t("err_update_fmt", { err: e.message }), { error: true });
      }
    });
    header.appendChild(cb);

    const nameEl = document.createElement("span");
    nameEl.className = "name";
    nameEl.textContent = port.name;
    header.appendChild(nameEl);

    const mapBtn = document.createElement("button");
    mapBtn.className = "ghost small";
    mapBtn.textContent = t("config_midi_map_button");
    mapBtn.addEventListener("click", () => openMidiMappingModal(port.name));
    header.appendChild(mapBtn);

    wrap.appendChild(header);

    const summary = document.createElement("div");
    summary.className = "summary";
    summary.textContent = midiMappingSummary(cfg);
    wrap.appendChild(summary);

    container.appendChild(wrap);
  });
}

function midiMappingSummary(cfg) {
  if (cfg.mapping_mode === "Simple") {
    return t("config_midi_summary_simple_fmt", {
      num: cfg.simple_target_channel + 1,
    });
  }
  const notes = [];
  cfg.complex_mapping.forEach((target, i) => {
    if (target !== i) notes.push(`${i + 1}→${target + 1}`);
  });
  if (notes.length === 0) return t("config_midi_summary_complex_default");
  return t("config_midi_summary_complex_fmt", { notes: notes.join(", ") });
}

function openMidiMappingModal(deviceName) {
  const c = state.config;
  const cfg = c.settings.midi_devices.find((d) => d.name === deviceName);
  if (!cfg) return;
  document.getElementById("midi-mapping-title").textContent = t(
    "midi_modal_title_fmt",
    { name: deviceName },
  );

  const radios = document.querySelectorAll(
    "input[name='midi-mapping-mode']",
  );
  radios.forEach((r) => {
    r.checked = r.value === cfg.mapping_mode;
    r.onchange = async () => {
      if (r.checked) {
        try {
          await api.cfgUpdateMidiDevice({
            name: deviceName,
            mapping_mode: r.value,
          });
          await loadConfigState();
          openMidiMappingModal(deviceName);
        } catch (e) {
          toast(t("err_update_fmt", { err: e.message }), { error: true });
        }
      }
    };
  });

  const simpleSection = document.getElementById("midi-mapping-simple");
  const complexSection = document.getElementById("midi-mapping-complex");
  if (cfg.mapping_mode === "Simple") {
    simpleSection.classList.remove("hidden");
    complexSection.classList.add("hidden");
    const sel = document.getElementById("midi-mapping-simple-channel");
    sel.innerHTML = "";
    for (let i = 0; i < 16; i++) {
      const opt = document.createElement("option");
      opt.value = String(i);
      opt.textContent = t("channel_fmt", { num: i + 1 });
      sel.appendChild(opt);
    }
    sel.value = String(cfg.simple_target_channel);
    sel.onchange = async () => {
      try {
        await api.cfgUpdateMidiDevice({
          name: deviceName,
          simple_target_channel: Number(sel.value),
        });
      } catch (e) {
        toast(t("err_update_fmt", { err: e.message }), { error: true });
      }
    };
  } else {
    simpleSection.classList.add("hidden");
    complexSection.classList.remove("hidden");
    const grid = document.getElementById("midi-mapping-grid");
    grid.innerHTML = "";
    cfg.complex_mapping.forEach((target, i) => {
      const row = document.createElement("div");
      row.className = "row";
      const label = document.createElement("label");
      label.textContent = t("midi_modal_input_fmt", { num: i + 1 });
      const sel = document.createElement("select");
      for (let target2 = 0; target2 < 16; target2++) {
        const opt = document.createElement("option");
        opt.value = String(target2);
        opt.textContent = String(target2 + 1);
        sel.appendChild(opt);
      }
      sel.value = String(target);
      sel.addEventListener("change", async () => {
        const newMap = cfg.complex_mapping.slice();
        newMap[i] = Number(sel.value);
        try {
          await api.cfgUpdateMidiDevice({
            name: deviceName,
            complex_mapping: newMap,
          });
        } catch (e) {
          toast(t("err_update_fmt", { err: e.message }), { error: true });
        }
      });
      row.appendChild(label);
      row.appendChild(sel);
      grid.appendChild(row);
    });
  }

  openModal("modal-midi-mapping");
}

function setupConfigControls() {
  // --- Audio device ---
  document
    .getElementById("config-audio-device")
    .addEventListener("change", async (e) => {
      const name = e.target.value || null;
      try {
        await api.cfgSetAudioDevice(name);
      } catch (err) {
        toast(t("err_audio_device_fmt", { err: err.message }), { error: true });
      }
    });

  // --- Sample rate ---
  document
    .getElementById("config-sample-rate")
    .addEventListener("change", async (e) => {
      try {
        await api.cfgSetSampleRate(Number(e.target.value));
      } catch (err) {
        toast(t("err_sample_rate_fmt", { err: err.message }), { error: true });
      }
    });

  // --- IR file ---
  document
    .getElementById("config-ir-file")
    .addEventListener("change", async (e) => {
      try {
        await api.cfgSetIrFile(e.target.value || null);
      } catch (err) {
        toast(t("err_ir_file_fmt", { err: err.message }), { error: true });
      }
    });

  // --- Reverb mix slider ---
  const mix = document.getElementById("config-reverb-mix");
  const mixVal = document.getElementById("config-reverb-mix-value");
  mix.addEventListener("input", () => {
    mixVal.textContent = Number(mix.value).toFixed(2);
  });
  mix.addEventListener("change", async () => {
    try {
      await api.cfgSetAudioSettings({ reverb_mix: Number(mix.value) });
    } catch (e) {
      toast(t("err_mix_fmt", { err: e.message }), { error: true });
    }
  });

  // --- Gain slider ---
  const gain = document.getElementById("config-gain");
  const gainVal = document.getElementById("config-gain-value");
  gain.addEventListener("input", () => {
    gainVal.textContent = Number(gain.value).toFixed(2);
  });
  gain.addEventListener("change", async () => {
    try {
      await api.cfgSetAudioSettings({ gain: Number(gain.value) });
    } catch (e) {
      toast(t("err_gain_fmt", { err: e.message }), { error: true });
    }
  });

  // --- Polyphony slider ---
  const poly = document.getElementById("config-polyphony");
  const polyVal = document.getElementById("config-polyphony-value");
  poly.addEventListener("input", () => {
    polyVal.textContent = String(poly.value);
  });
  poly.addEventListener("change", async () => {
    try {
      await api.cfgSetAudioSettings({ polyphony: Number(poly.value) });
    } catch (e) {
      toast(t("err_polyphony_fmt", { err: e.message }), { error: true });
    }
  });

  // --- Buffer ---
  document.getElementById("config-buffer").addEventListener("change", async (e) => {
    try {
      await api.cfgSetAudioSettings({
        audio_buffer_frames: Number(e.target.value),
      });
    } catch (err) {
      toast(t("err_buffer_fmt", { err: err.message }), { error: true });
    }
  });

  // --- Max RAM slider ---
  const ram = document.getElementById("config-max-ram");
  const ramVal = document.getElementById("config-max-ram-value");
  ram.addEventListener("input", () => {
    ramVal.textContent = Number(ram.value).toFixed(1);
  });
  ram.addEventListener("change", async () => {
    try {
      await api.cfgSetAudioSettings({ max_ram_gb: Number(ram.value) });
    } catch (e) {
      toast(t("err_ram_fmt", { err: e.message }), { error: true });
    }
  });

  // --- Boolean options ---
  const boolMap = {
    "config-precache": "precache",
    "config-compress-precache": "compress_precache",
    "config-convert-16bit": "convert_to_16bit",
    "config-original-tuning": "original_tuning",
  };
  Object.entries(boolMap).forEach(([elId, field]) => {
    document.getElementById(elId).addEventListener("change", async (e) => {
      try {
        await api.cfgSetAudioSettings({ [field]: e.target.checked });
      } catch (err) {
        toast(t("err_update_fmt", { err: err.message }), { error: true });
      }
    });
  });

  // --- Rescan MIDI ---
  document
    .getElementById("config-rescan-midi")
    .addEventListener("click", async () => {
      try {
        await api.cfgRescanMidi();
        toast(t("config_midi_rescan_done"));
      } catch (e) {
        toast(t("err_rescan_fmt", { err: e.message }), { error: true });
      }
    });

  // --- Start ---
  document
    .getElementById("config-start-btn")
    .addEventListener("click", async () => {
      // Toast first, before issuing the request. The WS will close shortly
      // (when the config server is dropped); if our fetch happens to be
      // aborted by the resulting reconnect logic, AbortError is expected
      // and not user-visible.
      toast(t("toast_loading_organ"));
      try {
        await api.cfgStart();
      } catch (e) {
        if (e.name === "AbortError") return;
        toast(t("err_start_fmt", { err: e.message }), { error: true });
      }
    });

  // --- Quit ---
  document
    .getElementById("config-quit-btn")
    .addEventListener("click", async () => {
      if (!confirm(t("config_quit_confirm"))) return;
      try {
        await api.cfgQuit();
      } catch (e) {
        if (e.name === "AbortError") return;
        toast(t("err_quit_fmt", { err: e.message }), { error: true });
      }
    });

  // --- Add organ button ---
  document
    .getElementById("config-add-organ-btn")
    .addEventListener("click", addOrganToLibrary);

  // --- Browse for IR file ---
  document
    .getElementById("config-browse-ir-btn")
    .addEventListener("click", async () => {
      const picked = await openFileBrowser({
        title: t("file_browser_title_ir"),
        exts: "wav,flac,mp3",
      });
      if (!picked) return;
      try {
        await api.cfgSetIrFile(picked);
        toast(t("config_ir_selected_fmt", { path: picked }));
      } catch (e) {
        toast(t("err_ir_file_fmt", { err: e.message }), { error: true });
      }
    });

  // --- Language selector ---
  document
    .getElementById("config-language")
    .addEventListener("change", async (e) => {
      const code = e.target.value;
      try {
        await api.cfgSetLocale(code);
        // Re-fetch translations and re-render dynamic text. Static
        // `data-i18n` text is updated by applyStaticTranslations() which
        // loadTranslations() calls.
        await loadTranslations();
        if (state.config) renderConfig();
      } catch (err) {
        toast(t("err_update_fmt", { err: err.message }), { error: true });
      }
    });
}

// =============================================================================
// WebSocket
// =============================================================================
function setStatus(state, label) {
  const el = document.getElementById("status-dot");
  if (!el) return;
  el.classList.remove("connected", "connecting", "reconnecting");
  el.classList.add(state);
  el.title = label;
}

function scheduleReconnect() {
  if (wsCtrl.reconnectTimer) return;
  const secs = Math.ceil(wsCtrl.reconnectDelay / 1000);
  setStatus("reconnecting", t("status_reconnecting_fmt", { secs }));
  wsCtrl.reconnectTimer = setTimeout(() => {
    wsCtrl.reconnectTimer = null;
    connectWebSocket();
  }, wsCtrl.reconnectDelay);
  wsCtrl.reconnectDelay = Math.min(wsCtrl.reconnectDelay * 2, WS_DELAY_MAX);
  startModeProbe();
}

function reconnectNow() {
  if (wsCtrl.reconnectTimer) {
    clearTimeout(wsCtrl.reconnectTimer);
    wsCtrl.reconnectTimer = null;
  }
  if (wsCtrl.ws && wsCtrl.ws.readyState === WebSocket.OPEN) return;
  wsCtrl.reconnectDelay = WS_DELAY_MIN;
  connectWebSocket();
}

// While disconnected, periodically probe /mode. When the play server
// finishes loading the organ and starts up on the same port, /mode begins
// responding — at which point we trigger an immediate WS reconnect (skipping
// the exponential-backoff wait) and update the page mode. This is the
// fallback path that recovers the UI even if the WS reconnect stalls.
const MODE_PROBE_INTERVAL_MS = 1500;
function startModeProbe() {
  if (wsCtrl.modeProbeTimer) return;
  wsCtrl.modeProbeTimer = setInterval(async () => {
    if (wsCtrl.ws && wsCtrl.ws.readyState === WebSocket.OPEN) {
      stopModeProbe();
      return;
    }
    try {
      const resp = await fetch("/mode", { cache: "no-store" });
      if (!resp.ok) return;
      const m = await resp.json();
      const newMode = m.mode;
      if (state.mode !== newMode) {
        setMode(newMode);
        // The HTTP server is up; force the WS to attempt reconnection now
        // and load the right view.
        if (newMode === "play") refetchAllPlay();
        else if (newMode === "config") refetchAllConfig();
      }
      // Server is reachable — try WS reconnect immediately.
      reconnectNow();
    } catch (_) {
      // Server still down; keep probing.
    }
  }, MODE_PROBE_INTERVAL_MS);
}
function stopModeProbe() {
  if (wsCtrl.modeProbeTimer) {
    clearInterval(wsCtrl.modeProbeTimer);
    wsCtrl.modeProbeTimer = null;
  }
}

function connectWebSocket() {
  if (wsCtrl.ws) {
    try {
      wsCtrl.ws.onopen =
        wsCtrl.ws.onmessage =
        wsCtrl.ws.onerror =
        wsCtrl.ws.onclose =
          null;
      wsCtrl.ws.close();
    } catch (_) {}
    wsCtrl.ws = null;
  }

  let ws;
  try {
    const proto = location.protocol === "https:" ? "wss:" : "ws:";
    ws = new WebSocket(`${proto}//${location.host}/ws`);
  } catch (_) {
    scheduleReconnect();
    return;
  }
  wsCtrl.ws = ws;
  setStatus("connecting", t("status_connecting"));

  ws.addEventListener("open", () => {
    if (ws !== wsCtrl.ws) return;
    wsCtrl.openedAt = Date.now();
    wsCtrl.reconnectDelay = WS_DELAY_MIN;
    wsCtrl.abortController = new AbortController();
    stopModeProbe();
    setStatus("connected", t("status_connected"));
    // Re-fetch translations on every reconnect: the active locale and
    // string set are the same across config/play servers in this build,
    // but a future build that allows changing the locale at runtime would
    // benefit from the refresh.
    loadTranslations().catch(() => {});
    // The mode might have changed since we last connected (config →
    // play after Start). Re-detect and reload the appropriate state.
    detectMode().then((m) => {
      if (m === "play") {
        refetchAllPlay();
      } else if (m === "config") {
        refetchAllConfig();
      }
    });
  });

  ws.addEventListener("message", (ev) => {
    if (ws !== wsCtrl.ws) return;
    let msg;
    try {
      msg = JSON.parse(ev.data);
    } catch (_) {
      return;
    }
    handleWsMessage(msg);
  });

  ws.addEventListener("close", () => {
    if (ws !== wsCtrl.ws) return;
    wsCtrl.ws = null;
    if (wsCtrl.abortController) {
      try {
        wsCtrl.abortController.abort();
      } catch (_) {}
      wsCtrl.abortController = null;
    }
    if (wsCtrl.openedAt && Date.now() - wsCtrl.openedAt > WS_STABLE_MS) {
      wsCtrl.reconnectDelay = WS_DELAY_MIN;
    }
    wsCtrl.openedAt = 0;
    scheduleReconnect();
  });

  ws.addEventListener("error", () => {});
}

window.addEventListener("online", reconnectNow);
document.addEventListener("visibilitychange", () => {
  if (document.visibilityState === "visible") reconnectNow();
});

function handleWsMessage(msg) {
  switch (msg.type) {
    case "Refetch":
      // The server's mode may have changed (config → idle → play, or
      // play → idle → play during organ reload), so re-detect it before
      // deciding which refetch to run. Translations are reloaded too in
      // case another client changed the active locale.
      Promise.allSettled([loadTranslations(), detectMode()]).finally(() => {
        if (state.mode === "play") {
          refetchAllPlay();
        } else if (state.mode === "config") {
          refetchAllConfig();
        }
        // mode === "idle" / "unknown" → nothing to fetch yet; we wait for
        // the next LoadingProgress / Refetch.
      });
      break;
    case "StopsChanged":
      loadStops().catch(() => {});
      break;
    case "PresetsChanged":
      loadPresets().catch(() => {});
      break;
    case "TremulantsChanged":
      loadTremulants().catch(() => {});
      loadConsole().catch(() => {});
      break;
    case "ConsoleChanged":
      loadConsole().catch(() => {});
      break;
    case "AudioChanged":
      api
        .audioSettings()
        .then((a) => {
          state.audio = a;
          renderAudio();
          renderRecording();
        })
        .catch(() => {});
      break;
    // (No ServerRestarting case — the unified server lives across organ
    // reloads, so the WebSocket no longer drops between modes.)
    case "ReverbsChanged":
      loadAudio().catch(() => {});
      break;
    case "ReverbFailed":
      toast(t("err_reverb_fmt", { err: msg.reason }), { error: true });
      break;
    case "MidiLearn":
      handleLearnUpdate(msg);
      break;
    case "LoadingProgress":
      handleLoadingProgress(msg);
      break;
    case "LoadingComplete":
      // Loading thread has exited. Schedule a deferred hide that yields
      // to a subsequent mode=play transition (which hides immediately).
      scheduleLoadingHide();
      break;
  }
}

function refetchAllPlay() {
  Promise.allSettled([
    refreshOrgan().then(() => loadOrgans().catch(() => {})),
    loadStops(),
    loadPresets(),
    loadTremulants(),
    loadConsole(),
    loadConsolePanels(),
    loadAudio(),
  ]);
}

function refetchAllConfig() {
  loadConfigState().catch(() => {});
}

// =============================================================================
// Init
// =============================================================================
async function init() {
  // Load translations first so subsequent setup uses the localized strings.
  await loadTranslations();

  setupTabs();
  setupConfigTabs();
  setupChannelSelect();
  setupAudioControls();
  setupConsoleControls();
  setupRecordingControls();
  setupConfigControls();
  setupFileBrowser();
  document
    .getElementById("add-organ-btn")
    .addEventListener("click", addOrganToLibrary);

  // Mark initial config-tab as active for visibility logic
  document
    .querySelector(".config-tab[data-config-tab='organ']")
    ?.setAttribute("aria-selected", "true");

  const mode = await detectMode();
  if (mode === "play") {
    await refreshOrgan();
    await Promise.allSettled([
      loadStops(),
      loadPresets(),
      loadTremulants(),
      loadAudio(),
    ]);
  } else if (mode === "config") {
    await loadConfigState().catch(() => {});
  }
  connectWebSocket();
}

init();
