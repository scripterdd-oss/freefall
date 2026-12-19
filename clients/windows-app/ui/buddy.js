// The buddy: a small Drop by the mouse that shows what Freefall does. A port
// of the Mac app's buddy: the same shape, colours, motion and timings.
// Rust sends global screen pixels. This window covers one screen, so a point
// is drawn at (point - the window's corner) / its scale. The window never
// takes a click: Rust makes it click-through.
"use strict";
const { listen } = window.__TAURI__.event;
const { invoke } = window.__TAURI__.core;

const $ = (id) => document.getElementById(id);
const OFFSET = { x: 24, y: 20 }; // the tip, from the mouse
const BODY = 13; // the body's centre, from the tip (both ways)
const K = 120;
const DAMP = 2 * Math.sqrt(K) * 0.72;
const FAR = 240; // coming back from farther than this: fly, not spring
const HOLD = 1; // seconds the Drop stays where a step acted
const TRAIL = 12;
const TRAIL_GAP = 0.022;
const RIPPLE = 0.6;
const BURST = 0.6;
const SHAKE = 0.4;
const BREATH = 3.6;
const REST = 20; // nothing new this long: stop breathing, draw nothing
const LONG = 34; // longer state texts go in the bubble
const WORD = { done: "Done", error: "Error", hint: "" };
const reduced = matchMedia("(prefers-reduced-motion: reduce)");

let screen = { x: 0, y: 0, scale: 1 };
let follow = true;
let state = "idle";
let tip = null; // the Drop's tip, in this window's CSS pixels
let vel = { x: 0, y: 0 };
let pointer = null;
let flight = null;
let lastFlight = null;
let followed = false;
let holdUntil = 0;
const ripples = [];
let level = 0;
let levelTo = 0;
let burstAt = -9;
let shakeAt = -9;
let bubble = null; // { kind, text, t0, typed }
let bubbleTimer = 0;
let ask = null; // { secs, t0 }
let breathFrom = 0;
let breathing = false;
let activeAt = 0;
let raf = 0;
let lastT = 0;

const now = () => performance.now() / 1000;
const clamp = (v, a, b) => Math.min(b, Math.max(a, v));
const ease = (u) => (u < 0.5 ? 4 * u * u * u : 1 - Math.pow(-2 * u + 2, 3) / 2);
const local = (x, y) => ({ x: (x - screen.x) / screen.scale, y: (y - screen.y) / screen.scale });

const trail = [];
for (let i = 0; i < TRAIL; i++) {
  const d = document.createElement("div");
  d.className = "abs trail";
  $("trail").append(d);
  trail.push(d);
}

// Something happened: draw until things settle.
function wake() {
  const t = now();
  activeAt = t;
  if (!breathing) {
    breathing = true;
    breathFrom = t + 2;
  }
  if (!raf) {
    lastT = t;
    raf = requestAnimationFrame(frame);
  }
}

function frame() {
  raf = 0;
  const t = now();
  const dt = Math.min(0.05, Math.max(0, t - lastT));
  lastT = t;
  const more = step(t, dt);
  draw(t);
  if (more) raf = requestAnimationFrame(frame);
}

// Whether the Drop goes after the mouse now.
function following(t) {
  if (!pointer || flight || t < holdUntil) return false;
  if (state === "working" || state === "waiting") return false;
  // Follow off: it stays put until a task starts.
  if (!follow && (state === "idle" || state === "hint")) return false;
  return true;
}

function fly(to, kind, drive) {
  const t = now();
  if (!tip || reduced.matches) {
    tip = { ...to };
    land(kind, drive, t);
    return;
  }
  const from = flight ? pose(flight, t).tip : { ...tip };
  const dx = to.x - from.x;
  const dy = to.y - from.y;
  const d = Math.hypot(dx, dy);
  if (d < 1) {
    tip = { ...to };
    flight = null;
    land(kind, drive, t);
    return;
  }
  // Bow up the screen, more for a longer flight.
  let nx = -dy / d;
  let ny = dx / d;
  if (ny > 0 || (ny === 0 && nx > 0)) {
    nx = -nx;
    ny = -ny;
  }
  const lift = Math.min(d * 0.22, 110);
  const c = { x: (from.x + to.x) / 2 + nx * lift, y: (from.y + to.y) / 2 + ny * lift };
  // A step that really acts waits for no one: a quicker flight.
  const dur = drive ? clamp(d / 1400, 0.3, 0.7) : clamp(d / 900, 0.55, 1.2);
  flight = { p0: from, c, p1: { ...to }, t0: t, dur, kind, drive };
  lastFlight = flight;
  vel = { x: 0, y: 0 };
}

function land(kind, drive, t) {
  if (kind !== "point") return;
  ripples.push({ x: tip.x, y: tip.y, t0: t, plan: !drive });
  holdUntil = t + HOLD;
}

// Where a flight is at time t: the tip, the tilt and the size.
function pose(f, t) {
  const s = clamp((t - f.t0) / f.dur, 0, 1);
  const u = ease(s);
  const a = (1 - u) * (1 - u);
  const b = 2 * (1 - u) * u;
  const c = u * u;
  const tipAt = {
    x: a * f.p0.x + b * f.c.x + c * f.p1.x,
    y: a * f.p0.y + b * f.c.y + c * f.p1.y,
  };
  const tx = 2 * (1 - u) * (f.c.x - f.p0.x) + 2 * u * (f.p1.x - f.c.x);
  const ty = 2 * (1 - u) * (f.c.y - f.p0.y) + 2 * u * (f.p1.y - f.c.y);
  // The tip points up and left: turn it along the flight.
  let angle = (Math.atan2(ty, tx) * 180) / Math.PI + 135;
  while (angle > 180) angle -= 360;
  while (angle <= -180) angle += 360;
  const arc = Math.sin(Math.PI * u);
  return { tip: tipAt, s, tilt: clamp(angle * arc, -40, 40), scale: 1 + 0.12 * arc };
}

let shown = { tilt: 0, scale: 1 };

function step(t, dt) {
  let more = false;
  if (flight) {
    const p = pose(flight, t);
    tip = p.tip;
    shown = { tilt: p.tilt, scale: p.scale };
    if (p.s >= 1) {
      const f = flight;
      flight = null;
      shown = { tilt: 0, scale: 1 };
      land(f.kind, f.drive, t);
    }
    more = true;
  }
  const chasing = following(t);
  if (chasing) {
    const to = { x: pointer.x + OFFSET.x, y: pointer.y + OFFSET.y };
    if (!tip || reduced.matches) {
      tip = to;
      vel = { x: 0, y: 0 };
    } else if (!followed && Math.hypot(to.x - tip.x, to.y - tip.y) > FAR) {
      // Back to the mouse from far away: a flight, not a dash.
      fly(to, "return", false);
      more = true;
    } else {
      for (let left = dt; left > 0; left -= 1 / 240) {
        const h = Math.min(left, 1 / 240);
        vel.x += (K * (to.x - tip.x) - DAMP * vel.x) * h;
        vel.y += (K * (to.y - tip.y) - DAMP * vel.y) * h;
        tip.x += vel.x * h;
        tip.y += vel.y * h;
      }
      const far = Math.hypot(to.x - tip.x, to.y - tip.y);
      if (far < 0.3 && Math.hypot(vel.x, vel.y) < 2) {
        tip = to;
        vel = { x: 0, y: 0 };
      } else {
        more = true;
      }
    }
  }
  followed = chasing && !flight;
  if (t < holdUntil) more = true;

  // The microphone level: quick up, slow down.
  const to = state === "listening" ? levelTo : 0;
  const tau = to > level ? 0.04 : 0.18;
  level += (to - level) * (1 - Math.exp(-dt / tau));
  if (state === "listening" || level > 0.002) more = true;

  while (ripples.length && t - ripples[0].t0 > RIPPLE) ripples.shift();
  if (ripples.length) more = true;
  if (lastFlight && t - (lastFlight.t0 + lastFlight.dur) < TRAIL * TRAIL_GAP) more = true;
  if (t - burstAt < BURST || t - shakeAt < SHAKE) more = true;
  if (bubble && !bubble.typed) more = true;

  // Breathing, until nothing new happened for a while, then stop at the
  // end of a breath so the next one starts smoothly.
  if (breathing && !reduced.matches) {
    if (t - activeAt > REST && t > breathFrom) {
      const end = breathFrom + Math.ceil((activeAt + REST - breathFrom) / BREATH) * BREATH;
      if (t >= end) breathing = false;
    }
    if (breathing) more = true;
  } else {
    breathing = false;
  }
  typeBubble(t);
  return more;
}

function ringAt(el, s, opacity) {
  el.setAttribute("transform", `matrix(${s} 0 0 ${s} ${16 - 16 * s} ${16 - 16 * s})`);
  el.setAttribute("opacity", opacity);
}

function draw(t) {
  const root = $("root");
  if (!tip) {
    root.style.visibility = "hidden";
    return;
  }
  const W = innerWidth;
  const H = innerHeight;
  const here = tip.x > -60 && tip.y > -60 && tip.x < W + 60 && tip.y < H + 60;
  root.style.visibility = here ? "visible" : "hidden";
  if (!here) return;

  let dx = 0;
  let dy = 0;
  let scale = shown.scale;
  const calm = !flight && state !== "working" && state !== "listening" && state !== "thinking";
  if (calm && breathing && t > breathFrom) {
    const b = (1 - Math.cos((2 * Math.PI * (t - breathFrom)) / BREATH)) / 2;
    scale *= 1 + 0.035 * b;
    dy -= 1.5 * b;
  }
  const sk = t - shakeAt;
  if (sk < SHAKE && !reduced.matches) dx += 6 * Math.sin((sk / SHAKE) * 3 * 2 * Math.PI) * (1 - sk / SHAKE);
  $("drop").style.transform =
    `translate(${tip.x - 3 + dx}px, ${tip.y - 3 + dy}px) rotate(${shown.tilt}deg) scale(${scale})`;

  // Listening: two rings that grow with the voice.
  const hear = state === "listening" ? 1 : 0;
  ringAt($("ring1"), 1 + level * 0.9, 0.55 * hear);
  ringAt($("ring2"), 1.3 + level * 1.3, 0.22 * hear);
  const b = t - burstAt;
  if (b < BURST) ringAt($("burst"), 0.6 + 1.6 * (b / BURST), 0.5 * (1 - b / BURST));
  else $("burst").setAttribute("opacity", 0);

  // The trail: where the body was, 22 ms apart.
  const f = lastFlight;
  for (let i = 0; i < TRAIL; i++) {
    const el = trail[i];
    const ti = t - (i + 1) * TRAIL_GAP;
    if (!f || reduced.matches || ti < f.t0 || ti >= f.t0 + f.dur) {
      el.style.opacity = 0;
      continue;
    }
    const k = (i + 1) / TRAIL;
    const p = pose(f, ti).tip;
    const size = 7 - 6 * k;
    el.style.width = el.style.height = size + "px";
    el.style.transform = `translate(${p.x + BODY - size / 2}px, ${p.y + BODY - size / 2}px)`;
    el.style.opacity = 0.45 * (1 - k);
  }

  // Ripples where a step acts: solid when it really acts, dashed when only
  // planned.
  const pool = $("ripples");
  while (pool.children.length < ripples.length) {
    const r = document.createElement("div");
    r.className = "abs ripple";
    pool.append(r);
  }
  [...pool.children].forEach((el, i) => {
    const r = ripples[i];
    if (!r) {
      el.style.opacity = 0;
      return;
    }
    const k = (t - r.t0) / RIPPLE;
    el.classList.toggle("plan", r.plan);
    el.style.transform = `translate(${r.x - 13}px, ${r.y - 13}px) scale(${0.4 + 1.2 * k})`;
    el.style.opacity = 0.7 * (1 - k);
  });

  // The label under the Drop, the bubble beside it.
  const cx = tip.x + BODY + dx;
  const cy = tip.y + BODY + dy;
  const label = $("label");
  label.style.transform = `translate(${cx}px, ${cy + 37}px) translate(-50%, -50%)`;
  const bub = $("bubble");
  const w = bub.offsetWidth;
  const h = bub.offsetHeight;
  // Beside the Drop, or above it near the right edge: on its left the
  // bubble would cover what the tip points at. Flip by the widest a bubble
  // gets, so it never flips while typing.
  const flip = cx + 16 + 264 + 8 > W;
  bub.classList.toggle("flip", flip);
  const left = flip ? Math.max(8, cx + 17 - w) : cx + 16;
  const top = clamp(flip ? tip.y - 10 - h : cy - h / 2, 8, Math.max(8, H - h - 8));
  bub.style.transform = `translate(${left}px, ${top}px)`;
}

function setLabel(text) {
  const label = $("label");
  $("say").textContent = text;
  label.className = "abs " + state + (text ? " on" : "");
}

function setState(s, text) {
  const t = now();
  if (s !== state) {
    if (s === "done") burstAt = t;
    if (s === "error") shakeAt = t;
    if (state === "waiting") {
      ask = null;
      if (bubble && bubble.kind === "ask") hideBubble();
    }
    state = s;
    breathFrom = t + 2;
  }
  let words = s === "idle" ? "" : text || "";
  if (s in WORD && words.length > LONG) {
    showBubble("note", words);
    words = WORD[s];
  }
  $("drop").className = "abs drop " + s;
  setLabel(words);
  wake();
}

function showBubble(kind, text) {
  clearTimeout(bubbleTimer);
  const typed = kind === "ask" || kind === "heard" || reduced.matches;
  bubble = { kind, text, t0: now(), typed };
  const bub = $("bubble");
  bub.className = "abs on " + kind;
  $("words").textContent = typed ? (kind === "heard" ? `“${text}”` : text) : "";
  if (typed && kind !== "ask") expire();
  wake();
}

// A line types in at 22 ms a letter (under a second in all).
function typeBubble(t) {
  if (!bubble || bubble.typed) return;
  const n = bubble.text.length;
  const each = Math.min(0.022, 0.9 / Math.max(1, n));
  const k = Math.min(n, Math.floor((t - bubble.t0) / each));
  $("words").textContent = bubble.text.slice(0, k);
  if (k >= n) {
    bubble.typed = true;
    expire();
  }
}

// Read time: 3 s and a little more for each word.
function expire() {
  const words = bubble.text.split(/\s+/).filter(Boolean).length;
  const me = bubble;
  bubbleTimer = setTimeout(() => {
    if (bubble === me) hideBubble();
  }, (3 + 0.04 * words) * 1000);
}

function hideBubble() {
  clearTimeout(bubbleTimer);
  bubble = null;
  $("bubble").classList.remove("on");
}

// The countdown on a drive step that waits for Allow.
setInterval(() => {
  if (!ask || state !== "waiting") return;
  const left = Math.max(0, Math.ceil(ask.secs - (now() - ask.t0)));
  setLabel(`Allow or deny in Freefall · ${left} s`);
}, 250);

function handle(p) {
  switch (p.kind) {
    case "state":
      setState(p.state, p.text);
      break;
    case "level":
      levelTo = clamp(Math.sqrt(p.level || 0) * 1.6, 0, 1);
      wake();
      break;
    case "say":
      showBubble("say", p.text);
      break;
    case "heard":
      showBubble("heard", p.text);
      break;
    case "ask":
      setState("waiting", "");
      ask = { secs: p.secs, t0: now() };
      setLabel(`Allow or deny in Freefall · ${Math.ceil(p.secs)} s`);
      showBubble("ask", p.text);
      break;
    case "point":
      fly(local(p.x, p.y), "point", p.drive);
      wake();
      break;
    case "follow":
      follow = p.on;
      wake();
      break;
    case "park":
      tip = local(p.x, p.y);
      flight = null;
      lastFlight = null;
      vel = { x: 0, y: 0 };
      followed = false;
      wake();
      break;
  }
}

async function place() {
  try {
    const s = await invoke("buddy_screen");
    const moved = s.x !== screen.x || s.y !== screen.y || s.scale !== screen.scale;
    screen = { x: s.x, y: s.y, scale: s.scale || 1 };
    follow = s.follow;
    if (s.cursor) {
      pointer = local(s.cursor[0], s.cursor[1]);
      if (!tip || moved) tip = { x: pointer.x + OFFSET.x, y: pointer.y + OFFSET.y };
    }
    wake();
  } catch (e) {
    console.error(e);
  }
}

listen("cursor", ({ payload }) => {
  pointer = local(payload[0], payload[1]);
  wake();
});
listen("buddy", ({ payload }) => handle(payload));
listen("screen", place);
addEventListener("resize", place);
reduced.addEventListener("change", wake);
place();
