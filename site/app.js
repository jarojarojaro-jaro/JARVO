// JARVO landing: winda z Jarvem jedzie w dół przez pikselowy świat. Pomysł (jeden świecący piksel) zostaje
// kursorem w terminalu, rysunkiem w PLAN, budową w BUILD, ostatnią poprawką w REVIEW i światłem latarni nad morzem.
// Tła pięter są w CSS i przewijają się natywnie. Tu rysowane jest tylko to, co stoi na windzie: bufor Uint32
// w siatce 1 piksel rysunku = całkowita liczba pikseli ekranu, więc krawędzie są ostre przy każdym zoomie.
(() => {
  // Kontakt: adres e-mail (mailto:) albo strona; pusto = zgłoszenia na GitHubie.
  const CONTACT = "";
  // Skąd instalatory: domena, a .htaccess przekierowuje install.sh i install.ps1 na bootstrap natywny z publicznego repo.
  const BASE = "https://jarvo.pl";
  const $ = (s, el = document) => el.querySelector(s);
  const root = document.documentElement;
  const reduced = matchMedia("(prefers-reduced-motion: reduce)");
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const clamp = (v, a = 0, b = 1) => v < a ? a : v > b ? b : v;
  const span = (v, a, b) => clamp((v - a) / (b - a));
  const ease = (t) => t * t * (3 - 2 * t);
  if (CONTACT) for (const a of document.querySelectorAll('a[href$="/issues"]')) a.href = CONTACT.includes("@") && !CONTACT.startsWith("mailto:") ? `mailto:${CONTACT}` : CONTACT;

  // ================================================================ rozmowy
  const talks = [
    ["yo, let's take over the world", "Already on it, boss. Phase one starts Monday."],
    ["build me a landing page by lunch", "Lunch? It's live. Go eat."],
    ["find the best CRM for a team of 5", "Read 40 reviews so you don't have to. Top 3 on your desk."],
    ["make a 30s promo from these photos", "Say less. Rendering the hype."],
    ["remind me what I promised the client", "Friday demo. I remembered, you're welcome."],
  ];
  const lines = [
    "Hi, I'm <b>JARVO</b>.\nWhat are we building today?",
    "Tap <b>Start building</b>\nand let's get to work.",
    "Research, sites, videos, docs.\nOne team, zero drama.",
    "Still here. Still ready, boss.",
  ];
  const askEl = $("#ask"), replyEl = $("#reply"), cursor = $("#cursor"), who = $(".t-who");
  let live = false, termSeen = false, wake = null;      // wake: budzi pętlę terminala, gdy wraca na ekran
  const awake = () => live && termSeen && !document.hidden ? null : new Promise((r) => { wake = r; });
  const nudge = () => { if (live && termSeen && !document.hidden && wake) { wake(); wake = null; } };
  async function type(el, text, min, spread) {
    el.after(cursor);
    for (let i = 1; i <= text.length; i++) { await awake(); el.textContent = text.slice(0, i); await sleep(min + Math.random() * spread); }
  }
  let looping = false;
  async function loop() {
    if (looping) return;
    looping = true;
    for (;;) for (const [q, a] of talks) {
      await awake();
      askEl.textContent = ""; replyEl.textContent = ""; who.style.visibility = "hidden"; askEl.after(cursor);
      await sleep(700);
      await type(askEl, q, 45, 70);          // człowiek pisze wolniej, z wahaniem
      await sleep(650);
      who.style.visibility = "";
      await type(replyEl, a, 16, 22);        // Jarvo odpowiada szybko
      await sleep(3200);
    }
  }
  new IntersectionObserver(([e]) => { termSeen = e.isIntersecting; nudge(); }, { threshold: .15 }).observe($(".term"));

  const bot = $("#bot"), bubble = $("#bubble"), hello = $("#hello"), helloSr = $("#hello-sr");
  let li = 0, talking = 0, talkUntil = 0;
  const parts = (s) => s.split(/(<b>.*?<\/b>)/).filter(Boolean).map((t) => t.startsWith("<b>") ? [t.slice(3, -4), true] : [t, false]);
  // pierwsze n znaków widać, reszta zajmuje miejsce, żeby dymek od razu miał swój rozmiar
  function write(ps, n, caret) {
    const el = (tag, cls, t) => Object.assign(document.createElement(tag), { className: cls, textContent: t });
    const out = [];
    let put = !caret;
    for (const [t, bold] of ps) {
      const tag = bold ? "b" : "span", k = clamp(n, 0, t.length);
      if (k) out.push(el(tag, "", t.slice(0, k)));
      if (k < t.length) { if (!put) { out.push(el("span", "caret", "")); put = true; } out.push(el(tag, "reszta", t.slice(k))); }
      n -= t.length;
    }
    hello.replaceChildren(...out);
  }
  async function speak(i, announce) {
    const id = ++talking, ps = parts(lines[i]), plain = ps.map((p) => p[0]).join("");
    li = i; talkUntil = performance.now() + 9000;
    if (announce) helloSr.textContent = plain;
    if (!live) { write(ps, plain.length, false); return; }
    for (let k = 1; k <= plain.length; k++) {
      if (id !== talking) return;
      write(ps, k, k < plain.length);
      await sleep(plain[k - 1] === "\n" ? 220 : 32 + Math.random() * 30);
    }
  }

  // ================================================================ winda
  const winda = $(".winda"), canvas = $("#scena"), ctx = canvas.getContext("2d");
  const floors = [...document.querySelectorAll("[data-pietro]")];
  const ATLAS = { head: [0, 0, 56, 43], body: [56, 0, 56, 48], bare: [112, 0, 56, 48], up: [168, 0, 44, 72], out: [212, 0, 44, 72],
    tower: [256, 0, 64, 152], ink: [320, 0, 64, 152], extra: [384, 0, 100, 164] };
  const WIDE = matchMedia("(min-width: 1100px), (min-width: 700px) and (orientation: landscape)");   // jak w style.css
  // kiedy w podróży dzieje się praca (część całkowita: piętro, ułamek: droga windy przez nie). Kończy się przed podłogą,
  // żeby gotowy wynik było widać, gdy całe piętro stoi w oknie
  const INK = [1.3, 1.8], BUILD = [2.2, 2.78], REVIEW = [3.28, 3.76], LAMP = 3.8;
  // platforma nad dolną krawędzią okna: tyle, co strop, więc na podłodze piętro wypełnia okno; nad morzem wyżej, bo skała
  const FLOOR = 16, ROCK = 44;
  const hex = (h, a = 255) => (a << 24 | parseInt(h.slice(4, 6), 16) << 16 | parseInt(h.slice(2, 4), 16) << 8 | parseInt(h.slice(0, 2), 16)) >>> 0;
  const K = Object.fromEntries(Object.entries({ m0: "0A0D14", m1: "0E121A", m2: "171D29", m3: "232B3B", m4: "343D50", m5: "525C72", m6: "747D90", m7: "A7AEBE",
    w0: "FFFDF4", w1: "F2F1E8", w2: "DEDBCD", w3: "C2BDAC", c1: "3D0D19", c2: "6A1024", c3: "98162C", c4: "D4213D", c5: "EE4457", c6: "FF7E6B",
    l1: "5C8518", l2: "8FCB26", l3: "B8FF3D", l4: "E2FF9E" }).map(([k, v]) => [k, hex(v)]));
  const BAYER = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5].map((v) => (v + .5) / 16);

  let ideaTop = 0, P = 3, W = 0, H = 0, base = 0, sh = 0, rock = 44, cx = 0, gy = 0, buf = null, image = null, deck = FLOOR, stops = [], scrolls = [], tops = [], warp = [], spr = null;

  // najmniejsza wysokość okna telefonu (100svh, paski przeglądarki na wierzchu): dach ma 100svh + 28 pikseli rysunku.
  // Windę liczymy zawsze od niej, a kiedy paski się chowają, canvas (100lvh) tylko odsłania ciąg dalszy
  const small = () => floors[0].getBoundingClientRect().height - 28 * parseFloat(getComputedStyle(root).getPropertyValue("--p"));
  // miejsce, w którym platforma stoi na podłodze kolejnych pięter, w pikselach dokumentu
  function measure() {
    const dpr = devicePixelRatio || 1, vw = root.clientWidth, wide = WIDE.matches;
    root.style.removeProperty("--p"); root.style.removeProperty("--cxp"); root.style.removeProperty("--cell");
    sh = small();
    let want = wide ? vw / 480 : vw < 560 ? vw / 195 : vw / 250;
    let k = Math.max(1, Math.min(Math.round(want * dpr), Math.floor(sh / 214 * dpr)));
    while (vw / (k / dpr) > 585) k++;                    // tło ma 600 pikseli szerokości
    while (!wide && k > 1 && vw / (k / dpr) < 172) k--;
    P = k / dpr;
    cx = Math.round(vw / P * (wide ? .66 : .5));
    root.style.setProperty("--p", P + "px"); root.style.setProperty("--cxp", cx * P + "px");
    if (wide) {
      const bok = parseFloat(getComputedStyle($(".nav")).left);
      root.style.setProperty("--cell", clamp(Math.floor((cx - 92 - bok / P) / 47), 2, 4) * P + "px");
    }
    W = Math.ceil(vw / P); base = Math.ceil(sh / P - .01); const more = Math.max(0, winda.clientHeight - sh), below = Math.ceil(more / P - .01); H = base + below; gy = base - deck;
    canvas.width = W; canvas.height = H;
    canvas.style.width = W * P + "px"; canvas.style.height = H * P + "px"; canvas.style.bottom = more - below * P + "px";
    image = ctx.createImageData(W, H); buf = new Uint32Array(image.data.buffer);
    remeasure();
  }
  function remeasure() {
    const last = floors[floors.length - 1].getBoundingClientRect();
    if (last.top > innerHeight || last.bottom < 0) root.style.setProperty("--okno", innerHeight + "px");
    const y0 = scrollY + winda.parentNode.getBoundingClientRect().top;
    ideaTop = WIDE.matches ? 0 : ($(".hero").getBoundingClientRect().bottom + scrollY) / P + 13;     // pod przyciskiem, nie na nim
    tops = floors.map((f) => scrollY + f.getBoundingClientRect().top - y0);
    sh = small();
    stars();
    stops = floors.map((f, i) => {
      const end = tops[i] + f.offsetHeight;
      return i === 0 || i === floors.length - 1 ? end - ROCK * P : end - FLOOR * P;
    });
    // na końcu strony okno bez pasków sięga niżej, więc winda schodzi do skały o tyle samo
    const over = Math.max(0, innerHeight - sh);
    rock = ROCK - over / P;
    scrolls = stops.map((y, i) => i === floors.length - 1 ? y + ROCK * P - sh - over : y + FLOOR * P - sh);
    // na wąskim ekranie napis piętra zasłania windę: praca (pomysł, rysunek, budowa, poprawki) zaczyna się, gdy ją widać
    warp = [0, 0, INK[0] - 1, BUILD[0] - 2, REVIEW[0] - 3].map((s, i) => [s, s && !WIDE.matches ? clamp((floors[i].querySelector(".tabl").offsetHeight + 56 * P) / (stops[i] - stops[i - 1]), s, .8) : s]);
  }
  // gwiazdy na niebie dachu i morza: rysowane raz, omijają napisy i przyciski
  function stars() {
    for (const [f, above, n] of [[floors[0], 214, 80], [floors[floors.length - 1], 198, 170]]) {
      const box = f.getBoundingClientRect(), h = Math.round(box.height / P), from = Math.max(0, h - 436), rows = h - above;      // ile nieba jest nad miastem albo zorzą
      let c = f.querySelector(".niebo");
      if (!c) { c = Object.assign(document.createElement("canvas"), { className: "niebo" }); c.setAttribute("aria-hidden", "true"); f.prepend(c); }
      c.width = W; c.height = Math.max(1, rows); c.style.width = W * P + "px"; c.style.height = c.height * P + "px";
      const text = [...f.querySelectorAll("p, a, button, img:not(.kadr)")].flatMap((el) => {
        const r = document.createRange(); r.selectNodeContents(el);
        return [...(el.tagName === "P" ? r : el).getClientRects()].map((b) => [(b.left - box.left) / P - 5, (b.top - box.top) / P - 5, (b.right - box.left) / P + 5, (b.bottom - box.top) / P + 5]);
      });
      const g = c.getContext("2d"), rnd = (i, k) => { const v = Math.sin(i * 127.1 + k * 311.7) * 43758.5453; return v - Math.floor(v); };
      for (let i = 0; i < n * W / 480; i++) {
        const x = Math.floor(rnd(i, 1) * W), y = from + Math.floor(rnd(i, 2) * (rows - from)), big = above < 200 && i % 24 === 0;
        if (text.some(([x0, y0, x1, y1]) => x > x0 && x < x1 && y > y0 && y < y1)) continue;
        if (big) { g.fillStyle = "#747D90"; g.fillRect(x - 1, y, 3, 1); g.fillRect(x, y - 1, 1, 3); }
        g.fillStyle = big ? "#FFFDF4" : ["#525C72", "#747D90", "#A7AEBE", above < 200 ? "#F2F1E8" : "#525C72"][i % 4];
        g.fillRect(x, y, 1, 1);
      }
    }
  }
  const deckY = () => clamp(scrollY, 0, root.scrollHeight) + sh - deck * P;       // platforma w świecie
  function progress() {
    const y = clamp(scrollY, 0, root.scrollHeight), end = scrolls.length - 1;
    let i = 1;
    while (i < end && y > scrolls[i]) i++;
    let f = clamp((y - scrolls[i - 1]) / (scrolls[i] - scrolls[i - 1]));
    const d = i < end ? FLOOR : Math.round(FLOOR + (rock - FLOOR) * ease(span(f, .3, .95)));
    if (d !== deck) { deck = d; gy = base - deck; root.style.setProperty("--deck", deck); }
    const [s, at] = warp[i] || [0, 0];
    if (at > s) f = f < at ? f * s / at : s + (f - at) * (1 - s) / (1 - at);
    return i - 1 + f;
  }
  const worldRow = (docY) => gy + (docY - deckY()) / P;                                           // rząd canvasa dla punktu świata

  // ---------------------------------------------------------------- rysowanie w buforze
  const set = (x, y, c) => { if (x >= 0 && y >= 0 && x < W && y < H) buf[y * W + x] = c; };
  function mix(x, y, c, a) {                 // kolor c z kryciem a (0..255) na tym, co już jest
    if (x < 0 || y < 0 || x >= W || y >= H) return;
    const i = y * W + x, d = buf[i], da = d >>> 24;
    if (da < 255) { if (a > da) buf[i] = (a << 24 | c & 0xFFFFFF) >>> 0; return; }
    const k = a / 255, r = (d & 255) + ((c & 255) - (d & 255)) * k, g = (d >> 8 & 255) + ((c >> 8 & 255) - (d >> 8 & 255)) * k, b = (d >> 16 & 255) + ((c >> 16 & 255) - (d >> 16 & 255)) * k;
    buf[i] = (255 << 24 | b << 16 | g << 8 | r) >>> 0;
  }
  function rect(x, y, w, h, c) {
    const x1 = Math.min(W, x + w), y1 = Math.min(H, y + h);
    for (let j = Math.max(0, y); j < y1; j++) buf.fill(c, j * W + Math.max(0, x), Math.max(j * W + Math.max(0, x), j * W + x1));
  }
  function blit(s, x, y, flip = false, sx0 = 0, sx1 = s.w) {
    for (let j = Math.max(0, -y); j < s.h && y + j < H; j++) for (let i = sx0; i < sx1; i++) {
      const c = s.d[j * s.w + (flip ? s.w - 1 - i : i)];
      if (c >>> 24 && x + i >= 0 && x + i < W) buf[(y + j) * W + x + i] = c;
    }
  }
  function line(x0, y0, x1, y1, c, t = 1) {
    const n = Math.max(Math.abs(x1 - x0), Math.abs(y1 - y0), 1);
    for (let k = 0; k <= n; k++) rect(Math.round(x0 + (x1 - x0) * k / n) - (t >> 1), Math.round(y0 + (y1 - y0) * k / n) - (t >> 1), t, t, c);
  }
  function glow(x, y, r, power, c = K.l3) {     // światło z ditheringiem, bez rozmycia
    for (let j = -r; j <= r; j++) for (let i = -r; i <= r; i++) {
      const d = Math.sqrt(i * i + j * j) / r;
      if (d < 1 && (1 - d) * (1 - d) * power > BAYER[(y + j & 3) * 4 + (x + i & 3)]) mix(x + i, y + j, c, 120);
    }
  }
  function bits(x, y, rows, pal) {
    for (let j = 0; j < rows.length; j++) for (let i = 0; i < rows[j].length; i++) { const c = pal[rows[j][i]]; if (c) set(x + i, y + j, c); }
  }

  // ---------------------------------------------------------------- cząstki: każdy piksel latarni osobno
  // a: 0 w pomyśle, 1 na rysunku; b: 0 rysunek albo dłoń, 1 na swoim miejscu w latarni
  const TX = 2, TH = 152;                       // latarnia stoi od cx + 2, podstawą na platformie
  const SOCKET = [29, 31];                        // gniazdo lampy (piksel 6 × 6)
  let N = 0, hx, hy, kind, tone, oa, ob, rnd, sa, sb, bug, dx, dy, vx, vy, win, loose = 0;
  // usterki do poprawienia w REVIEW: kępki 3 × 3 przesunięte z miejsca, od dołu do góry
  const BUGS = [[17, 124, -5, 2], [46, 108, 6, -1], [30, 92, 0, 0, 1], [18, 78, -6, 0], [41, 60, 5, 1], [30, 14, 0, -9]];
  const bugState = BUGS.map(() => 0);
  function particles() {
    const t = spr.tower, ink = spr.ink, ex = spr.extra, list = [];
    for (let y = 0; y < t.h; y++) for (let x = 0; x < t.w; x++) if (t.d[y * t.w + x] >>> 24) list.push([x, y, ink.d[y * t.w + x] >>> 24 ? 1 : 0, t.d[y * t.w + x]]);
    for (let y = 0; y < ex.h; y++) for (let x = 0; x < ex.w; x++) if (ex.d[y * ex.w + x] >>> 24) list.push([x - 18, y - 4, 2, ex.d[y * ex.w + x]]);
    N = list.length;
    [hx, hy, kind, bug, win] = [0, 0, 0, 0, 0].map(() => new Int16Array(N));
    [oa, ob, rnd, sa, sb, dx, dy, vx, vy] = Array.from({ length: 9 }, () => new Float32Array(N));
    tone = new Uint32Array(N);
    list.forEach(([x, y, k, c], i) => {
      const r = Math.abs(Math.sin(i * 12.9898) * 43758.5453) % 1;
      hx[i] = x; hy[i] = y; kind[i] = k; tone[i] = c; rnd[i] = r;
      oa[i] = (k === 2 ? .1 : 0) + clamp((156 - y) / 160) * .82 + r * .06;
      ob[i] = clamp((151 - y) / 152) * .93 + r * .06;
      bug[i] = k === 2 ? -1 : BUGS.findIndex(([bx, by]) => Math.abs(x - bx) < 2 && Math.abs(y - by) < 2);
      win[i] = k !== 2 && (y > 55 && y < 118 && c === K.m1 ? 1 : y > 25 && y < 41 && (c === K.m2 || c === K.m3) ? 2 : 0);
    });
  }

  // ---------------------------------------------------------------- stan
  const ptr = { x: 0, y: 0, vx: 0, vy: 0, t: -1e9, down: false };
  const idea = { x: 0, y: 0, s: 9, ready: false, docked: false };
  const trail = [], sparks = [];
  let u = 0, us = 0, lit = 0, litAt = -1e9, hop = -1e9, wave = -1e9, blinkAt = 1800, beamX = 1, beamY = .13, aim = 0, eyeX = 0, eyeY = 0, last = 0, lastDraw = 0, busyUntil = 0, lens = { x: 0, y: 0 };
  let ended = false;
  const spark = (x, y, n, c) => { for (let i = 0; i < n && sparks.length < 90; i++) { const a = Math.random() * 6.283, v = 14 + Math.random() * 46; sparks.push({ x, y, vx: Math.cos(a) * v, vy: Math.sin(a) * v - 18, t: .35 + Math.random() * .5, c }); } };

  function step(now, dt) {
    u = progress();
    us = Math.abs(u - us) > 1.2 ? u : us + (u - us) * (1 - Math.exp(-dt / .11));
    const pInk = span(us, ...INK), pBuild = span(us, ...BUILD), pRev = span(us, ...REVIEW);
    const tx = cx + TX, ty = gy - TH;
    let moving = 0, penX = 0, penY = 0, penN = 0;

    // rysunek i budowa: przewijanie decyduje, ile pikseli jest na miejscu, lot trwa w czasie
    const da = dt / .5, db = dt / .62;
    for (let i = 0; i < N; i++) {
      const built = kind[i] === 2 ? 0 : pBuild > ob[i] ? 1 : 0;
      const drawn = kind[i] && pInk > oa[i] && !(kind[i] === 2 && pBuild > ob[i]) ? 1 : 0;
      const a = sa[i], b = sb[i];
      if (a !== drawn) { sa[i] = a < drawn ? Math.min(1, a + da) : Math.max(0, a - da); moving++; }
      if (b !== built) { sb[i] = b < built ? Math.min(1, b + db) : Math.max(0, b - db); moving++; }
      if (drawn && a < .25) { penX += hx[i]; penY += hy[i]; penN++; }
    }
    // poprawki
    const p0 = pRev * 1.12;
    BUGS.forEach(([bx, by], i) => {
      const fixed = p0 > (i + 1) / (BUGS.length + .5) ? 1 : 0, s = bugState[i];
      if (s !== fixed) { bugState[i] = clamp(s + Math.sign(fixed - s) * dt / .28); moving++; if (bugState[i] === 1) spark(tx + bx, ty + by, 7, K.l1); }
    });

    // dotyk: piksele uciekają spod kursora i wracają na sprężynie
    const touching = now - ptr.t < 120 && u > 1.3 && !(u > 3.05 && u < 4.05);
    if (touching || loose) {
      loose = 0;
      const R = ptr.down ? 20 : 12, damp = Math.exp(-dt * 5.5);
      for (let i = 0; i < N; i++) {
        if (touching && (sb[i] || sa[i])) {
          const ex = tx + hx[i] + dx[i] - ptr.x, ey = ty + hy[i] + dy[i] - ptr.y, d2 = ex * ex + ey * ey;
          if (d2 < R * R) { const d = Math.sqrt(d2) + .5, f = (1 - d / R) * (ptr.down ? 1500 : 720) * dt * (.6 + rnd[i] * .8); vx[i] += ex / d * f + ptr.vx * dt * 3; vy[i] += ey / d * f + ptr.vy * dt * 3; }
        }
        if (vx[i] || vy[i] || dx[i] || dy[i]) {
          vx[i] = (vx[i] - dx[i] * 60 * dt) * damp; vy[i] = (vy[i] - dy[i] * 60 * dt) * damp;
          dx[i] += vx[i] * dt; dy[i] += vy[i] * dt;
          if (Math.abs(dx[i]) + Math.abs(dy[i]) < .4 && Math.abs(vx[i]) + Math.abs(vy[i]) < 3) dx[i] = dy[i] = vx[i] = vy[i] = 0; else loose++;
        }
      }
    }

    // gdzie jest pomysł
    let gx = cx + 36, gyy = Math.max(gy - 134, ideaTop) + Math.sin(now / 620) * 2.5, gs = 10, snap = 7;
    idea.docked = false;
    if (us < .42) {
      if (now - ptr.t < 1600) { gx += clamp((ptr.x - gx) / 12, -9, 9); gyy += clamp((ptr.y - gyy) / 12, -7, 7); }
    } else if (us < 1.2) {
      const r = cursor.getBoundingClientRect(), c = canvas.getBoundingClientRect();
      gx = (r.left + r.width / 2 - c.left) / P; gyy = (r.top + r.height / 2 - c.top) / P; gs = 5; snap = 13;
      if (Math.hypot(idea.x - gx, idea.y - gyy) < 5) idea.docked = true;
    } else if (us < INK[0]) { gx = cx + 34; gyy = gy - 12; gs = 7; }
    else if (us < 2.1) {
      if (penN) { gx = tx + penX / penN + Math.sin(now / 45) * 9; gyy = ty + penY / penN; snap = 16; }
      else { gx = cx + 34 + Math.sin(now / 700) * 3; gyy = (pInk > .5 ? ty - 9 : gy - 12) + Math.sin(now / 500) * 2; }
      gs = 6;
    } else if (us < 3.02) {
      const row = 151 - pBuild / .96 * 151, half = 13 + row / 12;
      gx = cx + 34 + Math.sin(now / 170) * (moving > 20 ? half : 4); gyy = ty + Math.max(-9, row - 12); gs = 6; snap = 14;
    } else if (us < LAMP) { gx = cx - 42 + Math.sin(now / 600) * 5; gyy = gy - 112 + Math.sin(now / 430) * 3; gs = 6; }
    else { gx = tx + SOCKET[0] + 3; gyy = ty + SOCKET[1] + 3; gs = 6; snap = 11; }
    if (!idea.ready) { idea.x = gx; idea.y = gyy; idea.s = gs; idea.ready = true; }
    const q = 1 - Math.exp(-dt * snap);
    const was = Math.hypot(idea.x - gx, idea.y - gyy);
    idea.x += (gx - idea.x) * q; idea.y += (gyy - idea.y) * q; idea.s += (gs - idea.s) * q;
    if (us >= LAMP && was > 1.5 && Math.hypot(idea.x - gx, idea.y - gyy) <= 1.5) spark(gx, gyy, 16, K.l3);
    trail.push(idea.x, idea.y); if (trail.length > 24) trail.splice(0, 2);
    cursor.style.opacity = idea.docked ? 1 : 0;

    // finał: lampa się zapala, snop chodzi po morzu albo słucha kursora
    const on = us > 4.12 ? 1 : 0;
    if (on && lit === 0) litAt = now;
    if (lit !== on) lit = clamp(lit + Math.sign(on - lit) * dt / .7);
    if (lit) {
      aim += ((now - ptr.t < 2600 ? 1 : 0) - aim) * (1 - Math.exp(-dt * 3));
      const ph = (now - litAt) / 1000 * .62 + 2.7, l = Math.hypot(ptr.x - (tx + 32), ptr.y - (ty + 34)) || 1;
      const ax = Math.cos(ph), wantX = ax * (1 - aim) + (ptr.x - (tx + 32)) / l * aim, wantY = .13 * Math.abs(ax) * (1 - aim) + (ptr.y - (ty + 34)) / l * aim;
      const f = 1 - Math.exp(-dt * 7); beamX += (wantX - beamX) * f; beamY += (wantY - beamY) * f;
    }
    // soczewka: jedzie po latarni albo za kursorem
    let lx = tx + 32 + Math.sin(pRev * 14) * 7, ly = ty + 128 - pRev * 100;
    const next = BUGS[Math.min(BUGS.length - 1, Math.floor(p0 * (BUGS.length + .5)))];
    if (p0 < 1) { lx = tx + next[0] + next[2] * .6; ly = ty + next[1] + next[3] * .6; } else { lx = tx + 32; ly = ty + 34; }
    if (now - ptr.t < 1500 && ptr.x > cx - 78 && ptr.x < cx + 78 && ptr.y > gy - 185) { lx = ptr.x; ly = ptr.y; }
    const lq = 1 - Math.exp(-dt * 6); lens.x += (lx - lens.x) * lq; lens.y += (ly - lens.y) * lq;

    for (let i = sparks.length - 1; i >= 0; i--) { const s = sparks[i]; s.t -= dt; s.vy += 130 * dt; s.x += s.vx * dt; s.y += s.vy * dt; if (s.t <= 0) sparks.splice(i, 1); }
    // oczy: kursor, a bez niego pomysł
    const seen = now - ptr.t < 2500, ex = (seen ? ptr.x : idea.x) - (cx - 45), ey = (seen ? ptr.y : idea.y) - (gy - 64);
    eyeX += (clamp(ex / 34, -3, 3) - eyeX) * (1 - Math.exp(-dt * 9)); eyeY += (clamp(ey / 40, -3, 3) - eyeY) * (1 - Math.exp(-dt * 9));
    if (now > blinkAt + 130) blinkAt = now + 2200 + Math.random() * 3800;

    if (!ended && us > 4.75) { ended = true; speak(1); }
    const near = us < .35 || us > 4.7;
    bubble.classList.toggle("show", hello.childNodes.length > 0 && (near || now < talkUntil && us > .35 && talkUntil > hop + 100 && hop > 0));
    bubble.classList.toggle("koncowy", us > .5);
    return moving + loose + sparks.length + Math.abs(u - us) * 100 + (was > .7 ? 1 : 0);
  }

  // ---------------------------------------------------------------- obraz
  const BOATS = [
    { r: 0, y: -30, v: 2.6, d: 1, rows: ["...w...", "...ww..", "...www.", "...w...", "hhhhhhh", ".hhhhh."] },
    { r: .37, y: -25, v: -4, d: -1, rows: [".....c....", ".....m....", "....wmw...", "...wwmww..", "..wwwmwww.", ".wwwwmwww.", ".....m....", "hhhhhhhhhh", ".hhhhhhhh.", "..hhhhhh.."] },
    { r: .7, y: -17, v: 5.5, d: 1, rows: ["......cc........", "......mm........", "......mm..ww....", "....wwwwwwww....", "....wlwlwlww....", "..wwwwwwwwwww...", "hhhhhhhhhhhhhhhh", "hcccccccccccccch", ".hhhhhhhhhhhhhh.", "..hhhhhhhhhhhh.."] },
  ];
  function beam(lx, ly, bx, by, power) {
    const m = Math.hypot(bx, by); if (m < .02) return;
    const nx = bx / m, ny = by / m, side = Math.min(1, m), len = W * (.25 + .9 * side), spread = .075 + .3 * (1 - side) * (1 - side);
    for (let y = 0; y < H; y++) {
      const ry = y - ly;
      for (let x = nx > .3 ? Math.max(0, lx | 0) : 0, x1 = nx < -.3 ? Math.min(W, lx + 1 | 0) : W; x < x1; x++) {
        const rx = x - lx, al = rx * nx + ry * ny;
        if (al < 4 || al > len) continue;
        const hw = 3 + al * spread, pe = Math.abs(ry * nx - rx * ny);
        if (pe < hw && power * Math.pow(1 - al / len, 1.4) * (1.5 - pe / hw) > BAYER[(y & 3) * 4 + (x & 3)]) mix(x, y, K.l3, 150);
      }
    }
  }
  const inBeam = (x, y, lx, ly) => { const m = Math.hypot(beamX, beamY) || 1, s = aim < .5 && Math.sign(x - lx) !== Math.sign(beamX) ? -1 : 1, nx = beamX * s / m, ny = beamY / m, rx = x - lx, ry = y - ly, al = rx * nx + ry * ny; return al > 0 && Math.abs(ry * nx - rx * ny) < 9 + al * .13 && m > .25; };

  function eyes(x, y, now) {
    const ox = Math.round(eyeX), oy = Math.round(eyeY), c = K.l3, bl = now > blinkAt && now < blinkAt + 130;
    const L = x + 17 + ox, R = x + 29 + ox, T = y + 20 + oy;
    if (us > 4.2 && lit > .5 || now - hop < 700) {              // zadowolony
      for (const X of [L - 1, R]) for (let k = 0; k < 4; k++) { rect(X + k, T + 6 - k, 2, 3, c); rect(X + 7 - k, T + 6 - k, 2, 3, c); }
    } else if (bl) { rect(L, T + 5, 4, 2, c); rect(R, T + 5, 8, 2, c); }
    else {
      rect(L, T, 4, 12, c);
      for (let k = 0; k < 6; k++) rect(R + (k < 3 ? k * 2 : (5 - k) * 2), T + k * 2, 4, 2, c);
    }
  }
  const hands = { l: [0, 0], r: [0, 0] };
  function robot(now, moving) {
    const t = now - hop, jump = t < 460 ? Math.round(Math.sin(t / 460 * Math.PI) * 10) : 0;
    const x = cx - 72, fy = gy - jump, bodyY = fy - 48, bob = Math.sin(now / 520) > .2 ? 1 : 0;
    const headY = fy - 91 + bob;
    let l = "hip", r = "hip";
    if (us > 1.3 && us < 2.12) r = "out";
    else if (us >= 2.12 && us < 3.02) { if (moving > 12) { const f = (now / 190 | 0) % 2; l = f ? "up" : "hip"; r = f ? "out" : "up"; } else r = "out"; }
    else if (us >= 3.02 && us < 4) r = "out";
    else if (lit > .3 && now - litAt < 2600) { l = r = "up"; }
    if (now - wave < 1500 && r === "hip") r = "up";
    const bodyFor = (side) => side === "hip" ? spr.body : spr.bare;
    blit(bodyFor(l), x, bodyY, false, 0, 28); blit(bodyFor(r), x, bodyY, false, 28, 56);
    const sway = (now / 170 | 0) % 2, up = Math.min(0, -sway);
    if (l === "up") { blit(spr.up, x - 20, bodyY - 46 + up, true); hands.l = [x - 4, bodyY - 24]; }
    if (r === "up") { blit(spr.up, x + 32, bodyY - 46 - up - 1, false); hands.r = [x + 58, bodyY - 24]; }
    if (r === "out") { blit(spr.out, x + 32, bodyY - 25, false); hands.r = [x + 66, bodyY - 1]; }
    if (l !== "up") hands.l = hands.r;
    if (r === "hip") hands.r = [x + 50, bodyY + 20];
    blit(spr.head, x, headY);
    eyes(x, headY, now);
  }

  function drawLens(now) {
    const S = 5, R = 19, x = Math.round(lens.x), y = Math.round(lens.y), show = Math.min(1, span(us, 3.02, 3.1), 1 - span(us, LAMP + .02, LAMP + .08));
    if (!show) return;
    const r = Math.round(R * show), n = Math.ceil(r / S) + 1, src = new Uint32Array((2 * n + 1) ** 2);
    for (let j = -n; j <= n; j++) for (let i = -n; i <= n; i++) { const X = x + i, Y = y + j; src[(j + n) * (2 * n + 1) + i + n] = X >= 0 && Y >= 0 && X < W && Y < H ? buf[Y * W + X] : 0; }
    // trzonek od dłoni do obręczy
    const [hx0, hy0] = hands.r, a = Math.atan2(hy0 - y, hx0 - x), ex = x + Math.cos(a) * (r + 1), ey = y + Math.sin(a) * (r + 1);
    line(hx0, hy0, ex, ey, K.m0, 5); line(hx0, hy0, ex, ey, K.c4, 3); line(hx0 - 1, hy0 - 1, ex - 1, ey - 1, K.c6, 1);
    rect(hx0 - 4, hy0 - 4, 8, 8, K.m0); rect(hx0 - 3, hy0 - 3, 6, 6, K.w0);
    for (let j = -r; j <= r; j++) for (let i = -r; i <= r; i++) {
      const d = Math.sqrt(i * i + j * j);
      if (d > r + .3) continue;
      if (d > r - 1) { set(x + i, y + j, K.m0); continue; }
      if (d > r - 3) { set(x + i, y + j, i + j < -r * .5 ? K.w0 : K.m7); continue; }
      if (d > r - 4) { set(x + i, y + j, K.m0); continue; }
      const si = Math.round(i / S), sj = Math.round(j / S), c = src[(sj + n) * (2 * n + 1) + si + n];
      const edge = (i + S * 50 + (S >> 1)) % S === 0 || (j + S * 50 + (S >> 1)) % S === 0;
      set(x + i, y + j, c >>> 24 > 200 ? c : hex("E9FFB9"));
      if (edge) mix(x + i, y + j, K.m0, 46);
    }
    line(x - r * .5 | 0, y - r * .2 | 0, x - r * .2 | 0, y - r * .5 | 0, K.w0, 1);
  }

  function draw(now, moving) {
    buf.fill(0);
    const tx = cx + TX, ty = gy - TH, lx = tx + 32, ly = ty + 34;
    // morze: łodzie, odblask i snop światła
    if (us > 4) {
      const sea = Math.round(worldRow(stops[5]));
      for (const b of BOATS) {
        const w = b.rows[0].length, L = W + 60, x = Math.round(((b.r * L + now / 1000 * b.v) % L + L) % L) - 30, y = sea + b.y - b.rows.length, on = lit > .4 && inBeam(x + w / 2, y + 5, lx, ly);
        const pal = on ? { w: K.w0, h: K.m2, m: K.m7, c: K.c4, l: K.l3 } : { w: hex("6F7899"), h: K.m0, m: hex("3B4566"), c: hex("7A2A45"), l: hex("FFB58F") };
        bits(x, y, b.d < 0 ? b.rows.map((r) => [...r].reverse().join("")) : b.rows, pal);
        for (let i = 0; i < w; i++) if ((i * 7 + (now / 300 | 0)) % 5 < 2) mix(x + i, sea + b.y, on ? K.l4 : K.m7, 150);
      }
      if (lit) {
        beam(lx, ly, beamX, beamY, lit * .85);
        if (aim < .95) beam(lx, ly, -beamX, beamY, lit * .85 * (1 - aim));
        for (let y = sea - 32; y < sea + 4; y += 2) for (let k = 0; k < 5; k++) {      // odblask lampy na wodzie
          const s = Math.sin(y * 91.7 + k * 47.3 + (now / 260 | 0) * 1.7), hw = 6 + (y - sea + 32) * .9;
          if (s > .1) rect(Math.round(lx + Math.sin(y * 12.9 + k * 78.2) * hw), y, 2 + (s * 5 | 0), 1, k % 2 ? K.l2 : K.l3);
        }
      }
    }
    // siłownik i platforma
    rect(cx - 6, gy + 5, 12, H, K.m0); rect(cx - 5, gy + 5, 10, H, K.m5); rect(cx - 4, gy + 5, 2, H, K.m7); rect(cx + 3, gy + 5, 2, H, K.m3);
    rect(cx - 78, gy, 156, 7, K.m0); rect(cx - 77, gy, 154, 2, K.m6); rect(cx - 77, gy + 2, 154, 3, K.m4);
    for (let x = cx - 74; x < cx + 74; x += 8) rect(x, gy + 3, 4, 1, K.l3);

    if (idea.s > 8) glow(Math.round(idea.x), Math.round(idea.y), 46, .62 + Math.sin(now / 420) * .06);
    robot(now, moving);

    // piksele latarni
    const planTop = worldRow(tops[2]), planEnd = worldRow(tops[3]), pl = us > 1.3 && us < 2.9;
    const [hlx, hly] = hands.l, [hrx, hry] = hands.r, glass = lit > .3;
    for (let i = 0; i < N; i++) {
      const a = sa[i], b = sb[i], k = kind[i];
      if (!b && !(a && k)) continue;
      let x, y, c = tone[i];
      const X = tx + hx[i], Y = ty + hy[i];
      if (b < 1) {
        const inkC = (yy) => k === 2 && c === K.c4 ? (yy > planTop && yy < planEnd ? K.c4 : K.c6) : yy > planTop && yy < planEnd ? K.m2 : K.w2;
        if (k) {
          const e = ease(a); x = idea.x + (X - idea.x) * e; y = idea.y + (Y - idea.y) * e;
          c = b > .5 ? c : inkC(y);
          if (b > 0) { y -= Math.sin(b * Math.PI) * (3 + rnd[i] * 5); }
        } else {
          const e = ease(b), left = rnd[i] < .5, sx = left ? hlx : hrx, sy = left ? hly : hry;
          x = sx + (X - sx) * e + Math.sin(i) * 5 * Math.sin(b * Math.PI); y = sy + (Y - sy) * e - Math.sin(b * Math.PI) * (16 + rnd[i] * 34);
        }
      } else {
        x = X; y = Y;
        const q = bug[i];
        if (q >= 0 && bugState[q] < 1) {
          const [bx, by, ox, oy, swap] = BUGS[q], e = 1 - ease(bugState[q]);
          x += ox * e; y += oy * e;
          if (swap) c = bugState[q] < .5 ? K.l3 : c;
        }
        if (glass && win[i]) c = win[i] === 1 ? K.l4 : (hx[i] + hy[i]) % 2 ? K.l3 : K.l4;
      }
      x = Math.round(x + dx[i]); y = Math.round(y + dy[i]);
      if (x >= 0 && y >= 0 && x < W && y < H) buf[y * W + x] = c;
    }
    if (us > 3.02 && us < 3.96) drawLens(now);

    // pomysł
    if (!idea.docked) {
      const n = trail.length / 2, sp = Math.hypot(idea.x - trail[0], idea.y - trail[1]);
      if (sp > 5) for (let k = 0; k < n - 1; k++) { const s = Math.max(1, Math.round(idea.s * k / n * .8)), X = Math.round(trail[k * 2] - s / 2), Y = Math.round(trail[k * 2 + 1] - s / 2); for (let j = 0; j < s; j++) for (let i = 0; i < s; i++) if (k / n > BAYER[(Y + j & 3) * 4 + (X + i & 3)]) set(X + i, Y + j, K.l2); }
      const s = Math.round(idea.s), x = Math.round(idea.x - s / 2), y = Math.round(idea.y - s / 2);
      if (us < 3.9 || lit) glow(x + (s >> 1), y + (s >> 1), lit ? 30 + Math.round((1 - Math.min(1, Math.abs(beamX))) * 16) : s * 2, lit ? .95 : .7, lit ? K.l4 : K.l2);
      rect(x - 1, y - 1, s + 2, s + 2, lit ? K.l3 : us > INK[0] && us < 4 ? K.m0 : K.l2);
      rect(x, y, s, s, lit ? K.w0 : K.l3); rect(x, y, s, Math.max(1, s >> 2), lit ? K.w0 : K.l4); rect(x, y, Math.max(1, s >> 2), s, lit ? K.w0 : K.l4);
      if (s > 8) for (const [ax, ay] of [[1, 0], [-1, 0], [0, 1], [0, -1]]) for (let k = 0, L = 5 + Math.round(Math.sin(now / 300) * 2); k < L; k++) if (k % 3 < 2) set(x + (s >> 1) + ax * (s + 1 + k), y + (s >> 1) + ay * (s + 1 + k), K.l3);
    }
    for (const s of sparks) rect(Math.round(s.x), Math.round(s.y), 2, 2, s.c);
    ctx.putImageData(image, 0, 0);
  }

  // ---------------------------------------------------------------- pętla: 60 klatek przy ruchu, w spoczynku rzadziej
  let raf = 0;
  const dialogOpen = () => $("#install").open;
  function frame(now) {
    raf = 0;
    if (!live || document.hidden || dialogOpen()) { last = 0; return; }
    raf = requestAnimationFrame(frame);
    if (now < busyUntil || now - lastDraw >= (lit ? 32 : 78)) {
      const dt = Math.min(.05, last ? (now - last) / 1000 : .016);
      last = now; lastDraw = now;
      const act = step(now, dt);
      if (act > .5) busyUntil = now + 250;
      draw(now, act);
    }
  }
  const go = () => { if (live && !raf) raf = requestAnimationFrame(frame); };
  const wakeUp = () => { busyUntil = performance.now() + 300; go(); };

  function settle() {                      // stan od razu dopasowany do miejsca na stronie (wejście, odświeżenie)
    us = u = progress(); idea.ready = false; trail.length = 0; sparks.length = 0;
    const pInk = span(us, ...INK), pBuild = span(us, ...BUILD), p0 = span(us, ...REVIEW) * 1.12;
    for (let i = 0; i < N; i++) { sb[i] = kind[i] !== 2 && pBuild > ob[i] ? 1 : 0; sa[i] = kind[i] && pInk > oa[i] && !(kind[i] === 2 && pBuild > ob[i]) ? 1 : 0; }
    BUGS.forEach((_, i) => { bugState[i] = p0 > (i + 1) / (BUGS.length + .5) ? 1 : 0; });
    lens.x = cx + 34; lens.y = gy - 40;
  }

  function point(e) {
    const r = canvas.getBoundingClientRect(), x = (e.clientX - r.left) / P, y = (e.clientY - r.top) / P, now = performance.now(), dt = Math.max(8, now - ptr.t) / 1000;
    ptr.vx = dt < .2 ? clamp((x - ptr.x) / dt, -400, 400) : 0; ptr.vy = dt < .2 ? clamp((y - ptr.y) / dt, -400, 400) : 0;
    ptr.x = x; ptr.y = y; ptr.t = now; wakeUp();
  }
  addEventListener("pointermove", point, { passive: true });
  addEventListener("pointerdown", (e) => { ptr.down = true; point(e); setTimeout(() => { ptr.down = false; }, 140); }, { passive: true });
  addEventListener("scroll", wakeUp, { passive: true });
  document.addEventListener("visibilitychange", () => { nudge(); go(); });
  $("#install").addEventListener("close", go);
  bot.addEventListener("click", () => { hop = performance.now(); wave = hop; speak((li + 1) % lines.length, true); wakeUp(); });

  let sizeKey = "";
  function resize(force) {
    const key = [root.clientWidth, winda.clientHeight, Math.round(small()), devicePixelRatio].join();
    if (!live && !force) return;
    if (key !== sizeKey || force) { sizeKey = key; measure(); settle(); draw(performance.now(), 0); } else remeasure();
    wakeUp();
  }
  addEventListener("resize", () => resize(false));

  async function start() {
    if (!spr) {
      const img = new Image(); img.src = "assets/atlas.webp"; await img.decode();
      const c = document.createElement("canvas"); c.width = img.width; c.height = img.height;
      const g = c.getContext("2d", { willReadFrequently: true }); g.drawImage(img, 0, 0);
      spr = Object.fromEntries(Object.entries(ATLAS).map(([k, [x, y, w, h]]) => [k, { w, h, d: new Uint32Array(g.getImageData(x, y, w, h).data.buffer) }]));
      particles();
      new ResizeObserver(() => { if (live) { remeasure(); wakeUp(); } }).observe($(".swiat"));
    }
    if (reduced.matches) return;
    live = true;
    resize(true);
    root.classList.add("zywy");
    nudge(); loop(); go();
    setTimeout(() => { wave = performance.now(); speak(0); }, 500);
  }
  function stop() {                        // ograniczony ruch: gotowe kadry, cała treść od razu
    live = false; root.classList.remove("zywy"); talking++;
    askEl.textContent = talks[0][0]; replyEl.textContent = talks[0][1]; who.style.visibility = ""; cursor.style.opacity = "";
    replyEl.after(cursor); measure(); write(parts(lines[0]), 1e3, false); bubble.classList.add("show"); bubble.classList.remove("koncowy");
  }
  const mode = () => reduced.matches ? stop() : start();
  reduced.addEventListener("change", mode); mode();
  document.fonts.ready.then(() => { if (W) stars(); });
  addEventListener("resize", () => { if (reduced.matches) measure(); });

  // ================================================================ instalacja: system → polecenie
  const dlg = $("#install");
  const OS = {
    macos: { label: "MACOS", tabs: {
      CURL: `curl -fsSL ${BASE}/install.sh | bash`,
    }, steps: [
      `Open <b>Terminal</b>, paste the command and press Enter. No Docker, no Homebrew, no admin password (Apple Silicon, macOS 15+).`,
      `Jarvo downloads its own pinned tools with checksums and sets up the whole team.`,
      `Connect your model on first start: ChatGPT sign-in or an API key.`,
      `Type <code>jarvo</code> to chat in the terminal, or open <a href="http://localhost:9119/jarvo">localhost:9119</a>.`,
    ] },
    linux: { label: "LINUX", tabs: {
      CURL: `curl -fsSL ${BASE}/install.sh | bash`,
    }, steps: [
      `Paste the command into your terminal and press Enter. No Docker and no sudo; only <code>git</code> is needed.`,
      `Jarvo downloads its own pinned tools with checksums and sets up the whole team.`,
      `Connect your model on first start: ChatGPT sign-in or an API key.`,
      `Type <code>jarvo</code> to chat in the terminal, or open <a href="http://localhost:9119/jarvo">localhost:9119</a>.`,
    ] },
    windows: { label: "WINDOWS", tabs: {
      PS1: `irm ${BASE}/install.ps1 | iex`,
    }, steps: [
      `Open <b>PowerShell</b> (no admin), paste the command and press Enter. No WSL, no Docker, no restart.`,
      `Jarvo downloads its own pinned tools with checksums and sets up the whole team. An older Docker or WSL install is detected and moved over after you agree.`,
      `Connect your model on first start: ChatGPT sign-in or an API key.`,
      `Type <code>jarvo</code> to chat in the terminal, or open <a href="http://localhost:9119/jarvo">localhost:9119</a>.`,
    ] },
  };
  function detect() {
    const p = (navigator.userAgentData && navigator.userAgentData.platform) || navigator.platform || navigator.userAgent;
    if (/win/i.test(p)) return "windows";
    if (/mac|iphone|ipad/i.test(p)) return "macos";
    if (/linux|x11|android|cros/i.test(p)) return "linux";
    return null;
  }
  const detected = detect(), radios = [...dlg.querySelectorAll("[data-os]")];
  let os = null, tab = null;
  // strzałki, Home i End w grupie przycisków (radio i zakładki): jeden przystanek Tab na grupę
  function arrows(e, list, choose) {
    const i = list.indexOf(document.activeElement), n = list.length;
    const to = { ArrowRight: i + 1, ArrowDown: i + 1, ArrowLeft: i - 1, ArrowUp: i - 1, Home: 0, End: n - 1 }[e.key];
    if (i < 0 || to === undefined) return;
    e.preventDefault(); choose((to + n) % n);
  }
  const roving = () => { for (const b of radios) b.tabIndex = os ? (b.dataset.os === os ? 0 : -1) : b === radios[0] ? 0 : -1; };
  function pick(name) {
    os = name; tab = Object.keys(OS[name].tabs)[0];
    for (const b of radios) b.setAttribute("aria-checked", String(b.dataset.os === name));
    roving(); render();
  }
  function render(focus) {
    const o = OS[os], box = $("#inst-cmd"), tabs = $(".tabs", box);
    box.hidden = false;
    tabs.replaceChildren(...Object.keys(o.tabs).map((t) => {
      const b = document.createElement("button"), on = t === tab;
      b.type = "button"; b.id = `tab-${t}`; b.textContent = t; b.tabIndex = on ? 0 : -1;
      b.setAttribute("role", "tab"); b.setAttribute("aria-selected", String(on)); b.setAttribute("aria-controls", "cmd-panel");
      b.onclick = () => { tab = t; render(true); };
      return b;
    }));
    $("#cmd-panel").setAttribute("aria-labelledby", `tab-${tab}`);
    if (focus) $(`#tab-${tab}`).focus();
    $(".inst-for", box).textContent = os === "windows" ? "WINDOWS 10 · 11" : "MACOS · LINUX";
    $("#cmd").textContent = o.tabs[tab];
    // kroki to nasze stałe teksty z linkami: parsujemy je poza dokumentem (DOMParser nie wykonuje skryptów)
    $("#steps").replaceChildren(...o.steps.map((s) => {
      const el = document.createElement("li");
      el.append(...new DOMParser().parseFromString(s, "text/html").body.childNodes);
      return el;
    }));
    uncopied();
  }
  $(".tabs").addEventListener("keydown", (e) => { const names = Object.keys(OS[os].tabs); arrows(e, [...$(".tabs").children], (i) => { tab = names[i]; render(true); }); });
  $(".inst-os").addEventListener("keydown", (e) => arrows(e, radios, (i) => { pick(radios[i].dataset.os); radios[i].focus(); }));
  for (const b of radios) {
    if (b.dataset.os === detected) b.dataset.detected = "";
    b.addEventListener("click", () => pick(b.dataset.os));
  }
  roving();
  const copy = $("#copy"), copySay = $("#copy-say");
  let copyTimer = 0;
  function uncopied() { clearTimeout(copyTimer); copy.textContent = "COPY"; copy.classList.remove("ok"); copySay.textContent = ""; }
  copy.addEventListener("click", async () => {
    const text = $("#cmd").textContent;
    try { await navigator.clipboard.writeText(text); }
    catch { const r = document.createRange(); r.selectNodeContents($("#cmd")); getSelection().removeAllRanges(); getSelection().addRange(r); document.execCommand("copy"); }
    copy.textContent = "COPIED"; copy.classList.add("ok"); copySay.textContent = "COPIED";
    clearTimeout(copyTimer); copyTimer = setTimeout(uncopied, 1800);
  });
  for (const b of document.querySelectorAll("[data-install]")) b.addEventListener("click", () => {
    if (detected && !os) pick(detected);
    dlg.showModal();
    (radios.find((r) => r.tabIndex === 0) || radios[0]).focus();
  });
  dlg.addEventListener("click", (e) => { if (e.target === dlg) dlg.close(); });   // klik w tło zamyka
})();
