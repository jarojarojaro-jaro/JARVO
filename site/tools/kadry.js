// Gotowe kadry windy (img.kadr: bez JS i przy ograniczonym ruchu), zdjęte z prawdziwego canvasa strony,
// i obraz do udostępniania assets/og.png (tools/og.html). Po zmianie grafiki albo app.js, z katalogu repo:
//   python3 -m http.server -d site 8080 &   bun site/tools/kadry.js http://localhost:8080/
const { spawn } = require("child_process"), fs = require("fs"), path = require("path");
const url = process.argv[2] || "http://localhost:8080/", out = path.join(__dirname, "..", "assets"), port = 9777;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const chrome = spawn("nice", ["-n", "15", "google-chrome", "--headless=new", "--no-sandbox", "--hide-scrollbars", "--user-data-dir=/tmp/kadry-profil", `--remote-debugging-port=${port}`, "about:blank"], { stdio: "ignore" });
let page;
for (let i = 0; i < 80 && !page; i++) { await sleep(150); try { page = (await (await fetch(`http://127.0.0.1:${port}/json`)).json()).find((t) => t.type === "page"); } catch {} }
const ws = new WebSocket(page.webSocketDebuggerUrl), wait = new Map(); let id = 0;
await new Promise((r) => { ws.onopen = r; });
ws.onmessage = (m) => { const d = JSON.parse(m.data); if (d.id) { wait.get(d.id)(d.result); wait.delete(d.id); } };
const cmd = (method, params = {}) => new Promise((r) => { wait.set(++id, r); ws.send(JSON.stringify({ id, method, params })); });
const ev = async (expression) => (await cmd("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true })).result.value;
await cmd("Emulation.setDeviceMetricsOverride", { width: 1440, height: 900, deviceScaleFactor: 1, mobile: false });
await cmd("Page.navigate", { url }); await sleep(2000);
// miejsce przewinięcia, w którym platforma stoi na podłodze kolejnych pięter (piksel rysunku = 3 px)
const at = await ev(`[...document.querySelectorAll("[data-pietro]")].map((e, i) => i ? e.getBoundingClientRect().bottom + scrollY - innerHeight + (i === 5 ? 0 : 84) : 0)`);
const go = async (u, ms) => { const i = Math.min(4, Math.floor(u)); await ev(`scrollTo(0, ${at[i] + (at[i + 1] - at[i]) * (u - i)})`); await sleep(ms); };
for (const [name, u, ms] of [["dach", 0, 2000], ["terminal", 1, 2000], ["plan", 1.97, 2500], ["build", 2.68, 230], ["review", 3.5, 2000], ["morze", 5, 6300]]) {
  if (name === "build") await go(2.6, 2500);
  await go(u, ms);
  const data = await ev(`(() => { const s = document.querySelector("#scena"), wide = ${name === "morze"}, c = document.createElement("canvas");
    c.width = wide ? 480 : 200; c.height = 192; c.getContext("2d").drawImage(s, wide ? 0 : -(317 - 100), -(s.height - 44 - 186)); return c.toDataURL("image/webp", 1); })()`);
  fs.writeFileSync(`${out}/kadr-${name}.webp`, Buffer.from(data.split(",")[1], "base64"));
  console.log(name, fs.statSync(`${out}/kadr-${name}.webp`).size);
}
await cmd("Emulation.setDeviceMetricsOverride", { width: 1200, height: 630, deviceScaleFactor: 1, mobile: false });
await cmd("Page.navigate", { url: new URL("tools/og.html", url).href }); await sleep(1500);
const og = await cmd("Page.captureScreenshot", { format: "png" });
fs.writeFileSync(`${out}/og.png`, Buffer.from(og.data, "base64"));
console.log("og.png", fs.statSync(`${out}/og.png`).size);
ws.close(); chrome.kill(); process.exit(0);
