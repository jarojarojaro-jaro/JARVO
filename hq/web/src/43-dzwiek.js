// ------------------------------------------------------------------ edytor: dźwięk (zanik i pasy audio)
// Bez Reacta i bez DOM (testy w node: tests/test_edytor_dzwiek.py). Narastanie (fadeIn) i wyciszanie (fadeOut) w sekundach
// liniowo, jak afade curve=tri w eksporcie (edytor.py build_command): ta sama głośność w podglądzie i w filmie.

const ZANIK_MAX = 10;              // najdłuższe narastanie albo wyciszanie (s); i tak najwyżej połowa elementu
const zanikMax = (d) => Math.max(0, Math.min(ZANIK_MAX, d / 2));

// Mnożnik głośności w chwili rel (s od początku elementu o długości d). Przed początkiem i po końcu (zapas przejścia)
// zanik daje ciszę, bez zaniku pełną głośność, jak afade w eksporcie.
function zanikGain(rel, d, fi, fo) {
  fi = Math.min(+fi || 0, zanikMax(d)); fo = Math.min(+fo || 0, zanikMax(d));
  let g = 1;
  if (fi > 0) g = Math.min(g, Math.max(0, Math.min(1, rel / fi)));
  if (fo > 0) g = Math.min(g, Math.max(0, Math.min(1, (d - rel) / fo)));
  return g;
}

// Pasy audio na osi (jak w CapCut): element trafia na pierwszy pas, na którym nie nachodzi na inny; muzyka, lektor
// i efekty grające naraz leżą jeden pod drugim. Tylko widok: w projekcie audio to dalej jedna lista (eksport miesza całość).
function pasyAudio(items) {
  const konce = [], pas = {};
  for (const m of [...items].sort((a, b) => a.start - b.start || String(a.id).localeCompare(String(b.id)))) {
    const end = m.start + (m.out - m.in);
    let k = konce.findIndex((e) => e <= m.start + 1e-6);
    if (k < 0) { k = konce.length; konce.push(end); } else konce[k] = end;
    pas[m.id] = k;
  }
  return { pas, n: Math.max(1, konce.length) };
}

// Rola elementu audio w miksie, jak edytor.rola_audio: muzyka cichnie pod mową, mowa steruje ściszaniem, efekt gra bez
// zmian. Pole `rola` wygrywa (wybór w panelu albo VAD przy dodaniu); bez niego czysty głos, nazwa, dźwięk filmu
// i długość (d = s na osi): od 10 s muzyka, krótszy efekt.
const ROLE_AUDIO = ["muzyka", "mowa", "efekt"];
const ROLA_EFEKT = /efekt|sfx|whoosh/i, ROLA_MUZYKA = /muzyk|music|podklad|podkład|soundtrack/i;
const ROLA_MOWA = /(^|[^a-ząćęłńóśźż])(lektor|nagranie|glos|głos|voice|mowa)|-dzwiek$/i;
const MUZYKA_MIN = 10;
function rolaZNazwy(m) {
  const czesci = String(m.src || "").split(/[\\/]/), plik = czesci.pop() || "";
  const nazwa = `${m.label || ""} ${plik.replace(/\.[^.]*$/, "")}`.trim();
  if (ROLA_EFEKT.test(nazwa)) return "efekt";
  if (czesci.pop() === "lektor" || ROLA_MOWA.test(nazwa)) return "mowa";
  return ROLA_MUZYKA.test(nazwa) ? "muzyka" : null;
}
function rolaAudio(m, d) {
  if (ROLE_AUDIO.includes(m.rola)) return m.rola;
  if (m.voice) return "mowa";
  const r = rolaZNazwy(m);
  if (r) return r;
  if (/\.(mp4|webm|mov|mkv|m4v)$/i.test(String(m.src || ""))) return "mowa";
  return d >= MUZYKA_MIN ? "muzyka" : "efekt";
}
// rola tylko z długości (długi plik audio bez podpowiedzi w nazwie): rozstrzyga VAD na serwerze (edytor.rola_niepewna)
const rolaNiepewna = (m, d) => !ROLE_AUDIO.includes(m.rola) && !m.voice && !rolaZNazwy(m)
  && !/\.(mp4|webm|mov|mkv|m4v)$/i.test(String(m.src || "")) && d >= MUZYKA_MIN;

// Ściszanie muzyki pod mową w podglądzie: ten sam kompresor co eksport (edytor.SCISZANIE_*): dwa sidechaincompress
// z kluczem z mowy 0,3 s wcześniej, threshold 0,006, ratio 20, knee 2, attack 400 ms i release 1500 ms (w ffmpeg stałe
// czasu attack/4000 i release/4000 s), a muzyka = g + (1 − g) · wzmocnienie kompresorów. Zamiast próbek bierze poziom
// klucza co 50 ms z serwera (edytor.klucz_cmd); `szum` to o ile detektor ffmpeg leży nad średnią mocą szumopodobnej mowy
// (szybszy atak niż powrót na każdej próbce: +2,6 dB dla szumu Gaussa). Podgląd i eksport: tests/test_edytor_dzwiek.py.
const SCISZANIE = { db: 14, min: 6, max: 24, wyprzedzenie: 0.3, prog: 0.006, ratio: 20, knee: 2, atak: 0.1, powrot: 0.375,
  krok: 0.02, szum: 1.8 };
function sciszanieHermite(x, x0, x1, p0, p1, m0, m1) {   // jak hermite_interpolation w af_sidechaincompress
  const w = x1 - x0, t = (x - x0) / w;
  m0 *= w; m1 *= w;
  return (2 * p0 + m0 - 2 * p1 + m1) * t * t * t + (-3 * p0 - 2 * m0 + 3 * p1 - m1) * t * t + m0 * t + p0;
}
// Mnożnik głośności muzyki na osi co SCISZANIE.krok s: segs = klipy na osi ({c, start, end}), klucze[src] = {krok, db}
// (poziom klucza źródła), db = siła. null, gdy nie ma muzyki albo mowy (eksport też wtedy nie ścisza).
function sciszanieKrzywa(segs, audio, total, klucze, db) {
  const K = SCISZANIE, n = Math.max(1, Math.ceil(total / K.krok) + 1), off = Math.round(K.wyprzedzenie / K.krok);
  const moc = new Float64Array(n + off);
  let mowa = false;
  const dodaj = (kl, start, end, od, tempo, vol, fi, fo) => {
    if (!kl || !kl.db || !kl.db.length || !(vol > 0)) return;
    mowa = true;
    for (let i = Math.max(0, Math.ceil(start / K.krok - 1e-9)); i < n && i * K.krok < end; i++) {
      const t = i * K.krok, v = kl.db[Math.floor((od + (t - start) * tempo) / kl.krok)];
      const z = zanikGain(t - start, end - start, fi, fo);
      if (v !== undefined && z > 0) moc[i] += 10 ** (v / 10) * vol * vol * z * z;
    }
  };
  for (const s of segs) {
    const c = s.c;
    if (c.kind !== "image" && !c.muted) dodaj(klucze[c.src], s.start, s.end, c.in, c.speed || 1, c.volume ?? 1, c.fadeIn, c.fadeOut);
  }
  let muzyka = false;
  for (const m of audio) {
    const d = Math.max(0, Math.min(m.out - m.in, total - m.start)), r = rolaAudio(m, d);
    if (r === "mowa") dodaj(klucze[m.src], m.start, m.start + d, m.in, 1, m.volume ?? 1, m.fadeIn, m.fadeOut);
    muzyka = muzyka || r === "muzyka";
  }
  if (!mowa || !muzyka) return null;
  const g = 10 ** (-db / 20), aA = Math.exp(-K.krok / K.atak), aR = Math.exp(-K.krok / K.powrot);
  const thr = Math.log(K.prog), kS = Math.log(K.prog / Math.sqrt(K.knee)), kE = Math.log(K.prog * Math.sqrt(K.knee));
  const ckE = (kE - thr) / K.ratio + thr, start = (K.prog / Math.sqrt(K.knee)) ** 2;
  const out = new Float32Array(n);
  let L = 0;
  for (let i = 0; i < n; i++) {
    const x = moc[i + off] * K.szum;
    L = x + (L - x) * (x > L ? aA : aR);
    let c = 1;
    if (L > start) {
      const sl = 0.5 * Math.log(L);
      const gl = sl < kE ? sciszanieHermite(sl, kS, kE, kS, ckE, 1, 1 / K.ratio) : (sl - thr) / K.ratio + thr;
      c = Math.exp(2 * (gl - sl));          // dwa kompresory z tym samym kluczem: wzmocnienie do kwadratu
    }
    out[i] = g + (1 - g) * c;
  }
  return { krok: K.krok, g: out };
}
function sciszanieW(k, t) {
  if (!k) return 1;
  const x = Math.max(0, t / k.krok), i = Math.floor(x), a = k.g[Math.min(i, k.g.length - 1)], b = k.g[Math.min(i + 1, k.g.length - 1)];
  return a + (b - a) * (x - i);
}
