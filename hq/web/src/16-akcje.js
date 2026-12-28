// Akcje aplikacji (docs/HQ.md „Aplikacja”): zwykłe funkcje, które pytają API i wkładają wynik do sklepu. Reduktory są
// czyste w 15-os.js; tu tylko kolejność wywołań, łączenie zapytań i błędy dla właściciela.

// krótka rola agenta w bieżącym języku (fleet.yaml `rola`); bez niej pierwsze zdanie opisu
function rolaAgenta(a) {
  if (!a) return "";
  const r = (!isPL() && a.rola_en) || a.rola;
  if (r) return r;
  const o = String((!isPL() && a.opis_en) || a.opis || "");
  const zdanie = o.split(/(?<=[.!?])\s/)[0] || "";
  return zdanie.length > 90 ? zdanie.slice(0, 88).trimEnd() + "…" : zdanie;
}

// nazwa agenta w bieżącym języku (nieznany agent, np. testowy: nazwa profilu)
function nazwaAgenta(nazwa) {
  const a = sklep.stan().agenci[nazwa];
  if (!a) return nazwa || "";
  return (!isPL() && a.nazwa_en) || a.nazwa || nazwa;
}

const akcje = {
  ustawAgentow(lista) {
    const agenci = {};
    (lista || []).forEach((a, i) => { agenci[a.name] = { barwa: i % 10, ...a }; });
    sklep.ustaw((s) => ({ ...s, agenci: Os.agenciRozmowcow(agenci, s.rozmowcy), kolejnosc: (lista || []).map((a) => a.name) }));
  },
  // rozmówcy lewej kolumny (GET /app, PATCH); stan i liczniki potem już tylko ze strumienia (15-os.js)
  ustawRozmowcow(lista) {
    sklep.ustaw((s) => ({ ...s, rozmowcy: lista || [], agenci: Os.agenciRozmowcow(s.agenci, lista || []) }));
    // następne wejście pyta o rozmowę razem ze stroną, zanim przyjdzie lista rozmówców (hq/web/start.html)
    if (lista && lista.length) Pamiec.daj("jarvo.watki_rozmowcow", Object.fromEntries(lista.filter((r) => r.watek_id).map((r) => [r.klucz, r.watek_id])));
  },
  // Aktualizacje: znacznik przeczytanych do najnowszego obejrzanego raportu (serwer go tylko podnosi i rozsyła licznik
  // zdarzeniem `raporty.licznik`); błąd zostawia licznik, następne wejście spróbuje znowu
  async raportyPrzeczytane(ts) {
    try {
      const r = await api.raporty.przeczytane(ts);
      sklep.zmien("raporty", { nieprzeczytane: (r && r.nieprzeczytane) || 0 });
    } catch (_) { /* bez sieci: licznik zostaje */ }
  },

  // pierwsza sesja (docs/HQ.md „Pierwsze spotkanie”): serwer zakłada ją raz na instalację; tu jedno żądanie naraz,
  // potem start aplikacji odświeżony (gotowosc.pierwsza_sesja) i przejście do wątku. Błąd idzie do wołającego.
  zacznijPierwszaSesje() {
    if (akcje._pierwsza) return akcje._pierwsza;
    akcje._pierwsza = (async () => {
      try {
        const r = await api.pierwszaSesja(isPL() ? "pl" : "en");
        sklep.ustaw({ poznanie: null });
        akcje.wczytajAplikacje();
        if (r && r.watek_id) Trasa.idz({ widok: "watek", watek: r.watek_id });
        return r;
      } finally {
        akcje._pierwsza = null;
      }
    })();
    return akcje._pierwsza;
  },

  // start aplikacji: GET /app (agenci, właściciel, gotowość, funkcje). Błąd: pasek „Nie udało się wczytać Jarva”
  // z ponowieniem i samo ponowienie po 2, 4, 8, 15, 30 s. Zmiany rozmówców, które przyszły ze strumienia, zanim doszła
  // odpowiedź, wchodzą na nią jeszcze raz: serwer drugi raz ich nie wyśle, a odpowiedź mogła powstać przed nimi
  // („pracuje” po końcu tury zostawałoby do następnej zmiany stanu).
  async wczytajAplikacje() {
    clearTimeout(akcje._appCzas);
    const wDrodze = [];
    const haki = ["rozmowca.stan", "watek.zmiana"].map((typ) => Strumien.naZdarzenie(typ, (_, z) => wDrodze.push(z)));
    try {
      const a = await api.aplikacja();
      akcje._appProba = 0;
      const jezyk = jezykNaStart(a, chosenLocale(), navigator.languages || [navigator.language]);
      if (jezyk) await ustawJezyk(jezyk).catch(() => {});         // bez angielskiego słownika zostaje polski
      if (a.katalog_danych) Sciezki.ustaw(a.katalog_danych);      // ścieżki floty w tekście (07-sciezki.js)
      akcje.ustawRozmowcow(a.rozmowcy);
      if (wDrodze.length) sklep.ustaw((s) => wDrodze.reduce((st, z) => Os.zastosujZdarzenie(st, z.typ, z.dane, z.id), s));
      akcje.ustawAgentow(a.agenci);
      sklep.ustaw((s) => ({ ...s, gotowosc: a.gotowosc || null, wlasciciel: a.wlasciciel || null,
        aktualizacja: a.aktualizacja || null, funkcje: a.funkcje || {},
        wersja: a.wersja || null, blad_aplikacji: false, dostep: a.dostep || null, aplikacje: a.aplikacje || [],
        raporty: { ...s.raporty, nieprzeczytane: (a.raporty && a.raporty.nieprzeczytane) || 0 } }));
      aplWyprzedz(a.aplikacje);              // strony aplikacji agentów do pamięci w bezczynności (17-aplikacje-pamiec.js)
    } catch (e) {
      if (e.status === 401) return;
      const proba = (akcje._appProba = (akcje._appProba || 0) + 1);
      sklep.ustaw({ blad_aplikacji: true });
      akcje._appCzas = setTimeout(() => akcje.wczytajAplikacje(), [2, 4, 8, 15, 30][Math.min(4, proba - 1)] * 1000);
    } finally {
      haki.forEach((f) => f());
    }
  },

  // stan aktualizacji (GET /update): odznaka „⬆ N” w stopce paska i Ustawienia › System
  async wczytajAktualizacje() {
    try { sklep.ustaw({ aktualizacja: await api.aktualizacjaStan() }); } catch (_) { /* dashboard się restartuje: zostaje ostatni stan */ }
  },
  // „Aktualizuj” (§15.3): gdy = "wolne" czeka na koniec pracy agentów, "teraz" prosi pomocnika od razu; cancel odwołuje
  async aktualizuj(action, gdy) {
    try {
      const r = await api.aktualizacja(action, gdy);
      const praca = ((sklep.stan().aktualizacja || {}).praca || {}).aktywne || 0;
      // POST /update może odpowiedzieć {gdy: "wolne", powod: "karty"}: karta z tablicy w toku, aktualizacja czeka
      const czeka = gdy === "wolne" || (r && r.gdy === "wolne");
      Komunikaty.pokaz(T(action === "cancel" ? "akt.odwolana" : r && r.powod === "karty" ? "akt.czeka_karty"
        : czeka ? "akt.po_pracy_ok" : praca ? "akt.zlecona_praca" : "akt.zlecona"));
      if (action === "update" && !czeka) sklep.ustaw((s) => ({ ...s, aktualizacja: { ...(s.aktualizacja || {}), pending: true } }));
      return true;
    } catch (e) { akcje._blad(e); return false; } finally { akcje.wczytajAktualizacje(); }
  },

  // ekran startu: „Czeka na Ciebie” i startery (GET /podpowiedzi); jedno zapytanie naraz, następne zebrane w jedno
  async wczytajPodpowiedzi() {
    if (akcje._podp) { akcje._podpJeszcze = true; return; }
    akcje._podp = true;
    try { sklep.ustaw({ podpowiedzi: await api.podpowiedzi("start") }); } catch (_) { /* start bez podpowiedzi */ } finally {
      akcje._podp = false;
      if (akcje._podpJeszcze) { akcje._podpJeszcze = false; akcje.wczytajPodpowiedzi(); }
    }
  },
  // reakcja na podpowiedź (pokazana, kliknieta, odrzucona, nigdy); klucz = ta sama reakcja raz (np. pokazana raz dziennie)
  reakcja(id, rodzaj, klucz) {
    return api.reakcja(id, rodzaj, klucz).then(() => true, () => false);
  },

  // lista wątków: pierwsza strona albo następna (dopisz); jedno zapytanie naraz, nowsze wyszukiwanie wygrywa
  async wczytajListe({ dopisz = false } = {}) {
    const l = sklep.stan().lista;
    if (dopisz && (!l.dalej || l.laduje)) return;
    const numer = (akcje._lista = (akcje._lista || 0) + 1);
    sklep.zmien("lista", { laduje: true, blad: null });
    try {
      const odp = await api.rozmowy.lista({ filtr: l.filtr, q: l.q.trim(), limit: 50, przed: dopisz ? l.dalej : null });
      if (numer !== akcje._lista) return;
      sklep.ustaw((s) => ({ ...s, lista: Os.listaStrona(s.lista, odp, dopisz) }));
      if (!dopisz && window.performance && performance.mark) performance.mark("jarvo:lista");
    } catch (e) {
      if (numer === akcje._lista) sklep.zmien("lista", { laduje: false, blad: e.tekst ? e.tekst() : String(e) });
    }
  },

  // świeża pierwsza strona w liście, którą właściciel zdążył już doczytać albo przeszukać: starsze strony zostają
  async odswiezListe() {
    const { filtr, q } = sklep.stan().lista;
    try {
      const odp = await api.rozmowy.lista({ filtr, q: q.trim(), limit: 50, przed: null });
      sklep.ustaw((s) => (s.lista.filtr !== filtr || s.lista.q !== q ? s
        : { ...s, lista: { ...Os.listaStrona(s.lista, odp, true), dalej: s.lista.dalej, laduje: s.lista.laduje } }));
    } catch (_) { /* zostaje lista, która jest */ }
  },

  szukaj(q) {
    sklep.zmien("lista", { q });
    clearTimeout(akcje._szukaj);
    akcje._szukaj = setTimeout(() => akcje.wczytajListe(), 250);
  },

  // wątek otwarty w widoku: migawka wątku, osi i aktywnych przebiegów bez rwania (Strumien.migawka)
  // Migawka wątku: wątek, oś i przebiegi z tekstem do chwili `seq`: aktywne, nieudane do ponowienia (karta z „Ponów”
  // po przeładowaniu) i te, które w sklepie wciąż wyglądają na trwające, choć wątek nie słuchał strumienia (przebieg
  // skończył się, gdy był zamknięty: bez tego dymek kręciłby się do przeładowania strony).
  // `przyrost`: z osi tylko to, co doszło od jej kursora (scalone po id pozycji); zamknięty wątek nie dostaje nowych
  // przebiegów, bo jego ramek karta nie słucha.
  otworzWatek(id, przyrost) {
    return Strumien.migawka(id, async () => {
      const { os: osie, przebiegi: przedOdczytem } = sklep.stan();
      const os0 = osie[id], po = przyrost && os0 ? os0.po : null;
      const [w, os] = await Promise.all([api.rozmowy.wez(id), api.rozmowy.os(id, po ? Os.dalszyCiag(os0) : {})]);
      const ids = new Set(((!przyrost || Strumien.slucha(id)) && w.watek.przebiegi_aktywne || []).map((p) => p.id));
      const lista = w.watek.przebiegi_do_ponowienia || [], ponowienia = lista.concat(os.zatrzymane || []);
      // Wątek oddaje najwyżej pięć prac. Przy pełnej liście sprawdź pominięte „Ponów” po numerze,
      // bez dokładania drugiego dymka do błędu już zapisanego na osi.
      const sprawdz = new Set();
      const pominiete = po && lista.length >= 5;
      const dodaj = (p) => {
        if (!p?.mozna_ponowic) return;
        const pid = p.przebieg_id || p.id;
        if (!ponowienia.some((q) => q.id === pid) && !os.ponowione?.includes(pid)) sprawdz.add(pid);
      };
      if (pominiete && !os.pelny) for (const x of os0.pozycje) dodaj(x.zatrzymany || x);
      for (const p of Object.values(sklep.stan().przebiegi)) if (p.watek_id === id) {
        if (!Os.KONCOWE.has(p.stan)) ids.add(p.id);
        else if (pominiete) dodaj(p);
      }
      const pelne = await Promise.all([...ids, ...sprawdz].map((pid) => api.przebiegi.wez(pid).then((r) => r.przebieg, () => null)));
      const nadal = new Set(ponowienia.filter((p) => p.mozna_ponowic).map((p) => p.id));
      for (const p of pelne) if (p?.mozna_ponowic) nadal.add(p.id);
      return { seq: w.seq, watek: w.watek, os, po, pelne: pelne.filter((p) => p && ids.has(p.id)), ponowienia, nadal, przedOdczytem };
    }, (r) => {
      // Przyrost nie powtarza starszych błędów. Po powrocie o „Ponów” rozstrzyga świeża lista z wątku.
      const wygaslo = (p) => p?.mozna_ponowic && !r.nadal.has(p.przebieg_id || p.id);
      const osOdczytu = (stara) => {
        if (r.po && !r.os.pelny && stara?.pozycje.some((x) => wygaslo(x.zatrzymany || x))) {
          stara = { ...stara, pozycje: stara.pozycje.map((x) => {
            if (wygaslo(x.zatrzymany)) return { ...x, zatrzymany: { ...x.zatrzymany, mozna_ponowic: false } };
            return wygaslo(x) ? { ...x, mozna_ponowic: false } : x;
          }) };
        }
        const os = r.po && !r.os.pelny && !r.os.pozycje?.length ? stara : Os.osStrona(r.po ? stara : null, r.os, r.po ? "po" : undefined);
        const akt = r.watek.aktywnosc_at;            // do tej aktywności wątku oś jest kompletna
        return os && os.akt !== akt ? { ...os, akt } : os;
      };
      sklep.ustaw((s) => {
        const przebiegi = { ...Os.dodajPrzebiegi(s.przebiegi, r.ponowienia, r.przedOdczytem), ...Object.fromEntries(r.pelne.map((p) => [p.id, Os.zMigawki(p)])) };
        if (r.po) for (const p of Object.values(s.przebiegi)) {
          if (p.watek_id === id && wygaslo(p)) przebiegi[p.id] = { ...przebiegi[p.id], mozna_ponowic: false };
        }
        const os = osOdczytu(s.os[id]);
        return Os.bezPonowionych({
          ...s, przebiegi,
          // drugi odczyt zaraz po otwarciu zwykle nic nie wnosi: te same obiekty, więc rozmowa nie rysuje się drugi raz
          watki: r.po && JSON.stringify(s.watki[id]) === JSON.stringify(r.watek) ? s.watki : { ...s.watki, [id]: r.watek },
          os: os === s.os[id] ? s.os : { ...s.os, [id]: os },
        }, id, r.os.ponowione);
      });
      if (Os.jestDalej(r.os, r.po)) akcje.dociagnijOs(id);
    });
  },
  // Telefon zaczyna od nowej rozmowy, a następne dotknięcie to zwykle ostatni rozmówca albo Jarvo. Jego rozmowa wczytuje
  // się i składa schowana (Rozmowy, 90-app.js), więc wejście tylko ją odsłania.
  async rozmowaNaZapas() {
    const { rozmowcy, aplikacje } = sklep.stan(), ostatni = Pamiec.wez("jarvo.ostatni_rozmowca", null);
    const r = rozmowcy.find((x) => x.klucz === ostatni) || rozmowcy.find((x) => x.klucz === "f:jarvo") || rozmowcy[0];
    if (!r || !r.watek_id || trasaRozmowcy(r, aplikacje).widok !== "rozmowca") return;
    if (!sklep.stan().os[r.watek_id]) await akcje.otworzWatek(r.watek_id);
    await Zasoby.wczytaj("podagenci");
    sklep.ustaw({ rozmowa_zapas: r.klucz });
  },
  // Lista rozmów nie wyprzedza rozmowy: `watek.zmiana` z nową aktywnością idzie do każdej karty, a treść tylko do
  // otwartego wątku z działającą subskrypcją. Wątek, którego oś jest już w sklepie (otwarty wcześniej albo z subskrypcją
  // zgubioną w tle), dostaje więc treść razem z sygnałem, a nie dopiero po wejściu (27.12 właściciel).
  poZmianie(w) {
    const akt = (akcje._akt = akcje._akt || {});
    if (!w || !sklep.stan().os[w.id] || !(w.aktywnosc_at > (akt[w.id] || 0))) return;
    akt[w.id] = w.aktywnosc_at;
    if (!Strumien.slychac(w.id)) akcje.otworzWatek(w.id, true).catch(() => akcje.dociagnijOs(w.id));
  },
  // wyjście z wątku: zakończone przebiegi bez kart (zgoda wygasła, odpowiedź na zgodę) wypadają ze sklepu, żeby nie
  // rósł z każdym otwartym wątkiem; następne otwarcie bierze świeżą migawkę
  zapomnijWatek(id) {
    sklep.ustaw((s) => {
      // Powrót czyta tylko przyrost. Usuń z pamięci ponowione błędy tak samo jak serwer z pełnej strony.
      const os = s.os[id], lista = Object.values(s.przebiegi).filter((p) => p.watek_id === id);
      // Ponowienie w kolejce tylko ukrywa poprzednią turę: można je jeszcze anulować.
      const ponowione = Os.ponowioneTury(lista, true);
      let wynik = s;
      if (os && ponowione.size) {
        const pozycje = os.pozycje.filter((x) => x.rodzaj !== "blad_tury" || !ponowione.has(x.przebieg_id));
        if (pozycje.length !== os.pozycje.length) wynik = { ...s, os: { ...s.os, [id]: { ...os, pozycje } } };
      }
      // Bez wiersza błędu sesji tylko przebieg pamięta Stop lub przyczynę przerwania.
      const zachowaj = (p) => p.stan === "zatrzymane" || Os.urwanaTura(p);
      const zapisane = new Set();
      if (os && lista.some(zachowaj)) {
        for (const x of os.pozycje) if (x.rodzaj === "blad_tury" && (x.zatrzymany || Os.urwanaTura(x))) zapisane.add(x.przebieg_id);
      }
      for (const p of lista) {
        if (!Os.KONCOWE.has(p.stan) || p.zgoda_wygasla) continue;
        if (os && zachowaj(p) && !ponowione.has(p.id) && !zapisane.has(p.id)) continue;
        if (wynik.przebiegi === s.przebiegi) wynik = { ...wynik, przebiegi: { ...s.przebiegi } };
        delete wynik.przebiegi[p.id];
      }
      return wynik;
    });
  },

  // nowe pozycje osi po watek.os / przebieg.koniec: najwyżej jedno zapytanie na wątek, następne zebrane w jedno; bez
  // sieci i przy błędzie serwera ponawiane, bo zdarzenie o tej wiadomości drugi raz nie przyjdzie
  dociagnijOs(id, pelny) {
    const k = (akcje._os = akcje._os || {});
    const st = k[id] || (k[id] = { trwa: false, jeszcze: false, pelny: false, proba: 0, czas: 0 });
    st.pelny = st.pelny || !!pelny;
    if (st.trwa) { st.jeszcze = true; return; }
    clearTimeout(st.czas);
    st.trwa = true;
    const { os: osie, przebiegi: przedOdczytem } = sklep.stan();
    const os0 = osie[id], calosc = st.pelny || !os0 || !os0.po;
    st.pelny = false;
    api.rozmowy.os(id, calosc ? {} : Os.dalszyCiag(os0)).then((odp) => {
      st.proba = 0;
      sklep.ustaw((s) => Os.bezPonowionych({
        ...s, os: { ...s.os, [id]: Os.osStrona(calosc ? null : s.os[id], odp, calosc ? undefined : "po") },
        przebiegi: Os.dodajPrzebiegi(s.przebiegi, odp.zatrzymane, przedOdczytem),
      }, id, odp.ponowione));
      if (!calosc && Os.jestDalej(odp, os0.po)) st.jeszcze = true;
    }, (e) => {
      st.pelny = st.pelny || calosc;
      if (!e.status || e.status >= 500) st.czas = setTimeout(() => akcje.dociagnijOs(id), [1, 2, 4, 8, 15][Math.min(4, st.proba++)] * 1000);
    }).finally(() => {
      st.trwa = false;
      if (st.jeszcze) { st.jeszcze = false; akcje.dociagnijOs(id); }
    });
  },

  // ------------------------------------------------------------------------------------------- wysyłka
  // Dymek właściciela od razu (wysylane w sklepie), potem POST. Bez wątku (`watek` null): POST /rozmowy z pierwszą
  // wiadomością i przejście do nowego wątku. Ten sam `klucz` przy ponowieniu = ta sama wiadomość na serwerze.
  // Zawsze `tryb_kolejki: "dopisz"`: Enter w trakcie pracy agenta dopisuje wiadomość do trwającej tury (jak terminal).
  async wyslij({ watek = null, tekst = "", pliki = [], obrazy = [], adresaci = null, koordynator = "jarvo", klucz = null, czat = false, proba = false }) {
    const k = watek || "nowa";
    klucz = klucz || Pisanie.klucz(crypto.getRandomValues(new Uint8Array(16)));
    const o = { klucz, tekst, pliki, obrazy, adresaci, koordynator, czat, proba, ts: Date.now() / 1000, stan: "wysylanie", blad: null };
    const zmienO = (s, f) => ({ ...s.wysylane, [k]: (s.wysylane[k] || []).flatMap((x) => (x.klucz === klucz ? f(x) : [x])) });
    sklep.ustaw((s) => ({ ...s, wysylane: { ...s.wysylane, [k]: (s.wysylane[k] || []).filter((x) => x.klucz !== klucz).concat([o]) } }));
    if (window.performance && performance.mark) performance.mark("jarvo:babel");
    zapamietajObrazy(klucz, obrazy);
    const cialo = { tekst, klucz, tryb_kolejki: "dopisz", zalaczniki: pliki.map((p) => p.path), obrazy: obrazy.map((x) => ({ nazwa: x.nazwa, dane: x.dane })) };
    if (adresaci) cialo.adresaci = adresaci;
    try {
      if (!watek) {
        // czat: zwykła rozmowa (wiadomość bez wzmianki do modelu, bez roli koordynatora); model: wybór ze startu (33-stopka.js)
        const odp = await api.rozmowy.utworz({ tytul: "", koordynator, czat, ...(proba ? { proba } : {}), model: sklep.stan().model_startu, wiadomosc: cialo });
        const id = odp.watek.id;
        sklep.ustaw((s) => ({ ...s, wysylane: zmienO(s, () => []),
          watki: { ...s.watki, [id]: odp.watek },
          os: s.os[id] ? s.os : { ...s.os, [id]: Os.osStrona(null, { pozycje: odp.wpis ? [Os.zWpisu(odp.wpis)] : [] }) },
          przebiegi: Os.dodajPrzebiegi(s.przebiegi, odp.przebiegi), lista: Os.listaZmiana(s.lista, odp.watek) }));
        akcje.ostrzezenia(odp.ostrzezenia, koordynator);
        Fokus.odloz("kompozytor");
        Trasa.idz({ widok: "watek", watek: id });
        return id;
      }
      const odp = await api.rozmowy.wyslij(watek, cialo);
      sklep.ustaw((s) => ({ ...s, wysylane: zmienO(s, () => []),
        os: s.os[watek] && odp.wpis ? { ...s.os, [watek]: Os.osWpis(s.os[watek], odp.wpis) } : s.os,
        przebiegi: Os.dodajPrzebiegi(Os.ciecie(s.przebiegi, odp.wpis), odp.przebiegi) }));
      akcje.ostrzezenia(odp.ostrzezenia, koordynator);
      return watek;
    } catch (e) {
      sklep.ustaw((s) => ({ ...s, wysylane: zmienO(s, (x) => [{ ...x, stan: "blad", blad: e.tekst ? e.tekst() : String(e), kod: e.kod || null }]) }));
      return null;
    }
  },
  ponowWysylke(k, klucz) {
    const o = (sklep.stan().wysylane[k] || []).find((x) => x.klucz === klucz);
    if (o) akcje.wyslij({ ...o, watek: k === "nowa" ? null : k });
  },
  // „Usuń” na nieudanej wiadomości: dymek znika, treść wraca do kompozytora (gdy jest pusty)
  porzucWysylke(k, klucz) {
    const o = (sklep.stan().wysylane[k] || []).find((x) => x.klucz === klucz);
    sklep.ustaw((s) => ({ ...s, wysylane: { ...s.wysylane, [k]: (s.wysylane[k] || []).filter((x) => x.klucz !== klucz) } }));
    if (o) akcje.doKompozytora(k, { tekst: o.tekst, tylkoPusty: true });
  },
  // wiadomość do kompozytora wątku `k` (Odpowiedz, przywrócony tekst, ↑): kompozytor nasłuchuje „jarvo-kompozytor”
  doKompozytora(k, szczegoly) {
    window.dispatchEvent(new CustomEvent("jarvo-kompozytor", { detail: { k, ...szczegoly } }));
  },
  // „Odpowiedz: Web”: wybór adresata na jedną wiadomość w kompozytorze tego wątku
  odpowiedz(watek, agent, panel = 0) {
    sklep.zmien("adresaci", { [`${panel}:${watek || "nowa"}`]: agent });
    akcje.doKompozytora(watek || "nowa", { fokus: true });
  },
  ostrzezenia(lista, koordynator = "jarvo") {
    for (const o of lista || []) {
      const [rodzaj, reszta] = [o.split(":")[0], o.slice(o.indexOf(":") + 1)];
      if (rodzaj === "nieznany") Komunikaty.pokaz(T("wysylka.nieznany", { nazwa: reszta, koord: nazwaAgenta(koordynator) }));
      else if (rodzaj === "dopisz_niemozliwe") Komunikaty.pokaz(T(`dopisz.${["zgoda", "zatrzymywanie", "wysylanie", "terminal", "stara_skrzynka"].includes(reszta) ? reszta : "odmowa"}`));
      else if (rodzaj === "wielu") Komunikaty.pokaz(T("wysylka.wielu", { n: Number(reszta) || 0 }));
    }
  },

  // ------------------------------------------------------------------------------------------- przebiegi
  _przebieg(p, dodatki) {
    if (p) sklep.ustaw((s) => ({ ...s, przebiegi: Os.scalPrzebieg(s.przebiegi, p, dodatki) }));
  },
  _blad(e) { Komunikaty.pokaz(e && e.tekst ? e.tekst() : String(e), { rodzaj: "blad" }); },
  // Stop (i Esc Esc): wszystkie pracujące przebiegi wątku, także nadzór; kolejka członka czeka (wstrzymane)
  async zatrzymaj(watek) {
    const s = sklep.stan();
    const lista = Os.doZatrzymania(Object.values(s.przebiegi).filter((p) => p.watek_id === watek));
    await Promise.all(lista.map((p) => api.przebiegi.stop(p.id).then((r) => akcje._przebieg(r && r.przebieg), (e) => {
      if (e.kod !== "nieaktywny") akcje._blad(e);
    })));
    return lista.length;
  },
  async zgoda(p, wybor) {
    const z = p.zgoda || {};
    try {
      const r = await api.przebiegi.zgoda(p.id, wybor, z.request_id);
      const a = document.activeElement, wKarcie = !!(a && a.closest && a.closest(".j-zgoda"));
      akcje._przebieg(r && r.przebieg, { zgoda_odp: { wybor, request_id: z.request_id } });
      if (wKarcie) Fokus.odloz(`[data-zgoda-po="${CSS.escape(p.id)}"]`);
    } catch (e) {
      if (e.kod === "zgoda_wygasla") akcje._przebieg({ id: p.id }, { zgoda: { ...z, wygasla: true }, zgoda_wygasla: { ...z, wygasla: true } });
      else akcje._blad(e);
    }
  },
  async ponow(pid) {
    try {
      const r = await api.przebiegi.ponow(pid);
      if (r && r.przebieg) sklep.ustaw((s) => ({ ...s, przebiegi: Os.dodajPrzebiegi(s.przebiegi, [r.przebieg]) }));
    } catch (e) { akcje._blad(e); }
  },
  async wyslijTeraz(pid) {
    try { const r = await api.przebiegi.wyslijTeraz(pid); akcje._przebieg(r && r.przebieg); } catch (e) { akcje._blad(e); }
  },
  // „Wyślij teraz do trwającej pracy”: wiadomość z kolejki jako dopisek do trwającej tury; gdy się nie da, serwer
  // mówi czemu (komunikat błędu w dymku)
  async doPracy(pid) {
    try { const r = await api.przebiegi.dopisz(pid, "", Pisanie.klucz(crypto.getRandomValues(new Uint8Array(16)))); akcje._przebieg(r && r.przebieg); } catch (e) { akcje._blad(e); }
  },
  async anuluj(pid) {
    try { const r = await api.przebiegi.anuluj(pid); akcje._przebieg(r && r.przebieg); } catch (e) { akcje._blad(e); }
  },

  // ------------------------------------------------------------------------------------------- wątki
  // okno z pytaniem; obietnica z odpowiedzią (null = Anuluj)
  zapytaj(pytanie) {
    return new Promise((ok) => sklep.ustaw({ pytanie: { ...pytanie, odpowiedz: (w) => { sklep.ustaw({ pytanie: null }); ok(w); } } }));
  },
  // archiwum i kosz przy pracy w toku: 409 praca_trwa → „zatrzymać czy zostawić?”, potem to samo z wyborem
  async _zPraca(fn) {
    try { return await fn(undefined); } catch (e) {
      if (e.status !== 409 || e.kod !== "praca_trwa") throw e;
      const praca = await akcje.zapytaj({ rodzaj: "praca", dane: e.dane });
      return praca ? fn(praca) : null;
    }
  },
  _watek(w) {
    if (w) sklep.ustaw((s) => ({ ...s, lista: Os.listaZmiana(s.lista, w), watki: s.watki[w.id] ? { ...s.watki, [w.id]: { ...s.watki[w.id], ...w } } : s.watki }));
  },
  async zmienWatek(id, zmiana) {
    try { const r = await api.rozmowy.zmien(id, zmiana); akcje._watek(r && r.watek); return true; } catch (e) { akcje._blad(e); return false; }
  },
  async archiwizuj(id, archiwum = true) {
    try {
      const r = await akcje._zPraca((praca) => api.rozmowy.zmien(id, praca ? { archiwum, praca } : { archiwum }));
      if (!r) return;
      akcje._watek(r.watek);
      if (archiwum) {
        akcje._poUsunieciu(id);
        Komunikaty.pokaz(T("watek.w_archiwum"), { etykieta: T("ui.cofnij"), akcja: () => akcje.archiwizuj(id, false) });
      }
    } catch (e) { akcje._blad(e); }
  },
  async doKosza(id) {
    try {
      const r = await akcje._zPraca((praca) => api.rozmowy.usun(id, { praca }).then(() => true));
      if (!r) return;
      sklep.ustaw((s) => ({ ...s, lista: Os.listaUsun(s.lista, id) }));
      akcje._poUsunieciu(id);
      Komunikaty.pokaz(T("watek.w_koszu"), { etykieta: T("ui.cofnij"), akcja: () => akcje.przywroc(id) });
    } catch (e) { akcje._blad(e); }
  },
  // rozmowa próbna nie ma kosza: znika od razu razem z sesjami i kartami, więc bez pytania „na zawsze?”
  async usunNaZawsze(id, { pytaj = true } = {}) {
    if (pytaj && !(await akcje.zapytaj({ rodzaj: "usun" }))) return;
    try {
      await api.rozmowy.usun(id, { trwale: true, praca: "zatrzymaj" });
      sklep.ustaw((s) => ({ ...s, lista: Os.listaUsun(s.lista, id) }));
      akcje._poUsunieciu(id);
    } catch (e) { akcje._blad(e); }
  },
  async przywroc(id) {
    try { const r = await api.rozmowy.przywroc(id); akcje._watek(r && r.watek); } catch (e) { akcje._blad(e); }
  },
  // otwarty wątek zniknął z listy (archiwum, kosz): widok wraca na start
  // fokus: na start (kompozytor) albo na sąsiedni wiersz listy, żeby nie spadł na <body>
  _poUsunieciu(id) {
    if (Trasa.biezaca().watek === id) { Fokus.odloz("kompozytor"); Trasa.idz({ widok: "start" }); return; }
    const a = document.activeElement, wiersz = a && a.closest && a.closest(".j-wiersz-l");
    const zWiersza = wiersz && wiersz.querySelector(`[data-watek="${CSS.escape(id)}"]`);
    if (a && a !== document.body && document.contains(a) && !zWiersza) return;
    const wiersze = [...document.querySelectorAll(".j-wiersz-w[data-watek]")].map((x) => x.dataset.watek);
    const i = wiersze.indexOf(id), obok = wiersze[i + 1] || wiersze[i - 1] || wiersze.find((x) => x !== id);
    Fokus.odloz(obok ? `.j-wiersz-w[data-watek="${CSS.escape(obok)}"]` : "kompozytor");
  },
  filtrListy(filtr) {
    sklep.zmien("lista", { filtr, q: "", porzadek: [], wg_klucza: {}, dalej: null, wczytana: false });
    akcje.wczytajListe();
  },
  async eksport(id) {
    try { const r = await api.rozmowy.eksport(id); pobierzBlob(r.blob, r.nazwa); } catch (e) { akcje._blad(e); }
  },
  podglad(plik) { sklep.ustaw({ podglad: plik || null }); },

  async wczesniejsze(id) {
    const { os: osie, przebiegi: przedOdczytem } = sklep.stan();
    const os = osie[id];
    if (!os || !os.przed || os.laduje) return;
    sklep.ustaw((s) => ({ ...s, os: { ...s.os, [id]: { ...s.os[id], laduje: true } } }));
    try {
      const odp = await api.rozmowy.os(id, { przed: os.przed });
      sklep.ustaw((s) => ({ ...s, os: { ...s.os, [id]: Os.osStrona(s.os[id], odp, "przed") },
        przebiegi: Os.dodajPrzebiegi(s.przebiegi, odp.zatrzymane, przedOdczytem) }));
    } catch (_) {
      sklep.ustaw((s) => ({ ...s, os: { ...s.os, [id]: { ...s.os[id], laduje: false } } }));
    }
  },
};
