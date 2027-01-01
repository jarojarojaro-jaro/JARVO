// Kompozytor (docs/HQ.md „Aplikacja”, §13.11): pole wiadomości z wyborem adresata na jedną wiadomość (ChipAdresata:
// „Do: Jarvo” albo „Do: Web · tylko ta wiadomość”, × i Esc anulują, po wysłaniu wraca „Do: Jarvo”; w nowej rozmowie
// i w zwykłej rozmowie na górze listy „Zwykła rozmowa”, a wybór „Do:” nowej rozmowy zostaje na urządzeniu), podpowiedziami
// @wzmianek (listbox, strzałki, Enter/Tab, Esc), załącznikami (przycisk, wklejenie, przeciągnięcie; obrazy jako data URL,
// reszta przez /upload), szkicem na wątek, Enter = wyślij, Shift+Enter = nowa linia, ↑ w pustym polu = ostatnia własna
// wiadomość, paskiem trwającej pracy z „Zatrzymaj” i Esc Esc (stop wszystkich prac wątku), komendami po „/” (menu
// MenuKomend, wykonanie przez POST /komendy, nigdy jako wiadomość do agenta; 33-komendy.js).

const ZAL_OBRAZ = /^image\/(png|jpeg|webp|gif)$/;
const ZAL_PLIKI_MAKS = 8, ZAL_OBRAZY_MAKS = 4, ZAL_OBRAZY_BAJTY = 7000000, ZAL_PLIK_BAJTY = 50 * 1024 * 1024;

const uchwytAgenta = (a) => a.handle || Wzmianki.aliasyAgenta(a)[0] || a.name;
// „Zwykła rozmowa” (docs/HQ.md „Zwykła rozmowa”, Pisanie.CZAT); ostatni wybór „Do:” nowej rozmowy w DO_PAMIEC
const DO_CZAT = Pisanie.CZAT, DO_PAMIEC = "jarvo.do.v1";
const nazwaDo = (n) => (n === DO_CZAT ? T("czat.nazwa") : nazwaAgenta(n));
const ZnakDo = ({ n, r }) => (n === DO_CZAT ? html`<${Ikona} n="spark" r=${r - 6}/>`
  : html`<${Awatar} agent=${sklep.stan().agenci[n] || { name: n }} r=${r}/>`);

// agenci floty w kolejności z /app (koordynator pierwszy), bez archiwalnych
function useAgenciFloty(koordynator) {
  const agenci = useSklep((s) => s.agenci);
  const kolejnosc = useSklep((s) => s.kolejnosc);
  return useMemo(() => {
    const l = kolejnosc.map((n) => agenci[n]).filter((a) => a && a.stan !== "archiwum");
    l.sort((a, b) => (b.name === koordynator) - (a.name === koordynator));
    return l;
  }, [agenci, kolejnosc, koordynator]);
}

function zapiszSzkic(k, tekst, pliki) {
  sklep.ustaw((s) => {
    // Odmontowanie po usunięciu otwartej próby nie odtwarza właśnie usuniętego szkicu.
    if (k.startsWith("wp_") && k !== "wp_nowa" && !s.watki[k]) return s;
    const sz = { ...s.szkice };
    if (String(tekst || "").trim() || (pliki && pliki.length)) sz[k] = { tekst, pliki, ts: Date.now() / 1000 };
    else if (sz[k]) delete sz[k];
    else return s;
    return { ...s, szkice: sz };
  });
}

// Wyłącznie lokalny model wektorów. Zmiana rozmowy lub adresata unieważnia wysłany szkic.
function useSzkicPamieci(tekst, agent, watek) {
  const okno = useRef(null);
  const wyczysc = () => {
    const o = okno.current;
    if (o) api.szkic({ klucz: o.klucz, nr: ++o.nr, tekst: "" });
    okno.current = null;
  };
  useEffect(() => wyczysc, [agent, watek]);
  const t = tekst.trim();
  useEffect(() => {
    if (!agent || t.startsWith("/") || t.length > 4096 || !/\S+\s+\S+\s+\S+/.test(t) || poufnySzkic(t)) {
      wyczysc();
      return undefined;
    }
    const timer = setTimeout(() => {
      if (!okno.current) okno.current = { klucz: Pisanie.klucz(crypto.getRandomValues(new Uint8Array(16))), nr: 0 };
      const o = okno.current;
      api.szkic({ klucz: o.klucz, nr: ++o.nr, tekst: t });
    }, 350);
    return () => clearTimeout(timer);
  }, [t, agent, watek]);
  // Nie kasuj przygotowanego wektora zanim trafi do niego wysłana wiadomość.
  return () => { okno.current = null; };
}

// ------------------------------------------------------------------------------------------------- wybór adresata
// `baza`: kto dostaje wiadomość bez wyboru (koordynator albo DO_CZAT), `rdzen`: wybór, który znaczy „bez wyboru”
function ChipAdresata({ wybor, koordynator, baza, rdzen, opcje, onWybierz }) {
  const [otwarte, setOtwarte] = useState(false);
  const [i, setI] = useState(0);
  const btn = useRef(null), lista = useRef(null);
  const id = useIdJarvo();
  const zamknij = () => setOtwarte(false);
  useWarstwa(otwarte, zamknij, lista, { pulapka: false });
  useEffect(() => {
    if (!otwarte) return undefined;
    const obok = (e) => { if (lista.current && !lista.current.contains(e.target) && !btn.current.contains(e.target)) zamknij(); };
    const t = setTimeout(() => document.addEventListener("pointerdown", obok), 0);
    return () => { clearTimeout(t); document.removeEventListener("pointerdown", obok); };
  }, [otwarte]);
  const otworz = () => { setI(Math.max(0, opcje.findIndex((a) => a.name === (wybor.agenci[0] || baza)))); setOtwarte(true); };
  const wybierz = (a) => { zamknij(); onWybierz(a.name === rdzen ? null : a.name); };
  const klawisz = (e) => {
    if (e.key === "ArrowDown") { e.preventDefault(); setI((i + 1) % opcje.length); }
    else if (e.key === "ArrowUp") { e.preventDefault(); setI((i - 1 + opcje.length) % opcje.length); }
    else if (e.key === "Home") { e.preventDefault(); setI(0); }
    else if (e.key === "End") { e.preventDefault(); setI(opcje.length - 1); }
    else if ((e.key === "Enter" || e.key === " ") && opcje[i]) { e.preventDefault(); wybierz(opcje[i]); }
    else if (e.key === "Tab") { e.preventDefault(); zamknij(); }   // jak menu: Tab zamyka listę, fokus wraca na chip
  };
  // fokus wyszedł z listy (czytnik ekranu, kliknięcie poza nią): lista się zamyka
  const wyszedl = (e) => { if (e.relatedTarget && !e.currentTarget.contains(e.relatedTarget) && e.relatedTarget !== btn.current) zamknij(); };
  useEffect(() => {
    const ul = otwarte && lista.current, el = ul && ul.querySelector(`[data-i="${i}"]`);
    if (!el) return;
    // tylko w liście (scrollIntoView przewinąłby też oś i korzeń aplikacji)
    if (el.offsetTop < ul.scrollTop) ul.scrollTop = el.offsetTop;
    else if (el.offsetTop + el.offsetHeight > ul.scrollTop + ul.clientHeight) ul.scrollTop = el.offsetTop + el.offsetHeight - ul.clientHeight;
  }, [i, otwarte]);
  const jeden = wybor.zrodlo != null;
  const glowny = jeden ? wybor.agenci[0] : baza;
  return html`<span class=${cx("j-do", jeden && "is-jeden")}>
    <button type="button" class="j-do-b" ref=${btn} data-agent=${glowny} aria-haspopup="listbox" aria-expanded=${String(otwarte)}
      aria-controls=${otwarte ? id : undefined} title=${T("kompozytor.do_opis")} onClick=${() => (otwarte ? zamknij() : otworz())}>
      <span class="j-do-l">${T("kompozytor.do")}</span><${ZnakDo} n=${glowny} r=${20}/><b>${(jeden ? wybor.agenci : [baza]).map(nazwaDo).join(", ")}</b>
      ${jeden ? html`<span class="j-do-jeden">· ${T("kompozytor.tylko_ta")}</span>` : html`<${Ikona} n="down" r=${14}/>`}
    </button>
    ${wybor.zrodlo === "wybor" && html`<button type="button" class="j-do-x" aria-label=${T("kompozytor.anuluj_wybor")}
      title=${T("kompozytor.anuluj_wybor")} onClick=${() => onWybierz(null)}><${Ikona} n="x" r=${14}/></button>`}
    ${otwarte && html`<ul class="j-lista-ag" role="listbox" id=${id} ref=${lista} tabIndex="-1" aria-label=${T("kompozytor.do_opis")} onBlur=${wyszedl}
        aria-activedescendant=${`${id}-${i}`} onKeyDown=${klawisz} data-fokus="">
      ${opcje.map((a, n) => html`<li key=${a.name} id=${`${id}-${n}`} data-i=${n} data-agent=${a.name} role="option" aria-selected=${String(n === i)}
          class=${cx("j-opcja-ag", n === i && "is-aktywna", a.name === DO_CZAT && "is-czat")} onMouseMove=${() => n !== i && setI(n)} onClick=${() => wybierz(a)}>
        <${ZnakDo} n=${a.name} r=${26}/><span class="j-opcja-t"><b>${nazwaDo(a.name)}</b>
          <small>${a.name === DO_CZAT ? T("czat.opis") : a.name === koordynator && baza === koordynator ? T("kompozytor.koordynuje") : rolaAgenta(a)}</small></span>
        ${a.name !== DO_CZAT && html`<span class="j-opcja-u">@${uchwytAgenta(a)}</span>`}</li>`)}
    </ul>`}
  </span>`;
}

// ------------------------------------------------------------------------------------------------- załączniki
function ZalacznikiKompozytora({ obrazy, pliki, wgrywa, onUsunObraz, onUsunPlik }) {
  if (!obrazy.length && !pliki.length && !wgrywa) return null;
  return html`<ul class="j-zal" aria-label=${T("zal.etykieta")}>
    ${obrazy.map((o) => html`<li key=${o.id} class="j-zal-p is-obraz"><img src=${o.dane} alt=""/><span class="j-zal-n">${o.nazwa}</span>
      <button type="button" class="j-zal-x" aria-label=${T("zal.usun", { nazwa: o.nazwa })} onClick=${() => onUsunObraz(o.id)}><${Ikona} n="x" r=${12}/></button></li>`)}
    ${pliki.map((p) => html`<li key=${p.path} class="j-zal-p"><${Ikona} n="clip" r=${14}/><span class="j-zal-n" title=${p.path}>${p.name}</span>
      <span class="j-zal-r">${bytes(p.size)}</span>
      <button type="button" class="j-zal-x" aria-label=${T("zal.usun", { nazwa: p.name })} onClick=${() => onUsunPlik(p.path)}><${Ikona} n="x" r=${12}/></button></li>`)}
    ${wgrywa > 0 && html`<li class="j-zal-p is-wgrywa"><${Spinner}/><span class="j-zal-n">${T("zal.wgrywam", { n: wgrywa })}</span></li>`}
  </ul>`;
}

// ------------------------------------------------------------------------------------------------- pasek pracy
// żywy moduł TARS nad kompozytorem: znak z czerwoną krawędzią, kto, co robi teraz (ostatni krok albo stan), czas, Zatrzymaj.
// Pokazuje przebieg, który pracuje (Os.wiodacy), a jego ostatni krok czyta ze sklepu: lista `przebiegi` (Os.rowneAktywne)
// nie zmienia się przy krokach.
function PasekNaZywo({ przebiegi, watek }) {
  const teraz = useTeraz(1000, przebiegi.length > 0);
  const [stop, setStop] = useState(false);
  const p = Os.wiodacy(przebiegi);
  const zywy = useSklep((s) => {
    const q = p && s.przebiegi[p.id];
    if (!q) return null;
    const mysli = Os.trwaMysl(q.kroki);
    return {
      mysli, gen: Os.postepGenerowania(q, teraz),
      skrot: q.postep?.prefill_total && Os.czekaNaOdczyt(q)
        ? `${Math.floor(100 * q.postep.prefill_n / q.postep.prefill_total)}%` : Os.tempoPaska(q, teraz),
      krok: !mysli && q.stan === "pracuje" ? Os.krokiPodsumowanie(q.kroki).ostatni : null,
    };
  }, plytko);
  const krok = zywy && zywy.krok;
  const postepCzytania = useSklep((s) => {
    if (!p || !s.reaktor?.ok || Date.now() - s.reaktor.ts > 5000 || !Os.mozeCzytacReaktor(s.przebiegi[p.id])) return null;
    return Os.postepCzytania(s.reaktor.llm);
  });
  // sama prośba o zgodę: karta w wątku mówi wszystko, pasek by ją powtarzał (Esc Esc dalej zatrzymuje)
  if (!przebiegi.length || przebiegi.every((x) => x.stan === "czeka_na_zgode")) return null;
  const gen = !postepCzytania && zywy ? zywy.gen : null;
  const trwa = !!(krok && krok.czas_ms == null);
  const krokEl = krok && html`<b>${czasownik(krok)}</b>`;
  const tekstPaska = trwa ? (krok.generuje && gen ? html`${krokEl} · ${gen}` : krokEl) : (postepCzytania || gen || krokEl || stanPracy(p));
  const skrot = gen && (!trwa || krok.generuje) && zywy.skrot;
  const tytulPaska = trwa ? [czasownik(krok), gen].filter(Boolean).join(" · ") : postepCzytania || gen || undefined;
  const od = p.przyjety_at || p.utworzony_at;
  const czas = Czas.trwanie(teraz - od);
  let wKolejce = 0;
  for (const q of przebiegi) if (q !== p && Os.czekaWiadomosc(q)) wKolejce++;
  const inne = przebiegi.length - 1 - wKolejce;
  const zatrzymuje = stop || przebiegi.every((x) => x.stan === "zatrzymywanie");
  const zatrzymaj = async () => { setStop(true); try { await akcje.zatrzymaj(watek); } finally { setStop(false); } };
  // urządzenie z tej tury, a gdy jeszcze go nie ma: ostatnie z rozmowy w ostatnich 30 min (przycisk nie znika)
  const urzadzenie = przebiegi.map((x) => NaZywo.ostatnie(x.kroki)).find(Boolean)
    || NaZywo.ostatnieWatku(Object.values(sklep.stan().przebiegi || {}), watek, teraz - 1800);
  return html`<div class="j-zywo" role="group" aria-label=${T("zywo.etykieta")}>
    <span class="j-zywo-z"><${ZnakDo} n=${p.czat ? DO_CZAT : p.agent} r=${22}/></span>
    <b class="j-zywo-n">${nazwaTury(p.agent, p.czat)}</b>
    <span class="j-zywo-t" title=${tytulPaska}>
      ${skrot ? html`<span class="j-zywo-opis">${tekstPaska}</span><b class="j-zywo-tempo">${skrot}</b>` : tekstPaska}${inne ? ` · ${T("zywo.i_inni", { n: inne })}` : ""}${wKolejce ? ` · ${T("zywo.w_kolejce", { n: wKolejce })}` : ""}
    </span>
    ${od ? html`<span class="j-zywo-c">${Os.czekaWiadomosc(p) ? czas : T("zywo.czas_tury", { czas })}</span>` : null}
    <${PrzyciskNaZywo} urz=${urzadzenie}/>
    <${Przycisk} maly rodzaj="cichy" ikona="stop" disabled=${zatrzymuje} onClick=${zatrzymaj} podpowiedz=${T("zywo.esc")}>
      ${T(zatrzymuje ? "zywo.zatrzymuje" : "zywo.zatrzymaj")}</${Przycisk}>
  </div>`;
}
// wiadomość do sesji omp czeka w skrzynce (przyjęta, powód terminal albo kolejka): „w terminalu” zamiast „Przyjęte”;
// tura sesji bez wiadomości z panelu (`tlo`): zdanie, czemu agent pracuje
const stanPracy = (p) => (p.tlo && p.stan === "pracuje" ? opisTla(p) : p.stan === "przyjety" && (p.powod === "terminal" || p.powod === "kolejka")
  ? T(p.powod === "terminal" ? "zywo.terminal" : "zywo.kolejka")
  : T(p.stan === "czeka_na_ture" && p.powod === "streszczanie" ? "przebieg.streszczanie" : `przebieg.${p.stan}`));

// ------------------------------------------------------------------------------------------------- kompozytor
// memo: wątek rysuje się przy każdej delcie strumienia, a pole z paskiem pracy nie ma po co (jego dane to props i sklep)
// `staly`: rozmowa z rozmówcą (Operator, Jarvo, Kernel…) idzie zawsze do niego: bez wyboru „Do:” i bez kierowania
// wzmianką (23.11 właściciel: „w tych czatach wybór, do kogo wiadomość, wypierdolmy; zawsze jest do danego agenta”).
// `czat`: zwykła rozmowa: bez wyboru wiadomość idzie do modelu (DO_CZAT), agenta woła wybór albo wiodąca @wzmianka
// `proba`: rozmowa próbna (docs/HQ.md): nowa zakłada wątek `wp_…`
const Kompozytor = React.memo(function KompozytorW({ watek = null, panel = 0, koordynator = "jarvo", start = false, staly = false, czat: czatWatku = false, proba = false, przyciskDol = null }) {
  const k = Pisanie.kluczPola(watek, proba);
  const kluczA = `${panel}:${k}`;
  const brama = useSklep((s) => (s.gotowosc && s.gotowosc.brama) || null);
  const aktywne = useSklep((s) => (watek ? Os.doZatrzymania(Object.values(s.przebiegi).filter((p) => p.watek_id === watek)) : []), Os.rowneAktywne);
  const agenci = useAgenciFloty(koordynator);
  // nowa rozmowa: bez wyboru w sklepie ostatni wybór „Do:” z tego urządzenia (agent, który zniknął, = koordynator)
  // (`null` w sklepie = wybór cofnięty tutaj: inna wartość niż brak wyboru, więc pole przerysowuje się od razu)
  const wSklepie = useSklep((s) => s.adresaci[kluczA]);
  const wybrany = wSklepie !== undefined || watek || proba ? wSklepie || null : Pisanie.zapamietany(Pamiec.wez(DO_PAMIEC, null), agenci);
  const czat = czatWatku || (!watek && wybrany === DO_CZAT);
  const baza = czat ? DO_CZAT : koordynator;
  const rdzen = czatWatku ? DO_CZAT : koordynator;
  const opcje = useMemo(() => (!watek || czatWatku ? [{ name: DO_CZAT }, ...agenci] : agenci), [watek, czatWatku, agenci]);
  const aliasy = useMemo(() => Wzmianki.mapaAliasow(agenci), [agenci]);
  const nazwy = useMemo(() => Wzmianki.nazwyAgentow(agenci), [agenci]);
  const szkic = useMemo(() => sklep.stan().szkice[k] || {}, [k]);
  const znanySzkic = useRef(sklep.stan().szkice[k]);
  const [tekst, setTekst] = useState(szkic.tekst || "");
  const [kompozycja, setKompozycja] = useState(false);
  const [pliki, setPliki] = useState(szkic.pliki || []);
  const [obrazy, setObrazy] = useState([]);
  const [wgrywa, setWgrywa] = useState(0);
  const [wzm, setWzm] = useState(null);
  const [uwaga, setUwaga] = useState(null);
  const [nad, setNad] = useState(false);
  const pole = useRef(null), wybierak = useRef(null), esc = useRef(0), czasUwagi = useRef(0);
  const stan = useRef({});
  stan.current = { tekst, pliki, obrazy, wybrany, wgrywa };
  const id = useIdJarvo();

  const a = useMemo(() => (staly ? Pisanie.adresat("", null, aliasy, koordynator, nazwy)
    : Pisanie.adresat(tekst, wybrany === DO_CZAT ? null : wybrany, aliasy, baza, nazwy)), [staly, tekst, wybrany, aliasy, baza, koordynator, nazwy]);
  const wyslanoSzkic = useSzkicPamieci(kompozycja ? "" : tekst, !proba && !k.startsWith("wp_") && a.agenci.length === 1 && a.agenci[0] !== DO_CZAT ? a.agenci[0] : null, watek);
  const ustawWybor = (agent) => {
    sklep.zmien("adresaci", { [kluczA]: agent || null });
    if (!watek && !proba) Pamiec.daj(DO_PAMIEC, agent || null);
  };
  const pokazUwage = (t, zle = false, ms = 4000) => {
    clearTimeout(czasUwagi.current);
    setUwaga({ t, zle });
    czasUwagi.current = setTimeout(() => setUwaga(null), ms);
  };

  // ------------------------------------------------------------------- komendy po „/” (33-komendy.js)
  // adresat komendy: wybrany chipem na tę wiadomość, inaczej serwer bierze koordynatora albo rozmówcę wątku
  const agentKom = (a.zrodlo === "wybor" && a.adresaci && a.adresaci[0]) || (watek ? null : koordynator);
  const jestKom = tekst.trimStart().startsWith("/");
  const qKom = Komendy.pisana(tekst);
  const [katKom, setKatKom] = useState(null);
  const [iKom, setIKom] = useState(0);
  const [komZamkniete, setKomZamkniete] = useState(false);
  const [wynikStart, setWynikStart] = useState(null);
  useEffect(() => {
    if (!jestKom) return undefined;
    let zywy = true;
    Komendy.katalog(watek, agentKom).then((x) => { if (zywy) setKatKom(x); }, () => { /* menu bez katalogu: Enter i tak wykona */ });
    return () => { zywy = false; };
  }, [jestKom, watek, agentKom]);
  const podpKom = useMemo(() => (qKom != null && !komZamkniete && katKom ? Komendy.podpowiedzi(katKom.komendy, qKom) : []),
    [qKom, komZamkniete, katKom]);
  const iK = Math.min(iKom, Math.max(0, podpKom.length - 1));
  // komenda nigdy nie idzie do agenta: POST /komendy, wynik w rozmowie (na starcie karta nad polem)
  const wykonajKomende = async (t) => {
    if (stan.current.pliki.length || stan.current.obrazy.length) { pokazUwage(T("komendy.bez_plikow"), true, 6000); return; }
    setTekst(""); setWzm(null); setKomZamkniete(false); setIKom(0);
    stan.current = { ...stan.current, tekst: "" };
    zapiszSzkic(k, "", stan.current.pliki);
    pokazUwage(T("komendy.wykonuje", { komenda: t.split(/\s+/)[0] }), false, 20000);
    try {
      const odp = await Komendy.wykonaj({ watek, agent: agentKom, tekst: t });
      clearTimeout(czasUwagi.current);
      setUwaga(null);
      if (!watek && odp && odp.wynik) setWynikStart(odp.wynik);
    } catch (e) {
      pokazUwage(T("komendy.blad", { blad: e && e.tekst ? e.tekst() : String(e) }), true, 8000);
      if (!stan.current.tekst) setTekst(t);
    }
  };
  const dopiszKomende = (c) => {
    const t = `/${c.nazwa} `;
    setTekst(t);
    requestAnimationFrame(() => { const el = pole.current; if (el) { el.focus(); el.setSelectionRange(t.length, t.length); } });
  };

  // szkic tego wątku: zapis po chwili bez pisania i przy wyjściu z wątku; wybór adresata nie przechodzi na inny wątek
  useEffect(() => {
    if (kompozycja) return;
    const t = setTimeout(() => zapiszSzkic(k, tekst, pliki), 400);
    return () => clearTimeout(t);
  }, [tekst, pliki, k, kompozycja]);
  // Schowana rozmowa zostaje zamontowana (React.Activity, 90-app.js): przy pokazaniu pole bierze szkic, który ktoś dopisał
  // w tym czasie („Odpowiedz” w Aktualizacjach, „Edytuj” w Mózgu), zanim zapis wyżej nadpisze go starym tekstem.
  React.useLayoutEffect(() => {
    const sz = sklep.stan().szkice[k];
    if (sz && sz !== znanySzkic.current) setTekst(sz.tekst || "");
  }, [k]);
  useEffect(() => () => {
    clearTimeout(czasUwagi.current);
    zapiszSzkic(k, stan.current.tekst, stan.current.pliki);
    znanySzkic.current = sklep.stan().szkice[k];
    if (sklep.stan().adresaci[kluczA] !== undefined) sklep.zmien("adresaci", { [kluczA]: undefined });
  }, [k]);

  // wysokość pola rośnie z treścią (do max-height w CSS)
  React.useLayoutEffect(() => {
    const el = pole.current;
    if (!el) return;
    el.style.height = "auto";
    // Po Enter wysokość pustego pola ustala CSS. Odczyt scrollHeight wymusiłby układ całej nowej wiadomości.
    if (tekst) el.style.height = `${el.scrollHeight}px`;
  }, [tekst, !!przyciskDol]);
  // Strzałka zwęża pole, klawiatura je skraca. Przy zmianie wymiarów zachowaj widoczny koniec
  // edytowanego tekstu, nie przesuwając kursora ani zaznaczenia w środku szkicu.
  useEffect(() => {
    const el = pole.current;
    if (!el || !window.ResizeObserver) return;
    let wysokosc = 0;
    const ro = new ResizeObserver(() => {
      const stara = wysokosc;
      wysokosc = el.clientHeight;
      if (el !== document.activeElement || !el.value) return;
      const koniec = el.scrollHeight;
      // Przy zaznaczeniu i otwieraniu klawiatury trzymaj dół tylko wtedy, gdy już był widoczny.
      if (el.selectionStart === el.value.length || (wysokosc < stara && el.scrollTop + stara >= koniec - 1)) {
        el.scrollTop = koniec;
      }
    });
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  // ------------------------------------------------------------------- załączniki
  const dodajPliki = async (lista) => {
    const zaDuzo = [];
    for (const f of [...(lista || [])]) {
      if (ZAL_OBRAZ.test(f.type || "")) {
        if (stan.current.obrazy.length >= ZAL_OBRAZY_MAKS) { zaDuzo.push(f.name || "obraz"); continue; }
        try {
          const dane = await imageDataUrl(f);
          const suma = stan.current.obrazy.reduce((s, o) => s + o.dane.length, 0) + dane.length;
          if (suma > ZAL_OBRAZY_BAJTY) { pokazUwage(T("zal.obrazy_za_duze"), true); continue; }
          const o = { id: `${Date.now()}-${Math.random().toString(36).slice(2, 7)}`, nazwa: f.name || "obraz", dane };
          stan.current.obrazy = stan.current.obrazy.concat([o]);
          setObrazy((x) => x.concat([o]));
        } catch (_) { pokazUwage(T("zal.zly_obraz", { nazwa: f.name || "obraz" }), true); }
        continue;
      }
      if (f.size > ZAL_PLIK_BAJTY) { pokazUwage(T("zal.za_duzy", { nazwa: f.name, mb: 50 }), true); continue; }
      if (!f.size) { pokazUwage(T("zal.pusty", { nazwa: f.name }), true); continue; }
      if (stan.current.pliki.length >= ZAL_PLIKI_MAKS) { pokazUwage(T("zal.za_duzo", { n: ZAL_PLIKI_MAKS }), true); continue; }
      setWgrywa((n) => n + 1);
      try {
        const e = await api.upload(f);
        const p = { path: e.path, name: e.name || f.name, size: e.size != null ? e.size : f.size, kind: e.kind || kindOf(e.path) };
        stan.current.pliki = stan.current.pliki.concat([p]);
        setPliki((x) => x.concat([p]));
      } catch (err) {
        pokazUwage(T("zal.nie_wgrano", { nazwa: f.name, blad: err.message || "" }), true, 7000);
      } finally { setWgrywa((n) => n - 1); }
    }
    if (zaDuzo.length) pokazUwage(T("zal.za_duzo_obrazow", { n: ZAL_OBRAZY_MAKS, nazwy: zaDuzo.join(", ") }), true, 7000);
  };

  // Odpowiedz, przywrócony tekst nieudanej wiadomości, pliki upuszczone na wątek (akcje.doKompozytora)
  useEffect(() => {
    const f = (e) => {
      const d = e.detail || {};
      if (d.k !== k) return;
      if (d.tekst != null && (!d.tylkoPusty || !stan.current.tekst.trim())) setTekst(d.tekst);
      if (d.pliki) dodajPliki(d.pliki);
      if (d.fokus || d.tekst != null) requestAnimationFrame(() => pole.current && pole.current.focus());
    };
    window.addEventListener("jarvo-kompozytor", f);
    return () => window.removeEventListener("jarvo-kompozytor", f);
  }, [k]);

  // ------------------------------------------------------------------- wzmianki
  const podp = useMemo(() => (wzm ? Pisanie.podpowiedzi(agenci, wzm.q, koordynator) : []), [wzm && wzm.q, agenci, koordynator]);
  const sprawdzWzmianke = (el) => {
    const m = Pisanie.wzmiankaPrzyKursorze(el.value, el.selectionStart);
    setWzm(m ? { ...m, i: wzm && wzm.q === m.q ? wzm.i : 0 } : null);
  };
  const wybierzWzmianke = (ag) => {
    const r = Pisanie.wstawWzmianke(tekst, wzm, uchwytAgenta(ag));
    setTekst(r.tekst);
    setWzm(null);
    requestAnimationFrame(() => { const el = pole.current; if (el) { el.focus(); el.setSelectionRange(r.kursor, r.kursor); } });
  };

  // ------------------------------------------------------------------- wysyłka
  const maleOkno = useSklep((s) => {
    const t = s.tryby?.[watek || "nowa"];
    return t?.powod_kod === "lokalny_okno" ? (isPL() ? t.powod : t.powod_en) : null;
  });
  const pusta = !tekst.trim() && !pliki.length && !obrazy.length;
  const mozna = !pusta && !wgrywa;
  const wyslij = async () => {
    if (!mozna) return;
    if (Komendy.parsuj(tekst)) { wykonajKomende(tekst.trim()); return; }
    // powyżej progu WIELU (wzmianki.py i 12-wzmianki.js) pytamy, zanim praca pójdzie do kilku agentów naraz
    if (a.wielu && !(await akcje.zapytaj({ rodzaj: "wielu", dane: { n: a.agenci.length } }))) return;
    akcje.wyslij({ watek, tekst: tekst.trim(), pliki, obrazy, adresaci: a.zrodlo === "wybor" ? a.adresaci : null, koordynator, czat: !watek && czat, proba: !watek && proba }, () => {
      // Szkic zostaje do potwierdzenia modelu. Edycja, zmiana adresata, wyjście albo
      // wcześniejszy Enter w trakcie oczekiwania unieważniają tę próbę.
      const s = stan.current;
      if (!pole.current || s.tekst !== tekst || s.pliki !== pliki || s.obrazy !== obrazy || s.wybrany !== wybrany || s.wgrywa) return false;
      wyslanoSzkic();
      setTekst(""); setPliki([]); setObrazy([]); setWzm(null);
      stan.current = { tekst: "", pliki: [], obrazy: [] };
      zapiszSzkic(k, "", []);
      if (wybrany && watek) ustawWybor(null);       // nowa rozmowa: wybór „Do:” zostaje (DO_PAMIEC)
      return true;
    });
  };
  // ↑ w pustym polu: ostatnia własna wiadomość jako szkic (historia Hermesa jest tylko do dopisywania)
  const przywolaj = () => {
    const os = watek && sklep.stan().os[watek];
    const ost = os && [...os.pozycje].reverse().find((x) => x.rodzaj === "wlasciciel" && x.tekst);
    if (ost) { setTekst(ost.tekst); return true; }
    return false;
  };

  const klawisz = (e) => {
    if (e.isComposing || e.keyCode === 229) return;
    if (podpKom.length && !wzm) {
      if (e.key === "ArrowDown") { e.preventDefault(); setIKom((iK + 1) % podpKom.length); return; }
      if (e.key === "ArrowUp") { e.preventDefault(); setIKom((iK - 1 + podpKom.length) % podpKom.length); return; }
      if (e.key === "Tab") { e.preventDefault(); dopiszKomende(podpKom[iK]); return; }
      if (e.key === "Enter" && !e.shiftKey) { e.preventDefault(); wykonajKomende(`/${podpKom[iK].nazwa}`); return; }
      if (e.key === "Escape") { e.preventDefault(); setKomZamkniete(true); return; }
    }
    if (wzm && podp.length) {
      const i = wzm.i || 0;
      if (e.key === "ArrowDown") { e.preventDefault(); setWzm({ ...wzm, i: (i + 1) % podp.length }); return; }
      if (e.key === "ArrowUp") { e.preventDefault(); setWzm({ ...wzm, i: (i - 1 + podp.length) % podp.length }); return; }
      if (e.key === "Enter" || e.key === "Tab") { e.preventDefault(); wybierzWzmianke(podp[i]); return; }
      if (e.key === "Escape") { e.preventDefault(); setWzm(null); return; }
    }
    if (e.key === "Enter" && !e.shiftKey) { e.preventDefault(); wyslij(); return; }
    if ((e.key === "PageUp" || e.key === "PageDown") && !e.shiftKey && !e.altKey && !e.ctrlKey && !e.metaKey) {
      const s = e.currentTarget.closest(".j-watek")?.querySelector(".j-watek-s");   // przewija swoją rozmowę, jak w czatach
      if (s) { e.preventDefault(); s.scrollBy({ top: (e.key === "PageUp" ? -1 : 1) * s.clientHeight * 0.85, behavior: Ruch.zachowanie() }); }
      return;
    }
    if (e.key === "ArrowUp" && !tekst && !pliki.length && przywolaj()) { e.preventDefault(); return; }
    if (e.key === "Escape" && !e.defaultPrevented) {
      if (wybrany && wybrany !== DO_CZAT) { e.preventDefault(); ustawWybor(null); return; }
      if (aktywne.length) {
        e.preventDefault();
        const t = Date.now();
        if (t - esc.current < 2000) {
          esc.current = 0;
          akcje.zatrzymaj(watek);
          pokazUwage(T("zywo.zatrzymuje"), false, 2000);
        } else {
          esc.current = t;
          pokazUwage(T("kompozytor.esc_ponownie"), false, 2000);
        }
      }
    }
  };
  const wklej = (e) => {
    const fs = e.clipboardData && e.clipboardData.files;
    if (fs && fs.length) { e.preventDefault(); dodajPliki(fs); }
  };
  const zPlikami = (e) => e.dataTransfer && [...(e.dataTransfer.types || [])].includes("Files");

  // ------------------------------------------------------------------- podpowiedź pod polem (jedna naraz)
  // podczas pisania wzmianki (lista podpowiedzi przy kursorze) nie podpowiadamy jeszcze, kto dostanie wiadomość
  const koord = czat ? T("czat.model") : nazwaAgenta(koordynator);
  let pod = null;
  if (uwaga) pod = uwaga;
  else if (wzm) pod = null;
  else if (jestKom && Komendy.parsuj(tekst)) pod = { t: T("komendy.podpowiedz") };
  else if (a.nieznany) pod = { t: T("kompozytor.nieznany", { nazwa: a.nieznany, koord }) };
  else if (a.srodek.length && a.zrodlo !== "tekst") pod = { t: T("kompozytor.srodek", { koord }) };
  else if (a.zrodlo === "wybor") pod = { t: T("kompozytor.wybor_opis") };
  // na starcie stan bramy pokazuje karta gotowości (jedno miejsce, nie dwa)
  else if (!start && (brama === "startuje" || brama === "niedostepna")) pod = { t: T(`kompozytor.brama_${brama}`) };
  else if (proba) pod = { t: T("proba.opis") };
  else if (czat && !a.zrodlo) pod = { t: `${T("czat.opis")} ${T("czat.wezwij")}` };
  const placeholder = T(start ? "kompozytor.ph_start" : "kompozytor.ph");
  const aktywnaWzm = wzm && podp.length ? `${id}-w-${wzm.i || 0}` : !wzm && podpKom.length ? `${id}-k-${iK}` : undefined;
  const listaPola = wzm && podp.length ? `${id}-w` : !wzm && podpKom.length ? `${id}-k` : undefined;

  return html`<div class=${cx("j-komp-w", start && "is-start")}
      onDragOver=${(e) => { if (zPlikami(e)) { e.preventDefault(); e.stopPropagation(); setNad(true); } }}
      onDragLeave=${(e) => { if (!e.currentTarget.contains(e.relatedTarget)) setNad(false); }}
      onDrop=${(e) => { if (zPlikami(e)) { e.preventDefault(); e.stopPropagation(); setNad(false); dodajPliki(e.dataTransfer.files); } }}>
   ${wynikStart && html`<${WynikKomendy} dane=${wynikStart} onZamknij=${() => setWynikStart(null)}/>`}
   ${maleOkno && html`<div class="j-baner-rozm is-offline" role="alert"><span>${maleOkno}</span></div>`}
   <div class=${cx("j-komp", nad && "is-nad")}>
    <${PasekNaZywo} przebiegi=${aktywne} watek=${watek}/>
    <${ZalacznikiKompozytora} obrazy=${obrazy} pliki=${pliki} wgrywa=${wgrywa}
      onUsunObraz=${(x) => { stan.current.obrazy = stan.current.obrazy.filter((o) => o.id !== x); setObrazy((o) => o.filter((y) => y.id !== x)); }}
      onUsunPlik=${(x) => { stan.current.pliki = stan.current.pliki.filter((p) => p.path !== x); setPliki((p) => p.filter((y) => y.path !== x)); }}/>
    <label class="j-sr" for=${`${id}-pole`}>${T("kompozytor.etykieta")}</label>
    <div class="j-komp-wiersz">
      <textarea id=${`${id}-pole`} ref=${pole} class="j-komp-pole" data-kompozytor="" rows="1" spellcheck="true"
        placeholder=${placeholder} value=${tekst} aria-describedby=${`${id}-pod`}
        aria-autocomplete="list" aria-controls=${listaPola} aria-activedescendant=${aktywnaWzm}
        onCompositionStart=${() => setKompozycja(true)}
        onCompositionEnd=${(e) => { setKompozycja(false); setTekst(e.currentTarget.value); }}
        onInput=${(e) => { setTekst(e.target.value); setKomZamkniete(false); setIKom(0); sprawdzWzmianke(e.target); }}
        onKeyDown=${klawisz} onKeyUp=${(e) => { if (e.key === "ArrowLeft" || e.key === "ArrowRight" || e.key === "Home" || e.key === "End") sprawdzWzmianke(e.target); }}
        onClick=${(e) => sprawdzWzmianke(e.target)} onFocus=${() => setKomZamkniete(false)}
        onBlur=${() => setTimeout(() => { setWzm(null); setKomZamkniete(true); }, 150)} onPaste=${wklej}></textarea>
      ${przyciskDol}
    </div>
    ${wzm && podp.length > 0 && html`<ul class="j-wzm" role="listbox" id=${`${id}-w`} aria-label=${T("kompozytor.wzmianki")}>
      ${podp.map((ag, n) => html`<li key=${ag.name} id=${`${id}-w-${n}`} data-agent=${ag.name} role="option" aria-selected=${String(n === (wzm.i || 0))}
          class=${cx("j-opcja-ag", n === (wzm.i || 0) && "is-aktywna")} onMouseDown=${(e) => { e.preventDefault(); wybierzWzmianke(ag); }}>
        <${Awatar} agent=${ag} r=${24}/><span class="j-opcja-t"><b>${nazwaAgenta(ag.name)}</b>
          <small>${ag.name === koordynator ? T("kompozytor.koordynuje") : rolaAgenta(ag)}</small></span>
        <span class="j-opcja-u">@${uchwytAgenta(ag)}</span></li>`)}
    </ul>`}
    ${!wzm && html`<${MenuKomend} id=${`${id}-k`} lista=${podpKom} aktywna=${iK} onNajedz=${setIKom}
      onWybierz=${(c) => wykonajKomende(`/${c.nazwa}`)}/>`}
    <div class="j-komp-pasek">
      ${!staly && html`<${ChipAdresata} wybor=${a} koordynator=${koordynator} baza=${baza} rdzen=${rdzen} opcje=${opcje}
        onWybierz=${(x) => { ustawWybor(x); requestAnimationFrame(() => pole.current && pole.current.focus()); }}/>`}
      <${Leniwy} pakiet="stopka" nazwa=${watek ? "Stopka" : "ModelStartu"} watek=${watek} agent=${koordynator}
        zastepczy=${html`<span class="j-rozpych"></span>`}/>
      <${Przycisk} rodzaj="cichy" ikona="clip" etykieta=${T("zal.dodaj")} podpowiedz=${T("zal.dodaj")} onClick=${() => wybierak.current && wybierak.current.click()}/>
      <input type="file" multiple hidden ref=${wybierak} onChange=${(e) => { dodajPliki(e.target.files); e.target.value = ""; }}/>
      <button type="button" class=${cx("j-wyslij", mozna && "is-gotowy")} disabled=${!mozna} onClick=${wyslij}
        aria-label=${T("kompozytor.wyslij")} title=${T("kompozytor.wyslij_opis")}><${Ikona} n="up" r=${18}/></button>
    </div>
   </div>
    <p class=${cx("j-komp-pod", pod && pod.zle && "is-zle")} id=${`${id}-pod`} aria-live="polite">${pod ? pod.t : ""}</p>
  </div>`;
});
