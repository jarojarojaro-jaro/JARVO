// REACTOR obok rozmowy (pakiet na żądanie „reaktor”): kolumna z prawej z liczbami monitora `reactor` serwera GPU
// (jaroserverai, RX 7900 XTX). U Kernela zawsze, w każdej innej rozmowie, gdy jej model jest z Local AI (90-app.js
// WidokRozmowcy, `model` = id wybranego modelu w llama-swap). Dane: GET /reactor pluginu (plugin_api.py), a ten pyta
// reactor_api.py po tunelu SSH Kernela. Serwer wyłączony albo brak tunelu = {ok: false}: u Kernela kolumny nie ma,
// przy wybranym modelu lokalnym kolumna mówi, że serwer nie odpowiada (pytamy wtedy co 15 s). Przy działającym
// serwerze co 1 s, w trakcie generowania co 0,4 s; kolumna schowana (wąskie okno) albo karta w tle = bez pytań.
// Liczby płyną między odczytami (requestAnimationFrame), kolor dużej liczby i wykresu idzie za prędkością.
// Właściciel 30.11: „pokazywał się ten reactor u nas na czacie z boku”, „bez scrolla”, „przyjemne dla oka, ale nie
// za mocno; kolorki, szczególnie jak zapierdala, realtime”; „wybieram np. Inklinga i od razu otwiera się REACTOR”.
const ReaktorDane = { GIB: 2 ** 30, SWIEZE_MS: 5000, CO_MS: 1000, CO_PRACA_MS: 400, CO_OFF_MS: 15000, CO_UKRYTY_MS: 3000,
  UKRYTY: "(max-width: 1100px)", ZWINIETY: "j-reaktor-zwiniety" };

// undefined = jeszcze bez odpowiedzi, null = serwer nie odpowiada, obiekt = świeży odczyt
function useReaktor() {
  const [d, setD] = useState(undefined);
  const ost = useRef(0), praca = useRef(false);
  useEffect(() => {
    let zyje = true, t = null;
    const ukryty = window.matchMedia ? window.matchMedia(ReaktorDane.UKRYTY) : { matches: false };
    const zgas = () => { if (Date.now() - ost.current > ReaktorDane.SWIEZE_MS) { ost.current = 0; setD(null); } };
    const krok = async () => {
      let nast = ReaktorDane.CO_OFF_MS;
      if (document.visibilityState !== "visible" || ukryty.matches) nast = ReaktorDane.CO_UKRYTY_MS;
      else if (api.reaktor) {
        try {
          const x = await api.reaktor();
          if (!zyje) return;
          if (x && x.ok) {
            ost.current = Date.now();
            const s = x.llm && x.llm.swap;
            praca.current = !!(x.llm && x.llm.phase !== "idle") || (x.gpu && x.gpu.busy > 20) || !!(s && s.some((m) => m.state !== "ready"));
            setD((p) => (p && p.t === x.t ? p : x));          // ten sam odczyt serwera nie rysuje kolumny na nowo
          } else zgas();
        } catch (_) {
          if (zyje) zgas();
        }
        if (ost.current) nast = praca.current ? ReaktorDane.CO_PRACA_MS : ReaktorDane.CO_MS;
      }
      if (zyje) t = setTimeout(krok, nast);
    };
    // karta wraca na wierzch albo okno się rozszerza: odczyt od razu, nie po przerwie
    const teraz = () => { if (document.visibilityState === "visible" && !ukryty.matches) { clearTimeout(t); krok(); } };
    document.addEventListener("visibilitychange", teraz);
    if (ukryty.addEventListener) ukryty.addEventListener("change", teraz);
    krok();
    return () => {
      zyje = false; clearTimeout(t);
      document.removeEventListener("visibilitychange", teraz);
      if (ukryty.removeEventListener) ukryty.removeEventListener("change", teraz);
    };
  }, []);
  return d;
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

// liczba płynie od poprzedniej wartości do nowej (ease-out ~0,45 s); renderuje się tylko ona, nie cała kolumna
function RPlynna({ v, n = 0 }) {
  const [w, setW] = useState(v);
  const r = useRef({ v, raf: 0 });
  useEffect(() => {
    if (v == null || !isFinite(v)) { setW(v); return undefined; }
    const od = r.current.v == null || !isFinite(r.current.v) ? v : r.current.v, t0 = performance.now();
    cancelAnimationFrame(r.current.raf);
    const krok = (t) => {
      const p = Math.min(1, (t - t0) / 450), e = 1 - (1 - p) ** 3;
      r.current.v = od + (v - od) * e;
      setW(r.current.v);
      if (p < 1) r.current.raf = requestAnimationFrame(krok);
    };
    r.current.raf = requestAnimationFrame(krok);
    return () => cancelAnimationFrame(r.current.raf);
  }, [v]);
  return rLiczba(w, n);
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
const R_FAZY = { decode: "DECODE", prefill: "PREFILL", idle: "IDLE", laduje: "LOADING", inny: "SWAP", off: "OFF" };

// Model w llama-swap wobec wybranego w rozmowie: {faza: laduje|inny|null, nazwa, wybrany, zaladowany}. llama-swap
// wczytuje model przy pierwszym pytaniu o niego, więc tuż po wyborze na serwerze bywa jeszcze poprzedni (SWAP),
// a w trakcie przełączania jego stan to „starting” (LOADING)
function rModel(llm, wybrany) {
  const swap = llm.swap || [];
  const zal = swap.find((m) => m.state === "ready") || swap[0] || null;
  const nazwa = rNazwa(zal) || String(llm.model || "");
  if (!wybrany) return { faza: zal && zal.state !== "ready" ? "laduje" : null, nazwa };
  const ten = swap.find((m) => m.id === wybrany);
  if (ten) return { faza: ten.state === "ready" ? null : "laduje", nazwa: rNazwa(ten) };
  return { faza: "inny", nazwa: wybrany, wybrany, zaladowany: rNazwa(zal) };
}

function ReaktorBok({ model = "" }) {
  const d = useReaktor();
  const [zwiniety, setZw] = useState(() => { try { return localStorage.getItem(ReaktorDane.ZWINIETY) === "1"; } catch (_) { return false; } });
  const zmien = () => setZw((z) => { try { localStorage.setItem(ReaktorDane.ZWINIETY, z ? "0" : "1"); } catch (_) { /* tryb prywatny */ } return !z; });
  // u Kernela bez serwera kolumny nie ma; przy wybranym modelu lokalnym widać, że serwer nie odpowiada
  if (d === undefined || (!d && !model)) return null;
  const g = (d && d.gpu) || {}, c = (d && d.cpu) || {}, io = (d && d.io) || {}, llm = (d && d.llm) || {}, h = (d && d.h) || {};
  const m = d ? rModel(llm, model) : { faza: "off", nazwa: model };
  // znak fazy mówi też o modelu (LOADING, SWAP, OFF); liczby idą za tym, co serwer robi naprawdę
  const fl = llm.phase || "idle", faza = m.faza || fl, pracuje = fl !== "idle" || faza === "laduje";
  const tps = fl === "decode" ? llm.tok : fl === "prefill" ? llm.pp : 0;
  const kolLlm = fl === "prefill" ? rKolor(Math.min(1, (llm.pp || 0) / 1500)) : faza === "laduje" ? R_UWAGA
    : rPredkosc(fl === "decode" ? llm.tok : llm.tok_peak);
  const znak = html`<span class=${cx("j-r-faza", `is-${faza}`)}><i aria-hidden="true"></i>${R_FAZY[faza] || faza.toUpperCase()}</span>`;
  if (zwiniety) {
    return html`<aside class=${cx("j-reaktor is-zwiniety", pracuje && "is-praca")} aria-label="REACTOR" style=${{ "--j-r-akcent": kolLlm }}>
      <button type="button" class="j-r-rozwin" onClick=${zmien} aria-label=${L("Rozwiń REACTOR", "Expand REACTOR")}
        title=${`${L("Rozwiń REACTOR", "Expand REACTOR")}${m.nazwa ? ` · ${m.nazwa}` : ""}`}>
        <span class="j-r-pion">REACTOR</span>${znak}
        ${d ? html`<b class="j-r-tps" style=${tps > 0 ? { color: kolLlm } : null}><${RPlynna} v=${tps}/></b><small>t/s</small>
          <b style=${{ color: rTemp(g.t_junc) }}>${rLiczba(g.t_junc)}°</b><b>${g.busy || 0}%</b>` : null}</button></aside>`;
  }
  const gora = html`<header class="j-r-gora"><b>REACTOR</b><span class="j-r-host">${d ? `${d.host} · up ${rCzas(c.uptime || 0)}` : ""}</span>
      <button type="button" class="j-r-zwin" onClick=${zmien} title=${L("Zwiń", "Collapse")} aria-label=${L("Zwiń", "Collapse")}>›</button></header>`;
  if (!d) {
    return html`<aside class="j-reaktor" aria-label="REACTOR">${gora}
      <section class="j-r-sek j-r-llm"><h3>${znak}<small title=${model}>${model}</small></h3>
        <p class="j-r-uwaga">${L("Serwer GPU nie odpowiada (wyłączony albo brak tunelu). Sprawdzam co 15 s.",
          "The GPU server does not answer (off or no tunnel). Checking every 15 s.")}</p></section></aside>`;
  }
  const vram = g.vram_total ? g.vram_used / g.vram_total : 0, ram = c.mem_total ? c.mem_used / c.mem_total : 0;
  const moc = g.cap ? (g.power || 0) / g.cap : 0;
  const [duza, jednostka] = fl === "decode" ? [llm.tok || 0, "t/s"] : fl === "prefill" ? [llm.pp || 0, "t/s prefill"]
    : [llm.tok_peak || 0, L("t/s szczyt (1 min)", "t/s peak (1 min)")];
  return html`<aside class=${cx("j-reaktor", pracuje && "is-praca")} aria-label="REACTOR" style=${{ "--j-r-akcent": kolLlm }}>
    ${gora}
    <section class="j-r-sek j-r-llm">
      <h3>${znak}<small title=${m.nazwa}>${m.nazwa || L("brak modelu", "no model")}</small></h3>
      ${m.faza === "laduje" && html`<p class="j-r-uwaga">${L("llama-swap wczytuje model do VRAM…", "llama-swap is loading the model into VRAM…")}</p>`}
      ${m.faza === "inny" && html`<p class="j-r-uwaga">${m.zaladowany ? L(`Teraz w VRAM: ${m.zaladowany}. `, `In VRAM now: ${m.zaladowany}. `) : ""}${
        L("llama-swap przełączy na wybrany model przy następnej wiadomości.", "llama-swap switches to the chosen model with the next message.")}</p>`}
      <div class="j-r-duza"><b><${RPlynna} v=${duza}/></b><span>${jednostka}</span>
        ${fl === "decode" && llm.n_gen != null && html`<em>${rLiczba(llm.n_gen)} tok</em>`}</div>
      ${fl === "prefill" && llm.prefill_progress != null ? html`<${RWiersz} k="prompt"
        v=${`${rLiczba(llm.prefill_n)} tok · ${rLiczba(llm.prefill_progress * 100)}%${llm.eta != null ? ` · ${rLiczba(llm.eta)} s` : ""}`}
        x=${llm.prefill_progress} kolor=${kolLlm}/>`
        : html`<${RWiersz} k=${L("ost. prompt", "last prompt")} v=${llm.last_prompt != null ? `${rLiczba(llm.last_prompt)} t/s · ${rLiczba(llm.last_prompt_n)} tok` : "–"}/>`}
      <${RWykres} v=${h.tok} kolor=${rPredkosc(llm.tok_peak)} wys=${28}/>
    </section>
    <${RSekcja} tytul=${g.name || "GPU"} prawa=${[g.gfx, g.link].filter(Boolean).join(" · ")}>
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
    </${RSekcja}>
    <${RSekcja} tytul="CPU" prawa=${`${rLiczba(c.temp)}°C · ${rLiczba(c.freq)} MHz`}>
      <div class="j-r-watki" aria-hidden="true">${(c.threads || []).map((x, i) => html`<i key=${i}
        style=${{ height: `${Math.max(3, x || 0)}%`, background: (x || 0) > 3 ? rKolor((x || 0) / 100) : null }}></i>`)}</div>
      <${RWiersz} k="CPU" v=${`${rLiczba(c.total)}% · load ${rLiczba((c.load || [])[0], 2)}`} x=${(c.total || 0) / 100} vu=${true}/>
      <${RWiersz} k="RAM" v=${`${rGib(c.mem_used)} / ${rGib(c.mem_total)} GiB`} x=${ram} kolor=${rProg(ram, 0.9, 0.97)}/>
    </${RSekcja}>
    <${RSekcja} tytul="I/O">
      <div class="j-r-male j-r-io"><span>disk ↓ <b>${rTempo(io.rd)}</b></span><span>disk ↑ <b>${rTempo(io.wr)}</b></span>
        <span>net ↓ <b>${rTempo(io.rx)}</b></span><span>net ↑ <b>${rTempo(io.tx)}</b></span></div>
    </${RSekcja}>
  </aside>`;
}

Zasoby.daj({ ReaktorBok });
