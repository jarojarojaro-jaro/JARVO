// Akcje aplikacji (docs/HQ.md „Aplikacja”): zwykłe funkcje, które pytają API i wkładają wynik do sklepu. Reduktory są
// czyste w 15-os.js; tu tylko kolejność wywołań, łączenie zapytań i błędy dla właściciela.

// agent z /fleet (surowy fleet.json) w kształcie Agent z GET /agenci, gdy tej trasy nie ma (starszy serwer)
const agentZFloty = (a, i) => ({
  name: a.name, handle: a.handle || "", aliasy: a.aliasy || [], nazwa: a.short || a.title || a.name,
  nazwa_en: (a.en && (a.en.short || a.en.title)) || a.short || a.name, opis: a.description || "",
  opis_en: (a.en && a.en.description) || "", rola: a.rola || "", rola_en: (a.en && a.en.rola) || "", pokoj: a.room || "",
  emoji: a.emoji || "", rodzaj: a.kind || "", barwa: i % 10,
});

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

// Migawka i przyrosty mają wspólną kolejność. Kursor serwera jest nieprzezroczysty,
// więc porównujemy kolejność rozpoczęcia GET, nie tekst kursora ani czas powrotu.
const odczytyOsi = new Map();
const usuwaneProby = new Set();
function odczytOsi(id) {
  if (!odczytyOsi.has(id)) odczytyOsi.set(id, { numer: 0, przyjety: 0, aktywnosc: 0, proba: 0, czas: 0 });
  return odczytyOsi.get(id);
}
const aktywnoscWatku = (s, id) => Math.max((s.watki[id] || {}).aktywnosc_at || 0, (s.lista.wg_klucza[`w:${id}`]?.watek || {}).aktywnosc_at || 0,
  (Os.rozmowcaWatku(s.rozmowcy, id) || {}).aktywnosc_at || 0);

async function pobierzOs(id, pelny) {
  const st = odczytOsi(id), nr = ++st.numer, przed = sklep.stan(), os0 = przed.os[id];
  const po = !pelny && os0?.po, akt = aktywnoscWatku(przed, id);
  const odp = await api.rozmowy.os(id, po ? Os.dalszyCiag(os0) : {});
  if (odczytyOsi.get(id) !== st || nr < st.przyjety) return;
  st.przyjety = nr;
  sklep.ustaw((s) => {
    let os = Os.osStrona(po ? s.os[id] : null, odp, po ? "po" : undefined);
    // `akt`: do tej aktywności wątku oś jest kompletna („Nowe od tąd” po powrocie, 31-watek.js)
    if (!(os.akt >= akt)) os = { ...os, akt: Math.max(akt, s.os[id]?.akt || 0) };
    const przebiegi = Os.dodajPrzebiegi(s.przebiegi, odp.zatrzymane);
    return Os.stanPonowien(os === s.os[id] && przebiegi === s.przebiegi ? s : { ...s, przebiegi, os: { ...s.os, [id]: os } }, id, odp);
  });
  // GET po zwraca najwyżej 80 wpisów. Nie kręć się na otwartej turze, którą serwer powtarza.
  if (Os.jestDalej(odp, po)) akcje.dociagnijOs(id);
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
    // następny start strony (hq/web/start.js) pyta o oś rozmówcy z adresu, zanim wczyta się aplikacja
    if (lista && lista.length) Pamiec.daj("jarvo.watki_rozmowcow", Object.fromEntries(lista.filter((r) => r.watek_id).map((r) => [r.klucz, r.watek_id])));
  },
  async zmienRozmowce(klucz, zmiana) {
    try {
      const r = await api.rozmowcy.zmien(klucz, zmiana);
      if (r && r.rozmowca) sklep.ustaw((s) => ({ ...s, rozmowcy: s.rozmowcy.map((x) => (x.klucz === klucz ? r.rozmowca : x)) }));
    } catch (e) {
      Komunikaty.pokaz(e.tekst ? e.tekst() : String(e), { rodzaj: "blad" });
    }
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

  // start aplikacji: GET /app (agenci, właściciel, gotowość, funkcje); bez tej trasy (404) agenci z /fleet i stan
  // aktualizacji. Inny błąd: pasek „Nie udało się wczytać Jarva” z ponowieniem i samo ponowienie po 2, 4, 8, 15, 30 s.
  async wczytajAplikacje() {
    clearTimeout(akcje._appCzas);
    // zmiany rozmówców ze strumienia z czasu tego odczytu wchodzą na niego jeszcze raz: serwer drugi raz ich nie wyśle
    const wDrodze = [];
    const haki = ["hello", "rozmowca.stan", "watek.zmiana"].map((typ) => Strumien.naZdarzenie(typ, (_, z) => wDrodze.push(z)));
    try {
      const a = await api.aplikacja();
      akcje._appProba = 0;
      if (a.katalog_danych) Sciezki.ustaw(a.katalog_danych);      // ścieżki floty w tekście (07-sciezki.js)
      Instalacja.id = a.instalacja || "";
      const jezyk = jezykNaStart(a, chosenLocale(), navigator.languages || [navigator.language]);
      if (jezyk) await ustawJezyk(jezyk).catch(() => {});         // bez angielskiego słownika zostaje polski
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
      if (e.status !== 404) {
        const proba = (akcje._appProba = (akcje._appProba || 0) + 1);
        sklep.ustaw({ blad_aplikacji: true });
        akcje._appCzas = setTimeout(() => akcje.wczytajAplikacje(), [2, 4, 8, 15, 30][Math.min(4, proba - 1)] * 1000);
        return;
      }
      sklep.ustaw({ blad_aplikacji: false });
      const [a, u] = await Promise.all([api.agenci().catch(() => null), api.aktualizacjaStan().catch(() => null)]);
      if (a && a.agenci) akcje.ustawAgentow(a.agenci);
      else {
        const f = await api.flotaAgenci().catch(() => null);
        akcje.ustawAgentow(((f && f.agents) || []).map(agentZFloty));
      }
      if (u) sklep.ustaw({ aktualizacja: u });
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
      Komunikaty.pokaz(T(action === "check" ? "akt.sprawdzam" : action === "cancel" ? "akt.odwolana" : r && r.powod === "karty" ? "akt.czeka_karty"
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

  szukaj(q) {
    sklep.zmien("lista", { q });
    clearTimeout(akcje._szukaj);
    akcje._szukaj = setTimeout(() => akcje.wczytajListe(), 250);
  },

  // wątek otwarty w widoku: migawka wątku, osi i aktywnych przebiegów bez rwania (Strumien.migawka)
  // Migawka wątku: wątek, oś i przebiegi z tekstem do chwili `seq`: aktywne, nieudane do ponowienia (karta z „Ponów”
  // po przeładowaniu) i te, które w sklepie wciąż wyglądają na trwające, choć wątek nie słuchał strumienia (przebieg
  // skończył się, gdy był zamknięty: bez tego dymek kręciłby się do przeładowania strony).
  otworzWatek(id) {
    return Strumien.migawka(id, async () => {
      const st = odczytOsi(id), poprzedni = sklep.stan().watki[id];
      // Nie wstrzymuj widocznej odpowiedzi do powrotu metadanych i przebiegów.
      const [w] = await Promise.all([api.rozmowy.wez(id), pobierzOs(id)]);
      st.aktywnosc = Math.max(st.aktywnosc, w.watek.aktywnosc_at || 0);
      const ids = new Set((w.watek.przebiegi_aktywne || []).map((p) => p.id));
      for (const p of Object.values(sklep.stan().przebiegi)) if (p.watek_id === id && !Os.KONCOWE.has(p.stan)) ids.add(p.id);
      const pelne = await Promise.all([...ids].map((pid) => api.przebiegi.wez(pid).then((r) => r.przebieg, () => null)));
      return { seq: w.seq, watek: w.watek, poprzedni, st, pelne: pelne.filter(Boolean), ponowienia: w.watek.przebiegi_do_ponowienia || [] };
    }, (r) => sklep.ustaw((s) => {
      if (odczytyOsi.get(id) !== r.st) return s;
      const teraz = s.watki[id] || s.lista.wg_klucza[`w:${id}`]?.watek;
      const watek = teraz !== r.poprzedni && teraz?.aktywnosc_at >= r.watek.aktywnosc_at ? { ...r.watek, ...teraz } : r.watek;
      const przebiegi = { ...Os.dodajPrzebiegi(s.przebiegi, r.ponowienia) };
      for (const p of r.pelne) {
        if (!Os.KONCOWE.has(przebiegi[p.id]?.stan) || Os.KONCOWE.has(p.stan)) przebiegi[p.id] = Os.zMigawki(p);
      }
      // drugi odczyt zaraz po otwarciu zwykle nic nie wnosi: ten sam obiekt, więc rozmowa nie rysuje się drugi raz
      const watki = JSON.stringify(s.watki[id]) === JSON.stringify(watek) ? s.watki : { ...s.watki, [id]: watek };
      return { ...s, watki, przebiegi };
    }));
  },
  // Telefon zaczyna od nowej rozmowy, a następne dotknięcie to zwykle ostatni rozmówca albo Jarvo. Jego rozmowa wczytuje
  // się i składa schowana (Rozmowy, 90-app.js), więc wejście tylko ją odsłania.
  async rozmowaNaZapas() {
    const { rozmowcy, aplikacje } = sklep.stan(), ostatni = Pamiec.wez("jarvo.ostatni_rozmowca", null);
    const r = rozmowcy.find((x) => x.klucz === ostatni) || rozmowcy.find((x) => x.klucz === "f:jarvo") || rozmowcy[0];
    if (!r || !r.watek_id || trasaRozmowcy(r, aplikacje).widok !== "rozmowca") return;
    if (!sklep.stan().os[r.watek_id]) await akcje.otworzWatek(r.watek_id);
    sklep.ustaw({ rozmowa_zapas: r.klucz });
  },
  // wyjście z wątku: zakończone przebiegi bez kart (zgoda wygasła, odpowiedź na zgodę) wypadają ze sklepu, żeby nie
  // rósł z każdym otwartym wątkiem. Zostaje tura zatrzymana albo urwana, której powodu oś nie ma: powrót czyta tylko
  // przyrost, więc bez niej „Zatrzymane · Ponów” znikałoby po przejściu do innej rozmowy.
  zapomnijWatek(id) {
    sklep.ustaw((s) => {
      const lista = Object.values(s.przebiegi).filter((p) => p.watek_id === id);
      // ponowienie w toku można jeszcze anulować, więc jego tura zostaje do końca
      const ponowione = Os.ponowioneTury(lista, true), naOsi = new Set();
      for (const x of (s.os[id] || {}).pozycje || []) if (x.rodzaj === "blad_tury" && (x.zatrzymany || Os.urwanaTura(x))) naOsi.add(x.przebieg_id);
      const zostaje = (p) => p.watek_id !== id || !Os.KONCOWE.has(p.stan) || p.zgoda_wygasla
        || (!!s.os[id] && (p.stan === "zatrzymane" || Os.urwanaTura(p)) && !ponowione.has(p.id) && !naOsi.has(p.id));
      const zostaja = Object.entries(s.przebiegi).filter(([, p]) => zostaje(p));
      return zostaja.length === Object.keys(s.przebiegi).length ? s : { ...s, przebiegi: Object.fromEntries(zostaja) };
    });
  },

  // Podgląd dociera także po wypisaniu z ramek wątku. Odśwież tylko odwiedzane rozmowy, w tym tę opuszczoną podczas
  // pobierania pierwszej strony i otwartą, której subskrypcję lider zdążył zapomnieć (karta długo w tle).
  poZmianie(w) {
    const st = odczytyOsi.get(w?.id);
    if (!st || !(w.aktywnosc_at > st.aktywnosc)) return;
    st.aktywnosc = w.aktywnosc_at;
    if (!Strumien.slucha(w.id) || !Strumien.slychac(w.id)) akcje.dociagnijOs(w.id);
  },

  // Jedno zapytanie w toku, następne zebrane w jedno. Bez subskrypcji nie przyjdzie przebieg.koniec: ustal stan żywych
  // dymków równolegle z osią, bez pełnej migawki. Bez sieci i przy błędzie serwera ponawiane, bo zdarzenie o tej
  // wiadomości drugi raz nie przyjdzie.
  async dociagnijOs(id, pelny) {
    const st = odczytOsi(id);
    st.pelny ||= !!pelny;
    if (st.trwa) { st.jeszcze = true; return; }
    clearTimeout(st.czas);
    st.trwa = true;
    const calosc = st.pelny, odczyty = [pobierzOs(id, calosc)];
    st.pelny = false;
    if (!Strumien.slucha(id) || !Strumien.slychac(id)) {
      for (const p of Object.values(sklep.stan().przebiegi)) {
        if (p.watek_id !== id || Os.KONCOWE.has(p.stan)) continue;
        odczyty.push(api.przebiegi.wez(p.id).then(({ przebieg }) => {
          if (Os.KONCOWE.has(przebieg.stan)) sklep.ustaw((s) => ({
            ...s, przebiegi: { ...s.przebiegi, [p.id]: Os.zMigawki(przebieg) },
          }));
        }));
      }
    }
    const [os] = await Promise.allSettled(odczyty);
    st.trwa = false;
    if (os.status === "fulfilled") st.proba = 0;
    else {
      st.pelny ||= calosc;
      const kod = os.reason?.status;
      if (!kod || kod >= 500) st.czas = setTimeout(() => akcje.dociagnijOs(id), [1, 2, 4, 8, 15][Math.min(4, st.proba++)] * 1000);
    }
    if (st.jeszcze) { st.jeszcze = false; return akcje.dociagnijOs(id); }
  },

  // ------------------------------------------------------------------------------------------- wysyłka
  // Dymek właściciela od razu (wysylane w sklepie), potem POST. Bez wątku (`watek` null): POST /rozmowy z pierwszą
  // wiadomością i przejście do nowego wątku. Ten sam `klucz` przy ponowieniu = ta sama wiadomość na serwerze.
  // Zawsze `tryb_kolejki: "dopisz"`: Enter w trakcie pracy agenta dopisuje wiadomość do trwającej tury (jak terminal).
  async wyslij(dane, przyjmij) {
    const { watek = null, tekst = "", pliki = [], obrazy = [], adresaci = null, koordynator = "jarvo", czat = false, proba = false } = dane;
    if (watek && Komendy.zmianaModelu(watek)) return Komendy.poWyborze(watek, () => akcje.wyslij(dane, przyjmij));
    if (przyjmij && !przyjmij()) return null;
    const k = Pisanie.kluczPola(watek, proba);
    const klucz = dane.klucz || Pisanie.klucz(crypto.getRandomValues(new Uint8Array(16)));
    // „Ponów” ma wysłać pierwotny wybór, nawet jeśli właściciel w międzyczasie przestawił stopkę.
    const opcjeStartu = watek ? null : dane.opcjeStartu || { model: sklep.stan().model_startu, wysilek: sklep.stan().wysilek_startu || undefined };
    const o = { watek, klucz, tekst, pliki, obrazy, adresaci, koordynator, czat, proba, opcjeStartu, ts: Date.now() / 1000, stan: "wysylanie", blad: null };
    const zmienO = (s, f) => ({ ...s.wysylane, [k]: (s.wysylane[k] || []).flatMap((x) => (x.klucz === klucz ? f(x) : [x])) });
    sklep.ustaw((s) => ({ ...s, wysylane: { ...s.wysylane, [k]: (s.wysylane[k] || []).filter((x) => x.klucz !== klucz).concat([o]) } }));
    if (window.performance && performance.mark) performance.mark("jarvo:babel");
    zapamietajObrazy(klucz, obrazy);
    const cialo = { tekst, klucz, tryb_kolejki: "dopisz", zalaczniki: pliki.map((p) => p.path), obrazy: obrazy.map((x) => ({ nazwa: x.nazwa, dane: x.dane })) };
    if (adresaci) cialo.adresaci = adresaci;
    try {
      if (!watek) {
        // czat: zwykła rozmowa (wiadomość bez wzmianki do modelu, bez roli koordynatora); model: wybór ze startu (33-stopka.js)
        const odp = await api.rozmowy.utworz({ tytul: "", koordynator, czat, ...(proba ? { proba } : {}), ...opcjeStartu, wiadomosc: cialo });
        const id = odp.watek.id;
        sklep.ustaw((s) => ({ ...s, wysylane: zmienO(s, () => []),
          watki: { ...s.watki, [id]: odp.watek },
          os: s.os[id] ? s.os : { ...s.os, [id]: Os.osStrona(null, { pozycje: odp.wpis ? [Os.zWpisu(odp.wpis)] : [] }) },
          przebiegi: Os.dodajPrzebiegi(s.przebiegi, odp.przebiegi), lista: Os.listaZmiana(s.lista, odp.watek) }));
        akcje.ostrzezenia(odp.ostrzezenia, koordynator);
        const teraz = Trasa.biezaca();
        if ((teraz.widok === "nowa" || teraz.widok === "start") && !!teraz.proba === proba) {
          Fokus.odloz("kompozytor");
          Trasa.idz({ widok: "watek", watek: id });
        }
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
    if (o) akcje.wyslij(o, () => sklep.stan().wysylane[k]?.includes(o));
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
  async zgoda(p, z, wybor) {
    const teraz = () => sklep.stan().przebiegi[p.id] || p;
    try {
      const r = await api.przebiegi.zgoda(p.id, wybor, z.request_id);
      const a = document.activeElement, wKarcie = !!(a && a.closest && a.closest(".j-zgoda"));
      const { zgoda_odp: odp } = teraz();
      akcje._przebieg(r && r.przebieg, { zgoda_odp: Os.dodajOdpowiedz(odp, r && r.przebieg && r.przebieg.zgoda, z, wybor) });
      if (wKarcie) Fokus.odloz(`[data-zgoda-po="${CSS.escape(z.request_id)}"]`);
    } catch (e) {
      if (e.kod === "zgoda_wygasla") akcje._przebieg({ id: p.id }, { zgoda: Os.bezProsby(teraz().zgoda, z.request_id), zgoda_wygasla: { ...z, wygasla: true } });
      else akcje._blad(e);
    }
  },
  async ponow(pid) {
    const watek = sklep.stan().przebiegi[pid]?.watek_id;
    if (watek && Komendy.zmianaModelu(watek)) return Komendy.poWyborze(watek, () => akcje.ponow(pid));
    try {
      const r = await api.przebiegi.ponow(pid);
      if (r && r.przebieg) sklep.ustaw((s) => ({ ...s, przebiegi: Os.dodajPrzebiegi(s.przebiegi, [r.przebieg]) }));
    } catch (e) { akcje._blad(e); }
  },
  async wyslijTeraz(pid) {
    const watek = sklep.stan().przebiegi[pid]?.watek_id;
    if (watek && Komendy.zmianaModelu(watek)) return Komendy.poWyborze(watek, () => akcje.wyslijTeraz(pid));
    try { const r = await api.przebiegi.wyslijTeraz(pid); akcje._przebieg(r && r.przebieg); } catch (e) { akcje._blad(e); }
  },
  // „Wyślij teraz do trwającej pracy”: wiadomość z kolejki jako dopisek do trwającej tury; gdy się nie da, serwer
  // mówi czemu (komunikat błędu w dymku)
  async doPracy(pid) {
    const watek = sklep.stan().przebiegi[pid]?.watek_id;
    if (watek && Komendy.zmianaModelu(watek)) return Komendy.poWyborze(watek, () => akcje.doPracy(pid));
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
  // rozmowa próbna nie ma kosza: znika od razu ze swoimi sesjami i kartami, bez „na zawsze?” i bez „Cofnij”
  async usunProbe(id) {
    if (usuwaneProby.has(id)) return;
    usuwaneProby.add(id);
    const trwa = Komunikaty.pokaz(T("proba.usuwam"), { czas: 60000 });
    try {
      await api.rozmowy.usun(id, { praca: "zatrzymaj" });
      clearTimeout(odczytyOsi.get(id)?.czas);
      odczytyOsi.delete(id);
      sklep.ustaw((s) => Os.zastosujZdarzenie(s, "watek.usuniety", { id }));
      akcje._poUsunieciu(id);
    } catch (e) { akcje._blad(e); } finally {
      usuwaneProby.delete(id);
      Komunikaty.zamknij(trwa);
    }
  },
  async usunNaZawsze(id) {
    if (!(await akcje.zapytaj({ rodzaj: "usun" }))) return;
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
    const os = sklep.stan().os[id];
    if (!os || !os.przed || os.laduje) return;
    sklep.ustaw((s) => ({ ...s, os: { ...s.os, [id]: { ...s.os[id], laduje: true } } }));
    try {
      const odp = await api.rozmowy.os(id, { przed: os.przed });
      sklep.ustaw((s) => s.os[id].laduje && s.os[id].przed === os.przed
        ? Os.stanPonowien({ ...s, os: { ...s.os, [id]: Os.osStrona(s.os[id], odp, "przed") },
          przebiegi: Os.dodajPrzebiegi(s.przebiegi, odp.zatrzymane) }, id, odp) : s);
    } catch (_) {
      sklep.ustaw((s) => ({ ...s, os: { ...s.os, [id]: { ...s.os[id], laduje: false } } }));
    }
  },
};
