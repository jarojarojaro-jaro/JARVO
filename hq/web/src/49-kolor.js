// ------------------------------------------------------------------ edytor: kolor klipu (strona koloru)
// Grade klipu (clip.color) to jeden słownik, ten sam co edytor.kolor_norm w Pythonie (testy w node:
// tests/test_edytor_kolor.py): styl i cztery suwaki jak dotąd oraz pola toru koloru (ekspozycja, balans, koła CDL,
// krzywe, odcienie, gęstość, vibrance, look z siłą, ochrona skóry, wykończenie). Eksport, kolor.py Wideografa
// i klatki strony koloru liczą go jednym torem na serwerze (tablica 3D lut3d i wykończenie). Podgląd przy
// odtwarzaniu: filtr SVG (feComponentTransfer „table” + feColorMatrix, sRGB) na warstwie klipu; styl i suwaki
// liczone tu dokładnie (przepis edytor.kolor_tabele), każdy inny grade przybliżony z jego tablicy (krzywe kanałów
// z osi szarości i nasycenie, /edit/kolor-przyblizenie). Dokładny obraz to klatki z serwera na stronie koloru.
const ED_KOLOR_STYLE = {
  naturalny: { contrast: 8, saturation: 6, krzywa: 0.5 },
  cieply: { contrast: 10, saturation: -6, temperature: 30, krzywa: 0.6 },
  chlodny: { contrast: 6, saturation: -4, temperature: -28 },
  kinowy: { contrast: 14, saturation: -16, temperature: 10, krzywa: 1.0 },
  zywy: { contrast: 10, saturation: 30 },
  czb: { contrast: 18, saturation: -100, krzywa: 0.6 },
  wyblakly: { contrast: -18, saturation: -24, lift: 0.07 },
};
const ED_KOLOR_NAZWY = [["naturalny", "Naturalny", "Natural"], ["cieply", "Ciepły", "Warm"], ["chlodny", "Chłodny", "Cool"],
  ["kinowy", "Kinowy", "Cinematic"], ["zywy", "Żywy", "Vivid"], ["czb", "Czarno-biały", "Black & white"], ["wyblakly", "Wyblakły", "Faded"]];
const ED_KOLOR_SUWAKI = [["brightness", "Jasność", "Brightness"], ["contrast", "Kontrast", "Contrast"],
  ["saturation", "Nasycenie", "Saturation"], ["temperature", "Temperatura", "Temperature"]];
const ED_KOLOR_X = [0, 0.25, 0.5, 0.75, 1];
const ED_KOLOR_S = [0, -0.04, 0, 0.04, 0];          // krzywa S: cienie w dół, światła w górę
// pola grade'u i zakresy: te same co KOLOR_* w edytor.py (test porównuje)
const ED_KOLOR_WEJSCIA = ["rec709", "hlg", "pq", "log"];
const ED_KOLOR_LICZBY = { ekspozycja: [-3, 3, 0], odcien: [-100, 100, 0], pivot: [0.2, 0.8, 0.5], gestosc: [-100, 100, 0],
  vibrance: [-100, 100, 0], skora: [0, 1, 0.6] };
const ED_KOLOR_TROJKI = { balans: [0.5, 2, 1], cienie: [-0.2, 0.2, 0], srodek: [0.5, 2, 1], swiatla: [0.5, 2, 1] };
const ED_KOLOR_KRZYWE = ["master", "r", "g", "b"];
const ED_KOLOR_KRZYWA_MAX = 16;
const ED_KOLOR_ODCIENIE = ["czerwien", "pomarancz", "zolc", "zielen", "turkus", "niebieski", "fiolet", "magenta"];
const ED_KOLOR_WYKONCZENIE = { poswiata: [0, 1], deband: [0, 1], winieta: [0, 1], ostrosc: [-1, 1], ziarno: [0, 1] };
const ED_KOLOR_LOOK_SILA = 0.35;
const kolorR4 = (v) => Math.floor(v * 10000 + 0.5) / 10000;
const kolorObj = (x) => !!x && typeof x === "object" && !Array.isArray(x);

// float(v) z Pythona ograniczony do lo…hi; zły zapis i nieskończoność = d (edytor._num)
function kolorNum(v, lo, hi, d) {
  const x = typeof v === "number" || typeof v === "boolean" ? +v
    : typeof v === "string" && /^\s*[+-]?(\d+\.?\d*|\.\d+)(e[+-]?\d+)?\s*$/i.test(v) ? +v : NaN;
  return Number.isFinite(x) ? Math.min(hi, Math.max(lo, x)) : d;
}
// round(x, nd) z Pythona: dokładna wartość liczby, remis do parzystej (toFixed daje remis w górę)
function kolorRound(x, nd) {
  if (!x) return 0;
  const a = Math.abs(x), s = a.toFixed(100), i = s.indexOf(".");
  let v = +a.toFixed(nd);
  if (/^50*$/.test(s.slice(i + 1 + nd))) {
    const ostatnia = +(nd ? s[i + nd] : s[i - 1]);
    if (ostatnia % 2 === 0) v = +s.slice(0, i + 1 + nd);
  }
  return x < 0 && v ? -v : v;
}
// punkty krzywej [[x, y], …] (2…16, 0…1, rosnące x); prosta y = x albo zły zapis = null (edytor._krzywa_norm)
function kolorKrzywaNorm(raw) {
  if (!Array.isArray(raw)) return null;
  const pts = new Map();
  for (const p of raw.slice(0, ED_KOLOR_KRZYWA_MAX)) {
    if (Array.isArray(p) && p.length === 2) pts.set(kolorRound(kolorNum(p[0], 0, 1, -1), 4), kolorRound(kolorNum(p[1], 0, 1, 0), 4));
  }
  pts.delete(-1);
  const out = [...pts.keys()].sort((a, b) => a - b).map((x) => [x, pts.get(x)]);
  if (out.length < 2 || (out.every(([x, y]) => Math.abs(x - y) < 1e-4) && out[0][0] === 0 && out[out.length - 1][0] === 1)) return null;
  return out;
}
// grade klipu: styl i suwaki całkowite −100…100 oraz pola toru koloru w zakresach; wartości neutralne odpadają,
// null = bez korekty (edytor.kolor_norm)
function kolorNorm(raw) {
  if (!kolorObj(raw)) return null;
  const out = typeof raw.look === "string" && Object.prototype.hasOwnProperty.call(ED_KOLOR_STYLE, raw.look) ? { look: raw.look } : {};
  for (const [k] of ED_KOLOR_SUWAKI) {
    const v = Math.floor(kolorNum(raw[k], -100, 100, 0) + 0.5);
    if (v) out[k] = v;
  }
  if (ED_KOLOR_WEJSCIA.includes(raw.wejscie)) out.wejscie = raw.wejscie;
  for (const [k, [lo, hi, n]] of Object.entries(ED_KOLOR_LICZBY)) {
    const v = kolorRound(kolorNum(raw[k], lo, hi, n), 4);
    if (v !== n) out[k] = v;
  }
  for (const [k, [lo, hi, n]] of Object.entries(ED_KOLOR_TROJKI)) {
    const t = raw[k];
    if (!Array.isArray(t) || t.length !== 3) continue;
    const v = t.map((x) => kolorRound(kolorNum(x, lo, hi, n), 4));
    if (v.some((x) => x !== n)) out[k] = v;
  }
  const kr = kolorObj(raw.krzywe) ? raw.krzywe : {}, krzywe = {};
  for (const k of ED_KOLOR_KRZYWE) {
    const p = kolorKrzywaNorm(kr[k]);
    if (p) krzywe[k] = p;
  }
  if (Object.keys(krzywe).length) out.krzywe = krzywe;
  const od = kolorObj(raw.odcienie) ? raw.odcienie : {}, odc = {};
  for (const k of ED_KOLOR_ODCIENIE) {
    const v = Math.floor(kolorNum(od[k], -100, 100, 0) + 0.5);
    if (v) odc[k] = v;
  }
  if (Object.keys(odc).length) out.odcienie = odc;
  const lk = raw.look;
  if (kolorObj(lk) && typeof lk.nazwa === "string" && lk.nazwa.trim()) {
    const s = kolorRound(kolorNum(lk.sila, 0, 1, ED_KOLOR_LOOK_SILA), 3);
    if (s > 0) out.look = { nazwa: lk.nazwa.trim(), sila: s };
  }
  const wk = kolorObj(raw.wykonczenie) ? raw.wykonczenie : {}, wyk = {};
  for (const [k, [lo, hi]] of Object.entries(ED_KOLOR_WYKONCZENIE)) {
    const v = kolorRound(kolorNum(wk[k], lo, hi, 0), 3);
    if (v) wyk[k] = v;
  }
  if (Object.keys(wyk).length) out.wykonczenie = wyk;
  return Object.keys(out).length ? out : null;
}
// suwaki, które ustawia wybór stylu (edytor.kolor_domyslne)
function kolorDomyslne(look) {
  const st = ED_KOLOR_STYLE[look] || {};
  return Object.fromEntries(ED_KOLOR_SUWAKI.filter(([k]) => st[k] !== undefined).map(([k]) => [k, st[k]]));
}
// krzywe R, G, B (5 punktów 0…1) i nasycenie s stylu i suwaków; ta sama kolejność działań co edytor.kolor_tabele
function kolorTabele(raw) {
  const k = kolorNorm(raw);
  if (!k || !(typeof k.look === "string" || ED_KOLOR_SUWAKI.some(([s]) => s in k))) return null;
  const st = ED_KOLOR_STYLE[typeof k.look === "string" ? k.look : ""] || {};
  const a = st.krzywa || 0, lift = st.lift || 0;
  const kon = 1 + (k.contrast || 0) / 100 * 0.35;
  const piv = k.pivot ?? 0.5;
  const jas = (k.brightness || 0) / 100 * 0.2;
  const t = (k.temperature || 0) / 100;
  const zysk = { r: 1 + 0.10 * t, g: 1 + 0.02 * t, b: 1 - 0.12 * t };
  const sn = (k.saturation || 0) / 100;
  const tab = {};
  for (const ch of ["r", "g", "b"]) {
    tab[ch] = ED_KOLOR_X.map((x, i) => {
      let y = lift + (1 - lift) * (x + a * ED_KOLOR_S[i]);
      y = (y - piv) * kon + piv + jas;
      return kolorR4(Math.min(1, Math.max(0, y * zysk[ch])));
    });
  }
  return { ...tab, s: kolorR4(sn < 0 ? 1 + sn : 1 + 0.8 * sn) };
}
// macierz nasycenia z Filter Effects (jak CSS saturate): wiersze R, G, B
const kolorMacierz = (s) => [[0.213 + 0.787 * s, 0.715 - 0.715 * s, 0.072 - 0.072 * s],
  [0.213 - 0.213 * s, 0.715 + 0.285 * s, 0.072 - 0.072 * s], [0.213 - 0.213 * s, 0.715 - 0.715 * s, 0.072 + 0.928 * s]];
// grade tylko ze stylu i suwaków: filtr SVG liczy go dokładnie, bez tablicy z serwera
const kolorStary = (k) => Object.keys(k).every((x) => (x === "look" ? typeof k.look === "string" : x === "pivot" || ED_KOLOR_SUWAKI.some(([s]) => s === x)));

// Przybliżenia z serwera (krzywe kanałów 9 punktów i nasycenie) po grade; po nadejściu podgląd rysuje się na nowo.
const kolorPrzyb = new Map();
const kolorPrzybSluchacze = new Set();
function kolorSluchaj(fn) { kolorPrzybSluchacze.add(fn); return () => kolorPrzybSluchacze.delete(fn); }
function kolorPrzyblizenie(k) {
  const klucz = JSON.stringify(k), hit = kolorPrzyb.get(klucz);
  if (hit !== undefined) return hit === "…" ? kolorTabele(k) : hit;
  if (typeof api === "undefined" || !api.editKolorPrzyblizenie) return kolorTabele(k);
  if (kolorPrzyb.size > 400) kolorPrzyb.clear();
  kolorPrzyb.set(klucz, "…");
  api.editKolorPrzyblizenie(k).then((r) => {
    kolorPrzyb.set(klucz, (r && r.przyblizenie) || null);
    kolorPrzybSluchacze.forEach((fn) => fn());
  }).catch(() => kolorPrzyb.delete(klucz));
  return kolorTabele(k);
}

// CSS `filter` warstwy klipu: url(#…) do filtra SVG ("" = bez korekty). Jeden filtr na każde inne ustawienie,
// w ukrytym <svg> strony; podgląd i kanwa (ctx.filter) biorą ten sam.
const kolorFiltry = new Map();
function kolorFiltrTab(t) {
  if (!t || typeof document === "undefined") return "";
  const klucz = JSON.stringify(t);
  let id = kolorFiltry.get(klucz);
  if (id) return `url(#${id})`;
  const NS = "http://www.w3.org/2000/svg";
  let svg = document.getElementById("thq-kolor-defs");
  if (!svg) {
    svg = document.createElementNS(NS, "svg");
    svg.id = "thq-kolor-defs";
    svg.setAttribute("aria-hidden", "true");
    svg.setAttribute("style", "position:absolute;width:0;height:0;overflow:hidden");
    document.body.appendChild(svg);
  }
  id = `thq-kolor-${kolorFiltry.size + 1}`;
  const f = document.createElementNS(NS, "filter");
  f.id = id;
  f.setAttribute("color-interpolation-filters", "sRGB");
  const ct = document.createElementNS(NS, "feComponentTransfer");
  for (const ch of ["r", "g", "b"]) {
    const fn = document.createElementNS(NS, `feFunc${ch.toUpperCase()}`);
    fn.setAttribute("type", "table");
    fn.setAttribute("tableValues", t[ch].join(" "));
    ct.appendChild(fn);
  }
  f.appendChild(ct);
  if (Math.abs(t.s - 1) > 1e-6) {
    const m = kolorMacierz(t.s);
    const cm = document.createElementNS(NS, "feColorMatrix");
    cm.setAttribute("type", "matrix");
    cm.setAttribute("values", [...m.map((w) => [...w.map((v) => v.toFixed(6)), "0", "0"].join(" ")), "0 0 0 1 0"].join(" "));
    f.appendChild(cm);
  }
  svg.appendChild(f);
  kolorFiltry.set(klucz, id);
  return `url(#${id})`;
}
function kolorFiltr(c) {
  const k = kolorNorm(c && c.color);
  if (!k || typeof document === "undefined") return "";
  return kolorFiltrTab(kolorStary(k) ? kolorTabele(k) : kolorPrzyblizenie(k));
}

// krzywa monotoniczna przez punkty (Fritsch–Carlson, jak edytor._krzywa_tab) jako n + 1 wartości na 0…1
function kolorKrzywaTab(pts, n) {
  const xs = pts.map((p) => p[0]), ys = pts.map((p) => p[1]), m = xs.length;
  const d = xs.slice(0, -1).map((x, i) => (ys[i + 1] - ys[i]) / Math.max(xs[i + 1] - x, 1e-6));
  const t = [d[0], ...d.slice(1).map((v, i) => (d[i] * v <= 0 ? 0 : (d[i] + v) / 2)), d[m - 2]];
  for (let i = 0; i < m - 1; i++) {
    if (d[i] === 0) { t[i] = 0; t[i + 1] = 0; continue; }
    const a = t[i] / d[i], b = t[i + 1] / d[i];
    if (a * a + b * b > 9) { const s = 3 / Math.hypot(a, b); t[i] = s * a * d[i]; t[i + 1] = s * b * d[i]; }
  }
  const out = [];
  let j = 0;
  for (let q = 0; q <= n; q++) {
    const x = q / n;
    if (x <= xs[0] || x >= xs[m - 1]) { out.push(x <= xs[0] ? ys[0] : ys[m - 1]); continue; }
    while (x > xs[j + 1]) j++;
    const h = xs[j + 1] - xs[j], u = (x - xs[j]) / h;
    const y = (1 + 2 * u) * (1 - u) ** 2 * ys[j] + u * (1 - u) ** 2 * h * t[j] + u * u * (3 - 2 * u) * ys[j + 1] + u * u * (u - 1) * h * t[j + 1];
    out.push(Math.min(1, Math.max(0, y)));
  }
  return out;
}

// Koła ASC CDL: punkt w kole (x, y w kole jednostkowym, y w górę; kąt = odcień jak na wektoroskopie: czerwień
// w prawo, zieleń w lewo u góry, błękit w lewo u dołu) i jasność j (−1…1) ↔ trójka R, G, B pola.
const ED_KOLOR_KOLA = { cienie: [0.1, 0.08, 1], srodek: [1, 0.4, -1], swiatla: [1, 0.35, 1] };   // [jasność, barwa, znak]
function kolorKoloNa(pole, x, y, j) {
  const [aj, ab, z] = ED_KOLOR_KOLA[pole], m = Math.min(1, Math.hypot(x, y)), h = Math.atan2(y, x);
  const d = [0, 2, 4].map((q) => m * Math.cos(h - q * Math.PI / 3));
  if (pole === "cienie") return d.map((v) => kolorRound(Math.max(-0.2, Math.min(0.2, aj * j + ab * v)), 4));
  return d.map((v) => kolorRound(Math.max(0.5, Math.min(2, 2 ** (z * (aj * j + ab * v)))), 4));
}
function kolorKoloZ(pole, v) {
  const [aj, ab, z] = ED_KOLOR_KOLA[pole];
  const u = pole === "cienie" ? v : v.map((x) => z * Math.log2(Math.max(1e-6, x)));
  const sr = (u[0] + u[1] + u[2]) / 3, dev = u.map((x) => (x - sr) / ab);
  let x = (2 / 3) * dev.reduce((s, q, i) => s + q * Math.cos(i * 2 * Math.PI / 3), 0);
  let y = (2 / 3) * dev.reduce((s, q, i) => s + q * Math.sin(i * 2 * Math.PI / 3), 0);
  const m = Math.hypot(x, y);
  if (m > 1) { x /= m; y /= m; }
  return { x, y, j: Math.max(-1, Math.min(1, sr / aj)) };
}

// Klatki i scopes z serwera jako adresy blob: (jedna prośba na klucz, najstarsze zwalniane). Jedna prośba naraz, po
// kolei jak ffmpeg na serwerze (_kolor_lekkie), więc zapis projektu i stempel edytora nie czekają za miniaturami.
// Pilne (klatki przed i po, scopes) idą przed miniaturami looków; nowa seria miniatur porzuca czekające stare.
const kolorObrazy = new Map();
const kolorKolejka = { trwa: 0, czeka: [] };
function kolorPusc() {
  while (kolorKolejka.trwa < 1 && kolorKolejka.czeka.length) {
    const z = kolorKolejka.czeka.shift();
    kolorKolejka.trwa++;
    z.fn().then(z.ok, z.zle).finally(() => { kolorKolejka.trwa--; kolorPusc(); });
  }
}
function kolorPorzucMiniatury() {
  const stare = kolorKolejka.czeka.filter((z) => !z.pilne);
  kolorKolejka.czeka = kolorKolejka.czeka.filter((z) => z.pilne);
  stare.forEach((z) => z.zle(new Error("porzucone")));
}
function kolorObraz(rodzaj, body, pilne = true) {
  const klucz = JSON.stringify([rodzaj, body]);
  let p = kolorObrazy.get(klucz);
  if (!p) {
    const fn = () => (rodzaj === "scopes" ? api.editKolorScopes(body) : api.editKolorKlatka(body)).then((b) => URL.createObjectURL(b));
    p = new Promise((ok, zle) => {
      const z = { fn, ok, zle, pilne }, i = kolorKolejka.czeka.findIndex((x) => !x.pilne);
      if (pilne && i >= 0) kolorKolejka.czeka.splice(i, 0, z);
      else kolorKolejka.czeka.push(z);
      kolorPusc();
    });
    p.catch(() => kolorObrazy.delete(klucz));
    kolorObrazy.set(klucz, p);
    if (kolorObrazy.size > 240) {
      const [k0, p0] = kolorObrazy.entries().next().value;
      kolorObrazy.delete(k0);
      p0.then((u) => URL.revokeObjectURL(u)).catch(() => {});
    }
  }
  return p;
}

const ED_KOLOR_LOOKI_NAZWY = { "cieply-film": ["Ciepły film", "Warm film"], "teal-pomarancz": ["Teal i pomarańcz", "Teal and orange"],
  "naturalny-plus": ["Naturalny +", "Natural +"], "chlodny-czysty": ["Chłodny", "Cool"], "zlota-godzina": ["Złota godzina", "Golden hour"],
  analog: ["Analog", "Analog"], "czb-film": ["Czarno-biały", "Black and white"], dokument: ["Dokument", "Documentary"] };
const kolorLookNazwa = (l) => (ED_KOLOR_LOOKI_NAZWY[l.etykieta] ? L(...ED_KOLOR_LOOKI_NAZWY[l.etykieta]) : l.etykieta);
const kolorLiczba = (v, d) => L(v.toFixed(d).replace(".", ","), v.toFixed(d)).replace("-", "−");
const kolorZnak = (v, d) => `${v > 0 ? "+" : ""}${kolorLiczba(v, d)}`;
const kolorProc = (v) => `${v ? kolorLiczba(v, 1) : "0"}%`;
const kolorRowne = (a, b) => JSON.stringify(kolorNorm({ wykonczenie: a })) === JSON.stringify(kolorNorm({ wykonczenie: b }));

// przeciąganie po elemencie: onMove(x, y) w ułamkach jego prostokąta (palec i mysz), onEnd po puszczeniu
function kolorCiagnij(e, el, onMove, onEnd) {
  e.preventDefault();
  const r = el.getBoundingClientRect();
  const ruch = (ev) => onMove((ev.clientX - r.left) / r.width, (ev.clientY - r.top) / r.height);
  const koniec = () => {
    window.removeEventListener("pointermove", ruch);
    window.removeEventListener("pointerup", koniec);
    window.removeEventListener("pointercancel", koniec);
    if (onEnd) onEnd();
  };
  window.addEventListener("pointermove", ruch);
  window.addEventListener("pointerup", koniec);
  window.addEventListener("pointercancel", koniec);
  ruch(e);
}

// liczby pomiaru (kolor.pomiar przed i po grade) z progami kolor.PROGI → wiersze paska pomiaru
function kolorPomiarWiersze(w, pelne) {
  if (!w || !w.po) return [];
  const P = w.progi || {}, a = w.przed || {}, b = w.po;
  const w_ = (x, [lo, hi]) => x >= lo && x <= hi;
  const out = [];
  if (b.skora && a.skora && !pelne) {
    out.push({ n: L("Twarz", "Face"), v: `${kolorLiczba(a.skora.jasnosc, 2)} → ${kolorLiczba(b.skora.jasnosc, 2)}`, ok: w_(b.skora.jasnosc, P.twarz || [0.4, 0.7]) });
  }
  if (b.skora) out.push({ n: L("Skóra", "Skin"), v: `${Math.round(b.skora.odcien)}°`, ok: w_(b.skora.odcien, P.skora_odcien || [105, 138]), znak: true });
  else if (w.skora_uwaga) out.push({ n: L("Skóra", "Skin"), v: L("niezmierzona", "not measured"), ok: null });
  const prz = (x) => (pelne ? `${kolorLiczba(x, 1)}%` : kolorProc(x));
  out.push({ n: L("Przepalenia", "Clipped"), v: !pelne && Math.abs(a.przepalenia - b.przepalenia) >= 0.05 ? `${prz(a.przepalenia)} → ${prz(b.przepalenia)}` : prz(b.przepalenia),
    ok: b.przepalenia <= (P.przepalenia ?? 2), znak: pelne });
  if (pelne || b.czernie > (P.czernie ?? 5)) out.push({ n: L("Czernie", "Crushed blacks"), v: prz(b.czernie), ok: b.czernie <= (P.czernie ?? 5), znak: pelne });
  if (pelne && w.sasiad) {
    const dj = b.jasnosc - w.sasiad.jasnosc, db = Math.hypot(b.a - w.sasiad.a, b.b - w.sasiad.b);
    const ok = Math.abs(dj) <= (P.skok_jasnosci ?? 0.12) && db <= (P.skok_barwy ?? 6);
    out.push({ n: L("Skok między ujęciami", "Jump between shots"), ok, znak: true,
      v: ok ? L("brak", "none") : Math.abs(dj) > (P.skok_jasnosci ?? 0.12) ? `${L("jasność", "brightness")} ${kolorZnak(dj, 2)}` : `${L("barwa", "color")} ${kolorLiczba(db, 1)}` });
  }
  return out;
}

// Strona koloru klipu (makiety kolor-telefon i kolor-komputer): podgląd „przed | po” z klatek serwera w chwili
// wskaźnika, looki z miniaturami z kadru klipu, korekta, koła, krzywe, wykończenie, scopes i pomiar, pasek ujęć.
// Każda zmiana idzie od razu do projektu (ustaw: jeden krok cofania na gest), więc zapis i eksport widzą ten sam grade.
function KolorStrona({ P, c, path, mobile, tOs, media, meta, strips, saved, eksport, agentOn, onAgent, onClose, onWybierz,
  ustaw, ustawWiele, commit, onTnij, onNapis, dodatki }) {
  const [zakl, setZakl] = useState("look");
  const [split, setSplit] = useState(true);
  const [linia, setLinia] = useState(0.5);
  const [lista, setLista] = useState(null);          // {looki, pomiar, powod} z /edit/kolor-looki
  const [obr, setObr] = useState({});                 // adresy klatek przed, po i scopes
  const [mini, setMini] = useState({});               // miniatury looków: id → adres
  const [pomiar, setPomiar] = useState(null);         // {klucz, wynik} | {klucz, busy} | {klucz, blad}
  const [auto, setAuto] = useState({});               // id klipu → wynik Auto (pomiar przed i po)
  const [busy, setBusy] = useState("");
  const [schowek, setSchowek] = useState(null);       // {id, color}: „Kopiuj kolor”
  const [naWszystkie, setNaWszystkie] = useState(false);
  const [uczenie, setUczenie] = useState(false);
  const [kanal, setKanal] = useState("master");
  const [edycja, setEdycja] = useState(null);         // przeciągane punkty krzywej {kanal, pts}
  const [msg, setMsg] = useState("");
  const [box, setBox] = useState({ w: 0, h: 0 });
  const podRef = useRef(null), kadrRef = useRef(null), krzRef = useRef(null), msgT = useRef(0);

  const segs = layoutClips(P.clips);
  const seg = segs.find((x) => x.c.id === c.id);
  const chwila = c.kind === "image" ? 0 : seg && tOs >= seg.start && tOs < seg.end ? c.in + (tOs - seg.start) * (c.speed || 1) : (c.in + c.out) / 2;
  const tK = Math.round(chwila * 100) / 100;
  const k = kolorNorm(c.color) || {};
  const bok = mobile ? 960 : 1280;
  const baza = Object.fromEntries(Object.entries(k).filter(([x]) => x !== "look" && x !== "wykonczenie"));   // korekta bez looku
  const looki = ((lista && lista.looki) || []).slice().sort((a, b) => {
    const kol = Object.keys(ED_KOLOR_LOOKI_NAZWY), ia = kol.indexOf(a.etykieta), ib = kol.indexOf(b.etykieta);
    return (ia < 0 ? 99 : ia) - (ib < 0 ? 99 : ib) || a.etykieta.localeCompare(b.etykieta);
  });
  const dom = (nazwa) => looki.find((l) => l.nazwa === nazwa) || { sila: ED_KOLOR_LOOK_SILA, wykonczenie: {} };
  const pomiarOn = !!(lista && lista.pomiar);
  const poprzedni = seg && (segs[segs.indexOf(seg) - 1] || segs[segs.indexOf(seg) + 1]);   // sąsiednie ujęcie (skok między ujęciami)
  const klip = (x) => ({ src: x.src, in: x.in, out: x.out, grade: kolorNorm(x.color) });

  const pokaz = (t) => { setMsg(t); clearTimeout(msgT.current); msgT.current = setTimeout(() => setMsg(""), 6000); };
  useEffect(() => () => clearTimeout(msgT.current), []);
  useEffect(() => {
    let z = true;
    api.editKolorLooki().then((d) => z && setLista(d)).catch((e) => z && setLista({ looki: [], pomiar: false, powod: e.message || String(e) }));
    return () => { z = false; };
  }, []);
  useEffect(() => {
    const el = podRef.current;
    if (!el || !window.ResizeObserver) return undefined;
    const ro = new ResizeObserver(([e]) => setBox({ w: e.contentRect.width, h: e.contentRect.height }));
    ro.observe(el);
    return () => ro.disconnect();
  }, [mobile]);
  // klatka przed: od razu; po: 250 ms po ostatniej zmianie grade'u (suwak nie zalewa serwera), scopes po 700 ms
  useEffect(() => {
    let z = true;
    setObr((o) => ({ ...o, przed: null, po: null }));
    kolorObraz("klatka", { src: c.src, t: tK, grade: null, bok }).then((u) => z && setObr((o) => ({ ...o, przed: u }))).catch(() => {});
    return () => { z = false; };
  }, [c.src, tK, bok]);
  const kluczK = JSON.stringify([c.src, tK, k]);
  useEffect(() => {
    let z = true;
    const a = setTimeout(() => kolorObraz("klatka", { src: c.src, t: tK, grade: k, bok }).then((u) => z && setObr((o) => ({ ...o, po: u, blad: "" })))
      .catch((e) => z && setObr((o) => ({ ...o, blad: e.message || String(e) }))), 250);
    const b = setTimeout(() => kolorObraz("scopes", { src: c.src, t: tK, grade: k }).then((u) => z && setObr((o) => ({ ...o, scopes: u }))).catch(() => {}), 700);
    return () => { z = false; clearTimeout(a); clearTimeout(b); };
  }, [kluczK, bok]);
  // miniatury looków z kadru tego klipu: korekta klipu + look z siłą przepisu, bez wykończenia
  const kluczM = JSON.stringify([c.src, tK, baza, looki.map((l) => [l.nazwa, l.sila]), typeof k.look === "string" ? k.look : ""]);
  useEffect(() => {
    if (!lista) return undefined;
    let z = true;
    const a = setTimeout(() => {
      const kafle = [["", baza], ...(typeof k.look === "string" ? [[`styl:${k.look}`, { ...baza, look: k.look }]] : []),
        ...looki.map((l) => [l.nazwa, { ...baza, look: { nazwa: l.nazwa, sila: l.sila } }])];
      kolorPorzucMiniatury();
      for (const [id, g] of kafle) {
        kolorObraz("klatka", { src: c.src, t: tK, grade: kolorNorm(g), bok: mobile ? 200 : 180 }, false).then((u) => z && setMini((m) => ({ ...m, [id]: u }))).catch(() => {});
      }
    }, 600);
    return () => { z = false; clearTimeout(a); };
  }, [kluczM, !!lista]);
  // pomiar klipu przed i po grade (kolor.py, twarz i skóra): 1,5 s po ostatniej zmianie
  const kluczP = JSON.stringify([klip(c), !mobile && poprzedni ? klip(poprzedni.c) : null]);
  useEffect(() => {
    if (!pomiarOn) return undefined;
    let z = true;
    const a = setTimeout(() => {
      setPomiar((p) => ({ ...(p && p.wynik ? { wynik: p.wynik } : {}), klucz: kluczP, busy: true }));
      api.editKolorPomiar({ ...klip(c), ...(!mobile && poprzedni ? { sasiad: klip(poprzedni.c) } : {}) })
        .then((w) => z && setPomiar({ klucz: kluczP, wynik: w })).catch((e) => z && setPomiar({ klucz: kluczP, blad: e.message || String(e) }));
    }, 1500);
    return () => { z = false; clearTimeout(a); };
  }, [kluczP, pomiarOn]);

  // ---- zmiany grade'u
  const ustawK = (patch, lv) => ustaw(c.id, (g) => ({ ...(g || {}), ...patch }), lv);
  // look z biblioteki: siła z przepisu, wykończenie z przepisu, gdy klip nie ma własnego (edytor.kolor_z_lookiem);
  // wykończenie poprzedniego looku nie jest własne klipu, więc nowy look je zastępuje
  const zLookiem = (g, nazwa, sila) => {
    const n = { ...(g || {}) };
    const stare = kolorObj(n.look) ? dom(n.look.nazwa).wykonczenie : null;
    const wlasne = n.wykonczenie && !(stare && kolorRowne(n.wykonczenie, stare)) ? n.wykonczenie : null;
    delete n.wykonczenie;
    delete n.look;
    if (wlasne) n.wykonczenie = wlasne;
    if (nazwa) {
      const d = dom(nazwa);
      n.look = { nazwa, sila: sila ?? d.sila };
      if (!wlasne && Object.keys(d.wykonczenie || {}).length) n.wykonczenie = d.wykonczenie;
    }
    return n;
  };
  const wybierzLook = (nazwa) => {
    if (naWszystkie) ustawWiele((x) => zLookiem(x.color, nazwa, nazwa && kolorObj(k.look) && k.look.nazwa === nazwa ? k.look.sila : undefined));
    else ustaw(c.id, (g) => zLookiem(g, nazwa));
  };
  const lookId = kolorObj(k.look) ? k.look.nazwa : typeof k.look === "string" ? `styl:${k.look}` : "";
  const sila = kolorObj(k.look) ? k.look.sila : 0;
  const setSila = (v, lv) => {
    if (!kolorObj(k.look)) return;
    const lk = { nazwa: k.look.nazwa, sila: v };
    if (naWszystkie) ustawWiele((x) => (kolorObj((x.color || {}).look) ? { ...x.color, look: lk } : x.color), lv);
    else ustawK({ look: lk }, lv);
  };
  const skora = (k.skora ?? 0.6) > 0;
  const setSkora = (on) => {
    const v = on ? undefined : 0;
    if (naWszystkie) ustawWiele((x) => ({ ...(x.color || {}), skora: v }));
    else ustawK({ skora: v });
  };
  const przelaczWszystkie = () => {
    const on = !naWszystkie;
    setNaWszystkie(on);
    if (on && P.clips.length > 1) {
      ustawWiele((x) => (x.id === c.id ? x.color : {
        ...(typeof k.look === "string" ? { ...zLookiem(x.color, null), look: k.look } : zLookiem(x.color, kolorObj(k.look) ? k.look.nazwa : null, sila || undefined)),
        skora: k.skora }));
      pokaz(L("Look tego ujęcia jest teraz na wszystkich ujęciach; zmiany looku idą na wszystkie.", "This shot's look is now on every shot; look changes go to all of them."));
    }
  };

  async function zrobAuto() {
    setBusy("auto");
    try {
      const r = await api.editKolorAuto(klip(c));
      ustaw(c.id, () => r.color || null);
      setAuto((a) => ({ ...a, [c.id]: r }));
      const KROKI = { ekspozycja: L("ekspozycja", "exposure"), srodek: L("środek", "midtones"), balans: L("balans", "balance"),
        kontrast: L("kontrast", "contrast"), gestosc: L("gęstość", "density") };
      const zm = (r.kroki || []).filter((x) => x.decyzja === "zostaje").map((x) => KROKI[x.krok] || x.krok);
      pokaz(r.droga === "signalstats" ? L(`Auto bez pomiaru twarzy (${r.powod}): suwaki z jasności klatek.`, `Auto without face measurement (${r.powod}): sliders from frame brightness.`)
        : zm.length ? L(`Auto: ${zm.join(", ")}.`, `Auto: ${zm.join(", ")}.`) : L("Auto: obraz jest w normie, bez zmian.", "Auto: the image is within range, no change."));
    } catch (e) { pokaz(e.message || String(e)); }
    finally { setBusy(""); }
  }
  async function dopasuj() {
    const inne = P.clips.filter((x) => x.id !== c.id && x.kind !== "image");
    if (!inne.length) return;
    setBusy("dopasuj");
    try {
      const r = await api.editKolorDopasuj({ wzor: klip(c), ujecia: inne.map((x) => ({ id: x.id, ...klip(x) })), sila: 0.7 });
      const nowe = new Map((r.ujecia || []).map((u) => [u.id, u.grade]));
      ustawWiele((x) => (nowe.has(x.id) ? nowe.get(x.id) : x.color));
      pokaz(L(`Dopasowano ${nowe.size} ${plForma(nowe.size, ["ujęcie", "ujęcia", "ujęć"])} do zaznaczonego.`, `Matched ${nowe.size} shot(s) to the selected one.`));
    } catch (e) { pokaz(e.message || String(e)); }
    finally { setBusy(""); }
  }
  async function naucz(m) {
    setUczenie(false);
    setBusy("naucz");
    try {
      const r = await api.editKolorNaucz({ path, src: m.path, in: 0, out: m.duration || 0, nazwa: m.name.replace(/\.[^.]+$/, "") });
      setLista((d) => ({ ...(d || {}), looki: r.looki || [] }));
      pokaz(L(`Nowy look „${r.look ? r.look.etykieta : m.name}” jest na liście looków.`, `New look “${r.look ? r.look.etykieta : m.name}” is in the look list.`));
    } catch (e) { pokaz(e.message || String(e)); }
    finally { setBusy(""); }
  }
  const kopiuj = () => {
    if (schowek && schowek.id !== c.id) { ustaw(c.id, () => schowek.color); pokaz(L("Wklejono kolor.", "Color pasted.")); return; }
    setSchowek({ id: c.id, color: c.color || null });
    pokaz(L("Skopiowano kolor. Wybierz inne ujęcie i wklej.", "Color copied. Pick another shot and paste."));
  };
  const wyzeruj = () => { ustaw(c.id, () => null); setAuto((a) => ({ ...a, [c.id]: undefined })); };

  // ---- elementy
  const nieUmie = !pomiarOn && lista ? L(`Wyłączone: ${lista.powod || "brak pomiaru"}`, `Off: ${lista.powod || "no measurement"}`) : undefined;
  const pig = (label, fn, on, opts = {}) => html`<button type="button" class=${cx("thq-kp-pig", on && "is-on")} onClick=${fn}
    disabled=${opts.disabled} title=${opts.title} aria-pressed=${opts.pressed}>${label}</button>`;
  const suwak = (label, v, min, max, step, fmt, set, opts = {}) => {
    const z = opts.srodek ?? min, a = (Math.min(v, z) - min) / (max - min) * 100, b = (Math.max(v, z) - min) / (max - min) * 100;
    return html`<div class=${cx("thq-kp-su", opts.disabled && "is-off")} key=${label}><label>${label}</label>
      <input type="range" min=${min} max=${max} step=${step} value=${v} disabled=${opts.disabled} aria-label=${label}
        style=${{ "--a": `${a}%`, "--b": `${b}%` }} onInput=${(e) => set(+e.target.value, true)} onChange=${commit}
        onDblClick=${() => { set(opts.zero ?? z, false); }}/>
      <output>${fmt(v)}</output></div>`;
  };
  const przel = (label, on, fn, opts = {}) => html`<button type="button" class="thq-kp-prz" role="switch" aria-checked=${on} onClick=${fn} disabled=${opts.disabled} title=${opts.title}>
    <span>${label}</span><i class=${cx("thq-kp-sw", on && "is-on")}></i></button>`;
  const wiersze = kolorPomiarWiersze(pomiar && pomiar.wynik, !mobile);
  const pomiarPasek = html`<div class="thq-kp-pom" aria-live="polite">
    ${!pomiarOn && lista ? html`<span title=${lista.powod || ""}>${L("Pomiar wyłączony", "Measurement off")}${lista.powod ? `: ${lista.powod}` : ""}</span>`
      : pomiar && pomiar.blad ? html`<span class="is-zle">${pomiar.blad}</span>`
      : !wiersze.length ? html`<span>${L("Mierzę…", "Measuring…")}</span>`
      : wiersze.map((x) => html`<span key=${x.n} class=${cx(pomiar.busy && "is-stare")}>${x.n} <b class=${cx(x.ok === false && "is-zle", x.ok === null && "is-dim")}>${x.v}${x.znak && x.ok ? " ✓" : ""}</b></span>`)}
  </div>`;

  const kafelki = html`<div class="thq-kp-looki" role="listbox" aria-label=${L("Looki", "Looks")}>
    ${[{ id: "", n: L("Brak", "None") },
      ...(typeof k.look === "string" ? [{ id: `styl:${k.look}`, n: `${L(...(ED_KOLOR_NAZWY.find(([s]) => s === k.look) || [k.look, k.look, k.look]).slice(1))} · ${L("styl", "style")}`,
        t: L("Styl ze starego projektu: zostaje, dopóki nie wybierzesz innego looku albo Brak", "Style from an older project: stays until you pick another look or None") }] : []),
      ...looki.map((l) => ({ id: l.nazwa, n: kolorLookNazwa(l), t: l.do_czego }))].map((x) => html`<button type="button" key=${x.id} role="option"
      aria-selected=${lookId === x.id} class=${cx("thq-kp-lk", lookId === x.id && "is-on")} title=${x.t}
      onClick=${() => (x.id.startsWith("styl:") ? null : wybierzLook(x.id || null))}>
      <i style=${mini[x.id] ? { backgroundImage: `url(${mini[x.id]})` } : null}></i><span>${x.n}</span></button>`)}
  </div>`;
  const lookSek = html`${kafelki}
    ${suwak(mobile ? L("Siła looku", "Look strength") : L("Siła", "Strength"), Math.round(sila * 100), 0, 100, 1, (v) => `${v}%`, (v, lv) => setSila(v / 100, lv),
      { disabled: !kolorObj(k.look), zero: Math.round(dom(lookId).sila * 100) })}
    <div class="thq-kp-przs">
      ${przel(L("Chroń skórę", "Protect skin"), skora, () => setSkora(!skora), { title: L("Look, koła i krzywe nie przebarwiają skóry", "Looks, wheels and curves keep skin tones") })}
      ${przel(mobile ? L("Na wszystkie ujęcia", "On every shot") : L("Na wszystkie", "On every shot"), naWszystkie, przelaczWszystkie, { disabled: P.clips.length < 2 })}
    </div>`;
  const autoZ = !!auto[c.id];
  const KOREKTA = [["ekspozycja", L("Ekspozycja", "Exposure"), -3, 3, 0.05, (v) => kolorZnak(v, 1)],
    ["temperature", L("Temperatura", "Temperature"), -100, 100, 1, (v) => kolorZnak(v, 0)], ["odcien", L("Odcień", "Tint"), -100, 100, 1, (v) => kolorZnak(v, 0)],
    ["contrast", L("Kontrast", "Contrast"), -100, 100, 1, (v) => kolorZnak(v, 0)], ["gestosc", L("Gęstość", "Density"), -100, 100, 1, (v) => kolorZnak(v, 0)],
    ["vibrance", "Vibrance", -100, 100, 1, (v) => kolorZnak(v, 0)],
    ...(k.brightness ? [["brightness", L("Jasność", "Brightness"), -100, 100, 1, (v) => kolorZnak(v, 0)]] : []),
    ...(k.saturation ? [["saturation", L("Nasycenie", "Saturation"), -100, 100, 1, (v) => kolorZnak(v, 0)]] : [])];
  const korektaSek = html`${KOREKTA.map(([pole, n, lo, hi, st, fmt]) => suwak(n, k[pole] ?? 0, lo, hi, st, fmt, (v, lv) => ustawK({ [pole]: v }, lv), { srodek: 0 }))}
    ${k.balans && html`<p class="thq-kp-uw">${L("Balans bieli z pomiaru", "White balance from measurement")}: R ×${kolorLiczba(k.balans[0], 2)} · G ×${kolorLiczba(k.balans[1], 2)} · B ×${kolorLiczba(k.balans[2], 2)}
      <button type="button" onClick=${() => ustawK({ balans: undefined })}>${L("Zdejmij", "Remove")}</button></p>`}`;
  const KOLA = [["cienie", L("Cienie", "Shadows"), [0, 0, 0]], ["srodek", L("Środek", "Midtones"), [1, 1, 1]], ["swiatla", L("Światła", "Highlights"), [1, 1, 1]]];
  const kolaSek = html`<div class="thq-kp-kola">${KOLA.map(([pole, n, neutral]) => {
    const pos = kolorKoloZ(pole, k[pole] || neutral);
    return html`<div class="thq-kp-kolo" key=${pole}>
      <div class="thq-kp-kolo-o" role="slider" aria-label=${n} aria-valuetext=${`${Math.round(Math.hypot(pos.x, pos.y) * 100)}%`}
        onPointerDown=${(e) => kolorCiagnij(e, e.currentTarget, (px, py) => ustawK({ [pole]: kolorKoloNa(pole, px * 2 - 1, 1 - py * 2, pos.j) }, true), commit)}
        onDblClick=${() => ustawK({ [pole]: kolorKoloNa(pole, 0, 0, pos.j) })}>
        <i></i><u style=${{ left: `${50 + pos.x * 42}%`, top: `${50 - pos.y * 42}%` }}></u></div>
      <input type="range" class="thq-kp-jas" min="-1" max="1" step="0.01" value=${pos.j} aria-label=${`${n}: ${L("jasność", "level")}`}
        onInput=${(e) => ustawK({ [pole]: kolorKoloNa(pole, pos.x, pos.y, +e.target.value) }, true)} onChange=${commit}
        onDblClick=${() => ustawK({ [pole]: kolorKoloNa(pole, pos.x, pos.y, 0) })}/>
      <span>${n}</span></div>`;
  })}</div>`;
  const KANALY = [["master", L("Główna", "Master"), "#f1f2f4"], ["r", "R", "#ff6b6b"], ["g", "G", "#5fd38d"], ["b", "B", "#5aa7ff"]];
  const pts = edycja && edycja.kanal === kanal ? edycja.pts : (k.krzywe && k.krzywe[kanal]) || [[0, 0], [1, 1]];
  const zapiszPts = (np, lv) => ustawK({ krzywe: { ...(k.krzywe || {}), [kanal]: np } }, lv);
  const ciagnijPunkt = (e, i0, start) => {
    let lista0 = start, i = i0;
    kolorCiagnij(e, krzRef.current, (bx, by) => {
      const px = bx * 1.06 - 0.03, py = by * 1.06 - 0.03;          // pole krzywej w viewBox −3…103
      const n = lista0.map((p) => [...p]);
      const lo = i > 0 ? n[i - 1][0] + 0.01 : 0, hi = i < n.length - 1 ? n[i + 1][0] - 0.01 : 1;
      if (n.length > 2 && (py < -0.12 || py > 1.12)) { n.splice(i, 1); lista0 = n; i = -1; }
      else if (i >= 0) n[i] = [kolorRound(Math.min(hi, Math.max(lo, px)), 4), kolorRound(Math.min(1, Math.max(0, 1 - py)), 4)];
      setEdycja({ kanal, pts: n });
      zapiszPts(n, true);
    }, () => { setEdycja(null); commit(); });
  };
  const krzyweSek = html`<div class="thq-kp-kan">${KANALY.map(([x, n, kol]) => html`<button type="button" key=${x} class=${cx(kanal === x && "is-on")}
      style=${{ "--k": kol }} onClick=${() => setKanal(x)}>${n}</button>`)}
      <button type="button" class="thq-kp-kan-r" disabled=${!(k.krzywe && k.krzywe[kanal])} onClick=${() => zapiszPts(null)}>${L("Prosta", "Reset")}</button></div>
    <svg class="thq-kp-krz" ref=${krzRef} viewBox="-3 -3 106 106" role="img" aria-label=${L("Krzywa", "Curve")}
      onPointerDown=${(e) => {
        if (e.target.tagName === "circle") return;
        const r = krzRef.current.getBoundingClientRect(), px = (e.clientX - r.left) / r.width * 1.06 - 0.03, py = (e.clientY - r.top) / r.height * 1.06 - 0.03;
        if (pts.length >= ED_KOLOR_KRZYWA_MAX) return;
        const n = [...pts, [kolorRound(Math.min(1, Math.max(0, px)), 4), kolorRound(Math.min(1, Math.max(0, 1 - py)), 4)]].sort((a, b) => a[0] - b[0]);
        ciagnijPunkt(e, n.findIndex((p) => p[0] === kolorRound(Math.min(1, Math.max(0, px)), 4)), n);
      }}>
      <rect x="0" y="0" width="100" height="100"/>
      ${[25, 50, 75].map((g) => html`<path key=${g} d=${`M${g} 0V100M0 ${g}H100`}/>`)}
      <path class="is-d" d="M0 100L100 0"/>
      <path class="is-k" style=${{ stroke: KANALY.find(([x]) => x === kanal)[2] }}
        d=${kolorKrzywaTab(pts, 64).map((y, i) => `${i ? "L" : "M"}${(i / 64 * 100).toFixed(2)} ${(100 - y * 100).toFixed(2)}`).join("")}/>
      ${pts.map((p, i) => html`<circle key=${i} cx=${p[0] * 100} cy=${100 - p[1] * 100} r="3.2"
        onPointerDown=${(e) => { e.stopPropagation(); ciagnijPunkt(e, i, pts); }}
        onDblClick=${() => pts.length > 2 && zapiszPts(pts.filter((_, j) => j !== i))}/>`)}
    </svg>
    <p class="thq-kp-uw">${L("Stuknij krzywą, żeby dodać punkt (do 16). Przeciągnij punkt poza pole, żeby go usunąć.", "Tap the curve to add a point (up to 16). Drag a point out of the box to remove it.")}</p>`;
  const WYK = [["poswiata", L("Poświata", "Glow"), 0], ["winieta", L("Winieta", "Vignette"), 0], ["ostrosc", L("Ostrość", "Sharpness"), -1],
    ["deband", "Deband", 0], ["ziarno", L("Ziarno", "Grain"), 0]];
  const wyk = k.wykonczenie || {};
  const wykSek = html`${WYK.map(([pole, n, lo]) => suwak(n, Math.round((wyk[pole] || 0) * 100), lo * 100, 100, 1, (v) => (lo ? kolorZnak(v, 0) : `${v}%`),
    (v, lv) => ustawK({ wykonczenie: { ...wyk, [pole]: v / 100 } }, lv), { srodek: 0 }))}`;

  const ar = (meta[c.src] && meta[c.src].w && meta[c.src].h) ? meta[c.src].w / meta[c.src].h : 16 / 9;
  const kw = box.w && box.h ? Math.min(box.w * (mobile ? 1 : 0.92), box.h * ar) : 0, kh = kw / ar;
  const podglad = html`<div class="thq-kp-pod" ref=${podRef}>
    <div class="thq-kp-kadr" ref=${kadrRef} style=${{ width: `${kw}px`, height: `${kh}px` }}
      onPointerDown=${split ? (e) => kolorCiagnij(e, kadrRef.current, (x) => setLinia(Math.min(0.98, Math.max(0.02, x)))) : null}>
      ${obr.przed && split && html`<img src=${obr.przed} alt="" draggable="false"/>`}
      ${obr.po && html`<img src=${obr.po} alt="" draggable="false" style=${split ? { clipPath: `inset(0 0 0 ${linia * 100}%)` } : null}/>`}
      ${split && html`<span class="thq-kp-et is-a">${L("PRZED", "BEFORE")}</span><span class="thq-kp-et is-b">${L("PO", "AFTER")}</span>
        <span class="thq-kp-linia" style=${{ left: `${linia * 100}%` }}></span>
        <span class="thq-kp-uch" style=${{ left: `${linia * 100}%` }} aria-hidden="true"><svg width="14" height="14" viewBox="0 0 14 14"><path d="M5 3L1.5 7 5 11M9 3l3.5 4L9 11" fill="none" stroke="#111" stroke-width="1.8"/></svg></span>`}
      ${mobile && obr.scopes && html`<div class="thq-kp-sc"><span>WAVEFORM</span><i style=${{ backgroundImage: `url(${obr.scopes})` }}></i></div>`}
      ${!obr.po && !obr.blad && html`<span class="thq-ed-spin thq-kp-spin"></span>`}
      ${obr.blad && html`<p class="thq-kp-blad">${obr.blad}</p>`}
    </div></div>`;
  const ujecia = html`${P.clips.map((x) => {
    const st = strips[x.src], d = x.out - x.in;
    const bg = st && st.url ? (x.kind === "image" ? { backgroundImage: `url(${st.url})`, backgroundSize: "cover" }
      : { backgroundImage: `url(${st.url})`, backgroundSize: `${(st.dur / Math.max(d, 0.01)) * 100}% 100%`,
        backgroundPosition: `${st.dur - d > 0.01 ? (x.in / (st.dur - d)) * 100 : 0}% 0` }) : null;
    const ma = !!kolorNorm(x.color), sg = segs.find((q) => q.c.id === x.id);
    return html`<button type="button" key=${x.id} class=${cx("thq-kp-k", x.id === c.id && "is-on", !ma && "is-bez")}
      style=${{ ...(bg || {}), ...(mobile ? {} : { flex: `${Math.max(0.6, sg ? sg.end - sg.start : 1)} 1 0` }) }}
      onClick=${() => onWybierz(x.id)} aria-pressed=${x.id === c.id} aria-label=${`${(meta[x.src] || {}).name || x.src.split("/").pop()}: ${ma ? L("ma kolor", "graded") : L("bez koloru", "no color")}`}>
      ${mobile ? html`<i></i>` : html`<span class=${cx(ma && "is-z")}>${ma ? `● ${L("kolor", "color")}` : L("bez koloru", "no color")}</span>`}</button>`;
  })}`;
  const dopBtn = (label) => html`<button type="button" class="thq-kp-dop" onClick=${dopasuj} disabled=${!pomiarOn || !!busy || P.clips.length < 2}
    title=${nieUmie || L("Ekspozycja, balans, kontrast i gęstość pozostałych ujęć do zaznaczonego", "Exposure, balance, contrast and density of the other shots matched to the selected one")}>
    ${busy === "dopasuj" ? L("Dopasowuję…", "Matching…") : label}</button>`;
  const kopiujTxt = schowek && schowek.id !== c.id ? L("Wklej kolor", "Paste color") : L("Kopiuj kolor", "Copy color");
  const autoBtn = pig(busy === "auto" ? L("Mierzę…", "Measuring…") : "Auto", zrobAuto, autoZ, { disabled: !!busy,
    title: L("Korekta z pomiaru klatek: ekspozycja twarzy, balans, kontrast, gęstość; zostaje tylko zmiana, która poprawia liczbę",
      "Correction from measured frames: face exposure, balance, contrast, density; only changes that improve the numbers stay") });
  const uczBtn = (label, cls) => html`<button type="button" class=${cls} onClick=${() => setUczenie(true)} disabled=${!pomiarOn || !!busy} title=${nieUmie}>
    ${busy === "naucz" ? L("Uczę…", "Learning…") : label}</button>`;
  const uczPanel = uczenie && html`<div class="thq-kp-ucz" role="dialog" aria-label=${L("Naucz look z filmu", "Learn a look from a film")}>
    <header><strong>${L("Naucz look z filmu", "Learn a look from a film")}</strong>
      <button type="button" class="thq-ed-ico" onClick=${() => setUczenie(false)} aria-label=${L("Zamknij", "Close")}>${ED_ICON.close}</button></header>
    <p>${L("Wybierz film z katalogu tego filmu, którego kolor chcesz powtórzyć. Look trafi do Twojej biblioteki looków.", "Pick a film from this film's folder whose color you want to repeat. The look goes to your look library.")}</p>
    <ul>${media.filter((m) => m.kind === "video").map((m) => html`<li key=${m.path}><button type="button" onClick=${() => naucz(m)}>${ED_ICON.film}<span>${m.name}</span></button></li>`)}</ul>
  </div>`;
  const komunikat = msg && html`<div class="thq-ed-banner is-ok thq-kp-msg" role="status"><span>${msg}</span></div>`;

  if (mobile) {
    const ZAKL = [["look", "Look"], ["korekta", L("Korekta", "Correct")], ["kola", L("Koła", "Wheels")], ["krzywe", L("Krzywe", "Curves")], ["wyk", L("Wykończenie", "Finish")]];
    return html`<div class="thq-ed is-mobile thq-kp" role="dialog" aria-modal="true" aria-label=${L("Kolor klipu", "Clip color")}>
      <header class="thq-ed-top">
        <button type="button" class="thq-ed-ico" onClick=${onClose} aria-label=${L("Wróć do edytora", "Back to the editor")}>${ED_ICON.close}</button>
        <span class="thq-ed-saved">${saved}</span><span class="thq-ed-grow"></span>
        <button type="button" class=${cx("thq-ed-pill", agentOn && "is-on")} onClick=${onAgent}><span>${L("Agent", "Agent")}</span></button>
        ${eksport}
      </header>
      ${podglad}
      <div class="thq-kp-uj">${ujecia}${dopBtn(L("Dopasuj ujęcia", "Match shots"))}</div>
      <section class="thq-kp-ark">
        <div class="thq-kp-h"><b>${L("Kolor", "Color")}</b>${autoBtn}${pig(L("Przed / po", "Before / after"), () => setSplit(!split), false, { pressed: split })}
          <button type="button" class="thq-ed-ico" onClick=${onClose} aria-label=${L("Gotowe", "Done")}>${ED_ICON.check}</button></div>
        <div class="thq-kp-tab" role="tablist">${ZAKL.map(([x, n]) => html`<button type="button" key=${x} role="tab" aria-selected=${zakl === x} class=${cx(zakl === x && "is-on")} onClick=${() => setZakl(x)}>${n}</button>`)}</div>
        <div class="thq-kp-tr">
          ${zakl === "look" ? lookSek : zakl === "korekta" ? html`${autoZ && html`<p class="thq-kp-uw is-acc">${L("z pomiaru", "from measurement")}</p>`}${korektaSek}`
            : zakl === "kola" ? kolaSek : zakl === "krzywe" ? krzyweSek : wykSek}
          ${(zakl === "look" || zakl === "korekta") && pomiarPasek}
        </div>
        <div class="thq-kp-dol">${uczBtn(L("Naucz look z filmu", "Learn look from film"), "")}<button type="button" onClick=${kopiuj}>${kopiujTxt}</button>
          <button type="button" onClick=${wyzeruj} disabled=${!c.color}>${L("Wyzeruj", "Reset")}</button></div>
      </section>
      ${uczPanel}${komunikat}${dodatki}
    </div>`;
  }
  const sek = (tytul, dopisek, tresc) => html`<div class="thq-kp-sek"><h4>${tytul}${dopisek}</h4>${tresc}</div>`;
  return html`<div class="thq-ed thq-kp is-pc" role="dialog" aria-modal="true" aria-label=${L("Kolor klipu", "Clip color")}>
    <header class="thq-ed-top">
      <button type="button" class="thq-ed-ico" onClick=${onClose} title=${L("Wróć do edytora", "Back to the editor")} aria-label=${L("Wróć do edytora", "Back to the editor")}>${ED_ICON.back}</button>
      <strong class="thq-ed-title" title=${path}>${path.split("/").pop()}</strong><span class="thq-ed-saved">${saved}</span><span class="thq-ed-grow"></span>
      <button type="button" class=${cx("thq-ed-pill", agentOn && "is-on")} onClick=${onAgent}><span>${L("Poproś agenta", "Ask the agent")}</span></button>
      ${eksport}
    </header>
    <div class="thq-kp-body">
      <aside class="thq-kp-pan">
        <div class="thq-kp-h"><b>${L("Kolor", "Color")}</b>${autoBtn}${pig(kopiujTxt.replace(L(" kolor", " color"), ""), kopiuj, false)}${pig(L("Wyzeruj", "Reset"), wyzeruj, false, { disabled: !c.color })}</div>
        <div class="thq-kp-sekcje">
          ${sek("Look", uczBtn(L("Naucz z filmu", "Learn from film"), "thq-kp-link"), lookSek)}
          ${sek(L("Korekta", "Correction"), autoZ && html`<i>${L("z pomiaru", "from measurement")}</i>`, korektaSek)}
          ${sek(L("Koła", "Wheels"), null, kolaSek)}
          ${sek(L("Krzywe", "Curves"), null, krzyweSek)}
          ${sek(L("Wykończenie", "Finish"), null, wykSek)}
        </div>
      </aside>
      <main class="thq-kp-sr">
        ${podglad}
        <div class="thq-kp-scopes">
          <div class="thq-kp-scp"><span>WAVEFORM</span><i class="is-w" style=${obr.scopes ? { backgroundImage: `url(${obr.scopes})` } : null}></i></div>
          <div class="thq-kp-scp"><span>${L("WEKTOROSKOP · LINIA SKÓRY", "VECTORSCOPE · SKIN LINE")}</span><i class="is-v" style=${obr.scopes ? { backgroundImage: `url(${obr.scopes})` } : null}>
            <svg viewBox="-1 -1 2 2" aria-hidden="true"><line x1="0" y1="0" x2=${(0.94 * Math.cos(123 * Math.PI / 180)).toFixed(3)} y2=${(-0.94 * Math.sin(123 * Math.PI / 180)).toFixed(3)}/></svg></i></div>
          <div class="thq-kp-pomw">${!pomiarOn && lista ? html`<div><span>${L("Pomiar wyłączony", "Measurement off")}</span><b class="is-dim">${lista.powod || ""}</b></div>`
            : pomiar && pomiar.blad ? html`<div><span class="is-zle">${pomiar.blad}</span></div>`
            : !wiersze.length ? html`<div><span>${L("Mierzę…", "Measuring…")}</span></div>`
            : wiersze.map((x) => html`<div key=${x.n} class=${cx(pomiar.busy && "is-stare")}><span>${x.n}</span><b class=${cx(x.ok === false && "is-zle", x.ok === null && "is-dim")}>${x.v}${x.znak && x.ok ? " ✓" : ""}</b></div>`)}</div>
        </div>
      </main>
    </div>
    <div class="thq-kp-os">
      <div class="thq-kp-pasek">
        <button type="button" onClick=${onTnij}>${L("Tnij", "Split")}</button><button type="button" onClick=${onNapis}>${L("Napis", "Text")}</button>
        ${dopBtn(L("Dopasuj ujęcia do zaznaczonego", "Match shots to the selected one"))}
        <span class="thq-kp-czas">${edTC(tOs)} / ${edTC(projTotal(P))}</span></div>
      <div class="thq-kp-kl">${ujecia}</div>
    </div>
    ${uczPanel}${komunikat}${dodatki}
  </div>`;
}
