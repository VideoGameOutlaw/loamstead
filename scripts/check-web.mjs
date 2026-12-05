// Browser smoke test for web/dist. Needs Playwright and a static server:
//   python3 -m http.server 8765 -d web/dist &
//   node scripts/check-web.mjs http://localhost:8765/ shots/
// Checks 1024 px and 375 px, both with Verdana forced, for drawing, overflow,
// window queries, k-NN animation and adding points.
import { chromium } from "playwright";
import { mkdirSync } from "node:fs";

const url = process.argv[2] || "http://localhost:8765/";
const shots = process.argv[3] || "shots/";
mkdirSync(shots, { recursive: true });
const fail = (m) => { console.error("FAIL: " + m); process.exitCode = 1; };

const browser = await chromium.launch({ args: ["--use-angle=swiftshader", "--enable-unsafe-swiftshader"] });
for (const [name, w, h, verdana] of [["desktop", 1024, 1400, true], ["mobile", 375, 1500, true]]) {
  const page = await browser.newPage({ viewport: { width: w, height: h } });
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  page.on("console", (m) => { if (m.type() === "error") errors.push(m.text()); });
  await page.goto(url);
  if (verdana) await page.addStyleTag({ content: "*{font-family: Verdana !important}" });
  await page.waitForFunction(() => document.getElementById("status").textContent.includes("points."));
  const canvas = page.getByRole("img", { name: "Tree view" });
  const box = await canvas.boundingBox();
  // Something is drawn: count non-white pixels.
  const inked = await page.evaluate(() => {
    const c = document.getElementById("view");
    const d = c.getContext("2d").getImageData(0, 0, c.width, c.height).data;
    let n = 0;
    for (let i = 0; i < d.length; i += 4) if (d[i] < 240 || d[i + 1] < 240 || d[i + 2] < 240) n++;
    return n;
  });
  if (inked < 1000) fail(`${name}: canvas nearly blank (${inked} inked pixels)`);
  // Window query by dragging.
  await page.mouse.move(box.x + box.width * 0.3, box.y + box.height * 0.3);
  await page.mouse.down();
  await page.mouse.move(box.x + box.width * 0.6, box.y + box.height * 0.55, { steps: 5 });
  await page.mouse.up();
  const winText = await page.locator("#status").textContent();
  if (!/opened \d+ of \d+ nodes and found \d+ points/.test(winText)) fail(`${name}: window status "${winText}"`);
  await page.screenshot({ path: `${shots}${name}-window.png`, fullPage: true });
  // k-NN animation.
  await page.getByRole("button", { name: "k-NN" }).click();
  await canvas.click({ position: { x: box.width * 0.5, y: box.height * 0.5 } });
  await page.waitForTimeout(250);
  const mid = await page.locator("#status").textContent();
  if (!/Best-first search, step/.test(mid)) fail(`${name}: no k-NN animation ("${mid}")`);
  await page.screenshot({ path: `${shots}${name}-knn-frontier.png` });
  await page.waitForFunction(() => document.getElementById("status").textContent.includes("nearest found"), null, { timeout: 15000 });
  // Add points.
  await page.getByRole("button", { name: "Add points" }).click();
  await canvas.click({ position: { x: 20, y: 20 } });
  const added = await page.locator("#status").textContent();
  if (!/Added a point\. 601 points/.test(added)) fail(`${name}: add point ("${added}")`);
  // Packed trees and the comparison table.
  for (const t of ["1", "2"]) {
    await page.getByRole("combobox", { name: "Tree" }).selectOption(t);
  }
  const rows = await page.locator("#cmp tbody tr").count();
  if (rows !== 3) fail(`${name}: comparison has ${rows} rows`);
  await page.getByRole("slider", { name: "Window side" }).fill("0.3");
  const overflow = await page.evaluate(() => {
    const bad = [];
    const vw = document.documentElement.clientWidth;
    if (document.documentElement.scrollWidth > vw) bad.push("page scrollWidth " + document.documentElement.scrollWidth);
    for (const el of document.querySelectorAll("select, input, button, canvas, table")) {
      const r = el.getBoundingClientRect();
      const p = el.parentElement.getBoundingClientRect();
      if (r.right > vw + 0.5) bad.push(el.tagName + " past viewport");
      if (r.right > p.right + 0.5 || r.left < p.left - 0.5) bad.push(el.tagName + "#" + el.id + " outside its box");
    }
    return bad;
  });
  if (overflow.length) fail(`${name}: ${overflow.join(", ")}`);
  await page.screenshot({ path: `${shots}${name}-full.png`, fullPage: true });
  if (errors.length) fail(`${name}: console errors ${errors.join(" | ")}`);
  console.log(`${name}: ok (${inked} inked pixels)`);
  await page.close();
}
await browser.close();
