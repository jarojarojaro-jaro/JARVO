// REACTOR w rozmowie Kernela (pakiet na żądanie „reaktor”): kolumna z prawej z liczbami monitora `reactor` serwera
// GPU (jaroserverai, RX 7900 XTX). Dane: GET /reactor pluginu (plugin_api.py), a ten pyta reactor_api.py po tunelu
// SSH Kernela. Serwer wyłączony albo brak tunelu = {ok: false} i kolumny nie ma; pytamy wtedy co 15 s, przy
// działającym serwerze co 1 s (tylko przy widocznej karcie). Właściciel 30.11: „jak działa serwer, pokazywał się
// ten reactor u nas na czacie z boku”.
const ReaktorDane = { GIB: 2 ** 30, SWIEZE_MS: 5000, CO_MS: 1000, CO_OFF_MS: 15000 };

function useReaktor() {
  const [d, setD] = useState(null);
  const ost = useRef(0);
  useEffect(() => {
    let zyje = true, t = null;
    const krok = async () => {
      let nast = ost.current ? ReaktorDane.CO_MS : ReaktorDane.CO_OFF_MS;
      if (document.visibilityState === "visible" && api.reaktor) {
        try {
          const x = await api.reaktor();
          if (!zyje) return;
          if (x && x.ok) { ost.current = Date.now(); setD(x); nast = ReaktorDane.CO_MS; }
          else if (Date.now() - ost.current > ReaktorDane.SWIEZE_MS) { ost.current = 0; setD(null); nast = ReaktorDane.CO_OFF_MS; }
        } catch (_) {
          if (zyje && Date.now() - ost.current > ReaktorDane.SWIEZE_MS) { ost.current = 0; setD(null); }
        }
      } else if (ost.current) nast = 3000;
      if (zyje) t = setTimeout(krok, nast);
    };
    krok();
    return () => { zyje = false; clearTimeout(t); };
  }, []);
  return d;
}

const rLiczba = (v, n = 0) => (v == null || !isFinite(v) ? "–" : Number(v).toFixed(n));
const rGib = (b) => (b == null ? "–" : (b / ReaktorDane.GIB).toFixed(1));
const rTempo = (b) => (b == null ? "–" : b >= 1e9 ? `${(b / 1e9).toFixed(1)} GB/s` : b >= 1e6 ? `${(b / 1e6).toFixed(1)} MB/s`
  : b >= 1e3 ? `${(b / 1e3).toFixed(0)} kB/s` : `${Math.round(b)} B/s`);
const rCzas = (s) => (s >= 86400 ? `${Math.floor(s / 86400)} d ${Math.floor((s % 86400) / 3600)} h`
  : s >= 3600 ? `${Math.floor(s / 3600)} h ${Math.floor((s % 3600) / 60)} min` : `${Math.floor(s / 60)} min`);
// skala ciepła monitora: cyjan → fiolet → róż → pomarańcz → czerwień
const R_SKALA = [[0, 210, 255], [125, 115, 255], [255, 60, 190], [255, 150, 40], [255, 60, 60]];
function rCieplo(x) {
  x = Math.max(0, Math.min(1, x || 0));
  const p = x * (R_SKALA.length - 1), i = Math.min(R_SKALA.length - 2, Math.floor(p)), t = p - i;
  return `rgb(${R_SKALA[i].map((a, k) => Math.round(a + (R_SKALA[i + 1][k] - a) * t)).join(",")})`;
}
const rTemp = (t) => rCieplo(((t || 0) - 30) / 65);

let rWykresId = 0;
function RWykres({ v, max, kolor, wys = 30 }) {
  const id = useMemo(() => `rw${++rWykresId}`, []);
  const pkt = (v || []).map((y) => (y == null ? 0 : y));
  if (pkt.length < 2) return html`<svg class="r-wyk" viewBox=${`0 0 100 ${wys}`} preserveAspectRatio="none" aria-hidden="true"></svg>`;
  const m = max || Math.max(1e-9, ...pkt), n = pkt.length;
  const xy = pkt.map((y, i) => `${((i / (n - 1)) * 100).toFixed(2)},${(wys - Math.min(1, y / m) * (wys - 2) - 1).toFixed(2)}`);
  return html`<svg class="r-wyk" viewBox=${`0 0 100 ${wys}`} preserveAspectRatio="none" aria-hidden="true">
    <defs><linearGradient id=${id} x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color=${kolor} stop-opacity=".55"/>
      <stop offset="1" stop-color=${kolor} stop-opacity="0"/></linearGradient></defs>
    <polygon points=${`0,${wys} ${xy.join(" ")} 100,${wys}`} fill=${`url(#${id})`}/>
    <polyline points=${xy.join(" ")} fill="none" stroke=${kolor} stroke-width="1.4" vector-effect="non-scaling-stroke"/></svg>`;
}

function RPasek({ x, kolor }) {
  const w = Math.max(0, Math.min(100, (x || 0) * 100));
  return html`<div class="r-pas"><i style=${{ width: `${w}%`, background: kolor }}></i></div>`;
}

function RWiersz({ k, v, x, kolor }) {
  return html`<div class="r-wiersz"><span class="r-k">${k}</span><span class="r-v">${v}</span>
    ${x != null && html`<${RPasek} x=${x} kolor=${kolor}/>`}</div>`;
}

function RKarta({ tytul, znak, kolor, children, prawa }) {
  return html`<section class="r-karta" style=${{ "--r-kol": kolor }}>
    <h3><span class="r-znak" aria-hidden="true">${znak}</span>${tytul}${prawa && html`<span class="r-prawa">${prawa}</span>`}</h3>
    ${children}</section>`;
}

// rdzeń: pierścień obciążenia GPU (łuk), obrót tym szybszy, im większe obciążenie, kolor z temperatury złącza;
// w środku t/s dekodu w trakcie generowania, prefill t/s w trakcie promptu, poza tym obciążenie GPU
function RRdzen({ g, llm }) {
  const busy = g.busy || 0, kol = rTemp(g.t_junc), obw = 2 * Math.PI * 46;
  const okres = busy > 2 ? Math.max(0.7, 9 - (busy / 100) * 8.3) : 0;
  const faza = llm.phase || "idle";
  const [liczba, opis] = faza === "decode" && llm.tok ? [rLiczba(llm.tok), L("t/s dekod", "t/s decode")]
    : faza === "prefill" && llm.pp ? [rLiczba(llm.pp), L("t/s prefill", "t/s prefill")] : [`${busy}%`, "GPU"];
  return html`<div class="r-rdzen" style=${{ "--r-kol": kol }}>
    <svg viewBox="0 0 120 120" aria-hidden="true">
      <circle cx="60" cy="60" r="52" class="r-orb" style=${{ animationDuration: okres ? `${okres}s` : "0s", animationPlayState: okres ? "running" : "paused" }}/>
      <circle cx="60" cy="60" r="46" class="r-tor"/>
      <circle cx="60" cy="60" r="46" class="r-luk" stroke-dasharray=${`${(busy / 100) * obw} ${obw}`} transform="rotate(-90 60 60)"/>
    </svg>
    <div class="r-srodek"><b>${liczba}</b><small>${opis}</small></div>
    <span class=${cx("r-faza", `is-${faza}`)}>${faza === "decode" ? "DECODE" : faza === "prefill" ? "PREFILL" : "IDLE"}</span>
  </div>`;
}

function ReaktorBok() {
  const d = useReaktor();
  const [zwiniety, setZw] = useState(() => { try { return localStorage.getItem("j-reaktor-zwiniety") === "1"; } catch (_) { return false; } });
  const zmien = () => setZw((z) => { try { localStorage.setItem("j-reaktor-zwiniety", z ? "0" : "1"); } catch (_) { /* tryb prywatny */ } return !z; });
  if (!d) return null;
  const g = d.gpu || {}, c = d.cpu || {}, io = d.io || {}, llm = d.llm || {}, h = d.h || {};
  if (zwiniety) {
    return html`<aside class="j-reaktor is-zwiniety" aria-label="REACTOR">
      <button type="button" class="r-rozwin" onClick=${zmien} title=${L("Rozwiń REACTOR", "Expand REACTOR")}>
        <span class="r-pion">REACTOR</span><b style=${{ color: rTemp(g.t_junc) }}>${rLiczba(g.t_junc)}°</b><b>${g.busy || 0}%</b>
        ${llm.tok > 0 && html`<b class="r-tok">${rLiczba(llm.tok)}</b>`}</button></aside>`;
  }
  const model = ((llm.swap && llm.swap[0] && (llm.swap[0].name || llm.swap[0].id)) || llm.model || "").replace(/\s*\(Local AI, XTX\)$/, "");
  const vram = g.vram_total ? g.vram_used / g.vram_total : 0;
  const ram = c.mem_total ? c.mem_used / c.mem_total : 0;
  return html`<aside class="j-reaktor" aria-label="REACTOR">
    <header class="r-gora"><span class="r-zyje" aria-hidden="true"></span><b>REACTOR</b>
      <span class="r-host">${d.host} · up ${rCzas(c.uptime || 0)}</span>
      <button type="button" class="r-zwin" onClick=${zmien} title=${L("Zwiń", "Collapse")} aria-label=${L("Zwiń", "Collapse")}>›</button></header>
    <${RRdzen} g=${g} llm=${llm}/>
    <${RKarta} tytul="LLM" znak="◉" kolor="#96ff3c" prawa=${llm.tok_peak ? `${L("szczyt", "peak")} ${rLiczba(llm.tok_peak)} t/s` : null}>
      <p class="r-model" title=${model}>${model || L("brak modelu na karcie", "no model loaded")}</p>
      ${llm.phase === "prefill" && llm.prefill_progress != null && html`<${RWiersz} k="prompt"
        v=${`${rLiczba(llm.prefill_n)} tok · ${rLiczba(llm.prefill_progress * 100)}%${llm.eta != null ? ` · ${rLiczba(llm.eta)} s` : ""}`}
        x=${llm.prefill_progress} kolor="#00c8ff"/>`}
      ${llm.phase === "decode" && llm.n_gen != null && html`<${RWiersz} k="gen" v=${`${rLiczba(llm.n_gen)} tok`}/>`}
      ${llm.last_prompt != null && html`<${RWiersz} k=${L("ost. prompt", "last prompt")} v=${`${rLiczba(llm.last_prompt)} t/s · ${rLiczba(llm.last_prompt_n)} tok`}/>`}
      <${RWykres} v=${h.tok} kolor="#96ff3c"/>
    </${RKarta}>
    <${RKarta} tytul=${g.name || "GPU"} znak="▣" kolor="#ff3cbe" prawa=${g.gfx}>
      <div class="r-duze">
        <span><b>${g.busy == null ? "–" : g.busy}</b><small>% GPU</small></span>
        <span><b style=${{ color: rTemp(g.t_junc) }}>${rLiczba(g.t_junc)}</b><small>°C junction</small></span>
        <span><b>${rLiczba(g.power)}</b><small>W / ${rLiczba(g.cap)}</small></span>
      </div>
      <${RWykres} v=${h.gpu} max=${100} kolor="#ff3cbe"/>
      <${RWiersz} k="VRAM" v=${`${rGib(g.vram_used)} / ${rGib(g.vram_total)} GiB`} x=${vram} kolor=${rCieplo(vram)}/>
      <${RWiersz} k=${L("moc", "power")} v=${`${rLiczba(g.power)} W`} x=${g.cap ? g.power / g.cap : 0} kolor=${rCieplo(g.cap ? g.power / g.cap : 0)}/>
      <${RWiersz} k=${L("pamięć", "mem bus")} v=${`${g.mbusy == null ? "–" : g.mbusy}%`} x=${(g.mbusy || 0) / 100} kolor="#ff9628"/>
      <${RWiersz} k=${L("wentylator", "fan")} v=${`${rLiczba(g.fan)} rpm`} x=${g.fan_max ? (g.fan || 0) / g.fan_max : 0} kolor="#7d73ff"/>
      <div class="r-male">
        <span>edge <b style=${{ color: rTemp(g.t_edge) }}>${rLiczba(g.t_edge)}°</b></span>
        <span>mem <b style=${{ color: rTemp(g.t_mem) }}>${rLiczba(g.t_mem)}°</b></span>
        <span>sclk <b>${rLiczba(g.sclk)}</b></span><span>mclk <b>${rLiczba(g.mclk)}</b></span>
      </div>
      <${RWykres} v=${h.tj} max=${100} kolor=${rTemp(g.t_junc)} wys=${18}/>
      ${(d.gpu_procs || []).length > 0 && html`<ul class="r-proc">${d.gpu_procs.slice(0, 4).map(([v, pid, comm]) =>
        html`<li key=${pid}><span>${comm}</span><b>${rGib(v)} GiB</b></li>`)}</ul>`}
    </${RKarta}>
    <${RKarta} tytul="CPU" znak="◈" kolor="#00d2ff" prawa=${`${rLiczba(c.temp)}°C`}>
      <div class="r-watki" aria-hidden="true">${(c.threads || []).map((x, i) =>
        html`<i key=${i} style=${{ height: `${Math.max(4, x || 0)}%`, background: rCieplo((x || 0) / 100) }}></i>`)}</div>
      <${RWiersz} k="CPU" v=${`${rLiczba(c.total)}% · ${rLiczba(c.freq)} MHz`} x=${(c.total || 0) / 100} kolor="#00d2ff"/>
      <${RWiersz} k="RAM" v=${`${rGib(c.mem_used)} / ${rGib(c.mem_total)} GiB`} x=${ram} kolor=${rCieplo(ram)}/>
      <${RWiersz} k="load" v=${(c.load || []).map((x) => rLiczba(x, 2)).join(" ")}/>
    </${RKarta}>
    <${RKarta} tytul="I/O" znak="↕" kolor="#ffb400">
      <div class="r-male r-io"><span>disk ↓ <b>${rTempo(io.rd)}</b></span><span>disk ↑ <b>${rTempo(io.wr)}</b></span>
        <span>net ↓ <b>${rTempo(io.rx)}</b></span><span>net ↑ <b>${rTempo(io.tx)}</b></span></div>
    </${RKarta}>
  </aside>`;
}

Zasoby.daj({ ReaktorBok });
