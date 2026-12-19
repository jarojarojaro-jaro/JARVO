// Okno podglądu na żywo (pakiet na żądanie „podglad”, docs/HQ.md „Podgląd na żywo”): jeden WebSocket
// /podglad/ws (hq/plugin/podglad_zywo.py) z tokenem sesji panelu, obraz telefonu w H.264 dekodowany przez WebCodecs
// (VideoDecoder z optimizeForLatency, rysowanie na canvas zaraz po dekodzie), JPEG Komputera, pulpitu i zrzutów
// telefonu przez createImageBitmap. Na komputerze (≥ 900 px) panel po prawej stronie rozmowy z dziennikiem działań
// agenta pod obrazem, na telefonie pływający podgląd w rogu (przeciąganie palcem, stuknięcie = pełny ekran, zrzucenie
// w dół = zamknij). Stany zawsze słowami, nigdy czarny ekran; znak NA ŻYWO bez liczby ms (24.11 właściciel: liczba
// myliła); krótki okrąg w miejscu stuknięcia agenta; zakładki urządzeń z kropką przy tym, na którym agent pracuje,
// i „Za agentem”. „Przejmij” daje właścicielowi klik, kółko i klawiaturę w Komputerze; schowana karta panelu nie
// patrzy (serwer gasi strumień, zero kosztu).

// SPS z konfiguracji H.264 (Annex B): pierwsza jednostka NAL typu 7, bez kodu startu
function spsZKonfiguracji(b) {
  for (let i = 0; i + 3 < b.length; i++) {
    if (b[i] === 0 && b[i + 1] === 0 && b[i + 2] === 1) {
      if ((b[i + 3] & 0x1f) === 7) return b.subarray(i + 3);
      i += 2;
    }
  }
  return null;
}
// kodek WebCodecs z SPS: avc1.<profil><ograniczenia><poziom> w hex
const kodekAvc = (sps) => `avc1.${[sps[1], sps[2], sps[3]].map((x) => x.toString(16).padStart(2, "0")).join("")}`;

// punkt agenta (piksele ekranu telefonu albo CSS strony Komputera) jako ułamek obrazu; telefon po obrocie: wymiary
// ekranu zamienione, gdy obraz jest poziomy, a ekran opisany pionowo
function punktNaObrazie(punkt, ekran, obraz) {
  if (!punkt || !ekran || !ekran.szer || !ekran.wys || !obraz || !obraz.w || !obraz.h) return null;
  let { szer, wys } = ekran;
  if ((obraz.w > obraz.h) !== (szer > wys)) [szer, wys] = [wys, szer];
  const x = punkt.x / szer, y = punkt.y / wys;
  return x >= 0 && x <= 1 && y >= 0 && y <= 1 ? { x, y } : null;
}

// kadr obrazu wpisany w pole (contain, także w górę) z ramką `ramka` px wokół; całe piksele; null bez pola
const RAMKA_TELEFONU = 5;
function kadrObrazu(pole, obraz, ramka) {
  if (!pole || !obraz || !obraz.w || !obraz.h || pole.w <= 2 * ramka || pole.h <= 2 * ramka) return null;
  const skala = Math.min((pole.w - 2 * ramka) / obraz.w, (pole.h - 2 * ramka) / obraz.h);
  return { w: Math.floor(obraz.w * skala) + 2 * ramka, h: Math.floor(obraz.h * skala) + 2 * ramka };
}

// który napis zamiast obrazu (albo null, gdy obraz jest i nic nie trzeba mówić)
function napisPodgladu(s, nazwa, koniecS) {
  if (s.bladObrazu) return typeof window !== "undefined" && !window.isSecureContext
    ? L("Obraz telefonu działa tylko w panelu z kłódką, pod adresem https.",
      "The phone view needs the panel over https.")
    : L("Ta przeglądarka nie pokaże obrazu telefonu. Otwórz panel w Chrome, Edge albo Safari 17.",
      "This browser cannot show the phone. Open the panel in Chrome, Edge or Safari 17.");
  if (s.polaczenie !== "otwarte") return L("Łączę…", "Connecting…");
  if (s.stan === "niedostepny") return s.opis || L("Podgląd tego urządzenia jest niedostępny.", "Live view of this device is unavailable.");
  if (s.stan === "poza_siecia") return s.u === "komputer" ? L("Komputer nie odpowiada, łączę ponownie", "The Computer does not answer, reconnecting")
    : s.u === "pulpit" ? L("Pulpit nie odpowiada, łączę ponownie", "The desktop does not answer, reconnecting")
    : L("Telefon poza siecią, łączę ponownie", "Phone offline, reconnecting");
  if (s.ekran && s.ekran.wlaczony === false) return L("Ekran wygaszony", "Screen is off");
  if (!s.klatka) return L(`Łączę z: ${nazwa}`, `Connecting to ${nazwa}`);
  if (koniecS != null) return L(`Skończył ${koniecS} s temu`, `Finished ${koniecS} s ago`);
  return null;
}

// pulpit: agent działa w obrazie 1280 px szerokości (narzędzie `pulpit`), klatka mówi o ekranie w pikselach
const ekranPulpitu = (o) => (o && o.szer && o.wys ? { szer: Math.min(1280, o.szer), wys: Math.round(o.wys * Math.min(1280, o.szer) / o.szer) } : null);

// „Przejmij”: punkt kliknięcia jako ułamek obrazu (0 do 1) albo null poza obrazem
function punktKlikniecia(r, x, y) {
  if (!r || !r.width || !r.height) return null;
  const fx = (x - r.left) / r.width, fy = (y - r.top) / r.height;
  return fx >= 0 && fx <= 1 && fy >= 0 && fy <= 1 ? { x: fx, y: fy } : null;
}
// klawisz właściciela → działanie sterownika (sterownik_cdp KLAWISZE): znak bez Ctrl, Alt i Cmd (także z AltGr, np. ą)
// to tekst, reszta klawisz z modyfikatorami; same modyfikatory nic nie wysyłają
const KLAWISZE_STEROWNIKA = { Enter: "enter", Tab: "tab", Escape: "escape", Backspace: "backspace", Delete: "delete",
  ArrowUp: "up", ArrowDown: "down", ArrowLeft: "left", ArrowRight: "right", Home: "home", End: "end",
  PageUp: "page_up", PageDown: "page_down", Insert: "insert" };
function zdarzenieKlawisza(e) {
  const altgr = !!(e.getModifierState && e.getModifierState("AltGraph"));
  const skrot = !altgr && (e.ctrlKey || e.altKey || e.metaKey);
  if (e.key && e.key.length === 1 && !skrot) return { typ: "tekst", tekst: e.key };
  const k = KLAWISZE_STEROWNIKA[e.key] || (/^F([1-9]|1[0-2])$/.test(e.key || "") ? e.key.toLowerCase()
    : e.key === " " ? "space" : e.key && e.key.length === 1 ? e.key.toLowerCase() : null);
  if (!k) return null;
  return { typ: "klawisz", klawisz: k, modyfikatory: [e.ctrlKey && "ctrl", e.altKey && "alt", e.metaKey && "cmd", e.shiftKey && "shift"].filter(Boolean) };
}

// Połączenie poza Reactem: WebSocket, dekoder i rysowanie; `zmien(stan)` daje Reactowi zmiany; ping co 10 s
// podtrzymuje połączenie, gdy obraz stoi (ekran wygaszony); schowana karta panelu wysyła „stop” (serwer gasi strumień
// bez widzów), widoczna znowu „patrz”
class PolaczeniePodgladu {
  constructor(canvas, zmien) {
    Object.assign(this, { canvas, zmien, u: undefined, proby: 0, koniec: false,
      dekoder: null, kodek: null, config: null, czekaKlucza: true, jpegZajety: false, jpegNastepny: null });
    this.widocznosc = () => {
      if (document.hidden) this.wyslij({ typ: "stop" });
      else if (this.u !== undefined) this.wyslij({ typ: "patrz", u: this.u });
    };
    document.addEventListener("visibilitychange", this.widocznosc);
    this.otworz();
  }
  otworz() {
    const proto = location.protocol === "https:" ? "wss" : "ws";
    const ws = this.ws = new WebSocket(`${proto}://${location.host}${basePath()}${API_ROOT}/podglad/ws?token=${encodeURIComponent(window.__HERMES_SESSION_TOKEN__ || "")}`);
    ws.binaryType = "arraybuffer";
    ws.onopen = () => {
      this.proby = 0;
      this.zmien({ polaczenie: "otwarte" });
      this.zegar = setInterval(() => this.wyslij({ typ: "ping", t: Date.now() }), 10000);
      if (this.u !== undefined && !document.hidden) this.wyslij({ typ: "patrz", u: this.u });
    };
    ws.onmessage = (e) => (typeof e.data === "string" ? this.tekst(JSON.parse(e.data)) : this.binarne(e.data));
    ws.onclose = () => {
      clearInterval(this.zegar);
      if (this.koniec) return;
      this.zmien({ polaczenie: "laczy" });
      this.ponow = setTimeout(() => this.otworz(), Math.min(5000, 500 * 2 ** this.proby++));
    };
  }
  wyslij(d) { if (this.ws && this.ws.readyState === 1) this.ws.send(JSON.stringify(d)); }
  patrz(u) {
    this.u = u;
    this.zamknijDekoder();
    this.config = null;
    const g = this.canvas && this.canvas.getContext("2d");
    if (g) g.clearRect(0, 0, this.canvas.width, this.canvas.height);
    this.zmien({ klatka: false, sesja: null, ekran: null, obrazOpis: null, stan: "laczy", opis: "" });
    if (!document.hidden) this.wyslij({ typ: "patrz", u });
  }
  tekst(d) {
    if (d.typ === "witaj") this.zmien({ telefony: d.telefony || [], komputerJest: !!d.komputer, pulpitJest: !!d.pulpit, agent: d.agent, przydzialy: d.przydzialy || {} });
    else if (d.typ === "agent") this.zmien({ agent: d.agent });
    else if (d.typ === "stan") this.zmien({ u: d.u, stan: d.stan, opis: d.opis || "" });
    else if (d.typ === "ekran") this.zmien({ ekran: { wlaczony: d.wlaczony, zablokowany: d.zablokowany, szer: d.szer, wys: d.wys } });
    else if (d.typ === "sesja") this.zmien({ u: d.u, sesja: { w: d.w, h: d.h } });
    else if (d.typ === "klatka") this.zmien({ obrazOpis: { u: d.u, szer: d.w_css, wys: d.h_css, tytul: d.tytul }, ...(d.przejete != null ? { przejete: !!d.przejete } : {}) });
    else if (d.typ === "ster") this.zmien({ ...(d.przejete != null ? { przejete: !!d.przejete } : {}), bladSteru: d.ok ? null : d.blad || L("Komputer nie przyjął działania.", "The Computer refused the action.") });
  }
  binarne(buf) {
    const v = new DataView(buf), typ = v.getUint8(0), pts = Number(v.getBigInt64(9));
    const dane = new Uint8Array(buf, 17);
    if (typ === 4) return this.jpeg(dane);
    if (typ === 1) {
      this.config = dane.slice();
      const sps = spsZKonfiguracji(this.config), kodek = sps && kodekAvc(sps);
      if (kodek && (kodek !== this.kodek || !this.dekoder || this.dekoder.state !== "configured")) this.nowyDekoder(kodek);
      this.czekaKlucza = true;
      return undefined;
    }
    const d = this.dekoder;
    if (!d || d.state !== "configured" || (typ === 3 && this.czekaKlucza)) return undefined;
    let dane2 = dane;
    if (typ === 2) {                                   // konfiguracja przed klatką kluczową (Annex B bez opisu)
      dane2 = new Uint8Array(this.config.length + dane.length);
      dane2.set(this.config);
      dane2.set(dane, this.config.length);
      this.czekaKlucza = false;
    } else if (d.decodeQueueSize > 30) {               // dekoder nie nadąża: do następnej klatki kluczowej
      this.czekaKlucza = true;
      return undefined;
    }
    d.decode(new EncodedVideoChunk({ type: typ === 2 ? "key" : "delta", timestamp: pts, data: dane2 }));
    return undefined;
  }
  nowyDekoder(kodek) {
    this.zamknijDekoder();
    if (typeof VideoDecoder === "undefined") { this.zmien({ bladObrazu: true }); return; }
    this.kodek = kodek;
    const d = this.dekoder = new VideoDecoder({
      output: (f) => { this.rysuj(f, f.displayWidth, f.displayHeight); f.close(); },
      // błąd dekodera: od nowa od serwera (sesja, konfiguracja i klatka kluczowa z pamięci strumienia)
      error: () => { if (this.dekoder === d) { this.dekoder = null; this.kodek = null; this.wyslij({ typ: "patrz", u: this.u }); } },
    });
    d.configure({ codec: kodek, optimizeForLatency: true });
  }
  zamknijDekoder() {
    const d = this.dekoder;
    this.dekoder = null;
    this.kodek = null;
    this.czekaKlucza = true;
    try { if (d && d.state !== "closed") d.close(); } catch (_) { /* już zamknięty */ }
  }
  jpeg(dane) {
    if (this.jpegZajety) { this.jpegNastepny = dane; return; }
    this.jpegZajety = true;
    createImageBitmap(new Blob([dane], { type: "image/jpeg" })).then((b) => { this.rysuj(b, b.width, b.height); b.close(); },
      () => {}).finally(() => {
      this.jpegZajety = false;
      const n = this.jpegNastepny;
      this.jpegNastepny = null;
      if (n) this.jpeg(n);
    });
  }
  rysuj(obraz, w, h) {
    const c = this.canvas;
    if (!c || this.koniec) return;
    if (c.width !== w || c.height !== h) { c.width = w; c.height = h; this.zmien({ obraz: { w, h } }); }
    c.getContext("2d").drawImage(obraz, 0, 0);
    if (!this.maKlatke) { this.maKlatke = true; this.zmien({ klatka: true }); }
  }
  zamknij() {
    this.koniec = true;
    clearTimeout(this.ponow);
    clearInterval(this.zegar);
    document.removeEventListener("visibilitychange", this.widocznosc);
    this.zamknijDekoder();
    try { this.ws.close(); } catch (_) { /* już zamknięte */ }
  }
}

const SZEROKI_PODGLAD = "(min-width: 900px)";
const SZER_KLUCZ = "jarvo.podglad.szer";
const szerPodgladu = (w) => Math.round(Math.max(320, Math.min(w, window.innerWidth * 0.7)));

function PodgladOkno({ stan, biezacy, wid }) {
  const szeroki = useMedia(SZEROKI_PODGLAD);
  const [szer, setSzer] = useState(() => szerPodgladu(Number(localStorage.getItem(SZER_KLUCZ)) || 460));
  const canvas = useRef(null), pol = useRef(null);
  const [s, setS] = useState({ polaczenie: "laczy", telefony: [], klatka: false });
  const [u, setU] = useState(stan.u || (biezacy && biezacy.u) || null);
  const [zaAgentem, setZaAgentem] = useState(true);
  const [pelny, setPelny] = useState(false);
  const [kregi, setKregi] = useState([]);
  const [koniecAt, setKoniecAt] = useState(null);
  const trwa = useSklep((x) => NaZywo.trwa(x.przebiegi, wid));
  const byl = useRef(trwa);
  useEffect(() => {
    const p = pol.current = new PolaczeniePodgladu(canvas.current, (z) => {
      if (z.klatka === false) p.maKlatke = false;
      setS((x) => ({ ...x, ...z }));
    });
    return () => p.zamknij();
  }, []);
  useEffect(() => { if (stan.u) { setU(stan.u); setZaAgentem(true); } }, [stan.od]);
  // urządzenie agenta: z kroku, a telefon bez argumentu phone: pliki .busy PhoneUse (serwer), przydział agenta
  const agentU = biezacy ? biezacy.u || s.agent || (s.przydzialy || {})[biezacy.agent] || null : null;
  useEffect(() => { if (zaAgentem && agentU && agentU !== u) setU(agentU); }, [zaAgentem, agentU]);
  useEffect(() => { if (pol.current) pol.current.patrz(u); }, [u]);
  const widac = s.u || u;
  // krąg w miejscu stuknięcia albo kliknięcia agenta (gdy krok ma współrzędne)
  useEffect(() => {
    if (!biezacy || !biezacy.punkt || (biezacy.u || agentU) !== widac) return undefined;
    const ekran = widac === "komputer" ? s.obrazOpis : widac === "pulpit" ? ekranPulpitu(s.obrazOpis) : s.ekran;
    const p = punktNaObrazie(biezacy.punkt, ekran, s.obraz);
    if (!p) return undefined;
    const k = { id: `${biezacy.krok.ts}`, ...p };
    setKregi((x) => [...x.slice(-3), k]);
    const t = setTimeout(() => setKregi((x) => x.filter((y) => y !== k)), 900);
    return () => clearTimeout(t);
  }, [biezacy && biezacy.krok]);
  // Krok wybiera ekran, ale dopiero koniec pracy w rozmowie uruchamia odliczanie.
  useEffect(() => {
    if (trwa) { byl.current = true; setKoniecAt(null); } else if (byl.current) setKoniecAt(Date.now() / 1000);
  }, [trwa]);
  const teraz = useTeraz(1000, koniecAt != null);
  const koniecS = !trwa && koniecAt != null ? Math.max(0, Math.floor(teraz - koniecAt)) : null;
  useEffect(() => { if (koniecS != null && koniecS >= 30) NaZywo.zamknij(); }, [koniecS]);
  // panel po prawej obok rozmowy (rozmowa robi mu miejsce), szerokość z uchwytu na lewej krawędzi
  React.useLayoutEffect(() => {
    const k = document.querySelector("[data-jarvo-korzen]");
    if (!k || !szeroki) return undefined;
    k.classList.add("is-podglad-bok");
    return () => k.classList.remove("is-podglad-bok");
  }, [szeroki]);
  React.useLayoutEffect(() => {
    const k = document.querySelector("[data-jarvo-korzen]");
    if (k) k.style.setProperty("--j-pz-szer", `${szer}px`);
  }, [szer]);
  const uchwyt = {
    onPointerDown: (e) => { e.preventDefault(); e.currentTarget.setPointerCapture(e.pointerId); e.currentTarget.dataset.ciagnie = "1"; },
    onPointerMove: (e) => { if (e.currentTarget.dataset.ciagnie) setSzer(szerPodgladu(window.innerWidth - e.clientX - 8)); },
    onPointerUp: (e) => { delete e.currentTarget.dataset.ciagnie; localStorage.setItem(SZER_KLUCZ, String(szerPodgladu(window.innerWidth - e.clientX - 8))); },
  };
  // telefon: przeciąganie po rogach, stuknięcie = pełny ekran, zrzucenie na dół = zamknij
  const [rog, setRog] = useState("dp");     // dół prawo; klasy rogów: gl, gp, dl, dp (25.11: „pd” bez klasy = okno pod ekranem)
  const [przes, setPrzes] = useState(null);
  const ruch = useRef(null);
  const dotyk = szeroki || pelny ? {} : {
    onPointerDown: (e) => { ruch.current = { x: e.clientX, y: e.clientY, t: Date.now() }; e.currentTarget.setPointerCapture(e.pointerId); },
    onPointerMove: (e) => { const r = ruch.current; if (r) setPrzes({ x: e.clientX - r.x, y: e.clientY - r.y }); },
    onPointerUp: (e) => {
      const r = ruch.current;
      ruch.current = null;
      setPrzes(null);
      if (!r) return;
      const dx = e.clientX - r.x, dy = e.clientY - r.y;
      if (Math.hypot(dx, dy) < 10 && Date.now() - r.t < 500) setPelny(true);
      else if (e.clientY > window.innerHeight - 48 && dy > 40) NaZywo.zamknij();
      else setRog(`${e.clientY < window.innerHeight / 2 ? "g" : "d"}${e.clientX < window.innerWidth / 2 ? "l" : "p"}`);
    },
    onPointerCancel: () => { ruch.current = null; setPrzes(null); },
  };
  const urzadzenia = [...(s.telefony || []).map((t) => t.id), ...(s.komputerJest ? ["komputer"] : []), ...(s.pulpitJest ? ["pulpit"] : [])];
  const nazwa = nazwaUrzadzenia(widac);
  const napis = napisPodgladu({ ...s, u: widac }, nazwa, koniecS);
  const naZywo = s.klatka && s.stan === "dziala" && !(s.ekran && s.ekran.wlaczony === false) && koniecS == null;
  const ruchAgenta = biezacy ? `${nazwaAgenta(biezacy.agent)}: ${czasownik(biezacy.krok)}${biezacy.krok.detail ? ` ${biezacy.krok.detail}` : ""}` : "";
  const tytulObrazu = s.obrazOpis && s.obrazOpis.u === widac && s.obrazOpis.tytul
    ? (widac === "pulpit" ? L(`pracuje: ${s.obrazOpis.tytul}`, `in use by ${s.obrazOpis.tytul}`) : s.obrazOpis.tytul) : "";
  const podpis = ruchAgenta || tytulObrazu;
  const pionowy = s.obraz ? s.obraz.h >= s.obraz.w : widac !== "komputer" && widac !== "pulpit";
  // kadr: obraz wpisany w wolne miejsce (także powiększony), ramka telefonu wokół; bez pasów pod i nad telefonem
  const ekranRef = useRef(null);
  const [pole, setPole] = useState(null);
  useEffect(() => {
    const el = ekranRef.current;
    if (!el || typeof ResizeObserver === "undefined") return undefined;
    const ro = new ResizeObserver(([e]) => setPole({ w: e.contentRect.width, h: e.contentRect.height }));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
  const kadr = kadrObrazu(pole, s.obraz || (pionowy ? { w: 9, h: 19.5 } : { w: 16, h: 10 }), pionowy ? RAMKA_TELEFONU : 0);
  const nrTelefonu = (id) => (s.telefony || []).findIndex((t) => t.id === id) + 1;
  // 29.11 właściciel: pod obrazem bez listy kroków agenta („słabo wygląda”); kroki są w rozmowie, tu sam ekran
  // „Przejmij” (Komputer): klik, prawy klik, kółko i klawiatura idą do karty, agent czeka do „Oddaj”
  const steruje = !!(s.przejete && widac === "komputer" && (szeroki || pelny));
  const kolko = useRef({ dx: 0, dy: 0, t: null, p: null });
  const wejscie = (z) => pol.current && pol.current.wyslij({ typ: "wejscie", z });
  const naObrazie = (e) => punktKlikniecia(canvas.current && canvas.current.getBoundingClientRect(), e.clientX, e.clientY);
  useEffect(() => { if (steruje && ekranRef.current) ekranRef.current.focus(); }, [steruje]);
  const sterowanie = !steruje ? {} : {
    tabIndex: 0,
    onClick: (e) => { const p = naObrazie(e); if (p) wejscie({ typ: "klik", x: p.x, y: p.y }); },
    onContextMenu: (e) => { e.preventDefault(); const p = naObrazie(e); if (p) wejscie({ typ: "klik", x: p.x, y: p.y, przycisk: "right" }); },
    onWheel: (e) => {
      const k = kolko.current, p = naObrazie(e);
      if (!p) return;
      k.dx += e.deltaX; k.dy += e.deltaY; k.p = p;
      if (k.t) return;
      k.t = setTimeout(() => { wejscie({ typ: "kolko", x: k.p.x, y: k.p.y, dx: Math.round(k.dx), dy: Math.round(k.dy) }); Object.assign(k, { dx: 0, dy: 0, t: null }); }, 80);
    },
    onKeyDown: (e) => { const z = zdarzenieKlawisza(e); if (z) { e.preventDefault(); wejscie(z); } },
    onPaste: (e) => { const t = e.clipboardData && e.clipboardData.getData("text"); if (t) { e.preventDefault(); wejscie({ typ: "tekst", tekst: t }); } },
  };
  const przejmij = () => pol.current && pol.current.wyslij({ typ: s.przejete ? "oddaj" : "przejmij" });
  return html`<aside class=${cx("j-pz", szeroki ? "is-bok" : "is-pip", !szeroki && `is-${rog}`, pelny && "is-pelny", koniecS != null && "is-koniec")}
      aria-label=${L("Podgląd na żywo", "Live view")} data-urzadzenie=${widac || ""}
      style=${przes ? { transform: `translate(${przes.x}px, ${przes.y}px)` } : undefined}>
    ${szeroki && html`<div class="j-pz-uchwyt" role="separator" aria-orientation="vertical" aria-label=${L("Szerokość podglądu", "Live view width")} ...${uchwyt}></div>`}
    <header class="j-pz-g">
      ${(szeroki || pelny) && urzadzenia.length > 0 ? html`<nav class="j-pz-z" aria-label=${L("Urządzenia", "Devices")}>
        ${urzadzenia.map((id) => {
          const opis = nazwaUrzadzenia(id);
          return html`<button type="button" key=${id} class="j-ma-tip" aria-pressed=${String(id === widac)} aria-label=${opis}
            onClick=${() => { setZaAgentem(false); setU(id); }}>
            <${Ikona} n=${ikonaUrzadzenia(id)} r=${16}/>${id !== "komputer" && id !== "pulpit" && html`<span class="j-pz-nr">${nrTelefonu(id) || ""}</span>`}
            ${id === agentU && biezacy && html`<span class="j-pz-tu" aria-hidden="true"></span>`}<${Podpowiedz} tekst=${opis}/></button>`;
        })}
        <span class="j-pz-kreska" aria-hidden="true"></span>
        <button type="button" class="j-ma-tip" aria-pressed=${String(zaAgentem)} aria-label=${L("Za agentem", "Follow agent")}
          onClick=${() => setZaAgentem(!zaAgentem)}><${Ikona} n="pin" r=${16}/><${Podpowiedz} tekst=${L("Za agentem: przełączam sam na urządzenie, na którym pracuje", "Follow agent: switch to the device it works on")}/></button>
      </nav>` : html`<b class="j-pz-n">${nazwa}</b>`}
      ${widac === "komputer" && s.komputerJest && (szeroki || pelny) && html`<${Przycisk} maly rodzaj=${s.przejete ? "mocny" : "cichy"} klasa="j-pz-przejmij"
        aria-pressed=${String(!!s.przejete)} onClick=${przejmij}>${s.przejete ? L("Oddaj", "Hand back") : L("Przejmij", "Take over")}</${Przycisk}>`}
      ${naZywo && html`<span class="j-pz-zywo" role="status"><span class="j-na-zywo-k" aria-hidden="true"></span>${L("NA ŻYWO", "LIVE")}</span>`}
      ${pelny && !szeroki && html`<${Przycisk} maly rodzaj="cichy" ikona="down" etykieta=${L("Mniejszy podgląd", "Smaller view")} onClick=${() => setPelny(false)}/>`}
      <${Przycisk} maly rodzaj="cichy" ikona="x" etykieta=${L("Zamknij podgląd", "Close live view")} onClick=${() => NaZywo.zamknij()}/>
    </header>
    ${(szeroki || pelny) && html`<p class=${cx("j-pz-ruch", steruje && "is-ty")} title=${podpis}>${steruje
      ? html`<b>${L("Sterujesz Ty", "You are in control")}</b> · ${s.bladSteru || L("klik, kółko i klawiatura idą do Komputera, agent czeka do „Oddaj”", "clicks, wheel and keys go to the Computer, the agent waits for Hand back")}`
      : html`<b>${nazwa}</b>${podpis && ` · ${podpis}`}`}</p>`}
    <div class=${cx("j-pz-ekran", pionowy ? "is-pion" : "is-poziom", widac === "komputer" && "is-komputer", steruje && "is-steruje")} ref=${ekranRef}
      aria-label=${steruje ? L("Ekran Komputera: klikasz i piszesz Ty", "Computer screen: you click and type") : undefined} ...${dotyk} ...${sterowanie}>
      <div class="j-pz-kadr" style=${kadr ? { width: `${kadr.w}px`, height: `${kadr.h}px` } : undefined}>
        <canvas ref=${canvas} class=${cx(!s.klatka && "is-pusty")}></canvas>
        ${kregi.map((k) => html`<span key=${k.id} class="j-pz-krag" style=${{ left: `${k.x * 100}%`, top: `${k.y * 100}%` }} aria-hidden="true"></span>`)}
      </div>
      ${napis && html`<p class="j-pz-napis" role="status">${s.polaczenie !== "otwarte" || (!s.klatka && s.stan !== "niedostepny") ? html`<${Spinner}/>` : null}${napis}</p>`}
    </div>
  </aside>`;
}

// Podagenci w tle (delegate_task) pod wiadomością agenta: nagłówek „Podagenci: 1 z 3 gotowe · 7:12” z paskiem postępu,
// wspólny cel raz, a pod nim wiersz na podagenta: numer i to, czym jego cel różni się od reszty (inaczej „Podagent N”),
// stan, czas, liczba narzędzi i błędów, a w drugiej linii ostatnia czynność (pracuje) albo wynik (gotowe); klik pokazuje
// koniec dziennika. Wszystko w szerokości kolumny rozmowy. Odpytuje co 3 s tylko, dopóki któraś delegacja trwa
// (24.11: właściciel nie widział pracy podagentów po końcu tury; 12.12: „to jest tragedia”: trzy wiersze z tym samym
// celem wychodziły poza kolumnę, bez śladu, co który robi).
function stanPodagentow(delegacje) {
  const zad = (delegacje || []).flatMap((d) => d.zadania || []);
  const przerwane = zad.filter((z) => z.stan === "interrupted").length;
  return { gotowe: zad.filter((z) => z.koniec).length - przerwane, przerwane, razem: zad.length,
    trwa: (delegacje || []).some((d) => !d.koniec) };
}

function DziennikPodagenta({ watek, did, nr, trwa }) {
  const [linie, setLinie] = useState(null);
  useEffect(() => {
    let zyje = true, t = null;
    const pobierz = () => zadanie("GET", `/rozmowy/${encodeURIComponent(watek)}/podagenci/${did}/${nr}`)
      .then((d) => { if (zyje) setLinie(d.linie || []); }).catch(() => { if (zyje) setLinie([]); })
      .finally(() => { if (zyje && trwa) t = setTimeout(pobierz, 3000); });
    pobierz();
    return () => { zyje = false; clearTimeout(t); };
  }, [watek, did, nr, trwa]);
  return html`<pre class="j-pa-log">${linie == null ? L("Wczytuję…", "Loading…") : linie.length ? linie.join("\n") : L("Dziennik jest pusty.", "The log is empty.")}</pre>`;
}

const STAN_PODAGENTA = { completed: ["gotowe", "done"], interrupted: ["przerwane", "interrupted"], failed: ["błąd", "failed"],
  error: ["błąd", "error"], timeout: ["za długo", "timed out"], cancelled: ["anulowane", "cancelled"], stopped: ["zatrzymane", "stopped"] };

const odmiana = (n, jeden, kilka, wiele) => (n === 1 ? jeden
  : n % 10 >= 2 && n % 10 <= 4 && (n % 100 < 12 || n % 100 > 14) ? kilka : wiele);

// opis wiersza podagenta: tytuł, druga linia i meta (czysta funkcja, testy w hq_front.test.cjs)
function wierszPodagenta(z, start, teraz) {
  const [pl, en] = STAN_PODAGENTA[z.stan] || (z.koniec ? [z.stan, z.stan] : ["pracuje", "working"]);
  const sek = z.czas_s != null ? z.czas_s : !z.koniec && start ? Math.max(0, teraz - start) : null;
  const meta = [L(pl, en), sek != null && Czas.trwanie(sek),
    z.narzedzia > 0 && L(`${z.narzedzia} ${odmiana(z.narzedzia, "narzędzie", "narzędzia", "narzędzi")}`,
      `${z.narzedzia} tool${z.narzedzia === 1 ? "" : "s"}`),
    z.bledy > 0 && L(`${z.bledy} ${odmiana(z.bledy, "błąd", "błędy", "błędów")}`, `${z.bledy} error${z.bledy === 1 ? "" : "s"}`)].filter(Boolean);
  const pod = z.koniec ? z.wynik || "" : z.czynnosc ? L(`teraz: ${z.czynnosc}`, `now: ${z.czynnosc}`) : L("zaczyna…", "starting…");
  return { tytul: z.etykieta || L(`Podagent ${z.nr + 1}`, `Subagent ${z.nr + 1}`), pod, meta };
}

function PodagenciLinia({ watek, pidy }) {
  const [delegacje, setDelegacje] = useState(null);
  const [zwiniete, setZwiniete] = useState(false);
  const [log, setLog] = useState(null);
  const klucz = (pidy || []).join(",");
  useEffect(() => {
    let zyje = true, t = null;
    const pobierz = () => zadanie("GET", `/rozmowy/${encodeURIComponent(watek)}/podagenci`)
      .then((d) => {
        if (!zyje) return;
        const moje = (d.delegacje || []).filter((x) => (pidy || []).includes(x.przebieg_id));
        setDelegacje(moje);
        if (moje.some((x) => !x.koniec)) t = setTimeout(pobierz, 3000);
      })
      .catch(() => { if (zyje) t = setTimeout(pobierz, 10000); });
    pobierz();
    return () => { zyje = false; clearTimeout(t); };
  }, [watek, klucz]);
  const zad = (delegacje || []).flatMap((d) => (d.zadania || []).map((z) => ({ d, z })));
  if (!zad.length) return null;
  const s = stanPodagentow(delegacje), teraz = Date.now() / 1000;
  const start = Math.min(...delegacje.map((d) => d.start || teraz));
  // koniec pracy: czas z dziennika, a bez niego (przerwany podagent) ostatni zapis delegacji, nigdy „teraz”
  const koniec = Math.max(...zad.map(({ d, z }) => (z.czas_s != null && d.start ? d.start + z.czas_s
    : z.koniec ? d.mtime || d.start || teraz : teraz)));
  const celDelegacji = (d) => d.cel_wspolny || ((d.zadania || []).every((z) => !z.etykieta) ? (d.zadania[0] || {}).cel || "" : "");
  const wiele = delegacje.length > 1;
  const cel = !wiele && celDelegacji(delegacje[0]);
  return html`<section class=${cx("j-pa", s.trwa && "is-trwa")} aria-label=${L("Podagenci w tle", "Background subagents")}>
    <button type="button" class="j-pa-g" aria-expanded=${String(!zwiniete)} onClick=${() => setZwiniete(!zwiniete)}>
      <span class=${cx("j-na-zywo-k", !s.trwa && "is-stoi")} aria-hidden="true"></span>
      <span class="j-pa-gt">${L(`Podagenci: ${s.gotowe} z ${s.razem} gotowe`, `Subagents: ${s.gotowe} of ${s.razem} done`)}${s.przerwane
        ? L(`, ${s.przerwane} przerwane`, `, ${s.przerwane} interrupted`) : ""}<span class="j-pa-czas"> · ${Czas.trwanie(Math.max(0, (s.trwa ? teraz : koniec) - start))}</span></span>
      <span class="j-pa-pasek" aria-hidden="true">${zad.map(({ d, z }) => html`<i key=${`${d.id}:${z.nr}`}
        class=${z.stan === "completed" ? "is-gotowe" : z.koniec ? "is-blad" : "is-pracuje"}></i>`)}</span>
      <${Ikona} n=${zwiniete ? "down" : "up"} r=${12}/>
    </button>
    ${!zwiniete && cel && html`<p class="j-pa-cel" title=${cel}><b>${L("Cel", "Goal")}</b> ${cel}</p>`}
    ${!zwiniete && html`<ol class="j-pa-l">${zad.map(({ d, z }, i) => {
      const k = `${d.id}:${z.nr}`, w = wierszPodagenta(z, d.start, teraz);
      const naglowek = wiele && (i === 0 || zad[i - 1].d.id !== d.id) && celDelegacji(d);
      const rodzaj = z.stan === "completed" ? "is-gotowe" : z.koniec ? "is-blad" : "is-pracuje";
      return html`<li key=${k}>${naglowek && html`<p class="j-pa-cel" title=${naglowek}><b>${L("Cel", "Goal")}</b> ${naglowek}</p>`}
        <button type="button" class=${cx("j-pa-z", rodzaj)} aria-expanded=${String(log === k)}
          onClick=${() => setLog(log === k ? null : k)}>
          <span class="j-pa-nr">${z.nr + 1}</span><span class="j-pa-t">${w.tytul}</span>
          <span class="j-pa-m">${w.meta.map((x, i) => html`<span key=${i} class=${i === 0 ? "j-pa-s" : undefined}>${x}</span>`)}</span>
          ${w.pod && html`<span class="j-pa-p">${w.pod}</span>`}
        </button>
        ${log === k && html`<${DziennikPodagenta} watek=${watek} did=${d.id} nr=${z.nr} trwa=${!z.koniec}/>`}</li>`;
    })}</ol>`}
  </section>`;
}

Zasoby.daj({ PodgladOkno, PodagenciLinia, stanPodagentow, wierszPodagenta, spsZKonfiguracji, kodekAvc, punktNaObrazie, kadrObrazu, napisPodgladu,
  ekranPulpitu, punktKlikniecia, zdarzenieKlawisza });
