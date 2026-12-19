// The setup window: model, key, voice, what leaves the PC, Drive, and a dry run.
// A key goes to the app once, on Next, and never comes back to this page.
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const $ = (id) => document.getElementById(id);
let state = null; // get_setup: providers, provider, model, onboarded, allow_drive, show_buddy, follow_cursor
let page = 0;
let reached = 0;
let replacing = false;
let testing = false;
let voice = null; // get_voice: voice, keys, openai_key_saved, local, installing, problem
let replacingOpenai = false;
let capturing = false;

const current = () => state.providers.find((p) => p.name === $("providers").dataset.pick);
const isLocal = (p) => p.vendor === "ollama" || p.vendor === "lmstudio";

function showError(e) {
  $("error").textContent = e ? String(e) : "";
}

function renderProviders() {
  const box = $("providers");
  box.innerHTML = "";
  for (const p of state.providers) {
    const label = document.createElement("label");
    label.className = "provider";
    const input = document.createElement("input");
    input.type = "radio";
    input.name = "provider";
    input.value = p.name;
    input.checked = p.name === box.dataset.pick;
    input.setAttribute("aria-label", p.name);
    input.addEventListener("change", () => pickProvider(p.name, ""));
    const b = document.createElement("b");
    b.textContent = p.name === "Demo" ? "Demo (try first)" : p.name;
    if (p.key_saved) {
      const tag = document.createElement("span");
      tag.className = "tag";
      tag.textContent = "key saved";
      b.append(tag);
    }
    const small = document.createElement("small");
    small.textContent = p.hint;
    label.append(input, b, small);
    box.append(label);
  }
}

function pickProvider(name, model) {
  $("providers").dataset.pick = name;
  const p = current();
  $("model").value = model || p.default_model;
  $("model").placeholder = p.default_model;
  $("modelBox").style.display = isLocal(p) || p.vendor === "fake" ? "none" : "";
  $("localBox").style.display = isLocal(p) ? "" : "none";
  replacing = false;
  $("key").value = "";
  showError("");
  if (isLocal(p)) loadLocal(model, p.default_model);
}

// `saved`: the model the settings name (kept even when not installed);
// `fallback`: the default, used only when nothing better is installed.
async function loadLocal(saved, fallback) {
  const p = current();
  const select = $("localModel");
  select.innerHTML = "";
  $("localNote").textContent = "Looking for " + p.name + " on this PC...";
  let models = [];
  try {
    models = await invoke("local_models", { vendor: p.vendor });
  } catch (e) {
    if (current() !== p) return;
    $("localNote").textContent =
      p.name + " is not running. Start it, then press Check again." +
      (p.vendor === "lmstudio" ? " In LM Studio, turn on the local server." : "");
  }
  if (current() !== p) return;
  const running = !$("localNote").textContent.includes("not running");
  const wanted = saved || (models.length ? models[0] : fallback);
  for (const m of models) add(select, m, m);
  if (wanted && !models.includes(wanted)) add(select, wanted, wanted + (running ? " (not installed)" : ""));
  if (wanted) select.value = wanted;
  if (running) {
    $("localNote").textContent = models.length
      ? "Pick a model that can see pictures (a vision model)."
      : p.name + " runs but has no models yet. Add a vision model, then press Check again.";
  }
}

function add(select, value, text) {
  const o = document.createElement("option");
  o.value = value;
  o.textContent = text;
  select.append(o);
}

function chosenModel() {
  const p = current();
  if (isLocal(p)) return $("localModel").value || "";
  if (p.vendor === "fake") return "";
  return $("model").value.trim();
}

function renderKey() {
  const p = current();
  $("keyTitle").textContent = "Your " + p.name + " key";
  $("keyHint").textContent = p.hint;
  const saved = p.key_saved && !replacing;
  $("keySaved").style.display = saved ? "" : "none";
  $("keyBox").style.display = saved ? "none" : "";
}

// The voice page. The talk keys and the choice are saved as soon as they
// change; an OpenAI key on Next or Enter.
const VOICE_LINE = {
  local: "Your voice stays on this PC: it becomes text here. Only the text goes to the model.",
  openai: "Your recording goes to OpenAI to become text. The text goes to the model.",
  off: "Talk keys are off: Freefall never records you.",
};

const pickedVoice = () => document.querySelector('input[name="voice"]:checked')?.value || "local";

function showKeys(text) {
  const box = $("keys");
  box.innerHTML = "";
  for (const k of text.split("+")) {
    const kbd = document.createElement("kbd");
    kbd.textContent = k;
    box.append(kbd);
  }
}

async function loadVoice() {
  try {
    voice = await invoke("get_voice");
  } catch (e) {
    showError(e);
    return;
  }
  const radio = document.querySelector(`input[name="voice"][value="${voice.voice}"]`);
  if (radio) radio.checked = true;
  if (page === 2) renderVoice();
}

const LOCAL_STATUS = {
  ready: ["ok", "The speech model is ready on this PC."],
  missing: ["", "Not downloaded yet."],
  "needs-runtime": ["err", "This install has no speech runtime. Pick OpenAI for now."],
  unavailable: ["err", "This brain's Python cannot run the speech model. Pick OpenAI for now."],
  unknown: ["err", "Could not check the speech model."],
};

function renderVoice() {
  if (!voice) {
    $("keys").textContent = "Loading...";
    return;
  }
  if (!capturing) showKeys(voice.keys);
  $("keysNote").textContent = voice.problem
    ? voice.problem
    : "Other apps don't get these keys while Freefall runs. Esc while holding cancels.";
  $("keysNote").className = voice.problem ? "err" : "muted";
  const v = pickedVoice();
  $("localCard").style.display = v === "local" ? "" : "none";
  $("openaiCard").style.display = v === "openai" ? "" : "none";
  const [cls, text] = voice.installing
    ? ["", "Downloading the speech model..."]
    : LOCAL_STATUS[voice.local] || LOCAL_STATUS.unknown;
  $("localStatus").className = cls;
  $("localStatus").textContent = text;
  $("install").style.display = voice.local === "missing" && !voice.installing ? "" : "none";
  $("progress").classList.toggle("on", Boolean(voice.installing));
  const saved = voice.openai_key_saved && !replacingOpenai;
  $("openaiSaved").style.display = saved ? "" : "none";
  $("openaiBox").style.display = saved ? "none" : "";
  renderWake();
}

// Settings > Voice > Listen for "freefall": saved at once. It needs the
// voice on and the speech model on this PC, whichever voice is picked.
const WAKE_ON =
  'Say "freefall, open Notepad". The microphone stays on. Each phrase is checked on this PC and dropped unless it starts with "freefall".';

function renderWake() {
  const off = voice.voice === "off";
  $("wakeWord").checked = Boolean(voice.wake);
  $("wakeWord").disabled = off;
  $("wakeNote").textContent =
    voice.wake_problem ||
    (voice.wake ? WAKE_ON : off ? "Turn the voice on first." : "Off. Needs the speech model on this PC (On this PC above).");
  $("wakeNote").className = voice.wake_problem ? "err" : "muted";
}

async function setWake(on) {
  showError("");
  try {
    await invoke("set_wake", { on });
  } catch (e) {
    showError(e);
  }
  await refreshWake();
}

async function refreshWake() {
  try {
    const fresh = await invoke("get_voice");
    voice.wake = fresh.wake;
    voice.wake_problem = fresh.wake_problem;
  } catch (e) {
    showError(e);
  }
  renderVoice();
}

// Save the voice settings, with the pasted OpenAI key when there is one.
async function saveVoice() {
  const v = pickedVoice();
  const typed = $("openaiKey").value.trim();
  const key = v === "openai" && typed ? typed : null;
  const keys = await invoke("save_voice", { voice: v, keys: voice.keys, key });
  $("openaiKey").value = "";
  voice.voice = v;
  voice.keys = keys;
  voice.problem = null;
  if (key) {
    voice.openai_key_saved = true;
    replacingOpenai = false;
    const openai = state.providers.find((p) => p.key_env === "OPENAI_API_KEY");
    if (openai) openai.key_saved = true;
    renderProviders();
  }
  // Voice off stops the listening for "freefall"; on again, it comes back.
  await refreshWake();
}

// The new talk keys: the next key pressed with Ctrl, Alt, Shift or Win.
const CODE_NAMES = {
  Space: "Space", Enter: "Enter", Tab: "Tab", Insert: "Insert", Home: "Home", End: "End",
  PageUp: "PageUp", PageDown: "PageDown", Pause: "Pause", ScrollLock: "ScrollLock",
  Backquote: "`", CapsLock: "CapsLock",
};

function keyName(code) {
  if (CODE_NAMES[code]) return CODE_NAMES[code];
  if (/^Key[A-Z]$/.test(code)) return code.slice(3);
  if (/^Digit[0-9]$/.test(code)) return code.slice(5);
  if (/^F([1-9]|1[0-9]|2[0-4])$/.test(code)) return code;
  return null;
}

async function startCapture() {
  if (capturing) return;
  showError("");
  capturing = true;
  await invoke("talk_pause", { on: true });
  $("keys").classList.add("capture");
  $("keys").textContent = "Press the new keys, or Esc to keep the old ones";
  $("changeKeys").disabled = true;
}

async function endCapture() {
  capturing = false;
  $("keys").classList.remove("capture");
  $("changeKeys").disabled = false;
  await invoke("talk_pause", { on: false });
}

window.addEventListener(
  "keydown",
  async (e) => {
    if (!capturing) return;
    e.preventDefault();
    e.stopPropagation();
    if (e.key === "Escape") {
      await endCapture();
      return renderVoice();
    }
    const name = keyName(e.code);
    if (!name) return; // a modifier alone, or a key Freefall cannot use
    const mods = [e.ctrlKey && "Ctrl", e.altKey && "Alt", e.shiftKey && "Shift", e.metaKey && "Win"].filter(Boolean);
    const text = [...mods, name].join("+");
    const old = voice.keys;
    await endCapture();
    voice.keys = text;
    try {
      await saveVoice();
    } catch (err) {
      voice.keys = old;
      renderVoice();
      showError(err);
    }
  },
  true,
);

async function renderPrivacy() {
  const p = current();
  let to = null;
  try {
    to = await invoke("recipient", { provider: p.name, model: chosenModel() });
  } catch (e) {
    showError(e);
  }
  $("voiceLine").textContent = VOICE_LINE[voice ? voice.voice : "local"];
  $("sendTitle").textContent = "Sent to " + to;
  $("sendList").style.display = to ? "" : "none";
  if (!to) {
    $("sendTitle").textContent =
      p.vendor === "fake"
        ? "Nothing leaves this PC: the Demo model is a script that runs here."
        : "Nothing leaves this PC: " + p.name + " runs here.";
  }
}

function needsKey() {
  return Boolean(current().key_env);
}

function show(n) {
  page = n;
  reached = Math.max(reached, n);
  for (let i = 0; i < 6; i++) {
    $("p" + i).classList.toggle("on", i === n);
    const tab = document.querySelector(`nav button[data-page="${i}"]`);
    tab.classList.toggle("on", i === n);
    tab.classList.toggle("done", i !== n && i <= reached);
    tab.disabled = i > reached || (i === 1 && !needsKey());
  }
  $("back").style.visibility = n === 0 ? "hidden" : "";
  $("next").textContent = n === 5 ? (state.onboarded ? "Done" : "Finish") : "Next";
  showError("");
  if (n === 1) {
    replacing = false;
    renderKey();
    $("key").focus();
  }
  if (n === 2) {
    replacingOpenai = false;
    renderVoice();
  }
  if (n === 2) renderBuddy();
  if (n === 3) renderPrivacy();
  if (n === 4) renderDrive();
  if (n === 5) $("prompt").focus();
}

// Settings > Drive. Turning it on shows what Drive does and waits for
// "Turn on"; turning it off is at once.
function renderDrive() {
  $("allowDrive").checked = state.allow_drive;
  $("driveAsk").classList.remove("on");
  $("driveState").textContent = state.allow_drive
    ? "On. Pick Drive in the popover to use it."
    : "Off. Every request is a dry run.";
  $("driveNote").textContent =
    current().vendor === "fake" ? "The Demo model only plans. Pick a real model on page 1 to drive." : "";
}

async function setDrive(allow) {
  showError("");
  try {
    await invoke("set_drive", { allow });
    state.allow_drive = allow;
  } catch (e) {
    showError(e);
  }
  renderDrive();
}

// Settings > Voice > The buddy: saved at once.
function renderBuddy() {
  $("showBuddy").checked = state.show_buddy;
  $("followCursor").checked = state.follow_cursor;
  $("followCursor").disabled = !state.show_buddy;
}

async function setBuddy() {
  showError("");
  const show = $("showBuddy").checked;
  const follow = $("followCursor").checked;
  try {
    await invoke("set_buddy", { show, follow });
    state.show_buddy = show;
    state.follow_cursor = follow;
  } catch (e) {
    showError(e);
  }
  renderBuddy();
}

// Save the model (and the key, when one was pasted) before leaving pages 1-2.
async function save() {
  const p = current();
  const key = needsKey() && (!p.key_saved || replacing) ? $("key").value.trim() : null;
  await invoke("save_setup", { provider: p.name, model: chosenModel(), key: key || null });
  $("key").value = "";
  if (key) {
    p.key_saved = true;
    replacing = false;
    renderProviders();
  }
}

async function next() {
  showError("");
  try {
    if (page === 0) {
      if (!needsKey()) await save();
      show(needsKey() ? 1 : 2);
    } else if (page === 1) {
      await save();
      show(2);
    } else if (page === 2) {
      if (voice) await saveVoice();
      show(3);
    } else if (page === 3) {
      show(4);
    } else if (page === 4) {
      show(5);
    } else {
      if (testing) return showError("Wait for the test to end, or press Esc twice to stop it.");
      await invoke("finish_setup");
    }
  } catch (e) {
    showError(e);
  }
}

function back() {
  if (page === 2 && !needsKey()) show(0);
  else if (page > 0) show(page - 1);
}

function log(text, cls) {
  const line = document.createElement("div");
  line.textContent = text;
  if (cls) line.className = cls;
  $("log").append(line);
  $("log").scrollTop = $("log").scrollHeight;
}

function setTesting(on) {
  testing = on;
  $("run").disabled = on;
  $("prompt").disabled = on;
  $("run").textContent = on ? "Running..." : "Run test";
}

async function runTest() {
  const text = $("prompt").value.trim() || $("prompt").placeholder;
  $("log").innerHTML = "";
  showError("");
  setTesting(true);
  log("> " + text);
  try {
    await invoke("run_test", { text });
  } catch (e) {
    setTesting(false);
    log(String(e), "bad");
  }
}

function answer(accept) {
  $("ask").classList.remove("on");
  invoke("test_answer", { accept });
}

listen("test", ({ payload }) => {
  const { kind, text } = payload;
  if (kind === "ask") {
    // The core gate's own question; the buttons stand in for its Enter / n line.
    $("question").textContent = text.replace(/\s*Press Enter to accept, or type n and Enter to stop:\s*$/, "");
    $("ask").classList.add("on");
    $("accept").focus();
  } else if (kind === "line") {
    log(text);
  } else {
    $("ask").classList.remove("on");
    log(text, kind === "done" ? "good" : "bad");
    setTesting(false);
  }
});

$("next").addEventListener("click", next);
$("back").addEventListener("click", back);
$("check").addEventListener("click", () => loadLocal($("localModel").value, current().default_model));
$("replace").addEventListener("click", () => {
  replacing = true;
  renderKey();
  $("key").focus();
});
$("remove").addEventListener("click", async () => {
  try {
    await invoke("remove_key", { provider: current().name });
    current().key_saved = false;
    renderProviders();
    renderKey();
  } catch (e) {
    showError(e);
  }
});
$("run").addEventListener("click", runTest);
$("prompt").addEventListener("keydown", (e) => {
  if (e.key === "Enter") runTest();
});
$("key").addEventListener("keydown", (e) => {
  if (e.key === "Enter") next();
});
$("changeKeys").addEventListener("click", startCapture);
document.querySelectorAll('input[name="voice"]').forEach((r) =>
  r.addEventListener("change", async () => {
    showError("");
    renderVoice();
    // OpenAI without a saved key waits for the key (Next or Enter).
    if (!voice || (r.value === "openai" && !voice.openai_key_saved)) return;
    try {
      await saveVoice();
    } catch (e) {
      showError(e);
    }
  }),
);
$("openaiReplace").addEventListener("click", () => {
  replacingOpenai = true;
  renderVoice();
  $("openaiKey").focus();
});
$("openaiKey").addEventListener("keydown", (e) => {
  if (e.key === "Enter") next();
});
$("install").addEventListener("click", async () => {
  showError("");
  try {
    await invoke("install_speech");
    voice.installing = true;
    $("bar").style.width = "0";
    renderVoice();
  } catch (e) {
    showError(e);
  }
});
listen("speech", ({ payload }) => {
  const { kind, value, text } = payload;
  if (!voice) return;
  if (kind === "progress") {
    voice.installing = true;
    $("bar").style.width = Math.round(value * 100) + "%";
    renderVoice();
    $("localStatus").textContent = "Downloading the speech model... " + Math.round(value * 100) + "%";
  } else {
    voice.installing = false;
    voice.local = kind === "ready" ? "ready" : voice.local;
    renderVoice();
    if (kind === "error") showError(text);
  }
});
$("allowDrive").addEventListener("change", (e) => {
  if (e.target.checked) {
    // Not yet: the card says what Drive does and waits for Turn on.
    e.target.checked = false;
    $("driveAsk").classList.add("on");
    $("driveYes").focus();
  } else {
    setDrive(false);
  }
});
$("driveYes").addEventListener("click", () => setDrive(true));
$("showBuddy").addEventListener("change", setBuddy);
$("wakeWord").addEventListener("change", (e) => setWake(e.target.checked));
$("followCursor").addEventListener("change", setBuddy);
$("driveNo").addEventListener("click", renderDrive);
$("accept").addEventListener("click", () => answer(true));
$("deny").addEventListener("click", () => answer(false));
document.querySelectorAll("nav button").forEach((b) =>
  b.addEventListener("click", async () => {
    const to = Number(b.dataset.page);
    // Leaving the model, key or voice page saves it first, as Next does
    // (the model page's Next goes to the key page without saving).
    try {
      if (to > page && page < 2 && !(page === 0 && to === 1)) await save();
      if (page === 2 && to !== 2 && voice && $("openaiKey").value.trim()) await saveVoice();
    } catch (e) {
      return showError(e);
    }
    if (capturing) await endCapture();
    show(to);
  }),
);

(async () => {
  state = await invoke("get_setup");
  $("title").textContent = state.onboarded ? "Freefall settings" : "Set up Freefall";
  document.title = state.onboarded ? "Freefall settings" : "Freefall setup";
  $("providers").dataset.pick = state.provider;
  renderProviders();
  pickProvider(state.provider, state.model);
  reached = state.onboarded ? 5 : 0;
  show(0);
  loadVoice();
})();
