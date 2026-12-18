// The popover: shows the brain's state and model, starts or stops it, the
// Dry run / Drive pick, the talk keys and a box for typed requests. A run's
// questions show here too: the consent question, and in Drive the ask card
// before each send, delete, pay or password step.
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const $ = (id) => document.getElementById(id);
const PHASE = {
  stopped: "Brain stopped",
  starting: "Starting the brain",
  running: "Brain running",
};
let phase = "stopped";
// Answers to the last click, shown until the popover hides.
let modeNote = "";
let talkNote = "";
const DRY = "Dry run: Freefall plans and does nothing on your screen.";
const DRIVE = "Drive: Freefall clicks and types for you. It asks before it sends, deletes, pays or types a password. Esc twice stops it.";

function render(s) {
  phase = s.phase;
  $("ver").textContent = "v" + s.version;
  $("brain").className = "card " + s.phase;
  $("phase").textContent = PHASE[s.phase];
  const detail = $("detail");
  detail.classList.toggle("note", Boolean(s.note) && s.phase === "stopped");
  if (s.note) detail.textContent = s.note;
  else if (s.url) detail.textContent = s.url;
  else detail.textContent = s.phase === "starting" ? "Up to a minute the first time." : "Starts on this computer.";
  const toggle = $("toggle");
  toggle.textContent = s.phase === "running" ? "Stop brain" : "Start brain";
  toggle.classList.toggle("stop", s.phase === "running");
  toggle.disabled = s.phase === "starting";
  $("autostart").checked = s.autostart;
  $("model").textContent = "Model: " + s.model;
  renderMode(s);
  renderTalk(s);
}

function renderMode(s) {
  const drive = s.mode === "drive";
  $("dry").setAttribute("aria-pressed", String(!drive));
  $("drive").setAttribute("aria-pressed", String(drive));
  $("drive").classList.toggle("locked", Boolean(s.drive_blocked));
  $("drive").title = s.drive_blocked || "";
  const sub = $("modeSub");
  sub.textContent = modeNote || (drive ? DRIVE : DRY);
  sub.classList.toggle("note", Boolean(modeNote));
}

function renderTalk(s) {
  const t = s.talk;
  const line = $("talkLine");
  line.innerHTML = "";
  const sub = $("talkSub");
  sub.classList.remove("note");
  if (!t.on) {
    line.textContent = "Talk keys are off";
    sub.textContent = "Turn them on in Settings > Voice.";
  } else if (t.problem) {
    line.textContent = "Talk keys don't work";
    sub.textContent = t.problem;
    sub.classList.add("note");
  } else {
    line.append("Hold");
    for (const k of t.keys.split("+")) {
      const kbd = document.createElement("kbd");
      kbd.textContent = k;
      line.append(kbd);
    }
    line.append("and talk");
    sub.textContent = t.last || "Say what you want, then let go.";
  }
  if (talkNote) {
    sub.textContent = talkNote;
    sub.classList.add("note");
  }
  $("debugTalk").style.display = s.debug_talk ? "" : "none";
  $("debugTalk").disabled = s.busy;
  $("go").disabled = s.busy;
  renderAsk(s);
}

function renderAsk(s) {
  const asking = Boolean(s.ask);
  if (asking && $("question").textContent !== s.ask) $("question").textContent = s.ask;
  const confirm = s.ask_kind === "confirm";
  $("askTitle").textContent = confirm ? "Allow this step?" : "Share your screen and voice?";
  $("deny").textContent = confirm ? "Deny" : "Don't share";
  $("accept").textContent = confirm ? "Allow" : "Accept";
  $("askLeft").textContent =
    confirm && s.ask_left != null ? `No answer in ${s.ask_left} s means Deny. Esc twice stops everything.` : "";
  document.body.classList.toggle("asking", asking);
}

async function pick(mode) {
  try {
    await invoke("set_mode", { mode });
    modeNote = "";
  } catch (e) {
    modeNote = String(e);
  }
  refresh();
}
$("dry").addEventListener("click", () => pick("dry-run"));
$("drive").addEventListener("click", () => pick("drive"));

$("typed").addEventListener("submit", async (e) => {
  e.preventDefault();
  const text = $("request").value.trim();
  if (!text) return;
  try {
    talkNote = "";
    await invoke("ask_text", { text });
    $("request").value = "";
  } catch (err) {
    talkNote = String(err);
    refresh();
  }
});

async function refresh() {
  try {
    render(await invoke("get_status"));
  } catch (e) {
    $("detail").textContent = String(e);
  }
}

$("toggle").addEventListener("click", async () => {
  await invoke(phase === "running" ? "stop_brain" : "start");
  refresh();
});

$("autostart").addEventListener("change", async (e) => {
  try {
    e.target.checked = await invoke("autostart", { on: e.target.checked });
  } catch (err) {
    $("detail").textContent = String(err);
    refresh();
  }
});

$("settings").addEventListener("click", () => invoke("open_settings"));
$("debugTalk").addEventListener("click", () => invoke("debug_talk").catch((e) => ($("talkSub").textContent = String(e))));

async function answer(accept) {
  document.body.classList.remove("asking");
  await invoke("test_answer", { accept });
  refresh();
}
$("accept").addEventListener("click", () => answer(true));
$("deny").addEventListener("click", () => answer(false));
listen("talk", refresh);
window.addEventListener("focus", () => {
  modeNote = "";
  talkNote = "";
  refresh();
});
$("quit").addEventListener("click", () => invoke("quit_app"));

document.addEventListener("keydown", (e) => {
  if (e.key === "Escape") invoke("hide_popover");
});

refresh();
setInterval(refresh, 1000);
