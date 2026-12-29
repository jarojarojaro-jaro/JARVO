// Głos Jarva (docs/HQ.md „Pierwsze spotkanie”). Kwestia to {tekst, nagranie}: najpierw gotowe nagranie z dysku tej
// instalacji (GET /app/glos/nagrania, hq/plugin/spotkanie.py; pobiera je instalator, jarvo/glos_spotkania.py), bez niego
// albo gdy plik się nie wczyta, lokalny lektor (POST /app/glos: Matcha-TTS-PL, bez sieci), a gdy instalacja go nie ma
// (503) albo nie odpowie, głos przeglądarki (speechSynthesis) w języku aplikacji; bez niczego zostaje tekst.
// Nagranie i lektor grają przez Web Audio z analizatorem, więc fala idzie za prawdziwym dźwiękiem.
// Właściciel może głos wyciszyć (localStorage tej przeglądarki, „jarvo.glos.v1”); lektor bierze stamtąd także głos
// i tempo wybrane w starszej wersji.
// Bez przestojów: nagrania są pobrane i zdekodowane z góry, więc kwestia rusza w tej samej klatce, w której wchodzi krok,
// a przerwana cichnie w 70 ms, bez trzasku i bez czekania następnej. Przeglądarka nie gra dźwięku przed pierwszym
// kliknięciem: wtedy `zablokowany` i przycisk „Włącz głos”.

const GLOS_DOMYSLNY = { glos: "meski", tempo: "normalnie", cisza: false };
const GLOS_SCISZENIE = 0.07;               // s: tyle cichnie przerwana kwestia

const Glos = {
  _sl: new Set(),
  _stan: { mowi: false, zablokowany: false, wersja: 0 },
  _ctx: null, _an: null, _zrodlo: null, _glosnosc: null, _nr: 0, _bufory: new Map(), _brakLektora: false, _ostatnia: null, _spis: null,

  ustawienia() { return { ...GLOS_DOMYSLNY, ...(Pamiec.wez("jarvo.glos.v1", null) || {}) }; },
  zmien(zmiana) {
    Pamiec.daj("jarvo.glos.v1", { ...Glos.ustawienia(), ...zmiana });
    if (zmiana.cisza) Glos.ucisz();
    Glos._ustaw({ wersja: Glos._stan.wersja + 1 });
  },
  stan: () => Glos._stan,
  subskrybuj(f) { Glos._sl.add(f); return () => Glos._sl.delete(f); },
  _ustaw(z) { Glos._stan = { ...Glos._stan, ...z }; Glos._sl.forEach((f) => f()); },

  // kontekst audio po geście właściciela (klik, Enter): bez tego przeglądarka trzyma go w stanie „suspended”
  odblokuj() {
    try {
      if (!Glos._ctx) {
        const AC = window.AudioContext || window.webkitAudioContext;
        if (!AC) return;
        Glos._ctx = new AC();
        Glos._an = Glos._ctx.createAnalyser();
        Glos._an.fftSize = 256;
        Glos._an.smoothingTimeConstant = 0.45;
        Glos._an.connect(Glos._ctx.destination);
      }
      if (Glos._ctx.state === "suspended") Glos._ctx.resume().catch(() => {});
    } catch (_) { /* bez Web Audio: głos przeglądarki */ }
  },

  _bezLektora() { return Glos._brakLektora || (typeof sklep !== "undefined" && !!(sklep.stan().funkcje && sklep.stan().funkcje.glos === false)); },
  _oznaczBrak() { if (!Glos._brakLektora) { Glos._brakLektora = true; Glos._ustaw({ wersja: Glos._stan.wersja + 1 }); } },

  _lektora() { const { glos, tempo } = Glos.ustawienia(); return { glos, tempo, jezyk: isPL() ? "pl" : "en" }; },
  // spis nagrań na dysku instalacji: {język: {kwestia: skrót pliku}}, raz na kartę; po błędzie pyta następnym razem
  _nagrania() {
    if (!Glos._spis) Glos._spis = api.nagrania().catch(() => { Glos._spis = null; return {}; });
    return Glos._spis;
  },
  // dźwięk kwestii gotowy do zagrania: { b: AudioBuffer, od: s ciszy na początku }, null = nie ma skąd go wziąć. Raz na
  // kwestię w tej karcie; `gotowy` w zapamiętanym wpisie pozwala ruszyć bez żadnego czekania
  _dzwiek(k, jezyk = isPL() ? "pl" : "en") {
    const klucz = `${jezyk}|${k.nagranie || ""}|${k.tekst}`;
    if (Glos._bufory.has(klucz)) return Glos._bufory.get(klucz);
    const w = { gotowy: undefined };
    const lektor = () => (Glos._bezLektora() ? null : api.glos({ tekst: k.tekst, ...Glos._lektora(), jezyk }).then(Glos._dekoduj)
      .catch((e) => { if (e && (e.status === 503 || e.status === 404)) Glos._oznaczBrak(); return null; }));
    w.p = (k.nagranie ? Glos._nagrania() : Promise.resolve({})).then((spis) => {
      const skrot = (spis[jezyk] || {})[k.nagranie];
      return skrot ? api.nagranie(jezyk, k.nagranie, skrot).then(Glos._dekoduj).catch(lektor) : lektor();
    }).then((d) => { w.gotowy = d; if (!d) Glos._bufory.delete(klucz); return d; });
    Glos._bufory.set(klucz, w);
    return w;
  },
  // dekodowanie bez gestu właściciela (OfflineAudioContext); cisza z początku pliku nie opóźnia mowy
  async _dekoduj(dane) {
    const OC = window.OfflineAudioContext || window.webkitOfflineAudioContext;
    const b = await new OC(1, 1, 24000).decodeAudioData(dane), d = b.getChannelData(0);
    let i = 0;
    while (i < d.length && Math.abs(d[i]) < 0.006) i++;
    return { b, od: i < d.length ? Math.max(0, i / b.sampleRate - 0.015) : 0 };
  },

  // dźwięk kwestii w innym języku gotowy, zanim panel się na niego przełączy (wyciszony głos i brak pliku: od razu)
  gotowy: (k, jezyk) => (Glos.ustawienia().cisza ? Promise.resolve() : Glos._dzwiek(k, jezyk).p.catch(() => {})),
  // stałe kwestie rozmowy z góry: nagrania pobrane i zdekodowane, resztę serwer robi jednym wsadem w tle, zanim padną
  przygotuj(kwestie) {
    if (Glos.ustawienia().cisza) return;
    const jezyk = isPL() ? "pl" : "en";
    Glos._nagrania().then((spis) => {
      const jest = (k) => !!(k.nagranie && (spis[jezyk] || {})[k.nagranie]);
      kwestie.filter(jest).forEach((k) => Glos._dzwiek(k, jezyk));
      const teksty = kwestie.filter((k) => !jest(k)).map((k) => k.tekst);
      if (!Glos._bezLektora() && teksty.length) Glos._wsad(teksty, jezyk);
    });
  },
  // brakujące zdania robi serwer w tle, najwyżej 12 w jednym wsadzie
  _wsad(teksty, jezyk) {
    for (let i = 0; i < teksty.length; i += 12) api.glosPrzygotuj({ teksty: teksty.slice(i, i + 12), ...Glos._lektora(), jezyk })
      .catch((e) => { if (e && (e.status === 503 || e.status === 404)) Glos._oznaczBrak(); });
  },

  ucisz() {
    Glos._nr++;
    const zr = Glos._zrodlo, g = Glos._glosnosc;
    Glos._zrodlo = null;
    if (zr) {
      const t = Glos._ctx.currentTime;
      g.gain.cancelScheduledValues(t);
      g.gain.setValueAtTime(g.gain.value, t);
      g.gain.linearRampToValueAtTime(0, t + GLOS_SCISZENIE);
      try { zr.stop(t + GLOS_SCISZENIE + 0.01); } catch (_) { /* już skończone */ }
    }
    try { if (window.speechSynthesis) window.speechSynthesis.cancel(); } catch (_) { /* brak */ }
    if (Glos._stan.mowi) Glos._ustaw({ mowi: false });
  },

  // jedna kwestia {tekst, nagranie}; nowa ucisza poprzednią. Gotowy dźwięk rusza od razu, bez oddawania sterowania.
  powiedz(k) {
    Glos.ucisz();
    Glos._ostatnia = k;
    if (Glos.ustawienia().cisza) return;
    const nr = Glos._nr, w = Glos._dzwiek(k);
    if (w.gotowy) { Glos._graj(w.gotowy, nr); return; }
    w.p.then((d) => { if (nr === Glos._nr) { if (d) Glos._graj(d, nr); else Glos._grajPrzegladarka(k.tekst, nr); } });
  },
  // ile sekund potrwa kwestia, która właśnie ruszyła; 0 = nie słychać jej (wyciszona, bez zgody przeglądarki, bez nagrania)
  dlugosc(k) {
    const w = Glos.ustawienia().cisza || Glos._stan.zablokowany ? null : Glos._dzwiek(k).gotowy;
    return w ? w.b.duration - w.od : 0;
  },
  powtorz() { Glos.odblokuj(); if (Glos._ostatnia) Glos.powiedz(Glos._ostatnia); },

  _graj({ b, od }, nr) {
    // strona odświeżona i jeszcze nikt nie kliknął: bez próby grania, od razu „Włącz głos”
    if (navigator.userActivation && !navigator.userActivation.hasBeenActive) { Glos._ustaw({ zablokowany: true }); return; }
    Glos.odblokuj();
    const ctx = Glos._ctx;
    if (!ctx) return;
    const zr = ctx.createBufferSource(), g = ctx.createGain();
    zr.buffer = b;
    zr.connect(g);
    g.connect(Glos._an);
    zr.onended = () => { if (Glos._zrodlo === zr) { Glos._zrodlo = null; Glos._ustaw({ mowi: false }); } };
    Glos._zrodlo = zr;
    Glos._glosnosc = g;
    zr.start(0, od);
    Glos._ustaw({ mowi: true, zablokowany: false });
    // kontekst dopiero wstaje po kliknięciu: dźwięk rusza razem z nim, a gdy przeglądarka go trzyma, zostaje przycisk
    if (ctx.state !== "running") setTimeout(() => { if (nr === Glos._nr && ctx.state !== "running") { Glos.ucisz(); Glos._ustaw({ zablokowany: true }); } }, 600);
  },

  _grajPrzegladarka(tekst, nr) {
    const s = window.speechSynthesis;
    if (!s || !window.SpeechSynthesisUtterance) return;
    const jezyk = isPL() ? "pl" : "en", w = new SpeechSynthesisUtterance(tekst);
    w.lang = jezyk === "pl" ? "pl-PL" : "en-US";
    const glosy = (s.getVoices() || []).filter((v) => (v.lang || "").toLowerCase().startsWith(jezyk));
    const zenski = /zofia|paulina|ewa|female|kobiet|woman|samantha|ava/i, damski = Glos.ustawienia().glos === "damski";
    const wybrany = glosy.find((v) => damski === zenski.test(v.name)) || glosy[0];
    if (wybrany) w.voice = wybrany;
    w.onstart = () => { if (nr === Glos._nr) Glos._ustaw({ mowi: true, zablokowany: false }); };
    w.onend = w.onerror = () => { if (nr === Glos._nr) Glos._ustaw({ mowi: false }); };
    try { s.speak(w); } catch (_) { /* zostaje tekst */ }
  },

  // poziomy pasm 0..1 do fali (n pasków); bez analizatora (głos przeglądarki) fala z czasu, gdy Jarvo mówi
  widmo(n) {
    const out = new Array(n).fill(0);
    if (!Glos._stan.mowi) return out;
    if (Glos._an && Glos._zrodlo) {
      const d = new Uint8Array(Glos._an.frequencyBinCount);
      Glos._an.getByteFrequencyData(d);
      const pasmo = Math.max(1, Math.floor((d.length * 0.6) / n));
      for (let i = 0; i < n; i++) {
        let s = 0;
        for (let j = 0; j < pasmo; j++) s += d[i * pasmo + j] || 0;
        out[i] = Math.min(1, s / pasmo / 180);
      }
      return out;
    }
    const t = performance.now() / 1000;
    for (let i = 0; i < n; i++) out[i] = 0.35 + 0.3 * Math.sin(t * 9 + i * 1.7) * Math.sin(t * 2.3 + i);
    return out;
  },
};

const useGlos = () => React.useSyncExternalStore(Glos.subskrybuj, Glos.stan);

// fala głosu: n pasków skalowanych w klatkach animacji (bez renderu Reacta w każdej klatce)
function GlosFala({ n = 9 }) {
  const ref = useRef(null);
  const { mowi } = useGlos();
  useEffect(() => {
    const el = ref.current;
    if (!el) return undefined;
    const paski = [...el.children];
    if (!mowi) { paski.forEach((p) => { p.style.transform = ""; }); return undefined; }
    let ramka = 0;
    const krok = () => {
      const w = Glos.widmo(paski.length);
      paski.forEach((p, i) => { p.style.transform = `scaleY(${(0.18 + 0.82 * w[i]).toFixed(3)})`; });
      ramka = requestAnimationFrame(krok);
    };
    ramka = requestAnimationFrame(krok);
    return () => cancelAnimationFrame(ramka);
  }, [mowi]);
  return html`<span class=${cx("j-fala", mowi && "is-mowi")} ref=${ref} aria-hidden="true">
    ${Array.from({ length: n }, (_, i) => html`<i key=${i}></i>`)}</span>`;
}

// wyciszenie głosu; gdy przeglądarka wstrzymała dźwięk do pierwszego kliknięcia, przycisk go włącza
function WylacznikGlosu() {
  const { zablokowany } = useGlos();
  const gra = !Glos.ustawienia().cisza && !zablokowany;
  const klik = () => { Glos.odblokuj(); if (gra) Glos.zmien({ cisza: true }); else { Glos.zmien({ cisza: false }); Glos.powtorz(); } };
  return html`<button type="button" class="j-link j-glos-b" data-glos=${gra ? "gra" : "cisza"} onClick=${klik}>
    <svg viewBox="0 0 12 10" width="22" height="18" shape-rendering="crispEdges" aria-hidden="true" focusable="false"><path fill="currentColor" d=${`M0 3h2v-1h1v-1h1v-1h2v10h-2v-1h-1v-1h-1v-1h-2z${gra ? "M7 3h1v4h-1zM9 1h1v1h1v6h-1v1h-1v-1h1v-6h-1z" : "M7 3h1v1h1v1h1v-1h1v-1h1v1h-1v1h-1v1h1v1h1v1h-1v-1h-1v-1h-1v1h-1v1h-1v-1h1v-1h1v-1h-1v-1h-1z"}`}/></svg>
    <span>${gra ? T("glos.wycisz") : T("glos.wlacz")}</span></button>`;
}
