// Piętro „co umiemy” w pierwszym spotkaniu (docs/HQ.md „Pierwsze spotkanie”, pakiet „budynek”, scena w 37-budynek.js):
// cztery pokoje zespołu, w każdym na dużym ekranie jedna praca od początku do gotowego wyniku. Każdy pokój to czysta
// funkcja postępu p (0..1), więc długość sceny idzie za nagraniem, a wynik (p = 1) stoi dalej bez liczenia klatek.
// Ekran ma 88 × 54 piksele rysunku; p < 0 = w pokoju ciemno, nikt jeszcze nie pracuje.

const BUD_SALA = { w: 100, h: 84, ex: 6, ey: 6, ew: 88, eh: 54 };     // pokój i miejsce ekranu w pokoju
const BUD_SALE = [["3B4A78", "2F3C64", 0], ["c2", "581020", 1], ["w2", "w3", 2], ["l1", "4A6C12", -1]];      // ściana, listwy, kto pracuje (-1 = komputer sam)

// gdzie stoją pokoje: na szerokim ekranie 2 × 2 przy prawym brzegu z windą po lewej, na wąskim jeden obok Jarva
function budSaleUklad(W, H, szeroko) {
  const { w, h } = BUD_SALA, gy = H - BUD_PODLOGA, dol = gy - h - 1, kx = w + 3, ky = h + 3;
  const x = szeroko ? W - 2 * w - 6 - Math.max(3, Math.min(34, Math.round((W - 440) / 3))) : Math.max(58, Math.min(W - w - 3, Math.round((W - w - 60) / 2) + 60));
  // [x, y] pokoju; na wąskim ekranie widać tylko ten, o którym mowa
  const miejsce = (i, teraz = i) => (szeroko ? [x + (i % 2) * kx, dol - (i < 2 ? ky : 0)] : i === teraz ? [x, dol] : null);
  return { x, dol, robot: x - (szeroko ? 66 : 60), szeroko, miejsce, gora: szeroko ? dol - ky : dol };
}
function budPokazPietro(W, H, sale) {
  const B = budPlansza(W, H), f = H - BUD_PODLOGA, { w, h } = BUD_SALA, sw = sale.szeroko ? 2 * w + 3 : w;
  B.rect(0, 0, W, H, "m2");
  for (let y = f % 12, k = 0; y < f; y += 12, k++) { B.rect(0, y, W, 1, "1C2331"); for (let x = (k % 2) * 14; x < W; x += 28) B.rect(x, y, 1, 12, "1C2331"); }
  B.rect(0, f - 3, W, 3, "m1");
  if (sale.szeroko) {                          // szyb windy: Jarvo jeździ między rzędami pokojów
    const x = sale.robot - 7;
    B.rect(x, 0, 70, f, "m1"); B.rect(x, 0, 1, f, "m0"); B.rect(x + 69, 0, 1, f, "m0");
    for (const q of [3, 65]) { B.rect(x + q, 0, 2, f, "m3"); for (let y = f % 14; y < f; y += 14) B.rect(x + q, y, 2, 1, "m5"); }
  }
  // rama pokojów: ściany nośne i strop z lampkami
  B.rect(sale.x - 4, sale.gora - 4, sw + 8, f - sale.gora + 4, "m0"); B.rect(sale.x - 3, sale.gora - 3, sw + 6, f - sale.gora + 3, "m5"); B.rect(sale.x - 3, sale.gora - 3, sw + 6, 1, "m7");
  B.rect(sale.x - 1, sale.gora - 1, sw + 2, f - sale.gora + 1, "m0");
  budStrop(B, "m4", "m6", "m2");
  return B;
}

const budE = (p, a, b) => { const t = (p - a) / (b - a); return t <= 0 ? 0 : t >= 1 ? 1 : t * t * (3 - 2 * t); };
const budLin = (p, a, b) => Math.max(0, Math.min(1, (p - a) / (b - a)));

// kursor 7 × 10, kółko kliknięcia i zielona pieczątka gotowej pracy (wyskakuje i staje)
const BUD_KURSOR = ["#......", "##.....", "#W#....", "#WW#...", "#WWW#..", "#WWWW#.", "#WWWWW#", "#WW####", "##W#...", ".###..."];
function budKursor(R, x, y, klik) {
  if (klik > 0 && klik < 1) {
    const r = 3 + klik * 6;
    for (let k = 0; k < 20; k++) R.dot(Math.round(x + Math.cos(k * 0.314) * r), Math.round(y + Math.sin(k * 0.314) * r), "c4");
  }
  const d = klik > 0 && klik < 0.5 ? 1 : 0;
  BUD_KURSOR.forEach((r, j) => [...r].forEach((c, i) => c !== "." && R.dot(Math.round(x) + i + d, Math.round(y) + j + d, c === "#" ? "m0" : "w0")));
}
function budPieczatka(R, x, y, q) {
  if (q <= 0) return;
  const d = q < 0.5 ? 2 : 0;
  R.box(x - d, y - d, 13 + d * 2, 11 + d * 2, "l3", "m0", "l4", "l2");
  for (const [i, j] of [[3, 5], [4, 6], [5, 7], [6, 6], [7, 5], [8, 4], [9, 3]]) R.rect(x + i, y + j - 1, 1, 2, "m0");
}
const budKreski = (R, x, y, w, h, c) => { for (let k = 0; k < w; k += 3) { R.rect(x + k, y, Math.min(2, w - k), 1, c); R.rect(x + k, y + h - 1, Math.min(2, w - k), 1, c); } for (let k = 0; k < h; k += 3) { R.rect(x, y + k, 1, Math.min(2, h - k), c); R.rect(x + w - 1, y + k, 1, Math.min(2, h - k), c); } };
// napis, który mieści się w szerokości: całość, węższe litery, potem samo słowo („Pizzeria Kometa” = „Kometa”, bo rodzaj
// lokalu nic nie mówi); null = krój nie ma tych znaków albo za długi
const BUD_RODZAJE = /^(pizzeria|restauracja|kawiarnia|cukiernia|piekarnia|bar|bistro|salon|studio|sklep|firma|gabinet|biuro|kancelaria|warsztat|hotel|fryzjer|the|cafe|restaurant|bakery|shop)\s+/i;
function budZmiesc(tekst, maks) {
  const caly = String(tekst || "").trim(), slowo = caly.replace(BUD_RODZAJE, "").split(/\s+/)[0];
  return [budNapis(caly), budNapis(caly, true), budNapis(slowo), budNapis(slowo, true)].find((n) => n && n.w > 0 && n.w <= maks) || null;
}
// widok ze wzgórzami i słońcem; `s` = wysokość słońca 0..1
function budWidok(R, x, y, w, h, s) {
  const S = budPlansza(w, h);
  S.vgrad(0, h, ["c2", "c3", "c4", "c5", "c6", "c7"]);
  S.disc(Math.round(w * 0.64), Math.round(h * (1.05 - 0.62 * s)), Math.max(3, Math.round(h * 0.2)), "c8");
  for (let i = 0; i < w; i++) { const a = Math.round(h * 0.3 + Math.sin(i / 6 + 1) * h * 0.09), b = Math.round(h * 0.17 + Math.sin(i / 9 + 4) * h * 0.08); S.rect(i, h - a, 1, a, "c1"); S.rect(i, h - b, 1, b, "l2"); S.rect(i, h - b, 1, 1, "l3"); }
  return S;
}
const budWklej = (R, S, x, y, ile = 1) => { for (let j = 0; j < S.h; j++) for (let i = 0; i < S.w; i++) if (ile >= 1 || ile > BUD_BAYER[(j & 3) * 4 + (i & 3)]) R.dot(x + i, y + j, S.d[j * S.w + i]); };

// 1. pusta przeglądarka → szkic z kresek → gotowa strona z nazwą, obrazem i przyciskiem, który już działa
function budPokazStrona(R, p, t, { nazwa }) {
  R.rect(0, 0, 88, 54, "w0");
  R.rect(0, 0, 88, 8, "m5"); R.rect(0, 7, 88, 1, "m0");
  ["c5", "c7", "l3"].forEach((c, i) => R.rect(3 + i * 4, 2, 2, 3, c));
  R.rect(17, 1, 58, 5, "w0"); R.rect(20, 3, Math.round(budLin(p, 0.03, 0.13) * 34), 1, "m4");
  if (p < 0.13 && (t / 220 | 0) % 2) R.rect(20 + Math.round(budLin(p, 0.03, 0.13) * 34), 2, 1, 3, "m0");
  const szkic = [[4, 11, 7, 6, 0.16], [4, 20, 80, 11, 0.26], [4, 34, 38, 18, 0.42], [47, 34, 37, 7, 0.56], [47, 43, 28, 9, 0.68]];
  szkic.forEach(([x, y, w, h, gotowe], i) => { if (p > 0.1 + i * 0.025 && p < gotowe + 0.05) budKreski(R, x, y, w, h, "w4"); });
  const logo = budE(p, 0.16, 0.22);
  if (logo) { R.rect(4, 11, 7, 6, "c4"); R.rect(6, 13, 3, 2, "w0"); [58, 67, 76].forEach((x, i) => R.rect(x, 13, Math.round(7 * budLin(p, 0.17 + i * 0.02, 0.23 + i * 0.02)), 2, "m5")); }
  const n = budZmiesc(nazwa, 80), pisz = budLin(p, 0.26, 0.4);
  if (n) { const S = budPlansza(Math.max(1, Math.ceil(n.w * pisz)), BUD_WYS_LITER); S.napis(n, 0, 0, "m1"); for (let i = 0; i < S.d.length; i++) if (S.d[i]) R.dot(4 + i % S.w, 18 + (i / S.w | 0), S.d[i]); }
  else for (const [y, w] of [[21, 66], [27, 44]]) R.rect(4, y, Math.round(w * pisz), 4, "m1");
  const ob = budLin(p, 0.42, 0.58);
  if (ob) { budWklej(R, budWidok(R, 0, 0, 38, 18, budE(p, 0.44, 0.7)), 4, 34, ob); if (ob >= 1) { R.rect(4, 34, 38, 1, "m1"); R.rect(4, 51, 38, 1, "m1"); R.rect(4, 34, 1, 18, "m1"); R.rect(41, 34, 1, 18, "m1"); } }
  [[34, 36], [37, 32], [40, 22]].forEach(([y, w], i) => R.rect(47, y, Math.round(w * budLin(p, 0.56 + i * 0.04, 0.64 + i * 0.04)), 1, "m5"));
  const g = budLin(p, 0.68, 0.74), wcisk = p > 0.87 && p < 0.91;
  if (g) {
    const d = g < 0.5 ? 1 : 0, y = 43 + (wcisk ? 1 : 0);
    R.box(47 - d, y - d, 28 + d * 2, 9 + d * 2 - (wcisk ? 1 : 0), wcisk ? "l2" : "l3", "m0", "l4", wcisk ? 0 : "l2"); R.rect(52, y + 4, 13, 1, "m0"); R.rect(68, y + 3, 1, 3, "m0"); R.rect(69, y + 4, 1, 1, "m0");
  }
  const k = budE(p, 0.76, 0.86);
  if (k) budKursor(R, 86 - 22 * k, 56 - 9 * k, budLin(p, 0.87, 0.95));
  budPieczatka(R, 73, 11, budLin(p, 0.93, 0.98));
}

// 2. ujęcia z kosza wskakują na oś, dochodzą napisy i dźwięk, głowica jedzie, a podgląd gra kolejne ujęcia
const BUD_UJECIA = [[3, 17, "c5"], [20, 15, "l2"], [35, 19, "c7"], [54, 13, "m6"], [67, 18, "c4"]];      // x na osi, długość, kolor
function budUjecie(S, nr, u, t, nazwa) {
  const { w, h } = S;
  if (nr === 0) { budWklej(S, budWidok(S, 0, 0, w, h, 0.2 + u * 0.8), 0, 0); return; }
  if (nr === 1) {                              // ktoś macha do kamery
    S.rect(0, 0, w, h, "l1"); for (let j = 4; j < h; j += 6) S.rect(0, j, w, 1, "4A6C12");
    const y = h - 17 + ((u * 8 | 0) % 2), r = (u * 7 | 0) % 2;
    budGlowaMala(S, 14, y, "c4", "w1", true); S.rect(16, h - 7, 9, 7, "c4"); S.rect(13, h - 6, 3, 6, "c3"); S.rect(25, h - 9, 3, 4, "c4"); S.rect(27 + r, h - 14, 4, 5, "w0"); S.rect(27, h - 10, 2, 3, "c4");
    return;
  }
  if (nr === 2) {                              // przejazd po mieście
    S.vgrad(0, h, ["1E2750", "3B4A78", "c4", "c7"]);
    const M = budPlansza(w + 26, h); budMiasto(M, h, -2, budKolor("19101C"), ["c8", "c6"], 0.45, 7, [9, 19], [6, 11], 999);
    const o = Math.round(u * 25); for (let j = 0; j < h; j++) for (let i = 0; i < w; i++) if (M.d[j * M.w + i + o]) S.dot(i, j, M.d[j * M.w + i + o]);
    return;
  }
  if (nr === 3) {                              // rosnące serce
    S.rect(0, 0, w, h, "w1"); const s = u < 0.35 ? 1 : u < 0.55 ? 3 : 2;
    [".#.#.", "#####", "#####", ".###.", "..#.."].forEach((r, j) => [...r].forEach((c, i) => c === "#" && S.rect((w >> 1) + (i - 2) * s * 2 - s, (h >> 1) + (j - 2) * s * 2 - s, s * 2, s * 2, "c4")));
    return;
  }
  S.rect(0, 0, w, h, "m0");                    // plansza końcowa z nazwą
  S.blask(w >> 1, h >> 1, 20, 0.5 * Math.min(1, u * 3), "c4");
  const n = budZmiesc(nazwa, w - 4);
  if (n) S.napis(n, (w - n.w) >> 1, (h >> 1) - 8, "w0"); else S.rect(8, (h >> 1) - 2, w - 16, 4, "w0");
  S.rect((w >> 1) - Math.round(12 * Math.min(1, u * 2)), h - 5, Math.round(24 * Math.min(1, u * 2)), 1, "l3");
}
function budPokazFilm(R, p, t, { nazwa }) {
  R.rect(0, 0, 88, 54, "m1"); R.rect(0, 32, 88, 22, "m2"); R.rect(0, 32, 88, 1, "m4");
  for (let x = 3; x < 86; x += 8) R.rect(x, 33, 1, x % 24 === 3 ? 2 : 1, "m6");
  R.rect(3, 36, 82, 9, "m1"); R.rect(3, 46, 82, 2, "m1"); R.rect(3, 49, 82, 4, "m1");
  R.rect(2, 2, 14, 28, "m2");                  // kosz z ujęciami
  const wpadlo = BUD_UJECIA.map((_, i) => budLin(p, 0.05 + i * 0.065, 0.14 + i * 0.065));
  BUD_UJECIA.forEach(([, , c], i) => { if (!wpadlo[i]) { R.box(4, 4 + i * 5, 10, 4, c, "m0"); } });
  const napisy = budLin(p, 0.36, 0.44), dzwiek = budLin(p, 0.4, 0.5);
  for (let x = 6; x < 6 + 76 * napisy; x += 15) R.rect(x, 46, 10, 2, "w1");
  for (let x = 3; x < 3 + 82 * dzwiek; x += 2) { const h = 1 + Math.round(Math.abs(Math.sin(x * 0.7) * Math.cos(x * 0.23)) * 3); R.rect(x, 53 - h, 1, h, "l2"); }
  BUD_UJECIA.forEach(([x, w, c], i) => {
    const q = wpadlo[i];
    if (!q) return;
    const e = q * q * (3 - 2 * q), px = Math.round(4 + (x - 4) * e), py = Math.round(4 + i * 5 + (36 - 4 - i * 5) * e - Math.sin(e * Math.PI) * 10), pw = Math.round(10 + (w - 10) * e);
    R.box(px, py, pw - 1, 9, c, "m0", "w0"); if (q >= 1) { R.rect(px + 2, py + 3, 4, 3, "m1"); R.rect(px + 2, py + 7, pw - 5, 1, "m0"); }
  });
  // podgląd: przed graniem pierwsza klatka, w trakcie ujęcie spod głowicy, na końcu plansza
  const u = budLin(p, 0.5, 0.92), gx = 3 + u * 82;
  let nr = BUD_UJECIA.findIndex(([x, w]) => gx < x + w);
  if (nr < 0) nr = 4;
  const S = budPlansza(48, 26);
  if (wpadlo[0] >= 1) budUjecie(S, nr, u >= 1 ? 1 : (gx - BUD_UJECIA[nr][0]) / BUD_UJECIA[nr][1], t, nazwa); else S.rect(0, 0, 48, 26, "m0");
  R.box(19, 2, 50, 28, "m0", "m5"); budWklej(R, S, 20, 3);
  if (u <= 0) for (let k = 0; k < 5; k++) R.rect(41 + k, 11 + k, 1, 10 - k * 2, "w0");
  R.rect(72, 5, 12, 1, "m4"); for (let i = 0; i < 4; i++) R.rect(72, 9 + i * 5, u > 0 && u < 1 ? 3 + ((t / 110 + i * 5) | 0) % 9 : 6, 2, i % 2 ? "c5" : "l3");      // poziomy dźwięku
  if (p > 0.46) { const x = Math.round(gx); R.rect(x, 33, 1, 21, "w0"); R.rect(x - 1, 32, 3, 2, "c5"); }
  budPieczatka(R, 72, 17, budLin(p, 0.93, 0.98));
}

// 3. trzy artykuły, lupa zaznacza w każdym jedno zdanie, a zdanie ląduje w notatce z kolorem swojego źródła
const BUD_ZRODLA = [[3, "c4"], [22, "l2"], [41, "5B7BD0"]];
function budPokazResearch(R, p, t) {
  R.rect(0, 0, 88, 54, "m3"); for (let y = 6; y < 54; y += 8) R.rect(0, y, 88, 1, "2A3346");
  const cele = [[10, 22], [29, 30], [48, 19]], start = [0.17, 0.39, 0.61];
  BUD_ZRODLA.forEach(([x, c], i) => {
    const e = budE(p, 0.02 + i * 0.03, 0.09 + i * 0.03), y = 4 + Math.round((1 - e) * 52), zazn = budLin(p, start[i] + 0.05, start[i] + 0.13);
    R.box(x, y, 17, 42, "w0", "m0"); R.rect(x + 2, y + 2, 13, 3, c); R.rect(x + 2, y + 7, 9, 2, "m1");
    for (let j = 0; j < 8; j++) R.rect(x + 2, y + 12 + j * 3 + (j > 3 ? 3 : 0), [13, 12, 13, 8, 13, 11, 13, 6][(j + i * 3) % 8], 1, "m7");
    const ly = cele[i][1] - 4;
    if (zazn) { R.rect(x + 1, y + ly - 2, Math.round(15 * zazn), 5, "l3"); R.rect(x + 2, y + ly - 1, 13, 1, "m1"); R.rect(x + 2, y + ly + 1, 10, 1, "m1"); }
  });
  // notatka z prawej: nagłówek i trzy zdania, każde z kwadratem w kolorze źródła
  const wjazd = budE(p, 0.12, 0.2), nx = 61 + Math.round((1 - wjazd) * 30);
  R.box(nx, 3, 25, 46, "c8", "m0", "w0", "c7"); R.rect(nx + 3, 6, 15, 3, "c3");
  start.forEach((s, i) => {
    const e = budE(p, s + 0.13, s + 0.2), pisz = budLin(p, s + 0.19, s + 0.24), [cx, cy] = cele[i], y = 14 + i * 10;
    if (e > 0 && e < 1) R.rect(Math.round(cx - 6 + (nx + 3 - cx + 6) * e), Math.round(cy + (y - cy) * e - Math.sin(e * Math.PI) * 9), 12, 3, "l3");
    if (pisz) { R.rect(nx + 3, y, 3, 3, "m0"); R.rect(nx + 3, y, 2, 2, BUD_ZRODLA[i][1]); R.rect(nx + 8, y, Math.round(13 * pisz), 1, "m1"); R.rect(nx + 8, y + 3, Math.round([10, 12, 8][i] * pisz), 1, "m1"); }
  });
  // spis źródeł pod notatką: trzy podkreślone adresy
  BUD_ZRODLA.forEach(([, c], i) => { const q = budLin(p, 0.86 + i * 0.015, 0.9 + i * 0.015); if (q) R.rect(nx + 3 + i * 7, 45, Math.round(5 * q), 2, c); });
  // lupa: droga między zdaniami, w środku ten sam obraz dwa razy większy
  const punkty = [[0.08, 30, 62], [0.17, 10, 22], [0.31, 11, 23], [0.39, 29, 30], [0.53, 30, 31], [0.61, 48, 19], [0.77, 49, 20], [0.88, 40, 66]];
  const k = punkty.findIndex(([q]) => p < q);
  if (k > 0) {
    const [a, ax, ay] = punkty[k - 1], [b, bx, by] = punkty[k], e = budE(p, a, b), x = Math.round(ax + (bx - ax) * e), y = Math.round(ay + (by - ay) * e), r = 8, zrodlo = R.d.slice();
    R.line(x + 6, y + 6, x + 12, y + 12, "m0", 4); R.line(x + 6, y + 6, x + 12, y + 12, "c4", 2);
    for (let j = -r - 1; j <= r + 1; j++) for (let i = -r - 1; i <= r + 1; i++) {
      const q = Math.hypot(i, j), sx = x + Math.trunc(i / 2), sy = y + Math.trunc(j / 2);
      if (q > r + 1) continue;
      R.dot(x + i, y + j, q > r ? "m0" : q > r - 1.6 ? "w2" : sx >= 0 && sy >= 0 && sx < R.w && sy < R.h ? zrodlo[sy * R.w + sx] : "m3");
    }
    R.rect(x - 4, y - 5, 3, 1, "w0"); R.rect(x - 5, y - 4, 1, 2, "w0");
  }
  budPieczatka(R, 53, 38, budLin(p, 0.93, 0.98));
}

// 4. kursor bez człowieka: klika pola, wpisuje, zaznacza i wysyła formularz
function budPokazKomputer(R, p, t) {
  R.vgrad(0, 54, ["1E2750", "16203E", "121A30"]);
  R.rect(0, 49, 88, 5, "m2"); R.rect(2, 50, 4, 3, "l3"); [9, 14, 19].forEach((x, i) => R.rect(x, 50, 3, 3, ["c4", "m6", "c7"][i]));
  R.box(7, 2, 74, 45, "w1", "m0"); R.rect(8, 3, 72, 6, "c4"); R.rect(11, 5, 22, 2, "w0"); R.rect(75, 5, 3, 2, "w0");
  const pola = [[13, 0.13, 0.17, 0.31, 34], [22, 0.36, 0.4, 0.52, 25]];                 // y, kliknięcie, pisanie od i do, długość wpisu
  pola.forEach(([y, klik, a, b, dl], i) => {
    const teraz = p > klik && p < b + 0.03, ile = Math.round(dl * budLin(p, a, b));
    R.rect(12, y + 2, [13, 10][i], 2, "m4"); R.box(30, y, 45, 7, "w0", teraz ? "c4" : "m6");
    for (let x = 0; x < ile; x++) if (x % 6 !== 5) R.rect(33 + x, y + 3 - (x * 7 % 3 === 0 ? 1 : 0), 1, 2, "m1");
    if (teraz && (t / 200 | 0) % 2) R.rect(33 + ile, y + 2, 1, 3, "c4");
  });
  const zazn = p > 0.62;
  R.box(12, 31, 7, 7, zazn ? "l3" : "w0", "m0"); if (zazn) for (const [i, j] of [[2, 3], [3, 4], [4, 3], [5, 2]]) R.dot(12 + i, 31 + j, "m0"); R.rect(22, 33, 38, 1, "m5"); R.rect(22, 35, 26, 1, "m5");
  const wcisk = p > 0.78 && p < 0.82, po = budLin(p, 0.83, 0.9), kol = po ? "l3" : "c4";
  R.box(50, 38 + (wcisk ? 1 : 0), 25, 7, kol, "m0", po ? "l4" : "c5", po ? "l2" : "c3"); if (po) for (const [i, j] of [[0, 2], [1, 3], [2, 4], [3, 3], [4, 2], [5, 1]]) R.dot(60 + i, 39 + j, "m0"); else R.rect(55, 41 + (wcisk ? 1 : 0), 15, 1, "w0");
  // wysłane: koperta odlatuje z okna
  const lot = budLin(p, 0.84, 0.96);
  if (lot > 0 && lot < 1) { const x = Math.round(56 + lot * 30), y = Math.round(36 - lot * 40); R.box(x, y, 13, 9, "w0", "m0"); for (let k = 0; k < 5; k++) { R.dot(x + 1 + k, y + 1 + k, "m4"); R.dot(x + 11 - k, y + 1 + k, "m4"); } }
  const droga = [[0, 82, 46], [0.05, 82, 46], [0.13, 46, 17], [0.3, 46, 17], [0.36, 42, 26], [0.52, 44, 27], [0.6, 15, 35], [0.68, 15, 35], [0.77, 64, 42], [1, 64, 42]];
  const k = Math.max(1, droga.findIndex(([q]) => p < q)), [a, ax, ay] = droga[p >= 1 ? 8 : k - 1], [b, bx, by] = droga[p >= 1 ? 9 : k], e = budE(p, a, b);
  const klik = [0.13, 0.36, 0.61, 0.78].map((q) => budLin(p, q, q + 0.07)).find((q) => q > 0 && q < 1) || 0;
  budKursor(R, ax + (bx - ax) * e, ay + (by - ay) * e, klik);
  budPieczatka(R, 63, 28, budLin(p, 0.93, 0.98));
}

const BUD_POKAZ = [budPokazStrona, budPokazFilm, budPokazResearch, budPokazKomputer];

// cały pokój: ściana w kolorze zespołu, ekran, biurko, ktoś przy pracy; ciemny, dopóki nikt tu nie zajrzał
function budSala(nr, p, t, zyje, o) {
  const { w, h, ex, ey, ew, eh } = BUD_SALA, R = budPlansza(w, h), jasno = p >= 0, [sc, sc2, kto] = BUD_SALE[nr], praca = zyje && p > 0 && p < 1;
  R.rect(0, 0, w, h, jasno ? sc : "1C2331"); for (let y = 5; y < h; y += 6) R.rect(0, y, w, 1, jasno ? sc2 : "m2");
  if (jasno) R.dith(8, 0, w - 16, 30, "w0", (i, j) => 0.42 - j / 50 - Math.abs(i - w / 2) / 130);
  R.box(ex - 2, ey - 2, ew + 4, eh + 4, "m0", "m0", jasno ? "m5" : "m4"); R.rect(ex - 1, ey + eh, ew + 2, 1, jasno ? "m4" : "m2");
  if (jasno) { const E = budPlansza(ew, eh); BUD_POKAZ[nr](E, p, t, o); budWklej(R, E, ex, ey); }
  else { R.rect(ex, ey, ew, eh, "m0"); R.rect(ex + ew - 5, ey + eh - 3, 2, 1, "c4"); }
  R.rect(0, h - 4, w, 4, jasno ? "m4" : "m2"); R.rect(0, h - 4, w, 1, jasno ? "m6" : "m3");
  const b = h - 14, c = (a, z) => (jasno ? a : z);              // biurko z klawiaturą i drobiazgami
  if (kto >= 0) {
    const kurtka = jasno ? budKolor(BUD_KURTKI[kto * 3 % BUD_KURTKI.length]) : BUD_K.m3, sk = praca && Math.sin(t / 130) > 0;
    R.rect(12, b - 4, 9, 8, "m0"); R.rect(13, b - 4, 7, 8, kurtka); budGlowaMala(R, 10, b - 13 + (jasno ? (sk ? 1 : 0) : 2), kurtka, jasno ? "w1" : "m5", jasno && !(praca && (t / 130 | 0) % 27 === 0), jasno);
    R.rect(4, b, w - 8, 3, c("w4", "m3")); R.rect(4, b, w - 8, 1, c("w0", "m4"));
    if (jasno) { R.rect(20, b - 2 + (sk ? 1 : 0), 3, 2, "w0"); R.rect(12, b - 2 + (sk ? 0 : 1), 3, 2, "w0"); }
  } else { R.rect(4, b, w - 8, 3, c("w4", "m3")); R.rect(4, b, w - 8, 1, c("w0", "m4")); R.box(12, b - 4, 26, 4, c("m2", "m1"), "m0"); for (let x = 14; x < 36; x += 3) R.rect(x, b - 2, 2, 1, praca && ((t / 90 | 0) * 7 + x) % 11 < 3 ? "l3" : c("m6", "m3")); }
  for (const x of [8, w - 12]) R.rect(x, b + 3, 3, 7, c("m5", "m3"));
  if (nr === 0) { R.box(66, b - 5, 7, 5, c("c4", "m2"), "m0"); R.rect(68, b - 8, 1, 3, c("c7", "m3")); R.rect(70, b - 9, 1, 4, c("l3", "m3")); R.rect(82, b - 3, 8, 3, c("w1", "m3")); }      // kubek z kredkami, papier
  if (nr === 1) { R.box(62, b - 7, 13, 7, c("m1", "m1"), "m0"); for (let x = 63; x < 74; x += 4) R.rect(x, b - 6, 2, 2, c("w0", "m4")); R.rect(82, b - 6, 1, 6, c("m6", "m3")); R.rect(80, b - 8, 5, 3, c("m0", "m0")); }      // klaps, mikrofon
  if (nr === 2) [["c4", 5], ["m5", 7], ["l2", 6], ["c7", 7], ["c3", 5]].forEach(([k, hh], i) => { R.rect(66 + i * 4, b - hh, 4, hh, "m0"); R.rect(66 + i * 4, b - hh + 1, 3, hh - 1, c(k, "m3")); });      // książki
  if (nr === 3) { R.box(74, b - 5, 8, 5, c("c6", "m2"), "m0"); [[76, 4], [78, 6], [80, 3]].forEach(([x, hh]) => R.rect(x, b - 5 - hh, 1, hh, c("l3", "m3"))); R.rect(75, b - 9, 3, 1, c("l3", "m3")); }      // roślina
  return R;
}
