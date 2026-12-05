// Hand-written glue for loamstead.wasm: no bindings generator, just the
// exported functions and a Float64Array view of the shared output buffer.
"use strict";

const LEVEL_COLORS = ["#5f8a2b", "#2a6f97", "#8e44ad", "#5c6b7a", "#138d75", "#7a5c3a", "#34495e"];
const TREE_NAMES = ["R*-tree", "STR", "Hilbert"];
const $ = (id) => document.getElementById(id);
const canvas = $("view");
const ctx = canvas.getContext("2d");

let wasm = null;
const st = {
  mode: "window",
  tree: 0,
  nodes: [],
  byId: new Map(),
  maxLevel: 0,
  points: new Float64Array(0),
  visited: new Set(),
  results: new Set(),
  drag: null,
  knn: null,
  timer: 0,
};

function out(n) {
  return new Float64Array(wasm.memory.buffer, wasm.ls_out_ptr(), n).slice();
}

function size() {
  const r = canvas.getBoundingClientRect();
  return Math.max(50, r.width);
}

function fitCanvas() {
  const dpr = window.devicePixelRatio || 1;
  const s = size();
  canvas.width = Math.round(s * dpr);
  canvas.height = Math.round(s * dpr);
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
}

const PAD = 8;
const toPx = (v) => PAD + v * (size() - 2 * PAD);
const toData = (px) => (px - PAD) / (size() - 2 * PAD);

function loadTree() {
  const m = wasm.ls_nodes(st.tree);
  const a = out(m * 6);
  st.nodes = [];
  st.byId = new Map();
  st.maxLevel = 0;
  for (let i = 0; i < m; i++) {
    const n = { level: a[i * 6], x0: a[i * 6 + 1], y0: a[i * 6 + 2], x1: a[i * 6 + 3], y1: a[i * 6 + 4], id: a[i * 6 + 5] };
    st.nodes.push(n);
    st.byId.set(n.id, n);
    st.maxLevel = Math.max(st.maxLevel, n.level);
  }
  st.nodes.sort((p, q) => q.level - p.level);
  const c = wasm.ls_points();
  st.points = out(c * 2);
  legend();
}

function legend() {
  const parts = [];
  for (let l = st.maxLevel; l >= 0; l--) {
    const name = l === 0 ? "leaves" : l === st.maxLevel ? "root" : "level " + l;
    parts.push(`<span style="--c:${LEVEL_COLORS[l % LEVEL_COLORS.length]}">${name}</span>`);
  }
  parts.push(`<span style="--c:#b4521f">opened by the query</span>`);
  $("legend").innerHTML = parts.join("");
}

function rectPx(n) {
  return [toPx(n.x0), toPx(n.y0), Math.max(1, toPx(n.x1) - toPx(n.x0)), Math.max(1, toPx(n.y1) - toPx(n.y0))];
}

function draw() {
  const s = size();
  ctx.clearRect(0, 0, s, s);
  ctx.fillStyle = "#ffffff";
  ctx.fillRect(0, 0, s, s);
  const highlight = st.knn ? st.knn.expanded : st.visited;
  for (const n of st.nodes) {
    const [x, y, w, h] = rectPx(n);
    if (highlight.has(n.id)) {
      ctx.fillStyle = "rgba(180, 82, 31, 0.14)";
      ctx.fillRect(x, y, w, h);
    }
  }
  for (const n of st.nodes) {
    const [x, y, w, h] = rectPx(n);
    ctx.strokeStyle = highlight.has(n.id) ? "#b4521f" : LEVEL_COLORS[n.level % LEVEL_COLORS.length];
    ctx.globalAlpha = highlight.has(n.id) ? 1 : 0.75;
    ctx.lineWidth = n.level === 0 ? 1 : 1 + n.level * 0.6;
    ctx.strokeRect(x, y, w, h);
  }
  ctx.globalAlpha = 1;
  const pts = st.points;
  const reported = st.knn ? st.knn.reported : st.results;
  ctx.fillStyle = "#1d232a";
  for (let i = 0; i < pts.length / 2; i++) {
    const x = toPx(pts[2 * i]);
    const y = toPx(pts[2 * i + 1]);
    ctx.fillRect(x - 1.25, y - 1.25, 2.5, 2.5);
  }
  ctx.fillStyle = "#b4521f";
  for (const i of reported) {
    const x = toPx(pts[2 * i]);
    const y = toPx(pts[2 * i + 1]);
    ctx.beginPath();
    ctx.arc(x, y, 3.5, 0, Math.PI * 2);
    ctx.fill();
  }
  if (st.drag) {
    const d = st.drag;
    ctx.strokeStyle = "#1d232a";
    ctx.setLineDash([5, 4]);
    ctx.lineWidth = 1.5;
    ctx.strokeRect(Math.min(d.ax, d.bx), Math.min(d.ay, d.by), Math.abs(d.bx - d.ax), Math.abs(d.by - d.ay));
    ctx.setLineDash([]);
  }
  if (st.knn) {
    const k = st.knn;
    const cx = toPx(k.x);
    const cy = toPx(k.y);
    ctx.strokeStyle = "#1d232a";
    ctx.lineWidth = 1.5;
    ctx.beginPath();
    ctx.arc(cx, cy, k.radius * (s - 2 * PAD), 0, Math.PI * 2);
    ctx.stroke();
    ctx.fillStyle = "#1d232a";
    ctx.beginPath();
    ctx.arc(cx, cy, 4, 0, Math.PI * 2);
    ctx.fill();
  }
}

function status(text) {
  $("status").textContent = text;
}

function runWindow() {
  const d = st.drag;
  const x0 = toData(Math.min(d.ax, d.bx));
  const x1 = toData(Math.max(d.ax, d.bx));
  const y0 = toData(Math.min(d.ay, d.by));
  const y1 = toData(Math.max(d.ay, d.by));
  const nv = wasm.ls_window(st.tree, x0, y0, x1, y1);
  const nr = wasm.ls_result_count();
  const a = out(nv + nr);
  st.visited = new Set(a.subarray(0, nv));
  st.results = new Set(a.subarray(nv));
  status(`${TREE_NAMES[st.tree]}: the window opened ${nv} of ${st.nodes.length} nodes and found ${nr} points.`);
}

function startKnn(x, y) {
  clearInterval(st.timer);
  const k = Math.max(1, Math.min(50, parseInt($("k").value, 10) || 1));
  const m = wasm.ls_knn_trace(st.tree, x, y, k);
  const ev = out(m * 3);
  st.knn = { x, y, k, ev, step: 0, expanded: new Set(), reported: new Set(), radius: 0, opened: 0 };
  st.visited.clear();
  st.results.clear();
  const tick = () => {
    const kn = st.knn;
    if (!kn) return;
    if (kn.step >= m) {
      clearInterval(st.timer);
      status(`${TREE_NAMES[st.tree]}: ${k} nearest found after opening ${kn.opened} of ${st.nodes.length} nodes. The circle is the distance of the last result.`);
      draw();
      return;
    }
    const i = kn.step++;
    const kind = ev[i * 3];
    const id = ev[i * 3 + 1];
    kn.radius = ev[i * 3 + 2];
    if (kind === 0) {
      kn.expanded.add(id);
      kn.opened++;
    } else {
      kn.reported.add(id);
    }
    status(`Best-first search, step ${kn.step} of ${m}: ${kn.opened} nodes opened, ${kn.reported.size} of ${k} neighbours reported.`);
    draw();
  };
  st.timer = setInterval(tick, 70);
  tick();
}

function pointer(e) {
  const r = canvas.getBoundingClientRect();
  return [e.clientX - r.left, e.clientY - r.top];
}

canvas.addEventListener("pointerdown", (e) => {
  if (!wasm) return;
  const [px, py] = pointer(e);
  if (st.mode === "window") {
    clearInterval(st.timer);
    st.knn = null;
    st.drag = { ax: px, ay: py, bx: px, by: py };
    canvas.setPointerCapture(e.pointerId);
    runWindow();
    draw();
  } else if (st.mode === "knn") {
    startKnn(toData(px), toData(py));
  } else {
    const x = toData(px);
    const y = toData(py);
    if (x >= 0 && x <= 1 && y >= 0 && y <= 1) {
      wasm.ls_add_point(x, y);
      loadTree();
      compare();
      status(`Added a point. ${st.points.length / 2} points, ${TREE_NAMES[st.tree]} has height ${wasm.ls_height(st.tree)}.`);
      draw();
    }
  }
});
canvas.addEventListener("pointermove", (e) => {
  if (!st.drag || st.mode !== "window") return;
  [st.drag.bx, st.drag.by] = pointer(e);
  runWindow();
  draw();
});
canvas.addEventListener("pointerup", () => {
  if (st.drag) draw();
});

function compare() {
  const side = parseFloat($("side").value);
  $("side-label").textContent = side.toFixed(2);
  wasm.ls_compare(side, 400, 3);
  const v = out(6);
  const rows = [];
  const bestW = Math.min(v[0], v[1], v[2]);
  const bestK = Math.min(v[3], v[4], v[5]);
  for (let i = 0; i < 3; i++) {
    rows.push(
      `<tr><td>${TREE_NAMES[i]}</td><td>${wasm.ls_height(i)}</td><td>${wasm.ls_node_count(i)}</td>` +
        `<td class="${v[i] === bestW ? "best" : ""}">${v[i].toFixed(1)}</td>` +
        `<td class="${v[3 + i] === bestK ? "best" : ""}">${v[3 + i].toFixed(1)}</td></tr>`
    );
  }
  document.querySelector("#cmp tbody").innerHTML = rows.join("");
}

function regenerate() {
  clearInterval(st.timer);
  st.knn = null;
  st.drag = null;
  st.visited.clear();
  st.results.clear();
  wasm.ls_generate(+$("dataset").value, +$("count").value, 7);
  loadTree();
  compare();
  status(`${st.points.length / 2} points. ${TREE_NAMES[st.tree]}: height ${wasm.ls_height(st.tree)}, ${st.nodes.length} nodes. Drag on the view to query a window.`);
  draw();
}

$("dataset").addEventListener("change", regenerate);
$("count").addEventListener("change", regenerate);
$("fanout").addEventListener("change", () => {
  wasm.ls_set_fanout(+$("fanout").value);
  regenerate();
});
$("tree").addEventListener("change", () => {
  st.tree = +$("tree").value;
  st.visited.clear();
  st.results.clear();
  loadTree();
  if (st.drag) runWindow();
  if (st.knn) startKnn(st.knn.x, st.knn.y);
  draw();
});
$("side").addEventListener("input", compare);
for (const b of document.querySelectorAll(".modes button")) {
  b.addEventListener("click", () => {
    st.mode = b.dataset.mode;
    for (const o of document.querySelectorAll(".modes button")) o.setAttribute("aria-pressed", String(o === b));
    const hints = { window: "Drag on the view to query a window.", knn: "Click the view to run a k-NN search.", add: "Click the view to add points." };
    status(hints[st.mode]);
  });
}
window.addEventListener("resize", () => {
  fitCanvas();
  draw();
});

async function main() {
  try {
    const resp = await fetch("loamstead.wasm");
    const bytes = await resp.arrayBuffer();
    const { instance } = await WebAssembly.instantiate(bytes, {});
    wasm = instance.exports;
  } catch (err) {
    status("Could not load loamstead.wasm: " + err);
    return;
  }
  fitCanvas();
  wasm.ls_set_fanout(+$("fanout").value);
  regenerate();
}
main();
