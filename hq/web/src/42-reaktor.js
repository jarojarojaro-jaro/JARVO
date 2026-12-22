// REACTOR obok rozmowy (pakiet na żądanie „reaktor”): kolumna z prawej z liczbami monitora `reactor` serwera GPU
// (jaroserverai, RX 7900 XTX). U Kernela zawsze, w każdej innej rozmowie, gdy jej model jest z Local AI (90-app.js
// WidokRozmowcy, `model` = id wybranego modelu w llama-swap). Dane: GET /reactor pluginu (plugin_api.py), a ten pyta
// reactor_api.py po tunelu SSH Kernela. Serwer wyłączony albo brak tunelu = {ok: false}: u Kernela kolumny nie ma,
// przy wybranym modelu lokalnym kolumna mówi, że serwer nie odpowiada (pytamy wtedy co 15 s). Przy działającym
// serwerze co 1 s, w trakcie prefillu, generowania i wczytywania co 0,25 s (tyle próbkuje reactor_api.py); zawsze
// jedno pytanie w locie, kolumna schowana (wąskie okno) albo karta w tle = bez pytań.
// Liczby płyną między odczytami (requestAnimationFrame), kolor dużej liczby i wykresu idzie za prędkością.
// Właściciel 30.11: „pokazywał się ten reactor u nas na czacie z boku”, „bez scrolla”, „przyjemne dla oka, ale nie
// za mocno; kolorki, szczególnie jak zapierdala, realtime”; „wybieram np. Inklinga i od razu otwiera się REACTOR”;
// „ma się pokazywać decode średni i prefill, na bieżąco realtime, wszystko mega wydajne”.
const ReaktorDane = { GIB: 2 ** 30, SWIEZE_MS: 5000, CO_MS: 1000, CO_PRACA_MS: 250, CO_OFF_MS: 15000, CO_UKRYTY_MS: 3000,
  UKRYTY: "(max-width: 1100px)", ZWINIETY: "j-reaktor-zwiniety", SR_MIN_S: 0.5 };

// Decode średni i prefill odpowiedzi z kolejnych odczytów (`t` serwera w sekundach). reactor_api.py bez logu
// llama-servera zna tylko /slots: fazę, `tok` (t/s z ostatniej sekundy) i `n_gen` (tokeny bieżącej odpowiedzi), a pola
// prefillu (`pp`, `prefill_n`, `prefill_progress`, `last_prompt`, `last_eval`) bywają puste. Stąd: decode średni =
// przyrost `n_gen` przez czas od pierwszego odczytu generowania (bez `n_gen` średnia z próbek `tok`), po końcu
// odpowiedzi `last_eval` serwera, jeśli jest; prefill = t/s serwera (`pp` na żywo, `last_prompt` po nim), a bez nich
// czas fazy prefill z odczytów. Wynik: {faza, dec: {sr, n, zywy} | null, pre: {tps, n, postep, eta, s, zywy} | null}.
function rTempa(a, x) {
  const l = (x && x.llm) || {}, f = l.phase || "idle", t = Number(x && x.t) || 0;
  const liczba = (v) => (typeof v === "number" && isFinite(v) ? v : null);
  const was = (a && a.faza) || "idle";
  let dec = (a && a.dec) || null, pre = (a && a.pre) || null;
  if (f === "prefill") {
    if (was !== "prefill" || !pre) pre = { t0: t, s: 0, tps: null, n: null, postep: null, eta: null, zywy: true };
    // bez `pp` serwera t/s z rzeczywiście przetworzonych tokenów (`prefill_n`) i czasu fazy, nie z długości promptu
    const s = Math.max(0, t - pre.t0), n = liczba(l.prefill_n) ?? pre.n;
    pre = { ...pre, s, tps: liczba(l.pp) > 0 ? l.pp : n > 0 && s >= 0.5 ? n / s : pre.tps, n,
      postep: liczba(l.prefill_progress), eta: liczba(l.eta), zywy: true };
  } else if (pre && pre.zywy) {
    // koniec prefillu: pierwszy odczyt generowania cofnięty o czas już wygenerowanych tokenów (n_gen / tok)
    const n = liczba(l.n_gen), tok = liczba(l.tok);
    const koniec = f === "decode" ? (n > 0 && tok > 0 ? Math.max(pre.t0, t - n / tok) : t) : null;
    // po prefillu: t/s serwera (`last_prompt`, `/_meter` `prefill_tps`), inaczej przetworzone tokeny / czas fazy
    const s = koniec != null ? Math.max(0, koniec - pre.t0) : pre.s, czytane = liczba(l.last_prompt_n);
    const nn = czytane == null ? pre.n : Math.max(0, czytane - (liczba(l.last_cached) || 0));   // bez tokenów z pamięci podręcznej
    pre = { ...pre, s, tps: liczba(l.last_prompt) ?? liczba(l.prefill_tps) ?? (nn > 0 && s > 0 ? nn / s : pre.tps),
      n: nn, postep: null, eta: null, zywy: false };
  }
  if (f === "decode") {
    const n = liczba(l.n_gen), tok = liczba(l.tok) || 0;
    // nowa odpowiedź: wejście w generowanie albo licznik tokenów od nowa (dwie odpowiedzi bez przerwy w odczytach)
    if (was !== "decode" || !dec || !dec.zywy || (n != null && dec.n != null && n < dec.n)) {
      dec = { t0: t, n0: n, t, n, suma: 0, ile: 0, sr: null, zywy: true };
    }
    dec = { ...dec, t, n: n ?? dec.n, suma: dec.suma + (tok > 0 ? tok : 0), ile: dec.ile + (tok > 0 ? 1 : 0), zywy: true };
    dec.sr = dec.n != null && dec.n0 != null && dec.t - dec.t0 >= ReaktorDane.SR_MIN_S && dec.n > dec.n0
      ? (dec.n - dec.n0) / (dec.t - dec.t0) : dec.ile ? dec.suma / dec.ile : null;
  } else if (dec && dec.zywy) {
    dec = { ...dec, sr: liczba(l.last_eval) ?? dec.sr, n: liczba(l.n_gen) ?? dec.n, zywy: false };
  }
  return { faza: f, dec, pre };
}

// undefined = jeszcze bez odpowiedzi, {ok: false, ...} / null = serwer nie odpowiada, obiekt z ok:true = świeży odczyt
// z `tempa` (rTempa). `tura`: rozmowa obok ma trwającą turę; wtedy odczyt od razu i co 0,25 s jeszcze przed prefillem.
function useReaktor(tura) {
  const [d, setD] = useState(undefined);
  const ost = useRef(0), praca = useRef(false), tempa = useRef(null), t0 = useRef(0), naTure = useRef(null), trwa = useRef(false);
  trwa.current = !!tura;
  useEffect(() => { if (tura && naTure.current) naTure.current(); }, [tura]);
  useEffect(() => {
    let zyje = true, t = null, wLocie = false;
    const ukryty = window.matchMedia ? window.matchMedia(ReaktorDane.UKRYTY) : { matches: false };
    const zgas = (off) => {
      if (Date.now() - ost.current > ReaktorDane.SWIEZE_MS) {
        ost.current = 0; tempa.current = null;
        const stan = off && typeof off === "object" ? { ok: false, ...off } : null;
        setD(stan);
        if (typeof sklep !== "undefined") sklep.ustaw({ reaktor: { ts: Date.now(), ok: false, llm: null } });
      }
    };
    const krok = async () => {
      if (wLocie) return;                                   // jedno pytanie w locie, nigdy zaległe naraz
      clearTimeout(t);
      let nast = ReaktorDane.CO_OFF_MS;
      const start = performance.now();
      if (document.visibilityState !== "visible" || ukryty.matches) nast = ReaktorDane.CO_UKRYTY_MS;
      else if (api.reaktor) {
        wLocie = true;
        try {
          const x = await api.reaktor();
          if (!zyje) return;
          if (x && x.ok) {
            ost.current = Date.now();
            const s = x.llm && x.llm.swap;
            praca.current = !!(x.llm && x.llm.phase && x.llm.phase !== "idle") || (x.gpu && x.gpu.busy > 20) || !!(s && s.some((m) => m.state !== "ready"));
            if (typeof sklep !== "undefined") sklep.ustaw({ reaktor: { ts: ost.current, ok: true, llm: x.llm || null } });
            if (x.t !== t0.current) {                       // ten sam odczyt serwera nie rysuje kolumny na nowo
              t0.current = x.t;
              tempa.current = rTempa(tempa.current, x);
              x.tempa = tempa.current;
              setD(x);
            }
          } else zgas(x);
        } catch (_) {
          if (zyje) zgas(null);
        } finally { wLocie = false; }
        // rytm od początku pytania (nie od odpowiedzi): co 0,25 s w pracy, co 1 s w spoczynku
        if (ost.current) nast = Math.max(0, (praca.current || trwa.current ? ReaktorDane.CO_PRACA_MS : ReaktorDane.CO_MS) - (performance.now() - start));
      }
      if (zyje) t = setTimeout(krok, nast);
    };
    // karta wraca na wierzch albo okno się rozszerza: odczyt od razu, nie po przerwie
    const teraz = () => { if (document.visibilityState === "visible" && !ukryty.matches) krok(); };
    naTure.current = teraz;
    document.addEventListener("visibilitychange", teraz);
    if (ukryty.addEventListener) ukryty.addEventListener("change", teraz);
    krok();
    return () => {
      zyje = false; clearTimeout(t);
      document.removeEventListener("visibilitychange", teraz);
      if (ukryty.removeEventListener) ukryty.removeEventListener("change", teraz);
    };
  }, []);
  return [d, () => naTure.current && naTure.current()];
}

const rLiczba = (v, n = 0) => (v == null || !isFinite(v) ? "–" : Number(v).toFixed(n));
const rGib = (b) => (b == null ? "–" : (b / ReaktorDane.GIB).toFixed(1));
const rTempo = (b) => (b == null ? "–" : b >= 1e9 ? `${(b / 1e9).toFixed(1)} GB/s` : b >= 1e6 ? `${(b / 1e6).toFixed(1)} MB/s`
  : b >= 1e3 ? `${(b / 1e3).toFixed(0)} kB/s` : `${Math.round(b)} B/s`);
const rCzas = (s) => (s >= 86400 ? `${Math.floor(s / 86400)} d ${Math.floor((s % 86400) / 3600)} h`
  : s >= 3600 ? `${Math.floor(s / 3600)} h ${Math.floor((s % 3600) / 60)} min` : `${Math.floor(s / 60)} min`);
const rNazwa = (m) => String((m && (m.name || m.id)) || "").replace(/\s*\(Local AI, XTX\)$/, "");

// stonowana skala: chłodny turkus → zieleń → złoto → koral (jasność podobna, żadna barwa nie krzyczy)
const R_SKALA = [[94, 196, 214], [122, 214, 150], [236, 196, 98], [255, 128, 96]];
function rKolor(x) {
  x = Math.max(0, Math.min(1, x || 0));
  const p = x * (R_SKALA.length - 1), i = Math.min(R_SKALA.length - 2, Math.floor(p)), t = p - i;
  return `rgb(${R_SKALA[i].map((a, k) => Math.round(a + (R_SKALA[i + 1][k] - a) * t)).join(",")})`;
}
const rPredkosc = (tps) => rKolor((tps || 0) / 160);     // 160 t/s = najgorętszy kolor (szczyt Mai ok. 160)
const rTemp = (t) => rKolor(((t || 0) - 35) / 55);      // 35 °C chłodno, 90 °C koral

// liczba płynie od poprzedniej wartości do nowej (ease-out ~0,28 s, krócej niż odstęp odczytów w pracy). Klatki
// animacji piszą tekst wprost w węzeł (bez renderu Reacta), nowy odczyt zmienia tylko cel; pierwszy tekst przed
// malowaniem (useLayoutEffect), więc bez pustej klatki
function RPlynna({ v, n = 0 }) {
  const el = useRef(null), r = useRef({ v: null, raf: 0 });
  React.useLayoutEffect(() => {
    const w = el.current, s = r.current;
    cancelAnimationFrame(s.raf);
    if (!w) return undefined;
    if (v == null || !isFinite(v) || s.v == null || !isFinite(s.v)) { s.v = v; w.textContent = rLiczba(v, n); return undefined; }
    const od = s.v, t0 = performance.now();
    const krok = (t) => {
      const p = Math.min(1, (t - t0) / 280), e = 1 - (1 - p) ** 3;
      s.v = od + (v - od) * e;
      w.textContent = rLiczba(s.v, n);
      if (p < 1) s.raf = requestAnimationFrame(krok);
    };
    s.raf = requestAnimationFrame(krok);
    return () => cancelAnimationFrame(s.raf);
  }, [v, n]);
  return html`<span ref=${el}></span>`;
}

let rWykresId = 0;
function RWykres({ v, max, kolor, wys = 20 }) {
  const id = useMemo(() => `rw${++rWykresId}`, []);
  const pkt = (v || []).map((y) => (y == null ? 0 : y));
  const styl = kolor ? { color: kolor } : null;
  if (pkt.length < 2) return html`<svg class="j-r-wyk" style=${styl} viewBox=${`0 0 100 ${wys}`} preserveAspectRatio="none" aria-hidden="true"></svg>`;
  const m = max || Math.max(1e-9, ...pkt), n = pkt.length;
  const xy = pkt.map((y, i) => `${((i / (n - 1)) * 100).toFixed(2)},${(wys - Math.min(1, y / m) * (wys - 1)).toFixed(2)}`);
  return html`<svg class="j-r-wyk" style=${styl} viewBox=${`0 0 100 ${wys}`} preserveAspectRatio="none" aria-hidden="true">
    <defs><linearGradient id=${id} x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="currentColor" stop-opacity=".28"/>
      <stop offset="1" stop-color="currentColor" stop-opacity="0"/></linearGradient></defs>
    <polygon points=${`0,${wys} ${xy.join(" ")} 100,${wys}`} fill=${`url(#${id})`}/>
    <polyline points=${xy.join(" ")} fill="none" stroke="currentColor" stroke-width="1.25" vector-effect="non-scaling-stroke"/></svg>`;
}

// pasek z 24 segmentów (jak licznik kontekstu w stopce): „vu” = każdy zapalony segment w kolorze swojej pozycji
// na skali (obciążenie, moc), inaczej jeden spokojny kolor (VRAM, RAM: pełne to u nas norma), bursztyn od progu
const R_SEG = 24;
function RSeg({ x, vu, kolor }) {
  const n = Math.round(Math.max(0, Math.min(1, x || 0)) * R_SEG);
  return html`<div class="j-r-seg" aria-hidden="true">${Array.from({ length: R_SEG }, (_, i) => html`<i key=${i}
    style=${i < n ? { background: vu ? rKolor(i / (R_SEG - 1)) : kolor } : null}></i>`)}</div>`;
}

function RWiersz({ k, v, x, vu, kolor, tytul }) {
  return html`<div class="j-r-wiersz"><span class="j-r-k">${k}</span><span class="j-r-v" title=${tytul}>${v}</span>
    ${x != null && html`<${RSeg} x=${x} vu=${vu} kolor=${kolor}/>`}</div>`;
}

function RSekcja({ tytul, prawa, children }) {
  return html`<section class="j-r-sek"><h3><span>${tytul}</span>${prawa && html`<small>${prawa}</small>`}</h3>${children}</section>`;
}

const R_SPOKOJNY = "rgb(94,196,214)", R_UWAGA = "rgb(236,196,98)", R_ALARM = "rgb(255,128,96)";
const rProg = (x, uwaga, alarm) => (x >= alarm ? R_ALARM : x >= uwaga ? R_UWAGA : R_SPOKOJNY);
const R_FAZY = { decode: "DECODE", prefill: "PREFILL", idle: "IDLE", laduje: "LOADING", inny: "SWAP", off: "OFF", error: "ERROR" };

// Model w llama-swap albo w lokalnym llama-server wobec wybranego w rozmowie:
// {faza: laduje|inny|error|null, nazwa, wybrany, zaladowany}. Bez listy `swap` (bezpośredni llama-server) nigdy nie
// pokazuje fałszywego „SWAP”.
function rModel(llm, wybrany) {
  const swap = (llm && llm.swap) || [];
  const zal = swap.find((m) => m.state === "ready") || swap[0] || null;
  const nazwa = rNazwa(zal) || String((llm && llm.model) || "");
  if (llm && llm.phase === "error") return { faza: "error", nazwa: nazwa || String(wybrany || "") };
  if (llm && llm.phase === "loading") return { faza: "laduje", nazwa: nazwa || String(wybrany || "") };
  if (!wybrany) return { faza: zal && zal.state !== "ready" ? "laduje" : null, nazwa };
  const czysty = String(wybrany).replace(/^local-ai\//, "");
  if (!swap.length) return { faza: null, nazwa: nazwa || czysty };
  // model lokalny bywa wskazany ścieżką katalogu (MLX: …/models/hf/<org>--<repo>), a serwer podaje samą nazwę
  const rdzen = (x) => String(x || "").split(/[\\/]/).pop().split("--").pop().toLowerCase();
  const ten = swap.find((m) => m.id === wybrany || m.id === czysty
    || (m.name && (m.name === wybrany || m.name === czysty))
    || (rdzen(czysty) && (rdzen(m.id) === rdzen(czysty) || rdzen(m.name) === rdzen(czysty))));
  if (ten) return { faza: ten.state === "ready" ? null : "laduje", nazwa: rNazwa(ten) };
  return { faza: "inny", nazwa: czysty, wybrany: czysty, zaladowany: rNazwa(zal) };
}

// decode średni i prefill (rTempa) obok bieżącej prędkości: dwie stałe komórki, puste pola = „–”
function RTempa({ tp, kolor }) {
  const dec = tp && tp.dec, pre = tp && tp.pre;
  const preSub = pre ? [pre.n != null && `${rLiczba(pre.n)} tok`, pre.postep != null && `${rLiczba(pre.postep * 100)}%`,
    pre.eta != null && `${L("zostało", "left")} ${rLiczba(pre.eta)} s`, pre.s > 0 && `${rLiczba(pre.s, 1)} s`].filter(Boolean).join(" · ") : "";
  return html`<div class="j-r-dwie">
    <span class=${cx(dec && dec.zywy && "is-zywy")}>
      <em>${L("decode śr.", "decode avg")}${dec && !dec.zywy ? html` <small>${L("ost.", "last")}</small>` : null}</em>
      <b style=${dec && dec.zywy ? { color: kolor } : null}>${dec && dec.sr != null ? html`<${RPlynna} v=${dec.sr} n=${1}/>` : "–"}<small>t/s</small></b>
      <small>${dec && dec.n != null ? `${rLiczba(dec.n)} tok` : " "}</small></span>
    <span class=${cx(pre && pre.zywy && "is-zywy")}>
      <em>prefill${pre && !pre.zywy ? html` <small>${L("ost.", "last")}</small>` : null}</em>
      <b>${pre && pre.tps != null ? html`<${RPlynna} v=${pre.tps}/>` : "–"}<small>t/s</small></b>
      <small>${preSub || " "}</small></span></div>`;
}

function ReaktorBok({ model = "", watek = "" }) {
  // trwająca tura rozmowy obok (jak stopka): REACTOR pyta szybko już od wysłania wiadomości
  const tura = useSklep((s) => !!watek && Os.doZatrzymania(Object.values(s.przebiegi).filter((p) => p.watek_id === watek)).length > 0);
  const [d, odswiez] = useReaktor(tura);
  const [zwiniety, setZw] = useState(() => { try { return localStorage.getItem(ReaktorDane.ZWINIETY) === "1"; } catch (_) { return false; } });
  const [uruchamia, setUruchamia] = useState(false);
  const [bladStartu, setBladStartu] = useState("");
  const zmien = () => setZw((z) => { try { localStorage.setItem(ReaktorDane.ZWINIETY, z ? "0" : "1"); } catch (_) { /* tryb prywatny */ } return !z; });
  const ok = !!(d && d.ok);
  // u Kernela bez serwera kolumny nie ma; przy wybranym modelu lokalnym widać, że serwer nie działa
  if (d === undefined || (!ok && !model)) return null;
  const g = (ok && d.gpu) || {}, c = (ok && d.cpu) || {}, io = (ok && d.io) || {}, llm = (ok && d.llm) || {}, h = (ok && d.h) || {};
  const maGpu = !!(g && (g.ok || g.busy != null || g.vram_total || g.power != null || g.t_junc != null));
  const maCpu = !!(c && (c.total != null || c.mem_total || (c.threads && c.threads.length)));
  const maIo = !!(io && (io.rd != null || io.wr != null || io.rx != null || io.tx != null));
  const m = ok ? rModel(llm, model) : { faza: "off", nazwa: (d && d.model) || model };
  // znak fazy mówi też o modelu (LOADING, SWAP, OFF); liczby idą za tym, co serwer robi naprawdę
  const fl = llm.phase || "idle", faza = m.faza || fl, pracuje = fl !== "idle" || faza === "laduje";
  // MLX nie loguje tokenów odpowiedzi: tempo i liczba z długości tekstu (ok. 4 znaki na token) to szacunek
  const szac = fl === "decode" && !!llm.tok_szacunek, przybl = szac ? "≈" : "";
  const tp = ok && d.tempa, pre = tp && tp.pre, dec = tp && tp.dec;
  // zwinięty pasek: bieżąca prędkość, w prefillu bez t/s z serwera jego czas
  const ppTps = llm.pp > 0 ? llm.pp : pre && pre.zywy ? pre.tps : null;
  const [tps, tpsJ, tpsN] = fl === "decode" ? [llm.tok, "t/s", 0] : fl === "prefill" && !(ppTps > 0) ? [pre ? pre.s : null, "s", 1]
    : [fl === "prefill" ? ppTps : 0, "t/s", 0];
  const kolLlm = faza === "error" ? R_ALARM : fl === "prefill" ? rKolor(Math.min(1, (llm.pp || 0) / 1500)) : faza === "laduje" ? R_UWAGA
    : rPredkosc(fl === "decode" ? llm.tok : llm.tok_peak);
  const mozeUruchomic = !!(d && d.moze_uruchomic);
  const uruchom = async () => {
    if (uruchamia) return;
    setUruchamia(true); setBladStartu("");
    try {
      await zadanie("POST", "/app/lokalne/uruchom", {});
      odswiez();
    } catch (e) {
      setBladStartu(e && e.tekst ? e.tekst() : String(e));
    } finally {
      setUruchamia(false);
    }
  };
  const znak = html`<span class=${cx("j-r-faza", `is-${faza}`)}><i aria-hidden="true"></i>${R_FAZY[faza] || faza.toUpperCase()}</span>`;
  if (zwiniety) {
    return html`<aside class=${cx("j-reaktor is-zwiniety", pracuje && "is-praca")} aria-label="REACTOR" style=${{ "--j-r-akcent": kolLlm }}>
      <button type="button" class="j-r-rozwin" onClick=${zmien} aria-label=${L("Rozwiń REACTOR", "Expand REACTOR")}
        title=${`${L("Rozwiń REACTOR", "Expand REACTOR")}${m.nazwa ? ` · ${m.nazwa}` : ""}`}>
        <span class="j-r-pion">REACTOR</span>${znak}
        ${ok ? html`<b class="j-r-tps" style=${fl !== "idle" ? { color: kolLlm } : null}>${przybl}<${RPlynna} key=${fl} v=${tps} n=${tpsN}/></b><small>${tpsJ}</small>
          <b class="j-r-tps" style=${dec && dec.zywy ? { color: kolLlm } : null}>${dec && dec.sr != null ? html`<${RPlynna} v=${dec.sr}/>` : "–"}</b>
          <small>${L("śr.", "avg")}</small>
          ${maGpu ? html`<b style=${{ color: rTemp(g.t_junc) }}>${rLiczba(g.t_junc)}°</b><b>${rLiczba(g.busy)}%</b>` : null}` : null}</button></aside>`;
  }
  const gora = html`<header class="j-r-gora"><b>REACTOR</b><span class="j-r-host">${ok ? `${d.host || ""}${c.uptime ? ` · up ${rCzas(c.uptime)}` : ""}` : ""}</span>
      <button type="button" class="j-r-zwin" onClick=${zmien} title=${L("Zwiń", "Collapse")} aria-label=${L("Zwiń", "Collapse")}>›</button></header>`;
  if (!ok) {
    return html`<aside class="j-reaktor" aria-label="REACTOR">${gora}
      <section class="j-r-sek j-r-llm"><h3>${znak}<small title=${m.nazwa}>${m.nazwa}</small></h3>
        <p class="j-r-uwaga">${L("Model na tym komputerze nie działa. Uruchom serwer albo sprawdź ustawienia modelu.",
          "The model on this computer is not running. Start the server or check model settings.")}</p>
        ${bladStartu && html`<p class="j-r-uwaga">${bladStartu}</p>`}
        <div class="j-blad-b">
          ${mozeUruchomic && html`<${Przycisk} maly rodzaj="mocny" disabled=${uruchamia} onClick=${uruchom}>
            ${uruchamia ? L("Uruchamiam…", "Starting…") : L("Uruchom model", "Start model")}</${Przycisk}>`}
          <${Przycisk} maly onClick=${() => Trasa.idz({ widok: "ustawienia", sekcja: "model" })}>${T("blad.otworz_model")}</${Przycisk}>
        </div></section></aside>`;
  }
  const vram = g.vram_total ? g.vram_used / g.vram_total : 0, ram = c.mem_total ? c.mem_used / c.mem_total : 0;
  const moc = g.cap ? (g.power || 0) / g.cap : 0;
  // duża liczba: bieżąca prędkość; w prefillu bez t/s z serwera czas prefillu, w spoczynku szczyt z ostatniej minuty
  const [duza, jednostka, dzies] = fl === "decode" ? [llm.tok || 0, "t/s", 0]
    : fl === "prefill" ? (ppTps > 0 ? [ppTps, "t/s prefill", 0] : [pre ? pre.s : null, L("s prefill", "s prefill"), 1])
    : [llm.tok_peak || 0, L("t/s szczyt (1 min)", "t/s peak (1 min)"), 0];
  const cpuPrawa = [c.temp != null && `${rLiczba(c.temp)}°C`, c.freq != null && `${rLiczba(c.freq)} MHz`].filter(Boolean).join(" · ");
  return html`<aside class=${cx("j-reaktor", pracuje && "is-praca")} aria-label="REACTOR" style=${{ "--j-r-akcent": kolLlm }}>
    ${gora}
    <section class="j-r-sek j-r-llm">
      <h3>${znak}<small title=${m.nazwa}>${m.nazwa || L("brak modelu", "no model")}</small></h3>
      ${faza === "error" && html`<p class="j-r-uwaga">${L(
        "Model na tym komputerze przestał liczyć (za mało pamięci karty). Uruchamiam go ponownie z mniejszym oknem.",
        "The model on this computer stopped computing (not enough GPU memory). Restarting it with a smaller context window.",
      )}</p>
        ${bladStartu && html`<p class="j-r-uwaga">${bladStartu}</p>`}
        <div class="j-blad-b">
          ${(mozeUruchomic || d.lokalny) && html`<${Przycisk} maly rodzaj="mocny" disabled=${uruchamia} onClick=${uruchom}>
            ${uruchamia ? L("Uruchamiam…", "Starting…") : L("Uruchom model", "Start model")}</${Przycisk}>`}
          <${Przycisk} maly onClick=${() => Trasa.idz({ widok: "ustawienia", sekcja: "model" })}>${T("blad.otworz_model")}</${Przycisk}>
        </div>`}
      ${m.faza === "laduje" && html`<p class="j-r-uwaga">${d.lokalny
        ? L("Serwer modelu wczytuje wagi do pamięci…", "The model server is loading weights into memory…")
        : L("llama-swap wczytuje model do VRAM…", "llama-swap is loading the model into VRAM…")}</p>`}
      ${m.faza === "inny" && html`<p class="j-r-uwaga">${d.lokalny
        ? L(`Serwer na tym komputerze ma ${m.zaladowany || "inny model"}; następna wiadomość pójdzie na niego.`,
          `The server on this computer runs ${m.zaladowany || "another model"}; the next message goes to it.`)
        : `${m.zaladowany ? L(`Teraz w VRAM: ${m.zaladowany}. `, `In VRAM now: ${m.zaladowany}. `) : ""}${
          L("llama-swap przełączy na wybrany model przy następnej wiadomości.", "llama-swap switches to the chosen model with the next message.")}`}</p>`}
      <div class="j-r-duza" title=${szac ? L("Szacunek z długości tekstu: serwer MLX nie podaje liczby tokenów", "Estimate from text length: the MLX server does not report tokens") : undefined}>
        <b>${przybl}<${RPlynna} key=${fl} v=${duza} n=${dzies}/></b><span>${jednostka}${szac ? L(" (szacunek)", " (estimate)") : ""}</span>
        ${fl === "decode" && llm.n_gen != null && html`<em>${przybl}${rLiczba(llm.n_gen)} tok</em>`}</div>
      <${RTempa} tp=${tp} kolor=${kolLlm}/>
      ${fl === "prefill" && pre && pre.postep != null && html`<${RWiersz} k="prompt"
        v=${`${rLiczba(pre.n)} tok · ${rLiczba(pre.postep * 100)}%${pre.eta != null ? ` · ${rLiczba(pre.eta)} s` : ""}`}
        x=${pre.postep} kolor=${kolLlm}/>`}
      <${RWykres} v=${h.tok} kolor=${rPredkosc(llm.tok_peak)} wys=${28}/>
    </section>
    ${maGpu && html`<${RSekcja} tytul=${g.name || "GPU"} prawa=${[g.gfx, g.link].filter(Boolean).join(" · ")}>
      <div class="j-r-trzy">
        <span><b style=${{ color: g.busy > 5 ? rKolor(g.busy / 100) : null }}><${RPlynna} v=${g.busy}/><small>%</small></b><em>GPU</em></span>
        <span><b style=${{ color: rTemp(g.t_junc) }}><${RPlynna} v=${g.t_junc}/><small>°C</small></b><em>junction</em></span>
        <span><b style=${{ color: moc > 0.15 ? rKolor(moc) : null }}><${RPlynna} v=${g.power}/><small>W</small></b><em>/ ${rLiczba(g.cap)} W</em></span>
      </div>
      <${RWykres} v=${h.gpu} max=${100} kolor=${rKolor((g.busy || 0) / 100)}/>
      <${RWiersz} k="VRAM" v=${`${rGib(g.vram_used)} / ${rGib(g.vram_total)} GiB`} x=${vram} kolor=${rProg(vram, 0.985, 0.997)}/>
      <${RWiersz} k=${L("moc", "power")} v=${`${rLiczba(moc * 100)}%`} x=${moc} vu=${true}/>
      <${RWiersz} k=${L("szyna pamięci", "mem bus")} v=${`${g.mbusy == null ? "–" : g.mbusy}%`} x=${(g.mbusy || 0) / 100} vu=${true}/>
      <div class="j-r-male">
        <span>edge <b style=${{ color: rTemp(g.t_edge) }}>${rLiczba(g.t_edge)}°</b></span><span>mem <b style=${{ color: rTemp(g.t_mem - 10) }}>${rLiczba(g.t_mem)}°</b></span>
        <span>${L("went.", "fan")} <b>${rLiczba(g.fan)}</b></span>
        <span>sclk <b>${rLiczba(g.sclk)}</b></span><span>mclk <b>${rLiczba(g.mclk)}</b></span>
        <span>${(d.gpu_procs || [])[0] ? html`${d.gpu_procs[0][2]} <b>${rGib(d.gpu_procs[0][0])}G</b>` : ""}</span>
      </div>
    </${RSekcja}>`}
    ${maCpu && html`<${RSekcja} tytul="CPU" prawa=${cpuPrawa}>
      ${(c.threads || []).length > 0 && html`<div class="j-r-watki" aria-hidden="true">${(c.threads || []).map((x, i) => html`<i key=${i}
        style=${{ height: `${Math.max(3, x || 0)}%`, background: (x || 0) > 3 ? rKolor((x || 0) / 100) : null }}></i>`)}</div>`}
      ${c.total != null && html`<${RWiersz} k="CPU" v=${`${rLiczba(c.total)}%${(c.load || [])[0] != null ? ` · load ${rLiczba(c.load[0], 2)}` : ""}`} x=${(c.total || 0) / 100} vu=${true}/>`}
      ${c.mem_total > 0 && html`<${RWiersz} k="RAM" v=${`${rGib(c.mem_used)} / ${rGib(c.mem_total)} GiB`} x=${ram} kolor=${rProg(ram, 0.9, 0.97)}/>`}
    </${RSekcja}>`}
    ${maIo && html`<${RSekcja} tytul="I/O">
      <div class="j-r-male j-r-io"><span>disk ↓ <b>${rTempo(io.rd)}</b></span><span>disk ↑ <b>${rTempo(io.wr)}</b></span>
        <span>net ↓ <b>${rTempo(io.rx)}</b></span><span>net ↑ <b>${rTempo(io.tx)}</b></span></div>
    </${RSekcja}>`}
  </aside>`;
}

Zasoby.daj({ ReaktorBok });
