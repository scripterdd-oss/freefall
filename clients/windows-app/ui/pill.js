// The talk pill: what the talk keys are doing. Rust shows and hides it.
const { listen } = window.__TAURI__.event;

const $ = (id) => document.getElementById(id);
let shape = "";

function icon(state) {
  const box = $("icon");
  const want = state === "listen" ? "bars" : state === "think" || state === "work" ? "ring" : "dot";
  if (want === shape) return;
  shape = want;
  box.innerHTML = "";
  if (want === "bars") {
    for (let i = 0; i < 5; i++) {
      const bar = document.createElement("div");
      bar.className = "bar";
      box.append(bar);
    }
  } else {
    const el = document.createElement("div");
    el.className = want;
    box.append(el);
  }
}

// The middle bars move most, like a voice.
const WEIGHT = [0.45, 0.8, 1, 0.8, 0.45];

listen("pill", ({ payload }) => {
  const { state, text, level } = payload;
  $("pill").className = "pill " + state;
  icon(state);
  $("text").textContent = text;
  if (state === "listen") {
    const loud = Math.min(1, Math.sqrt(level || 0) * 1.6);
    document.querySelectorAll(".bar").forEach((bar, i) => {
      bar.style.height = 4 + Math.round(18 * loud * WEIGHT[i]) + "px";
    });
  }
});
