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
// ton liczby jak w panelu: zwykły tekst, ostrzeżenie (bursztyn), alarm (czerwień pracy)
const rTon = (v, uwaga, alarm) => (v == null ? "" : v >= alarm ? "is-alarm" : v >= uwaga ? "is-uwaga" : "");

let rWykresId = 0;
function RWykres({ v, max }) {
  const id = useMemo(() => `rw${++rWykresId}`, []);
  const pkt = (v || []).map((y) => (y == null ? 0 : y)), wys = 20;
  if (pkt.length < 2) return html`<svg class="r-wyk" viewBox=${`0 0 100 ${wys}`} preserveAspectRatio="none" aria-hidden="true"></svg>`;
  const m = max || Math.max(1e-9, ...pkt), n = pkt.length;
  const xy = pkt.map((y, i) => `${((i / (n - 1)) * 100).toFixed(2)},${(wys - Math.min(1, y / m) * (wys - 1)).toFixed(2)}`);
  return html`<svg class="r-wyk" viewBox=${`0 0 100 ${wys}`} preserveAspectRatio="none" aria-hidden="true">
    <defs><linearGradient id=${id} x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="currentColor" stop-opacity=".22"/>
      <stop offset="1" stop-color="currentColor" stop-opacity="0"/></linearGradient></defs>
    <polygon points=${`0,${wys} ${xy.join(" ")} 100,${wys}`} fill=${`url(#${id})`}/>
    <polyline points=${xy.join(" ")} fill="none" stroke="currentColor" stroke-width="1" vector-effect="non-scaling-stroke"/></svg>`;
}

// pasek z 24 segmentów jak licznik kontekstu w stopce kompozytora
function RSeg({ x, ton }) {
  const n = Math.round(Math.max(0, Math.min(1, x || 0)) * 24);
  return html`<div class=${cx("r-seg", ton)} aria-hidden="true">${Array.from({ length: 24 }, (_, i) => html`<i key=${i} class=${i < n ? "is-on" : ""}></i>`)}</div>`;
}

function RWiersz({ k, v, x, ton }) {
  return html`<div class="r-wiersz"><span class="r-k">${k}</span><span class=${cx("r-v", ton)}>${v}</span>
    ${x != null && html`<${RSeg} x=${x} ton=${ton}/>`}</div>`;
}

function RSekcja({ tytul, prawa, children }) {
  return html`<section class="r-sek"><h3><span>${tytul}</span>${prawa && html`<small>${prawa}</small>`}</h3>${children}</section>`;
}

function ReaktorBok() {
  const d = useReaktor();
  const [zwiniety, setZw] = useState(() => { try { return localStorage.getItem("j-reaktor-zwiniety") === "1"; } catch (_) { return false; } });
  const zmien = () => setZw((z) => { try { localStorage.setItem("j-reaktor-zwiniety", z ? "0" : "1"); } catch (_) { /* tryb prywatny */ } return !z; });
  if (!d) return null;
  const g = d.gpu || {}, c = d.cpu || {}, io = d.io || {}, llm = d.llm || {}, h = d.h || {};
  const faza = llm.phase || "idle";
  if (zwiniety) {
    return html`<aside class="j-reaktor is-zwiniety" aria-label="REACTOR">
      <button type="button" class="r-rozwin" onClick=${zmien} title=${L("Rozwiń REACTOR", "Expand REACTOR")}>
        <span class="r-pion">REACTOR</span><b class=${rTon(g.t_junc, 80, 95)}>${rLiczba(g.t_junc)}°</b><b>${g.busy || 0}%</b>
        ${llm.tok > 0 && html`<b>${rLiczba(llm.tok)}</b>`}</button></aside>`;
  }
  const model = ((llm.swap && llm.swap[0] && (llm.swap[0].name || llm.swap[0].id)) || llm.model || "").replace(/\s*\(Local AI, XTX\)$/, "");
  const vram = g.vram_total ? g.vram_used / g.vram_total : 0, ram = c.mem_total ? c.mem_used / c.mem_total : 0;
  const moc = g.cap ? (g.power || 0) / g.cap : 0;
  const [duza, jednostka] = faza === "decode" && llm.tok ? [rLiczba(llm.tok), "t/s"] : faza === "prefill" && llm.pp ? [rLiczba(llm.pp), "t/s prefill"]
    : [rLiczba(llm.tok_peak || 0), L("t/s szczyt", "t/s peak")];
  return html`<aside class="j-reaktor" aria-label="REACTOR">
    <header class="r-gora"><b>REACTOR</b><span class="r-host">${d.host} · up ${rCzas(c.uptime || 0)}</span>
      <button type="button" class="r-zwin" onClick=${zmien} title=${L("Zwiń", "Collapse")} aria-label=${L("Zwiń", "Collapse")}>›</button></header>
    <section class="r-sek r-llm">
      <h3><span class=${cx("r-faza", `is-${faza}`)}><i aria-hidden="true"></i>${faza === "decode" ? "DECODE" : faza === "prefill" ? "PREFILL" : "IDLE"}</span>
        <small title=${model}>${model || L("brak modelu", "no model")}</small></h3>
      <div class="r-duza"><b>${duza}</b><span>${jednostka}</span></div>
      ${faza === "prefill" && llm.prefill_progress != null ? html`<${RWiersz} k="prompt"
        v=${`${rLiczba(llm.prefill_n)} tok · ${rLiczba(llm.prefill_progress * 100)}%${llm.eta != null ? ` · ${rLiczba(llm.eta)} s` : ""}`} x=${llm.prefill_progress}/>`
        : html`<${RWiersz} k=${L("ost. prompt", "last prompt")} v=${llm.last_prompt != null ? `${rLiczba(llm.last_prompt)} t/s · ${rLiczba(llm.last_prompt_n)} tok` : "–"}/>`}
      <${RWykres} v=${h.tok}/>
    </section>
    <${RSekcja} tytul=${g.name || "GPU"} prawa=${[g.gfx, g.link].filter(Boolean).join(" · ")}>
      <div class="r-trzy">
        <span><b>${g.busy == null ? "–" : g.busy}<small>%</small></b><em>GPU</em></span>
        <span><b class=${rTon(g.t_junc, 80, 95)}>${rLiczba(g.t_junc)}<small>°C</small></b><em>junction</em></span>
        <span><b>${rLiczba(g.power)}<small>W</small></b><em>/ ${rLiczba(g.cap)} W</em></span>
      </div>
      <${RWykres} v=${h.gpu} max=${100}/>
      <${RWiersz} k="VRAM" v=${`${rGib(g.vram_used)} / ${rGib(g.vram_total)} GiB`} x=${vram} ton=${rTon(vram, 0.97, 0.995)}/>
      <${RWiersz} k=${L("moc", "power")} v=${`${rLiczba(moc * 100)}%`} x=${moc} ton=${rTon(moc, 0.9, 0.98)}/>
      <${RWiersz} k=${L("szyna pamięci", "mem bus")} v=${`${g.mbusy == null ? "–" : g.mbusy}%`} x=${(g.mbusy || 0) / 100}/>
      <div class="r-male">
        <span>edge <b class=${rTon(g.t_edge, 75, 90)}>${rLiczba(g.t_edge)}°</b></span><span>mem <b class=${rTon(g.t_mem, 90, 100)}>${rLiczba(g.t_mem)}°</b></span>
        <span>${L("went.", "fan")} <b>${rLiczba(g.fan)}</b></span>
        <span>sclk <b>${rLiczba(g.sclk)}</b></span><span>mclk <b>${rLiczba(g.mclk)}</b></span>
        <span>${(d.gpu_procs || [])[0] ? html`${d.gpu_procs[0][2]} <b>${rGib(d.gpu_procs[0][0])}G</b>` : ""}</span>
      </div>
    </${RSekcja}>
    <${RSekcja} tytul="CPU" prawa=${`${rLiczba(c.temp)}°C · ${rLiczba(c.freq)} MHz`}>
      <div class="r-watki" aria-hidden="true">${(c.threads || []).map((x, i) => html`<i key=${i} style=${{ height: `${Math.max(3, x || 0)}%` }}></i>`)}</div>
      <${RWiersz} k="CPU" v=${`${rLiczba(c.total)}% · load ${(c.load || []).slice(0, 1).map((x) => rLiczba(x, 2)).join("")}`} x=${(c.total || 0) / 100}/>
      <${RWiersz} k="RAM" v=${`${rGib(c.mem_used)} / ${rGib(c.mem_total)} GiB`} x=${ram} ton=${rTon(ram, 0.9, 0.97)}/>
    </${RSekcja}>
    <${RSekcja} tytul="I/O">
      <div class="r-male r-io"><span>disk ↓ <b>${rTempo(io.rd)}</b></span><span>disk ↑ <b>${rTempo(io.wr)}</b></span>
        <span>net ↓ <b>${rTempo(io.rx)}</b></span><span>net ↑ <b>${rTempo(io.tx)}</b></span></div>
    </${RSekcja}>
  </aside>`;
}

Zasoby.daj({ ReaktorBok });
