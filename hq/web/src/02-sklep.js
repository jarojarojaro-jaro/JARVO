// Sklep aplikacji (docs/HQ.md „Aplikacja”): jeden obiekt stanu, zmiany przez sklep.ustaw / sklep.zmien,
// odczyt w komponentach przez useSklep(wybór). Reduktory zdarzeń strumienia są czyste i leżą w 15-os.js.
// Ustawienia, układ podziału, szkice i ostatni wątek zostają w localStorage tej przeglądarki.

const Pamiec = {
  wez(klucz, domyslnie) {
    try { const v = localStorage.getItem(klucz); return v == null ? domyslnie : JSON.parse(v); } catch (_) { return domyslnie; }
  },
  daj(klucz, wartosc) {
    try { if (wartosc == null) localStorage.removeItem(klucz); else localStorage.setItem(klucz, JSON.stringify(wartosc)); } catch (_) { /* pełne albo zablokowane */ }
  },
};

function utworzSklep(poczatek) {
  let stan = poczatek;
  const sluchacze = new Set();
  const sklep = {
    stan: () => stan,
    // zmiana: funkcja (stan → nowy stan) albo obiekt scalany płytko z korzeniem
    ustaw(zmiana) {
      const nowy = typeof zmiana === "function" ? zmiana(stan) : { ...stan, ...zmiana };
      if (!nowy || nowy === stan) return;
      stan = nowy;
      sluchacze.forEach((f) => f());
    },
    // płytkie scalenie jednej gałęzi: sklep.zmien("pasek", {otwarty: true}); szuflada ustawień żyje w trasie (?u=)
    zmien(galaz, zmiana) {
      sklep.ustaw((s) => ({ ...s, [galaz]: typeof zmiana === "function" ? zmiana(s[galaz]) : { ...s[galaz], ...zmiana } }));
    },
    subskrybuj(f) { sluchacze.add(f); return () => sluchacze.delete(f); },
  };
  return sklep;
}

// powiadomienia przeglądarki domyślnie włączone (centrum D9): „czeka na Ciebie” i koniec długiej pracy rozmówcy;
// motyw TARS (22.11) domyślnie ciemny; `tars: 1` = ustawienia zapisane już w nim (motyw z nich obowiązuje);
// `podglad_sam`: podgląd na żywo telefonu i Komputera otwiera się sam, gdy agent na nich pracuje (41-na-zywo.js),
// domyślnie włączony od 25.11 (właściciel: „nie pokazały się same live”); `zywo: 1` = zapis po tej zmianie, więc
// wcześniejsze `false` (stara domyślna, nie wybór) nie przechodzi, a wyłączenie w Ustawieniach zostaje
const USTAWIENIA_DOMYSLNE = { motyw: "ciemny", szczegoly: false, gestosc: "wygodna", dzwiek: false, powiadomienia: true,
  zapytano_o_powiadomienia: false, tars: 1, podglad_sam: true, zywo: 1 };
// wybór motywu zapisany przed TARS (jasny albo „jak w systemie” starego wyglądu) nie przechodzi: każdy zaczyna od TARS
// ciemnego, a własny wybór z Ustawień zostaje już na stałe (zapis niesie `tars`)
function ustawieniaZPamieci() {
  const z = Pamiec.wez("jarvo.ustawienia.v1", null) || {};
  return { ...USTAWIENIA_DOMYSLNE, ...z, ...(z.tars ? {} : { motyw: USTAWIENIA_DOMYSLNE.motyw, tars: 1 }),
    ...(z.zywo ? {} : { podglad_sam: true, zywo: 1 }) };
}

function stanPoczatkowy() {
  return {
    gotowe: false, wersja: null, silnik: null,
    agenci: {}, kolejnosc: [], gotowosc: null,
    rozmowcy: [],      // rozmówcy lewej kolumny (GET /app, rozmowcy.lista, rozmowca.stan) w stałej kolejności
    aplikacje: [],     // agenci z własną aplikacją (GET /app `aplikacje`, 66-aplikacje.js): [{agent, nazwa, ikona, akcent}]
    apl_ramki: {},     // ramki aplikacji ze stroną w stałym gnieździe (aplWyprzedz, AplGniazdo): {agent: wersja strony}
    inne_otwarte: !!Pamiec.wez("jarvo.inne_rozmowy", false),   // „Inne rozmowy” rozwinięte (przy rozmówcach)
    dostep: null,      // panel w sieci (GET /app, Ustawienia › Dostęp)
    // lista wątków (docelowo jednolita lista §10.8): klucz „w:<id>” → {typ: "watek", watek}
    lista: { porzadek: [], wg_klucza: {}, filtr: "rozmowy", q: "", dalej: null, laduje: false, blad: null, wczytana: false },
    // Aktualizacje (64-raporty.js): licznik w lewej kolumnie; `wersja` rośnie z każdym nowym raportem (odświeża widok)
    raporty: { nieprzeczytane: 0, wersja: 0 },
    adresaci: {},      // "<panel>:<wątek|nowa>" → agent na jedną wiadomość (wybór w kompozytorze)
    os: {},            // wątek → {pozycje, przed, po, pelny, laduje}
    watki: {},         // wątek → Watek (pełny, otwarte wątki)
    przebiegi: {},     // id → Przebieg + tekst, kroki, komentarze, _kursor migawki (+ zgoda_wygasla, zgoda_odp)
    wysylane: {},      // wątek (albo „nowa”) → wiadomości w drodze [{klucz, tekst, pliki, obrazy, adresaci, ts, stan, blad}]
    podglad: null,     // plik w oknie podglądu {path, name, kind, …}
    pytanie: null,     // okno z pytaniem (praca w toku przy archiwum i koszu, trwałe usunięcie, wysyłka do wielu) + odpowiedz(wartość)
    karty: {},         // id karty kanbana → karta pracy z GET /karty (35-karty.js: etap, agent, teraz, wynik)
    decyzje: { liczba: 0 },
    strumien: { stan: "laczy", epoka: null, lider: false, wielokarty: false, nowa_wersja: false },
    podzial: Pamiec.wez("jarvo.podzial.v1", null) || { tryb: "jeden", panele: [], proporcja: 0.5, aktywny: 0 },
    ustawienia: ustawieniaZPamieci(),
    szkice: Pamiec.wez("jarvo.szkice.v1", null) || {},
    pasek: { otwarty: false, zwiniety: !!Pamiec.wez("jarvo.pasek_zwiniety", false) },
    toasty: [], aktualizacja: null, stara_baza: false,
    okno_aktualizacji: false,   // okno „Agenci pracują” (62-ustawienia.js) w korzeniu aplikacji, obok OknoPytania
    funkcje: {}, blad_aplikacji: false,
    podpowiedzi: null,  // ekran startu: {tryb, podpowiedzi, czeka, wersja} z GET /podpowiedzi
    poznanie: null,     // „trwa”: pierwsze spotkanie otwarte (37-poznajmy.js) do „Do pracy”, „Pomiń” albo „Zrobię to później”
  };
}

const sklep = utworzSklep(stanPoczatkowy());

// zapis do localStorage tylko zmienionych gałęzi; szkice z opóźnieniem 500 ms (pisanie)
(() => {
  let byl = sklep.stan(), czasSzkicow = null;
  sklep.subskrybuj(() => {
    const s = sklep.stan();
    if (s.ustawienia !== byl.ustawienia) Pamiec.daj("jarvo.ustawienia.v1", s.ustawienia);
    if (s.podzial !== byl.podzial) Pamiec.daj("jarvo.podzial.v1", s.podzial);
    if (s.pasek.zwiniety !== byl.pasek.zwiniety) Pamiec.daj("jarvo.pasek_zwiniety", s.pasek.zwiniety || null);
    if (s.inne_otwarte !== byl.inne_otwarte) Pamiec.daj("jarvo.inne_rozmowy", s.inne_otwarte || null);
    if (s.szkice !== byl.szkice) {
      clearTimeout(czasSzkicow);
      czasSzkicow = setTimeout(() => Pamiec.daj("jarvo.szkice.v1", sklep.stan().szkice), 500);
    }
    byl = s;
  });
})();

// równość płytka (tablice i obiekty jednego poziomu): wybór zwracający nowy obiekt nie przerysowuje bez potrzeby
function plytko(a, b) {
  if (Object.is(a, b)) return true;
  if (!a || !b || typeof a !== "object" || typeof b !== "object") return false;
  const ka = Object.keys(a), kb = Object.keys(b);
  return ka.length === kb.length && ka.every((k) => Object.is(a[k], b[k]));
}

function useSklep(wybor, rowne = Object.is) {
  const ostatni = useRef(null);
  const migawka = () => {
    const w = wybor(sklep.stan());
    if (ostatni.current && rowne(ostatni.current.w, w)) return ostatni.current.w;
    ostatni.current = { w };
    return w;
  };
  return React.useSyncExternalStore(sklep.subskrybuj, migawka);
}
