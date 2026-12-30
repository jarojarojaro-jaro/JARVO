// Widok wątku (docs/HQ.md „Aplikacja”): oś czasu (role=log) z wiadomościami z 32-wiadomosc.js, „Nowe od tąd” (stała
// granica z liczby nieprzeczytanych przy otwarciu), przyklejenie do dołu przy nowych treściach (ResizeObserver),
// przycisk „Na dół”, wcześniejsze wiadomości przewijaniem w górę albo przyciskiem (pozycja przewijania zostaje),
// komunikaty dla czytnika ekranu (stan pracy, najwyżej jeden na 3 s) i kompozytor na dole. Menu wątku w nagłówku
// (Zmień nazwę, Przypnij, Szczegóły pracy, Eksportuj, Archiwizuj, Usuń) i okno pytań (praca w toku, trwałe usunięcie,
// wysyłka do więcej niż 3 agentów).

const OGLOSZENIA = { gotowe: "ogl.gotowe", czeka_na_zgode: "ogl.zgoda", blad: "ogl.blad", przerwane: "ogl.blad", zgubione: "ogl.blad" };

// region aria-live: jedno ogłoszenie na 3 s (późniejsze czeka i zastępuje wcześniejsze z kolejki)
function useOgloszenia() {
  const [tekst, setTekst] = useState("");
  const st = useRef({ ostatnie: 0, czeka: null, czas: 0 });
  useEffect(() => () => clearTimeout(st.current.czas), []);
  const oglos = useCallback((t) => {
    const s = st.current, teraz = Date.now();
    if (teraz - s.ostatnie >= 3000) { s.ostatnie = teraz; setTekst(t); return; }
    s.czeka = t;
    clearTimeout(s.czas);
    s.czas = setTimeout(() => { s.ostatnie = Date.now(); setTekst(s.czeka); s.czeka = null; }, 3000 - (teraz - s.ostatnie));
  }, []);
  return [tekst, oglos];
}

// `przed`: treść na początku przewijanej osi (aplikacja agenta w rozmowie na telefonie, 66-aplikacje.js); z nią
// wcześniejsze wiadomości dochodzą tylko przyciskiem (samo dociąganie przy przewijaniu w górę odsuwałoby `przed`
// bez końca); `nadKompozytorem`: rząd nad polem wiadomości (szybkie wpisy aplikacji); `karta(tekst, pomin)`:
// odpowiedź agenta jako karta aplikacji albo null (wtedy zwykły tekst)
const ODSTEP_CELU = 24;       // nagłówek celu skoku pod wygaszoną górną krawędzią osi
function Watek({ id, panel = 0, rozmowca = null, przed = null, nadKompozytorem = null, karta = null }) {
  const watek = useSklep((s) => s.watki[id] || (s.lista.wg_klucza[`w:${id}`] || {}).watek || null);
  const os = useSklep((s) => s.os[id]);
  // szkielety przebiegów (Os.szkielety): delta tekstu i myśli nie zmienia wątku, tylko żywy dymek (czyta przebieg po id)
  const przebiegi = useSklep((s) => Os.szkielety(s.przebiegi, id), plytko);
  const oczekujace = useSklep((s) => s.wysylane[id]);
  const szczegoly = useSklep((s) => s.ustawienia.szczegoly);
  const [blad, setBlad] = useState(null);
  const koordynator = (watek && watek.koordynator) || "jarvo";
  const scroller = useRef(null), tresc = useRef(null), gora = useRef(null);
  const naDole = useRef(true), doczytuje = useRef(null), stanOsi = useRef(null);
  const [pokazDol, setPokazDol] = useState(false);
  const [ogloszenie, oglos] = useOgloszenia();

  useEffect(() => {
    let zywy = true;
    setBlad(null);
    // nieudane odświeżenie nie zasłania rozmowy, którą już widać: oś ponawia sama
    const wczytaj = () => akcje.otworzWatek(id).then(() => { if (zywy) setBlad(null); }, (e) => {
      if (!zywy) return;
      if (sklep.stan().os[id] && !(e.status >= 400 && e.status < 500)) akcje.dociagnijOs(id);
      else { ustawiona.current = false; setBlad(e); }      // po ekranie błędu oś rysuje się od nowa: znów na dole
    });
    // Oś idzie od razu, bez czekania na subskrypcję; co przyszło, zanim serwer ją przyjął, dochodzi drugim, małym
    // odczytem. Tak samo po powrocie karty z tła: lider mógł w tym czasie zapomnieć jej wątek
    const dogon = () => Strumien.subskrybuj([id]).then(() => { if (zywy) wczytaj(); });
    const wraca = () => { if (document.visibilityState === "visible") dogon(); };
    wczytaj();
    dogon();
    document.addEventListener("visibilitychange", wraca);
    const haki = [
      () => document.removeEventListener("visibilitychange", wraca),
      Strumien.naZdarzenie("watek.os", (d) => d.watek_id === id && akcje.dociagnijOs(id, d.pelny)),
      Strumien.naZdarzenie("przebieg.koniec", (d) => d.watek_id === id && akcje.dociagnijOs(id)),
      Strumien.naZdarzenie("reset", wczytaj),
    ];
    return () => { zywy = false; haki.forEach((f) => f()); Strumien.subskrybuj([]); akcje.zapomnijWatek(id); };
  }, [id]);

  // przeczytane: wątek otwarty i widoczny (także po powrocie do karty). Granica „do” = później z aktywności wątku
  // i zegara przeglądarki: nowa aktywność po wysłaniu (koniec przebiegu, druga odpowiedź) nie zostawia licznika
  const nieprzeczytane = watek && watek.nieprzeczytane;
  const aktywnosc = watek && watek.aktywnosc_at;
  useEffect(() => {
    const oznacz = () => {
      if (nieprzeczytane > 0 && document.visibilityState === "visible") {
        api.rozmowy.przeczytane(id, Math.max(aktywnosc || 0, Date.now() / 1000)).catch(() => {});
      }
    };
    oznacz();
    document.addEventListener("visibilitychange", oznacz);
    return () => document.removeEventListener("visibilitychange", oznacz);
  }, [id, nieprzeczytane, aktywnosc]);

  // „Nowe od tąd”: liczba nieprzeczytanych z chwili otwarcia, granica liczona raz po pierwszej stronie osi; w efekcie
  // układu (przed malowaniem), więc pierwsza klatka rozmowy stoi już na dole albo przy granicy. Zwykły efekt rysował
  // jedną klatkę od góry osi i dopiero potem skakał na dół (28.11: przeskok przy każdym przełączeniu rozmowy)
  const nieprzeczytane0 = useRef(null);
  if (nieprzeczytane0.current === null) {
    // rozmowa z rozmówcą nie stoi na liście: licznik zna lewa kolumna, zanim przyjdą metadane wątku
    const z = watek || Os.rozmowcaWatku(sklep.stan().rozmowcy, id);
    if (z) nieprzeczytane0.current = z.nieprzeczytane || 0;
  }
  // złożona na zapas (akcje.rozmowaNaZapas), gdy adres jest gdzie indziej: licznik i granica liczą się przy odsłonięciu
  const nowe = useRef(undefined), kotwica = useRef(null), ustawiona = useRef(false);
  const schowana = useRef(null);
  if (schowana.current === null) schowana.current = !!rozmowca && Trasa.biezaca().rozmowca !== rozmowca;
  // Powrót do rozmowy z pamięci: lista zna już nową wiadomość, a oś jeszcze nie (`os.akt`: aktywność wątku z jej
  // ostatniego odczytu). Do końca odczytu rozmowa stoi na dole bez granicy, żeby nie stanęła nad starą wiadomością.
  if (nowe.current === undefined && os && !os.laduje && nieprzeczytane0.current !== null
    && (!nieprzeczytane0.current || os.akt >= aktywnoscWatku(sklep.stan(), id))) {
    nowe.current = Os.noweOdTad(os.pozycje, nieprzeczytane0.current || 0);
    if (nowe.current && ustawiona.current && naDole.current) { ustawiona.current = false; kotwica.current = null; }
  }
  const granica = nowe.current === undefined && os && !os.laduje ? null : nowe.current;

  // ten sam obiekt dla niezmienionej pozycji (Os.stabilny): ElementOsi (memo) rysuje tylko to, co się zmieniło
  const poprzednie = useRef(null);
  const pozycje = useMemo(() => {
    const p = Os.stabilny(Os.widok(os ? os.pozycje : [], przebiegi, { szczegoly, oczekujace }), poprzednie.current);
    poprzednie.current = new Map(p.map((x) => [x.id, x]));
    return p;
  }, [os && os.pozycje, przebiegi, szczegoly, oczekujace]);
  // karty pracy przekazane w wątku: stan z tablicy na żywo (35-karty.js)
  const idsKart = useMemo(() => [...Os.kartyWatku(os ? os.pozycje : [])], [os]);
  useKartyWatku(id, idsKart);
  const zespoly = useMemo(() => pozycje.filter((x) => x.rodzaj === "zespol"), [pozycje]);
  const [delegacje, setDelegacje] = useState([]);
  const [naEkranie, setNaEkranie] = useState({});
  // ostatnia pozycja każdego przebiegu: pod nią zostaje wygasła zgoda
  const ostatnie = useMemo(() => {
    const m = {};
    for (const x of pozycje) if (x.rodzaj === "agent" && x.przebieg_id) m[x.przebieg_id] = x.id;
    return m;
  }, [pozycje]);
  // „[[czeka-na-tak]]”: ostatni plan bez odpowiedzi właściciela = przyciski Tak/Nie, także gdy agent pracuje i pisze
  // dalej; odpowiedziany = linia z odpowiedzią (pierwszy dymek właściciela po nim)
  const tak = useMemo(() => {
    const m = {};
    let pyta = null;
    for (const x of pozycje) {
      if (x.rodzaj === "agent" && czekaNaTak(x)) pyta = x.id;
      else if (x.rodzaj === "wlasciciel" && pyta && !Os.automat(x.tekst)) { m[pyta] = String(x.tekst || "").slice(0, 90); pyta = null; }
    }
    if (pyta) m[pyta] = "czeka";
    return m;
  }, [pozycje]);
  stanOsi.current = os;

  // komunikaty czytnika: zmiana stanu przebiegu (gotowe, czeka na zgodę, błąd); pierwszy odczyt bez ogłoszeń
  const stany = useRef(null);
  useEffect(() => {
    const byly = stany.current || {}, nowe = {};
    for (const p of przebiegi) {
      nowe[p.id] = p.stan;
      if (stany.current && byly[p.id] !== p.stan && OGLOSZENIA[p.stan]) oglos(T(OGLOSZENIA[p.stan], { agent: nazwaAgenta(p.agent) }));
    }
    stany.current = nowe;
  }, [przebiegi]);

  // Od doczytania starszych wiadomości do powrotu na dół: dymki na ekranie i ich miejsca. Pierwszy z nich trzyma swoje
  // miejsce, gdy strona dochodzi u góry i gdy obrazy nad nim dostają wysokość. Właściciel może przewijać w trakcie
  // pobierania, więc miejsca liczą się od nowa przy każdym przewinięciu.
  const widoczne = useRef(null);
  const zapamietajWidoczne = () => {
    const ekran = scroller.current.getBoundingClientRect(), lista = [];
    for (const w of tresc.current.children) {
      if (w === gora.current || w.classList.contains("j-wczesniej")) continue;
      const r = w.getBoundingClientRect();
      if (r.top >= ekran.bottom) break;
      if (r.bottom > ekran.top) lista.push({ w, top: r.top - ekran.top });
    }
    widoczne.current = lista;
  };
  // Skok do bloku zadań: jego nagłówek stoi pod górną krawędzią, dopóki właściciel sam nie przewinie. Jednorazowe
  // przewinięcie uciekało (27.12: „wraca randomowo do tekstu”): blok rozwijał się dopiero po nim, przy dole osi widok
  // wracał na sam dół, a doczytane starsze wiadomości i obrazy zmieniały wysokość nad blokiem.
  const cel = useRef(null);
  const doCelu = () => {                                             // ile px do celu; null: blok nie jest narysowany
    const el = scroller.current, b = el && el.querySelector(`[data-zespol="${CSS.escape(cel.current)}"]`);
    return b ? b.getBoundingClientRect().top - el.getBoundingClientRect().top - ODSTEP_CELU : null;
  };
  const trzymajWidoczne = () => {
    if (cel.current) {
      const el = scroller.current, d = doCelu();
      if (d == null) return;
      if (Math.abs(d) >= 0.5) el.scrollTop += d;
      pam.current.t = el.scrollTop;
      setPokazDol(el.scrollHeight - el.scrollTop - el.clientHeight > 8);
      return;
    }
    const el = scroller.current, k = el && widoczne.current?.find((x) => x.w.isConnected);
    if (!k) return;
    // Przy dokładaniu w ruchu nie poprawiaj ułamka piksela po kotwiczeniu
    // przeglądarki: zapis przerywa rozpęd. W ciszy wyrównaj sumę do najbliższego piksela.
    const przesuniecie = k.w.getBoundingClientRect().top - el.getBoundingClientRect().top - k.top;
    const d = doczytuje.current?.tryb === "zapas" ? Math.round(przesuniecie) : Math.trunc(przesuniecie);
    if (!d) return;
    el.scrollTop += d;
    pam.current.t = el.scrollTop;
  };

  // przewijanie: przyklejone do dołu, dopóki właściciel sam nie przewinie w górę; wysłana wiadomość też go wtedy nie rusza
  const naDol = (gladko) => {
    const el = scroller.current;
    if (el) {
      const top = el.scrollHeight;
      // Długa wiadomość: nowy krok ma być widoczny od razu, nie po przejechaniu przez cały prompt.
      const blisko = gladko && top - el.scrollTop <= 2 * el.clientHeight;
      if (blisko) odlozZapas();   // również czas od kliknięcia do pierwszej klatki ruchu
      el.scrollTo({ top, behavior: blisko ? Ruch.zachowanie() : "auto" });
      pam.current.t = el.scrollTop;
    }
    naDole.current = true;
    widoczne.current = cel.current = null;
    setPokazDol(false);
  };
  // dół trzyma przewinięcie właściciela w górę; ruch w dół (gładkie przewinięcie na dół w toku, kotwica przeglądarki)
  // nie odkleja, więc treść dopisana w trakcie animacji dalej ciągnie oś na dół
  const pam = useRef({ t: 0, zapasOd: 0, przedStrona: 0, ponowOd: 0, odstep: 0, kursor: null });
  const odlozZapas = () => { pam.current.zapasOd = Math.max(pam.current.zapasOd, performance.now() + 140); };
  const przytrzymaj = (e) => {
    const suwak = e.pointerType === "mouse" || e.pointerType === "pen";
    if (suwak && e.button !== 0) return;
    const m = pam.current;
    if (!m.palce) {
      m.palce = new Set();
      const sluchacze = new AbortController();
      const opcje = { signal: sluchacze.signal, capture: true, passive: true };
      m.zwolnij = () => {
        sluchacze.abort();
        m.zwolnij = m.palce = m.mysz = null;
      };
      const koniec = () => {
        m.zwolnij();
        odlozZapas();
        m.wznow?.();
        m.wznow = null;
      };
      const pusc = (id) => {
        if (id === m.mysz) {
          m.mysz = null;
          // Tylko przeciągnięcie do góry. Samo kliknięcie „Wcześniejsze” ma własną porcję.
          if (m.przeciagnal && !document.hidden && !naDole.current && scroller.current?.scrollTop <= 1) odswiezOkno((n) => n + 1);
        }
        if (m.palce.delete(id) && !m.palce.size) koniec();
      };
      // Natywny suwak może przejąć pointerup. Zwykły scroll nie ma buttons,
      // więc sam ruch suwaka nie jest dowodem puszczenia przycisku.
      const sprawdz = (z) => {
        if (m.mysz != null && z.buttons != null && !(z.buttons & 1) && (!z.pointerType || z.pointerType === "mouse" || z.pointerType === "pen")) pusc(m.mysz);
      };
      const zwolnij = (z) => pusc(z.pointerId);
      window.addEventListener("pointerup", zwolnij, opcje);
      window.addEventListener("pointercancel", zwolnij, opcje);
      window.addEventListener("pointermove", sprawdz, opcje);
      window.addEventListener("wheel", sprawdz, opcje);
      window.addEventListener("scroll", sprawdz, opcje);
      window.addEventListener("contextmenu", koniec, opcje);
      window.addEventListener("blur", koniec, { signal: sluchacze.signal });
      document.addEventListener("visibilitychange", koniec, opcje);
    }
    // Pierwszy palec nowego gestu oznacza, że poprzednich już nie ma,
    // nawet gdy system przejął gest bez wysłania pointercancel.
    if (e.pointerType === "touch" && e.isPrimary) {
      m.palce.clear();
      if (m.mysz != null) m.palce.add(m.mysz);
    }
    if (suwak) {
      if (m.mysz != null) m.palce.delete(m.mysz);
      m.mysz = e.pointerId;
      m.przeciagnal = false;
    }
    m.palce.add(e.pointerId);
  };
  const naScroll = (e) => {
    // Po schowaniu Activity może jeszcze dojść zdarzenie przewinięcia poprzedniego widoku.
    const el = e.currentTarget;
    if (el !== scroller.current) return;
    const t = el.scrollTop, d = el.scrollHeight - t - el.clientHeight <= 8;
    if (cel.current) {
      const c = doCelu();
      if (t === pam.current.t || (c != null && Math.abs(c) < 1)) { pam.current.t = t; return; }     // własne przewinięcie skoku
      cel.current = null;
    }
    const ruch = t !== pam.current.t, wGore = t < pam.current.t;
    if (wGore && pam.current.mysz != null) pam.current.przeciagnal = true;
    if (ruch) odlozZapas();
    if (d || wGore) naDole.current = d;
    pam.current.t = t;
    if (naDole.current === pokazDol) setPokazDol(!naDole.current);
    // W rozpędzie obraz może przejechać kilka ekranów, zanim React złoży porcję.
    // Samo otwarcie krótkiego okna nie jest pilne. wczesniej zapamiętuje już dymki.
    // Pod chwyconym suwakiem zakres osi musi być stały. Dotyk potrzebuje zapasu także w ruchu.
    if (wGore && !d && pam.current.mysz == null && okna && granica !== undefined) {
      if (od && t < 8 * el.clientHeight && wczesniej(false, true)) return;
      // Dopiero ruch czytającego po historię pozwala pobrać następną stronę.
      if (!od && os?.przed && t < Math.max(10 * el.clientHeight, (el.scrollHeight - pam.current.przedStrona) / 2)) {
        wczesniej(false);  // samo pobranie nie zapamiętuje położenia widocznych dymków
      }
    }
    if (naDole.current && !doczytuje.current?.klik) widoczne.current = null;
    else if (ruch) zapamietajWidoczne();
  };
  // nowa treść (tresc) i zmiana wysokości samej osi (scroller: klawiatura telefonu zmienia --j-vh, a .jarvo-app jest
  // fixed, więc przeglądarka nie trzyma pozycji sama): przewinięcie z powrotem na dół, jeśli właściciel tam był
  useEffect(() => {
    const el = tresc.current;
    if (!el || !window.ResizeObserver) return undefined;
    const ro = new ResizeObserver(() => {
      if (naDole.current && !doczytuje.current?.klik) {
        odlozZapas();   // również gdy dół rośnie od pisanej odpowiedzi
        naDol(false);
      } else trzymajWidoczne();
    });
    ro.observe(el);
    if (scroller.current) ro.observe(scroller.current);
    // treść nad osią (panel aplikacji) rośnie po wczytaniu danych: dół zostaje na dole, bez skoku pod palcem
    const nad = el.previousElementSibling;
    if (nad) ro.observe(nad);
    return () => ro.disconnect();
  }, [!!przed, !!blad]);
  // Strona z serwera ma do 80 wpisów. Montujemy od końca, w wolnych chwilach dobieramy
  // resztę z pamięci. Kotwica to id, nie liczba: nowa odpowiedź nie usuwa
  // dymków czytanych wyżej. W aplikacji z panelem nad rozmową początek musi być od razu.
  const skok = useRef(null);
  const okno = useRef({ ile: 0, druga: null });
  const [zmianaOkna, odswiezOkno] = useState(0);
  const okna = !przed && window.IntersectionObserver;
  let od = 0;
  if (okna && os && pozycje.length) {
    od = kotwica.current ? pozycje.findIndex((x) => x.id === kotwica.current) : -1;
    // Starsza strona może wchłonąć pierwsze kroki okna w turę o innym id.
    // Druga pozycja wyznacza miejsce tej tury nawet przy równoczesnej nowej odpowiedzi.
    if (od < 0 && kotwica.current && okno.current.druga) {
      const druga = pozycje.findIndex((x) => x.id === okno.current.druga);
      if (druga >= 0) od = Math.max(0, druga - 1);
    }
    if (od < 0) od = Os.poczatekOkna(pozycje, pozycje.length, granica);
    else if (od && !os.laduje && doczytuje.current?.id === kotwica.current) {
      od = Os.poczatekOkna(pozycje, od, null, doczytuje.current.tryb);
    }
    // Utrata obu id nie może zwinąć historii do pierwszego okna.
    od = Math.min(od, Math.max(0, pozycje.length - okno.current.ile));
    // Podczas doczytywania znamy już koniec osi, ale jeszcze nie granicę nieprzeczytanych.
    if (granica !== undefined) {
      kotwica.current = pozycje[od].id;
      okno.current.druga = pozycje[od + 1]?.id;
      okno.current.ile = pozycje.length - od;
    }
  }
  const pierwsza = pozycje.length ? pozycje[od].id : null;
  // Na dużym ekranie kilka krótkich wpisów może nie wystarczyć. Dobierz z pamięci przed
  // malowaniem, także gdy brakuje miejsca nad granicą nieprzeczytanych.
  // Przy powrocie zachowujemy dymki, nie starą granicę przeczytania ani pozycję przewijania.
  React.useLayoutEffect(() => {
    // Activity rysuje też schowaną rozmowę: licznik i granica z tamtego czasu są nieaktualne
    if (schowana.current) {
      schowana.current = false;
      nieprzeczytane0.current = null;
      nowe.current = undefined;
      odswiezOkno((n) => n + 1);
    }
    return () => {
      schowana.current = true;
      ustawiona.current = false;
      naDole.current = true;
      pam.current.t = pam.current.przedStrona = pam.current.ponowOd = pam.current.odstep = 0;
      pam.current.kursor = null;
      okno.current.ile = 0;
      okno.current.druga = null;
      pam.current.zwolnij?.();
      pam.current.wznow = null;
      nieprzeczytane0.current = kotwica.current = doczytuje.current = skok.current = widoczne.current = cel.current = null;
      nowe.current = undefined;
    };
  }, []);
  React.useLayoutEffect(() => {
    if (granica === undefined || ustawiona.current || blad) return;
    const el = scroller.current, g = el && el.querySelector(".j-nowe");
    if (od && (g ? g.offsetTop < el.clientHeight / 3 : el.scrollHeight <= el.clientHeight)) {
      kotwica.current = pozycje[Os.poczatekOkna(pozycje, od)].id;
      odswiezOkno((n) => n + 1);
      return;
    }
    ustawiona.current = true;
    // Najpierw odsłonięcie rozmowy i schowanie paska, dopiero potem praca w tle.
    pam.current.zapasOd = performance.now() + 320;
    if (!g) naDol(false);
    else {
      // przewija tylko oś (scrollIntoView przesunąłby też korzeń aplikacji)
      el.scrollTop += g.getBoundingClientRect().top - el.getBoundingClientRect().top - el.clientHeight / 3;
      naDole.current = el.scrollHeight - el.scrollTop - el.clientHeight <= 8;
      setPokazDol(!naDole.current);
    }
    // Po odsłonięciu pozycja może być ta sama i przeglądarka nie wyśle scroll.
    if (el) pam.current.t = el.scrollTop;
  }, [granica, pierwsza, !!blad]);
  const wczesniej = (klik, pilne = false) => {
    const el = scroller.current, o = stanOsi.current;
    if (!el || !o || (!od && !o.przed) || o.laduje || doczytuje.current != null) return;
    // Pobranie bez kliknięcia uzupełnia tylko pamięć. Dymki pojawią się w kolejnym
    // ruchu ku górze albo w ciszy, tak jak na pierwszej stronie.
    if (klik || od) {
      const tryb = klik ? "start" : pilne ? "pilne" : "zapas";
      doczytuje.current = { id: pierwsza, klik, tryb };
      if (klik) cel.current = null;
      // Cała seria cichych porcji ma jeden punkt odniesienia. Po każdej korekcie
      // przeglądarka zaokrągla scrollTop, więc ponowny pomiar sumowałby ułamki piksela.
      if (klik || (!naDole.current && (pilne || !widoczne.current?.some((x) => x.w.isConnected)))) zapamietajWidoczne();
      // Także przy kliknięciu na granicy strony: szybki błąd może nie pokazać stanu ładowania.
      odswiezOkno((n) => n + 1);
    }
    if (!od) {
      const m = pam.current, teraz = performance.now();
      if (!klik && o.przed === m.kursor && teraz < m.ponowOd) return;
      m.odstep = klik || o.przed !== m.kursor ? 3000 : Math.min(60000, m.odstep * 2);
      m.kursor = o.przed;
      m.ponowOd = teraz + m.odstep;  // także gdy szybki błąd nie pokaże stanu ładowania
      m.przedStrona = el.scrollHeight;
      akcje.wczesniejsze(id);
    }
    return true;
  };
  const pokazZespol = (klucz, otworz) => {
    // Wybór zespołu zastępuje przywracanie pozycji sprzed doczytania. Odkrywamy tylko
    // grupy nad oknem; grupa już na ekranie nie powinna stać się jego początkiem.
    const i = pozycje.findIndex((x) => x.id === klucz);
    if (i < 0) return;
    doczytuje.current = widoczne.current = null;
    naDole.current = false;
    cel.current = klucz;
    if (i >= od) { trzymajWidoczne(); otworz(); return; }
    kotwica.current = klucz;
    skok.current = otworz;
    odswiezOkno((n) => n + 1);
  };
  React.useLayoutEffect(() => {
    // Bez kotwiczenia przeglądarki nowa porcja przesuwa dół jeszcze przed pierwszym malowaniem.
    if (doczytuje.current && naDole.current && !doczytuje.current.klik) naDol(false);
    else trzymajWidoczne();
    if (skok.current) { const f = skok.current; skok.current = null; f(); }
    if (!os) return;
    const m = pam.current;
    if (os.laduje) { m.ponowOd = Infinity; return; }
    // Czekamy od końca błędu, nie od startu żądania. Nowy kursor wystarczy,
    // bo cała strona kroków może wejść w widoczną turę bez dodania dymku.
    if (m.ponowOd === Infinity) {
      if (od || os.przed !== m.kursor) { m.kursor = null; m.ponowOd = 0; }
      else m.ponowOd = performance.now() + m.odstep;
    }
    // Przycisk to prośba o historię: odpowiedź pisana na dole nie ściąga już widoku, jeśli dół uciekł z ekranu. Samo
    // dociąganie krótkiej osi stojącej na dole dalej śledzi odpowiedź.
    const el = scroller.current;
    if (el && doczytuje.current?.klik) {
      naDole.current = el.scrollHeight - el.scrollTop - el.clientHeight <= 8;
      setPokazDol(!naDole.current);
    }
    // Również własne kotwiczenie przeglądarki wyśle scroll po dołożeniu.
    if (el && doczytuje.current) {
      pam.current.t = el.scrollTop;
      odlozZapas();   // każda następna porcja czeka na własną przerwę
    }
    // Porcja mogła zniknąć przed renderem, np. po usunięciu błędu tury.
    // Samo żądanie zmiany okna też kończy doczytywanie, nawet bez zmiany pierwszej pozycji.
    doczytuje.current = null;
  }, [zmianaOkna, pierwsza, os && os.laduje]);
  // Odpowiedź mogła przyjść po wyhamowaniu na krawędzi. To nie zapas:
  // odkryj jedną porcję także przy oszczędzaniu danych, bez czekania na scroll.
  React.useLayoutEffect(() => {
    const el = scroller.current;
    if (!el || !okna || granica === undefined || naDole.current || cel.current || pam.current.mysz != null || document.hidden) return;
    if (el.scrollTop <= 1 && el.scrollHeight > el.clientHeight + 8) wczesniej(false, true);
  }, [zmianaOkna, granica, pierwsza, !!od, os?.laduje, os?.przed, !!przed]);
  useEffect(() => {
    const el = gora.current, root = scroller.current;
    if (!el || granica === undefined || !okna || !od || Zasoby.oszczednie()) return;
    let koniec = false;
    // Małe porcje montuj w ciszy. Bez kotwiczenia przeglądarki utrzymanie widoku
    // wymaga zapisu scrollTop, który może przerwać rozpęd. Zasoby.spokojnie nie śledzi
    // końca przewijania ani nie pozwala odwołać pracy po schowaniu rozmowy.
    let timer, idle;
    const zapas = () => {
      if (koniec || root.scrollTop >= 10 * root.clientHeight) return;
      if (pam.current.palce) { pam.current.wznow = zaplanuj; return; }
      const czekaj = pam.current.zapasOd - performance.now();
      if (czekaj > 0) timer = setTimeout(zaplanuj, czekaj);
      else wczesniej(false);
    };
    const zaplanuj = () => {
      // Przy ciągłym odświeżaniu Chromium potrafi wstrzymać idle do następnego
      // dotknięcia. Po upływie limitu nadal obowiązuje warunek ciszy w zapas().
      if (window.requestIdleCallback) idle = window.requestIdleCallback(zapas, { timeout: 140 });
      else timer = setTimeout(zapas, 50);
    };
    const odwolaj = () => {
      if (pam.current.wznow === zaplanuj) pam.current.wznow = null;
      clearTimeout(timer);
      if (idle != null) window.cancelIdleCallback(idle);
    };
    // Ogranicz zapas z pamięci do dziesięciu ekranów. Poza zasięgiem nie pracuje nawet zegar.
    const io = new IntersectionObserver((w) => {
      odwolaj();
      if (!koniec && w.some((x) => x.isIntersecting)) zaplanuj();
    }, { root, rootMargin: "1000% 0px 0px 0px" });
    io.observe(el);
    return () => {
      koniec = true;
      io.disconnect();
      odwolaj();
    };
  }, [granica, id, !!przed, pierwsza, !!od, !!blad]);

  // upuszczone pliki gdziekolwiek w wątku trafiają do kompozytora
  const [nad, setNad] = useState(false);
  const zPlikami = (e) => e.dataTransfer && [...(e.dataTransfer.types || [])].includes("Files");
  const upusc = (e) => {
    if (!zPlikami(e)) return;
    e.preventDefault();
    setNad(false);
    akcje.doKompozytora(id, { pliki: [...e.dataTransfer.files], fokus: true });
  };

  // ctx stały między renderami (ElementOsi jest memo): nowy tylko przy zmianie wątku, ustawień albo języka; liczony
  // przed wczesnym returnem błędu (inaczej błąd ładowania wątku zmienia liczbę hooków i React gasi cały panel)
  const pl = isPL();
  const ctx = useMemo(() => ({ watek: id, k: id, koordynator, szczegoly, panel, pl, rozmowca, karta }),
    [id, koordynator, szczegoly, panel, pl, rozmowca, karta]);
  const widacDol = granica !== undefined && pokazDol;
  const przyciskDol = useMemo(() => widacDol && html`<button type="button" class="j-dodolu" onClick=${() => naDol(true)} aria-label=${T("watek.na_dol")}>
    <${Ikona} n="down" r=${18}/></button>`, [widacDol, pl]);
  if (blad) {
    return html`<${Pusto} ikona="alert" tytul=${blad.status === 404 ? T("watek.brak") : blad.tekst ? blad.tekst() : String(blad)}>
      <a class="j-link" href="#/">${T("watek.do_startu")}</a></${Pusto}>`;
  }
  const wKoszu = !!(watek && watek.usuniety_at);
  // bloki zadań poza widokiem i strona, po której są („up”, „down”): te, które obserwatorzy widzą poza ekranem, i te nad
  // oknem osi, jeszcze nienarysowane
  const poza = new Map(zespoly.filter((z) => naEkranie[z.id]?.widac === false || pozycje.indexOf(z) < od)
    .map((z) => [z.id, naEkranie[z.id]?.nieNizej === false ? "down" : "up"]));
  return html`<div class=${cx("j-watek", nad && "is-nad")} onDragOver=${(e) => { if (zPlikami(e)) { e.preventDefault(); setNad(true); } }}
      onDragLeave=${(e) => { if (!e.currentTarget.contains(e.relatedTarget)) setNad(false); }} onDrop=${upusc}>
    <div class="j-watek-s" ref=${scroller} onScroll=${naScroll} onPointerDown=${przytrzymaj}>${przed}
      <div class="j-os" role="log" aria-live="off" tabIndex="0" aria-label=${(watek && watek.tytul) || T("watek.bez_tytulu")} ref=${tresc}>
        <div ref=${gora} class="j-os-gora"></div>
        ${os && (od > 0 || os.przed) && html`<button type="button" class="j-link j-wczesniej" disabled=${os.laduje} onClick=${() => wczesniej(true)}>
          ${os.laduje ? html`<${Spinner}/>` : null}${T("os.wczesniejsze")}</button>`}
        ${!os && html`<p class="j-pasek-pusto"><${Spinner}/></p>`}
        ${os && !pozycje.length && html`<p class="j-os-pusto">${T("watek.pusty")}</p>`}
        ${(od ? pozycje.slice(od) : pozycje).map((x) => html`<${React.Fragment} key=${x.id}>
          ${granica && granica === x.id && html`<div class="j-nowe" role="separator"><span>${T("watek.nowe_od_tad")}</span></div>`}
          ${x.rodzaj === "zespol"
            ? html`<${Leniwy} pakiet="podagenci" nazwa="ZespolJarva" grupa=${x} ctx=${ctx} delegacje=${delegacje} naDole=${naDole}
                scroller=${scroller} setNaEkranie=${setNaEkranie}/>`
            : html`<${ElementOsi} x=${x} ctx=${ctx} ostatniaPrzebiegu=${ostatnie[x.przebieg_id] === x.id} tak=${tak[x.id]}/>`}</${React.Fragment}>`)}
      </div>
    </div>
    <p class="j-sr" aria-live="polite" aria-atomic="true">${ogloszenie}</p>
    <div class="j-dok" onKeyDownCapture=${odlozZapas} onInputCapture=${odlozZapas}>
      ${rozmowca && html`<${BanerRozmowcy} klucz=${rozmowca}/>`}
      ${rozmowca && html`<${PasekPodagentow} klucz=${rozmowca} watek=${id}/>`}
      ${zespoly.length > 0 && html`<${Leniwy} pakiet="podagenci" nazwa="PowrotDoZadan" grupy=${zespoly} watek=${id}
        delegacje=${delegacje} setDelegacje=${setDelegacje} poza=${poza} pokazZespol=${pokazZespol}/>`}
      ${!wKoszu && html`<${BanerTrybu} watek=${id}/>`}
      ${!wKoszu && nadKompozytorem}
      ${wKoszu ? html`<div class="j-kosz-uwaga"><${Ikona} n="trash" r=${16}/><span>${T("watek.w_koszu_opis")}</span>
          <${Przycisk} maly onClick=${() => akcje.przywroc(id)}>${T("watek.przywroc")}</${Przycisk}>${przyciskDol}</div>`
        : html`<${Kompozytor} key=${id} watek=${id} panel=${panel} koordynator=${koordynator} staly=${!!rozmowca} czat=${!!(watek && watek.czat)}
            przyciskDol=${przyciskDol} proba=${Os.probna(id, watek)}/>`}
    </div>
  </div>`;
}

// pasek nad kompozytorem w rozmowie z rozmówcą: sesja w terminalu, kolejka w skrzynce albo rozmówca niedostępny
// (centrum §6: „nigdy ciche czekanie”; po 2 min jedno powiadomienie przeglądarki z 30-pasek.js)
function BanerRozmowcy({ klucz }) {
  const r = useSklep((s) => s.rozmowcy.find((x) => x.klucz === klucz));
  if (!r || !["terminal", "kolejka", "offline"].includes(r.stan)) return null;
  const tekst = r.stan === "offline" ? T("rozm.baner_offline", { powod: r.powod || T("rozm.offline") })
    : T(r.stan === "terminal" ? "rozm.baner_terminal" : "rozm.baner_kolejka", { n: r.czeka || 0 });
  return html`<div class=${cx("j-baner-rozm", `is-${r.stan}`)} role="status">
    <b><${LiniaStanu} r=${r} podglad=${false}/></b><span>${tekst}</span></div>`;
}

// pasek nad kompozytorem, gdy rozmowa idzie w trybie lekkim (bez narzędzi floty); pełny tryb nie ma ostrzeżenia
function BanerTrybu({ watek }) {
  const info = useSklep((s) => (s.tryby || {})[watek] || null);
  if (!info || !info.lokalny || info.tryb !== "lekki") return null;
  const przelacz = () => Komendy.wykonaj({ watek, tekst: "/tryb pelny" }).catch((e) => akcje._blad(e));
  return html`<div class="j-baner-rozm j-baner-tryb is-lekki" role="status">
    <span>${isPL() ? info.powod : info.powod_en || info.powod}</span>
    <span class="j-rozpych"></span>
    <button type="button" class="j-link" onClick=${przelacz}>${T("tryb.przelacz_pelny")}</button></div>`;
}

// nagłówek rozmowy z rozmówcą: znak agenta ze stanem, nazwa w kroju nagłówków, opis, z prawej sygnał stanu (kwadrat
// i słowo, czerwień = pracuje) i „wspólna rozmowa” z kanałami jednej historii, gdy poza panelem jest terminal
function NaglowekRozmowcy({ klucz }) {
  const r = useSklep((s) => s.rozmowcy.find((x) => x.klucz === klucz));
  // agent z aplikacją z własną stroną (manifest `strona`): z rozmowy wraca się do niej przyciskiem w nagłówku
  const apl = useSklep((s) => (r ? s.aplikacje.find((a) => a.agent === r.cel && a.strona) || null : null));
  if (!r) return null;
  const opis = (!isPL() && r.opis_en) || r.opis, st = stanRozmowcy(r);
  const kanaly = ["panel", r.zaplecze === "omp" && "terminal"].filter(Boolean);
  return html`<${AwatarRozmowcy} r=${r} rozmiar=${32}/>
    <div class="j-gora-rozm"><h1 class="j-gora-t" tabIndex="-1">${nazwaRozmowcy(r)}</h1>
      ${opis && html`<p class="j-gora-opis">${opis}</p>`}</div>
    <span class=${`j-sygn ${klasaStanu(st)}`} title=${st === "w_tle" ? tytulyPrac(r.powod) : undefined}><i aria-hidden="true"></i>${slowoStanu(r)}</span>
    ${kanaly.length > 1 && html`<span class="j-wspolna" title=${T("rozm.wspolna_opis")}><span class="j-wspolna-t">${T("rozm.wspolna")}</span><small>${kanaly.join(" · ")}</small></span>`}
    ${apl && html`<a class="j-gora-apl" href=${Trasa.zbuduj({ widok: "app", agent: r.cel })} aria-label=${T("rozm.do_aplikacji")}
      style=${{ "--apl": apl.akcent || "var(--j-uwaga)" }}><span aria-hidden="true">${apl.ikona}</span><span class="j-gora-apl-t">${T("rozm.do_aplikacji")}</span></a>`}
    ${r.watek_id && html`<${MenuRozmowcy} watekId=${r.watek_id}/>`}`;
}

// ------------------------------------------------------------------------------------------------- nagłówek wątku
// tytuł do zmiany w miejscu: Enter zapisuje, Esc wraca, pusty tytuł nie przechodzi (serwer też go odrzuca)
// fokusPo: selektor, na który wraca fokus po zapisie albo Esc (wiersz listy, nagłówek wątku)
function EdycjaTytulu({ watek, onKoniec, klasa, fokusPo }) {
  const [t, setT] = useState(watek.tytul || "");
  const ref = useRef(null), klawisz = useRef(false);
  useEffect(() => { if (ref.current) { ref.current.focus(); ref.current.select(); } }, []);
  // fokus wraca tylko po Enter/Esc; klik gdzie indziej zostawia go tam, gdzie właściciel kliknął
  const koniec = () => { if (fokusPo && (klawisz.current || ref.current === document.activeElement)) Fokus.odloz(fokusPo); onKoniec(); };
  const zapisz = async () => {
    const nowy = t.trim().slice(0, 120);
    koniec();
    if (nowy && nowy !== watek.tytul) await akcje.zmienWatek(watek.id, { tytul: nowy });
  };
  return html`<input ref=${ref} class=${cx("j-tytul-pole", klasa)} value=${t} maxLength="120" aria-label=${T("watek.zmien_nazwe")}
    onInput=${(e) => setT(e.target.value)} onBlur=${zapisz}
    onKeyDown=${(e) => {
      if (e.key === "Enter") { e.preventDefault(); klawisz.current = true; e.currentTarget.blur(); }
      if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); setT(watek.tytul || ""); koniec(); }
    }}/>`;
}

// stała rozmowa z rozmówcą (#/o/<klucz>) nie ma menu wątku (nazwy, kosza), więc eksport całej historii i poziom
// szczegółów pracy mają tu własne „Więcej” (30.11: pierwsza osoba spoza nas nie miała jak wysłać nam rozmowy z Jarvem)
function MenuRozmowcy({ watekId }) {
  const [kotwica, setKotwica] = useState(null);
  const szczegoly = useSklep((s) => s.ustawienia.szczegoly);
  const pozycje = [
    { id: "eksport", ikona: "dl", tekst: T("watek.eksportuj"), akcja: () => akcje.eksport(watekId) },
    { id: "szczegoly", ikona: "spark", tekst: T(szczegoly ? "watek.prosty" : "watek.szczegoly"),
      akcja: () => sklep.zmien("ustawienia", { szczegoly: !szczegoly }) }];
  return html`<${Przycisk} rodzaj="cichy" ikona="more" etykieta=${T("watek.menu")} aria-haspopup="menu"
      aria-expanded=${kotwica ? "true" : "false"} onClick=${(e) => setKotwica(e.currentTarget)}/>
    ${kotwica && html`<${Menu} kotwica=${kotwica} etykieta=${T("watek.menu")} pozycje=${pozycje} onZamknij=${() => setKotwica(null)}/>`}`;
}

function MenuWatku({ watek, onZmienNazwe }) {
  const [kotwica, setKotwica] = useState(null);
  const szczegoly = useSklep((s) => s.ustawienia.szczegoly);
  const pozycje = pozycjeMenuWatku(watek, { onZmienNazwe });
  // wąski ekran: koło zębate z nagłówka wątku jest tutaj (mniej ikon w nagłówku telefonu)
  if (window.innerWidth < 1024) {
    pozycje.push({ oddzielnik: true }, { id: "ustawienia", ikona: "gear", tekst: T("pasek.ustawienia"),
      akcja: () => Trasa.idz({ widok: "ustawienia" }) });
  }
  pozycje.splice(watek.usuniety_at ? 0 : 2, 0,
    { id: "szczegoly", ikona: "spark", tekst: T(szczegoly ? "watek.prosty" : "watek.szczegoly"),
      akcja: () => sklep.zmien("ustawienia", { szczegoly: !szczegoly }) },
    { id: "eksport", ikona: "dl", tekst: T("watek.eksportuj"), akcja: () => akcje.eksport(watek.id) });
  return html`<${Przycisk} rodzaj="cichy" ikona="more" etykieta=${T("watek.menu")} aria-haspopup="menu"
      aria-expanded=${kotwica ? "true" : "false"} onClick=${(e) => setKotwica(e.currentTarget)}/>
    ${kotwica && html`<${Menu} kotwica=${kotwica} etykieta=${T("watek.menu")} pozycje=${pozycje} onZamknij=${() => setKotwica(null)}/>`}`;
}

// ------------------------------------------------------------------------------------------------- okno pytań
// praca w toku przy archiwum lub koszu (zatrzymać czy pozwolić skończyć), wysyłka do wielu agentów i trwałe usunięcie
function OknoPytania() {
  const p = useSklep((s) => s.pytanie);
  if (!p) return null;
  const nie = () => p.odpowiedz(null);
  if (p.rodzaj === "praca") {
    const d = p.dane || {};
    const n = (d.przebiegi || []).length + (d.karty || []).length;
    return html`<${Okno} tytul=${T("pytanie.praca_t")} onZamknij=${nie} stopka=${html`
      <${Przycisk} rodzaj="cichy" onClick=${nie}>${T("ui.anuluj")}</${Przycisk}>
      <${Przycisk} onClick=${() => p.odpowiedz("zostaw")}>${T("pytanie.zostaw")}</${Przycisk}>
      <${Przycisk} rodzaj="mocny" data-fokus="" onClick=${() => p.odpowiedz("zatrzymaj")}>${T("pytanie.zatrzymaj")}</${Przycisk}>`}>
      <p class="j-okno-p">${T("pytanie.praca", { n: Math.max(1, n) })}</p></${Okno}>`;
  }
  if (p.rodzaj === "wielu") {
    return html`<${Okno} tytul=${T("pytanie.wielu_t", { n: (p.dane || {}).n || 0 })} onZamknij=${nie} stopka=${html`
      <${Przycisk} rodzaj="cichy" onClick=${nie}>${T("ui.anuluj")}</${Przycisk}>
      <${Przycisk} rodzaj="mocny" data-fokus="" onClick=${() => p.odpowiedz(true)}>${T("kompozytor.wyslij")}</${Przycisk}>`}>
      <p class="j-okno-p">${T("pytanie.wielu_opis")}</p></${Okno}>`;
  }
  return html`<${Okno} tytul=${T("pytanie.usun_t")} onZamknij=${nie} stopka=${html`
    <${Przycisk} rodzaj="cichy" data-fokus="" onClick=${nie}>${T("ui.anuluj")}</${Przycisk}>
    <${Przycisk} rodzaj="niebezpieczny" ikona="trash" onClick=${() => p.odpowiedz(true)}>${T("pytanie.usun")}</${Przycisk}>`}>
    <p class="j-okno-p">${T("pytanie.usun_opis")}</p></${Okno}>`;
}
