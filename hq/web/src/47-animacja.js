// Animacja HTML Wideografa w edytorze filmu („Edytuj ujęcie”, 47-ujecie.js): pola parametrów z parametry.json,
// krzywe i kadr strony. Strona działa na serwerze podglądu :9120 w piaskownicy (inne pochodzenie), więc rozmawiamy
// z nią przez postMessage: mostek /_jarvo/most.js wstrzykuje serwer tylko w tym trybie (hq/plugin/animacja.py).

const AN_EASE = [["łagodne wyjście", "ease out", [0.16, 1, 0.3, 1]], ["wejście i wyjście", "in-out", [0.65, 0, 0.35, 1]],
  ["sprężyste", "springy", [0.34, 1.56, 0.64, 1]], ["liniowe", "linear", [0, 0, 1, 1]]];

function anValuesOf(pola) { return Object.fromEntries((pola || []).map((p) => [p.klucz, p.wartosc])); }
function anSame(a, b) { return JSON.stringify(a) === JSON.stringify(b); }
function anShow(v) { return Array.isArray(v) ? `[${v.join(", ")}]` : typeof v === "boolean" ? (v ? "tak" : "nie") : String(v); }

// Edytor krzywej cubic-bezier: dwa uchwyty do przeciągania (x 0–1, y −0,5–1,5 w polu), gotowe krzywe obok.
function AnCurve({ value, onChange }) {
  const ref = useRef(null);
  const S = 150, pad = 10, y0 = -0.5, y1 = 1.5;
  const X = (x) => pad + x * (S - 2 * pad), Y = (y) => pad + (1 - (y - y0) / (y1 - y0)) * (S - 2 * pad);
  const v = value || [0.16, 1, 0.3, 1];
  const drag = (k) => (e) => {
    e.preventDefault();
    const box = ref.current.getBoundingClientRect();
    const move = (ev) => {
      const x = Math.min(1, Math.max(0, ((ev.clientX - box.left) / box.width * S - pad) / (S - 2 * pad)));
      const y = Math.min(y1, Math.max(y0, y1 - ((ev.clientY - box.top) / box.height * S - pad) / (S - 2 * pad) * (y1 - y0)));
      const n = v.slice(); n[k] = Math.round(x * 100) / 100; n[k + 1] = Math.round(y * 100) / 100; onChange(n, true);
    };
    const up = () => { window.removeEventListener("pointermove", move); window.removeEventListener("pointerup", up); onChange(null, false); };
    window.addEventListener("pointermove", move); window.addEventListener("pointerup", up);
  };
  return html`<div class="thq-an-curve">
    <svg ref=${ref} viewBox=${`0 0 ${S} ${S}`} width=${S} height=${S} role="img" aria-label=${`cubic-bezier(${v.join(", ")})`}>
      <rect x=${pad} y=${Y(1)} width=${S - 2 * pad} height=${Y(0) - Y(1)} class="thq-an-curve-box"/>
      <line x1=${X(0)} y1=${Y(0)} x2=${X(v[0])} y2=${Y(v[1])} class="thq-an-curve-arm"/>
      <line x1=${X(1)} y1=${Y(1)} x2=${X(v[2])} y2=${Y(v[3])} class="thq-an-curve-arm"/>
      <path d=${`M${X(0)},${Y(0)} C${X(v[0])},${Y(v[1])} ${X(v[2])},${Y(v[3])} ${X(1)},${Y(1)}`} class="thq-an-curve-line"/>
      <circle cx=${X(v[0])} cy=${Y(v[1])} r="7" class="thq-an-curve-h" onPointerDown=${drag(0)}/>
      <circle cx=${X(v[2])} cy=${Y(v[3])} r="7" class="thq-an-curve-h" onPointerDown=${drag(2)}/>
    </svg>
    <div class="thq-an-curve-pre">${AN_EASE.map(([pl, en, c]) => html`<button type="button" key=${pl} class=${cx("thq-ed-btn", anSame(c, v) && "is-on")}
      onClick=${() => { onChange(c, true); onChange(null, false); }}>${L(pl, en)}</button>`)}</div>
  </div>`;
}

function AnField({ p, value, saved, onChange }) {
  const changed = !anSame(value, saved);
  const set = (v) => onChange(p.klucz, v);
  let control;
  if (p.typ === "liczba") {
    control = html`<span class="thq-an-row"><input type="range" min=${p.min} max=${p.max} step=${p.krok} value=${value}
      onInput=${(e) => set(+e.target.value)} aria-label=${p.etykieta}/><output>${+(+value).toFixed(3)}</output></span>`;
  } else if (p.typ === "kolor") {
    control = html`<span class="thq-an-row"><input type="color" value=${value} onInput=${(e) => set(e.target.value.toUpperCase())} aria-label=${p.etykieta}/>
      <code>${value}</code></span>`;
  } else if (p.typ === "tekst") {
    control = html`<textarea rows="2" value=${value} maxlength="400" onInput=${(e) => set(e.target.value)} aria-label=${p.etykieta}></textarea>`;
  } else if (p.typ === "przelacznik") {
    control = html`<label class="thq-an-row"><input type="checkbox" checked=${!!value} onChange=${(e) => set(e.target.checked)}/> ${value ? L("tak", "on") : L("nie", "off")}</label>`;
  } else if (p.typ === "wybor") {
    control = html`<select value=${value} onChange=${(e) => set(e.target.value)} aria-label=${p.etykieta}>${p.opcje.map((o) => html`<option key=${o} value=${o}>${o}</option>`)}</select>`;
  } else {
    control = html`<${AnCurve} value=${value} onChange=${(v, live) => v && set(v)}/>`;
  }
  return html`<div class=${cx("thq-an-field", changed && "is-changed")}>
    <div class="thq-an-label"><span>${p.etykieta}</span>${changed && html`<button type="button" class="thq-an-undo" onClick=${() => set(saved)}
      title=${L(`Przywróć: ${anShow(saved)}`, `Restore: ${anShow(saved)}`)} aria-label=${L("Przywróć", "Restore")}>${ED_ICON.reset}</button>`}</div>
    ${p.opis && html`<p class="thq-ed-note">${p.opis}</p>`}${control}</div>`;
}

// Rozmowa z animacją w ramce przez mostek /_jarvo/most.js: jedna klatka naraz; gdy strona rysuje, czekamy i wysyłamy
// tylko najnowszy czas (z parametrami, gdy się zmieniły).
// onReady({W, H, DUR, parametry}) po wczytaniu strony; start = pierwsza chwila osi strony.
function useAnimMost(frameRef, valsRef, start, onReady) {
  const [ready, setReady] = useState(null);       // {W, H, DUR, parametry} z mostka strony
  const [pageErr, setPageErr] = useState(null);
  const [t, setT] = useState(start || 0);
  const tRef = useRef(start || 0), seek = useRef({ busy: false, next: null, id: 0 }), gotowe = useRef(onReady);
  gotowe.current = onReady;
  const post = (m) => { const w = frameRef.current && frameRef.current.contentWindow; if (w) w.postMessage({ jarvo: "hq", ...m }, "*"); };
  function seekTo(x, withParams) {
    tRef.current = x; setT(x);
    const S = seek.current;
    if (S.busy) { S.next = { t: x, p: withParams || (S.next && S.next.p) }; return; }
    S.busy = true; S.id += 1;
    post(withParams ? { typ: "params", t: x, id: S.id, wartosci: valsRef.current } : { typ: "seek", t: x, id: S.id });
  }
  useEffect(() => {
    const onMsg = (e) => {
      if (!frameRef.current || e.source !== frameRef.current.contentWindow) return;
      const d = e.data || {};
      if (d.jarvo !== "anim") return;
      const S = seek.current;
      if (d.typ === "gotowe") {
        const r = { W: +d.W || 1920, H: +d.H || 1080, DUR: +d.DUR || null, parametry: !!d.parametry };
        setReady(r);
        if (gotowe.current) gotowe.current(r);
        S.busy = false; S.next = null;
        seekTo(tRef.current, true);
      } else if (d.typ === "klatka" || d.typ === "blad") {
        if (d.typ === "blad") setPageErr(String(d.tekst || "").slice(0, 300));
        S.busy = false;
        if (S.next) { const n = S.next; S.next = null; seekTo(n.t, n.p); }
      }
    };
    window.addEventListener("message", onMsg);
    return () => window.removeEventListener("message", onMsg);
  }, []);
  return { ready, pageErr, t, tRef, seekTo };
}

// Kadr strony w skali pola (iframe w pełnym rozmiarze kadru, pomniejszony transformacją)
function AnKadr({ src, ready, frameRef, title }) {
  const boxRef = useRef(null);
  const [box, setBox] = useState({ w: 0, h: 0 });
  useEffect(() => {
    const el = boxRef.current;
    if (!el || typeof ResizeObserver === "undefined") return undefined;
    const ro = new ResizeObserver(() => setBox({ w: el.clientWidth, h: el.clientHeight }));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
  const W = (ready && ready.W) || 1920, H = (ready && ready.H) || 1080;
  const k = box.w && box.h ? Math.min(box.w / W, box.h / H) : 0.3;
  return html`<div class="thq-an-stage" ref=${boxRef}>
    <div class="thq-an-frame" style=${{ width: `${W * k}px`, height: `${H * k}px` }}>
      <iframe ref=${frameRef} src=${src} title=${title} sandbox="allow-scripts"
        style=${{ width: `${W}px`, height: `${H}px`, transform: `scale(${k})` }}></iframe>
    </div>
    ${!ready && html`<p class="thq-an-wait"><span class="thq-ed-spin is-small"></span> ${L("Wczytuję animację…", "Loading the animation…")}</p>`}
  </div>`;
}
