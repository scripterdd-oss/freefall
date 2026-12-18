// The setup window: model, key, what leaves the PC, and a dry run.
// The key goes to the app once, on Next, and never comes back to this page.
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const $ = (id) => document.getElementById(id);
let state = null; // get_setup: providers, provider, model, onboarded
let page = 0;
let reached = 0;
let replacing = false;
let testing = false;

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

async function renderPrivacy() {
  const p = current();
  let to = null;
  try {
    to = await invoke("recipient", { provider: p.name, model: chosenModel() });
  } catch (e) {
    showError(e);
  }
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
  for (let i = 0; i < 4; i++) {
    $("p" + i).classList.toggle("on", i === n);
    const tab = document.querySelector(`nav button[data-page="${i}"]`);
    tab.classList.toggle("on", i === n);
    tab.classList.toggle("done", i !== n && i <= reached);
    tab.disabled = i > reached || (i === 1 && !needsKey());
  }
  $("back").style.visibility = n === 0 ? "hidden" : "";
  $("next").textContent = n === 3 ? (state.onboarded ? "Done" : "Finish") : "Next";
  showError("");
  if (n === 1) {
    replacing = false;
    renderKey();
    $("key").focus();
  }
  if (n === 2) renderPrivacy();
  if (n === 3) $("prompt").focus();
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
      show(3);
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
$("accept").addEventListener("click", () => answer(true));
$("deny").addEventListener("click", () => answer(false));
document.querySelectorAll("nav button").forEach((b) =>
  b.addEventListener("click", async () => {
    const to = Number(b.dataset.page);
    // Leaving the model or key page saves it first, as Next does (the
    // model page's Next goes to the key page without saving).
    if (to > page && page < 2 && !(page === 0 && to === 1)) {
      try {
        await save();
      } catch (e) {
        return showError(e);
      }
    }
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
  reached = state.onboarded ? 3 : 0;
  show(0);
})();
