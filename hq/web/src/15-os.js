// Oś czasu i reduktory zdarzeń (czyste, testy node w tests/test_hq_front.py): lista wątków, strony osi (scalanie po
// stałym `id` pozycji), przebiegi ze strumienia (delty i kroki tylko po kursorze migawki), przebiegi z odpowiedzi
// zapisów (bez gubienia tekstu ze strumienia), widok osi (kroki zwinięte w trybie Prosty, pozycje trwającej tury
// schowane w żywym dymku, wiadomości w drodze), „Nowe od tąd”, zgoda (ryzyko, wybory) i klasa błędu przebiegu.
// `Pisanie`: czyste pomocniki kompozytora (adresat wiadomości, podpowiedzi wzmianek, klucz wysyłki).

const Os = (() => {
  const KONCOWE = new Set(["gotowe", "blad", "zatrzymane", "przerwane", "zgubione", "anulowane", "wlaczony"]);
  const PONOWIALNE = new Set(["blad", "przerwane", "zgubione", "zatrzymane"]);
  const urwanaTura = (p) => p.blad?.kod === "przerwana_restartem"
    || (!p.blad?.kod && (p.stan === "przerwane" || p.stan === "zgubione"));
  function ponowioneTury(lista, tylkoZakonczone = false) {
    const ids = new Set();
    for (const p of lista) {
      if (p.ponowienie_z && p.stan !== "anulowane" && (!tylkoZakonczone || KONCOWE.has(p.stan))) ids.add(p.ponowienie_z);
    }
    return ids;
  }
  // Stop: przebiegi z turą u bramy (i wysyłane: stop zaraz po przyjęciu); drugi Stop na „zatrzymywanie” ponawia
  const DO_ZATRZYMANIA = new Set(["wysylanie", "przyjety", "pracuje", "czeka_na_ture", "czeka_na_zgode", "zatrzymywanie"]);
  const czesci = (k) => { const s = String(k || ""), i = s.lastIndexOf("."); return i <= 0 ? null : [s.slice(0, i), Number(s.slice(i + 1))]; };
  // > 0: kursor `a` późniejszy niż `b`. Inna epoka (restart serwera) = późniejszy; brak `b` = późniejszy.
  function porownaj(a, b) {
    const x = czesci(a), y = czesci(b);
    if (!x) return -1;
    if (!y || x[0] !== y[0]) return 1;
    return x[1] - y[1];
  }

  // ------------------------------------------------------------------------------------------- lista wątków
  const FILTRY = {
    rozmowy: (w) => !w.usuniety_at && !w.archiwum && w.rodzaj !== "test",
    archiwum: (w) => !w.usuniety_at && !!w.archiwum,
    kosz: (w) => !!w.usuniety_at,
  };
  const klucz = (w) => `w:${w.id}`;
  function sortuj(lista) {
    const wg = lista.wg_klucza, przypiete = lista.filtr === "rozmowy";
    const porzadek = Object.keys(wg).sort((a, b) => {
      const x = wg[a].watek, y = wg[b].watek;
      return (przypiete ? (y.przypiety ? 1 : 0) - (x.przypiety ? 1 : 0) : 0)
        || (y.aktywnosc_at || 0) - (x.aktywnosc_at || 0) || (y.id > x.id ? 1 : y.id < x.id ? -1 : 0);
    });
    return { ...lista, porzadek };
  }
  // strona z GET /rozmowy: pierwsza zastępuje listę, następne (przed=dalej) dopisują
  function listaStrona(lista, odp, dopisz) {
    const wg = dopisz ? { ...lista.wg_klucza } : {};
    for (const w of odp.watki || []) wg[klucz(w)] = { typ: "watek", watek: w };
    return sortuj({ ...lista, wg_klucza: wg, dalej: odp.dalej || null, laduje: false, blad: null, wczytana: true });
  }
  // watek.zmiana: wstaw albo zaktualizuj, gdy pasuje do filtra; inaczej usuń. Przy wyszukiwaniu tylko aktualizacja.
  function listaZmiana(lista, w) {
    const k = klucz(w), jest = !!lista.wg_klucza[k];
    const pasuje = (FILTRY[lista.filtr] || FILTRY.rozmowy)(w);
    if (pasuje && (jest || !lista.q)) return sortuj({ ...lista, wg_klucza: { ...lista.wg_klucza, [k]: { typ: "watek", watek: w } } });
    return jest ? listaUsun(lista, w.id) : lista;
  }
  function listaUsun(lista, id) {
    const k = `w:${id}`;
    if (!lista.wg_klucza[k]) return lista;
    const wg = { ...lista.wg_klucza };
    delete wg[k];
    return { ...lista, wg_klucza: wg, porzadek: lista.porzadek.filter((x) => x !== k) };
  }

  // ------------------------------------------------------------------------------------------- oś wątku
  // Przyrost nie powtarza starych pozycji, więc każda odpowiedź osi niesie bieżący stan ponowień wątku: `ponowione`
  // (tury z zakończonym ponowieniem, ich błąd znika) i `do_ponowienia` (tury, które można jeszcze ponowić).
  function stanPonowien(s, id, odp) {
    if (!odp.do_ponowienia) return s;
    const ponowione = new Set(odp.ponowione), mozna = new Set(odp.do_ponowienia), os = s.os[id];
    const zgodny = (p, pid) => (p.mozna_ponowic === undefined || p.mozna_ponowic === mozna.has(pid) ? p : { ...p, mozna_ponowic: mozna.has(pid) });
    let przebiegi = s.przebiegi, osie = s.os, zmiana = false;
    for (const p of Object.values(s.przebiegi)) {
      if (p.watek_id !== id || !KONCOWE.has(p.stan)) continue;
      const n = ponowione.has(p.id) ? null : zgodny(p, p.id);
      if (n === p) continue;
      if (przebiegi === s.przebiegi) przebiegi = { ...przebiegi };
      if (n) przebiegi[p.id] = n; else delete przebiegi[p.id];
    }
    const pozycje = [];
    for (const x of (os && os.pozycje) || []) {
      if (x.rodzaj === "blad_tury" && ponowione.has(x.przebieg_id)) { zmiana = true; continue; }
      const z = x.zatrzymany && zgodny(x.zatrzymany, x.przebieg_id);
      const n = z !== x.zatrzymany ? { ...x, zatrzymany: z } : x.rodzaj === "blad_tury" ? zgodny(x, x.przebieg_id) : x;
      zmiana = zmiana || n !== x;
      pozycje.push(n);
    }
    if (zmiana) osie = { ...osie, [id]: { ...os, pozycje } };
    return osie === s.os && przebiegi === s.przebiegi ? s : { ...s, os: osie, przebiegi };
  }
  // strona osi: `kierunek` "przed" (starsze, na początek), "po" (nowsze, na koniec) albo brak (najnowsza strona).
  // Pozycje o znanym id podmieniane w miejscu; `pelny` (kompresja) zastępuje wszystko. Nowe wiersze agenta ze strony
  // „po” stają przed wpisami panelu o późniejszym czasie, jak w scalaniu serwera (25.11: odpowiedź Jarva z 876,25
  // przyszła po wpisie właściciela z 876,37, który osWpis dał już na koniec, i stała pod nim).
  function osStrona(os, odp, kierunek) {
    // Kursor nie przeskakuje trwającej tury. Na powrocie serwer może więc jeszcze raz
    // oddać jej ostatnią grupę kroków. Bez zmian nie ma po co układać osi od początku.
    if (os && kierunek === "po" && !odp.pelny && odp.po === os.po && !odp.niedostepni && !os.niedostepni?.length
      && (!odp.pozycje?.length || (odp.pozycje.length === 1 && rowne(odp.pozycje[0], os.pozycje.at(-1), 4)))) return os;
    if (odp.pelny) { os = null; kierunek = undefined; }
    const stare = os && kierunek ? os.pozycje : [];
    const wgId = new Map(stare.map((p, i) => [p.id, i]));
    const pozycje = stare.slice(), nowe = [];
    for (const p of odp.pozycje || []) {
      const i = wgId.get(p.id);
      if (i != null) { if (!cofaKomende(pozycje[i], p.wpis)) pozycje[i] = p; }
      else { wgId.set(p.id, -1); nowe.push(p); }
    }
    if (kierunek !== "po") return strona(os, odp, kierunek, kierunek === "przed" ? nowe.concat(pozycje) : pozycje.concat(nowe));
    const out = pozycje;
    for (const p of nowe) {
      let j = out.length;
      if (!p.wpis) while (j > 0 && out[j - 1].wpis && (out[j - 1].ts || 0) > (p.ts || 0)) j--;
      out.splice(j, 0, p);
    }
    return strona(os, odp, kierunek, out);
  }
  function strona(os, odp, kierunek, out) {
    return {
      pozycje: out, laduje: !!(kierunek === "po" && os?.laduje),
      przed: kierunek === "po" && os ? os.przed : odp.przed || null,
      po: kierunek === "przed" && os ? os.po : odp.po || (os && os.po) || null,
      niedostepni: odp.niedostepni || [],
    };
  }
  // strona „po” pełna i z nowym kursorem: serwer ma następne pozycje (ten sam kursor = znów ta sama trwająca tura)
  const STRONA = 80;
  const jestDalej = (odp, po) => !!po && !odp.pelny && (odp.pozycje || []).length >= STRONA && odp.po !== po;
  // Odczyt „po” kursorze. Wynik komendy zmienia jej wpis zamiast dodać nowy, więc serwer dostaje też numery komend,
  // które ta karta zna jako trwające, i oddaje ich bieżący stan (27.12: kompresja kręciła się bez końca po powrocie).
  const dalszyCiag = (os) => {
    const trwa = os.pozycje.filter((p) => p.wpis?.dane?.trwa).map((p) => p.wpis.seq).join(",");
    return trwa ? { po: os.po, trwa } : { po: os.po };
  };
  // spóźniona odpowiedź z początkiem komendy, gdy jej wynik już przyszedł strumieniem
  const cofaKomende = (byla, wpis) => !!wpis?.dane?.trwa && byla?.wpis?.dane?.typ === "komenda" && !byla.wpis.dane.trwa;
  const zWpisu = (wpis) => ({ id: wpis.id, rodzaj: wpis.rodzaj === "system" ? "system" : "wlasciciel", ts: wpis.utworzony_at,
    tekst: wpis.tekst, tryb: wpis.tryb, wpis });
  function osWpis(os, wpis) {
    if (!os) return os;
    const i = os.pozycje.findIndex((p) => p.id === wpis.id), p = zWpisu(wpis);
    if (cofaKomende(os.pozycje[i], wpis)) return os;
    const pozycje = os.pozycje.slice();
    if (i >= 0) pozycje[i] = { ...pozycje[i], ...p };
    else pozycje.push(p);
    return { ...os, pozycje };
  }

  // dopisek właściciela do trwającej tury (`dane.dopisane_do`) tnie jej żywy dymek: tekst i kroki do tej chwili
  // stoją nad dopiskiem, dalsza praca pod nim (25.11 właściciel: „nowsza wiadomość pokazuje się wcześniej”, bo cały
  // dymek tury od 01:11 stał pod dopiskami z 01:12 i 01:17). Migawka serwera niesie te same cięcia (`ciecia`).
  function ciecie(przebiegi, wpis) {
    const pid = wpis && wpis.dane && wpis.dane.dopisane_do, p = pid && przebiegi[pid];
    if (!p || KONCOWE.has(p.stan) || (p.ciecia || []).some((c) => c.wpis === wpis.id)) return przebiegi;
    const c = { wpis: wpis.id, tekst: (p.tekst || "").length, ts: wpis.utworzony_at };
    return { ...przebiegi, [pid]: { ...p, ciecia: (p.ciecia || []).concat([c]) } };
  }

  // ------------------------------------------------------------------------------------------- przebiegi
  // migawka GET /przebiegi/{id}: tekst i kroki do chwili `seq`; późniejsze zdarzenia dochodzą po kursorze
  const zMigawki = (p) => {
    const { tekst_dotad, kroki_dotad, seq, wiek_tempa, ...reszta } = p;
    if (p.postep?.strumien && Number.isFinite(wiek_tempa)) reszta.postep_at = Date.now() / 1000 - wiek_tempa;
    return { ...reszta, tekst: tekst_dotad || "", kroki: kroki_dotad || [], _kursor: seq || null };
  };
  const swiezy = (p, kursor) => !p || !p._kursor || !kursor || porownaj(kursor, p._kursor) > 0;
  // krok myśli na żywo (`kid`, sesje omp): `zmiana` podmienia go (koniec myśli: zwinięty, tekst po redakcji), delty
  // `przebieg.krokd` dopisują tekst (ostatnie MYSL_ZYWA znaków, jak serwer)
  const MYSL_ZYWA = 2048;
  // kod pisany na żywo w kroku: najwyżej KOD_ZYWY znaków końca (serwer trzyma do 2 mln; pętla w argumentach
  // narzędzia nie zamrozi karty sklejaniem wielu megabajtów co 32 ms)
  const KOD_ZYWY = 1000000;
  const poKid = (kroki, kid) => { for (let i = kroki.length - 1; i >= 0; i--) if (kroki[i].kid === kid) return i; return -1; };
  // kod pisany w argumentach (`kod`, tylko z `przebieg.krokd` i migawki) zostaje, gdy serwer przysyła krok bez niego
  const zKodem = (stary, k) => (stary.kod && !k.kod ? { ...k, kod: stary.kod } : k);
  function krok(kroki, faza, k) {
    if (faza === "wyjscie") {                    // wyjście kroku w trakcie (sesje omp): ten sam krok z nowym podglądem
      const i = kroki.findIndex((x) => x.ref && x.ref === k.ref);
      if (i < 0) return kroki;
      const n = kroki.slice(); n[i] = zKodem(kroki[i], k); return n;
    }
    if (faza === "zmiana") {
      const i = k.kid ? poKid(kroki, k.kid) : -1;
      if (i < 0) return kroki.concat([k]);
      const n = kroki.slice(); n[i] = zKodem(kroki[i], k); return n;
    }
    if (faza === "koniec") {
      for (let i = kroki.length - 1; i >= 0; i--) {
        const x = kroki[i];
        if ((k.kid && x.kid === k.kid) || (x.narzedzie === k.narzedzie && x.ts === k.ts && x.czas_ms == null)) {
          const n = kroki.slice(); n[i] = zKodem(x, k); return n;
        }
      }
    }
    if (faza === "start" && k.kid && poKid(kroki, k.kid) >= 0) return kroki;     // ta sama myśl z migawki i ze strumienia
    return kroki.concat([k]);
  }
  function krokDelta(kroki, kid, tekst, kod) {
    const i = poKid(kroki, kid);
    if (i < 0 || (!tekst && !kod)) return kroki;
    const n = kroki.slice();
    n[i] = kod ? { ...kroki[i], kod: ((kroki[i].kod || "") + kod).slice(-KOD_ZYWY) }
      : { ...kroki[i], komentarz: (kroki[i].komentarz + tekst).slice(-MYSL_ZYWA) };
    return n;
  }
  const pusty = (id) => ({ id, tekst: "", kroki: [] });
  function przebieg(przebiegi, typ, d, kursor) {
    const id = typ === "przebieg.stan" ? d.przebieg && d.przebieg.id : d.id;
    if (!id) return przebiegi;
    const p = przebiegi[id];
    // Migawka zawiera też stan. Starsze „pracuje” potrafiło wyzerować nowszy postęp czytania.
    if (typ !== "przebieg.koniec" && !swiezy(p, kursor)) return przebiegi;
    const b = p || { ...pusty(id), watek_id: d.watek_id, agent: d.agent };
    // postęp z ciszy znika przy każdym zdarzeniu; tempo z własnego strumienia tury (`strumien`) zostaje do następnego
    const zywy = { ostatnie_zdarzenie_at: d.ostatnie_at || Date.now() / 1000, postep: b.postep && b.postep.strumien ? b.postep : null };
    let n = b;
    switch (typ) {
      case "przebieg.stan": n = { ...b, ...d.przebieg }; break;
      case "przebieg.delta": n = { ...b, ...zywy, tekst: b.tekst + (d.tekst || "") }; break;
      case "przebieg.narzedzie": n = { ...b, ...zywy, kroki: krok(b.kroki, d.faza, d.krok || {}),
        ...(d.granica ? { granice: (b.granice || []).concat([d.granica]) } : {}) }; break;
      case "przebieg.krokd": n = d.kod ? { ...b, kroki: krokDelta(b.kroki, d.kid, null, d.kod) }   // kod nie przerywa ciszy
        : { ...b, ...zywy, kroki: krokDelta(b.kroki, d.kid, d.tekst) }; break;
      case "przebieg.komentarz": case "przebieg.podagent": n = { ...b, ...zywy }; break;
      case "przebieg.postep": n = { ...b, postep: d.postep || null,
        ...(d.postep && d.postep.strumien ? { postep_at: Date.now() / 1000 } : {}),
        ...(d.ostatnie_at ? { ostatnie_zdarzenie_at: d.ostatnie_at } : {}) }; break;
      // wygasła prośba zostaje w `zgoda_wygasla` także po końcu przebiegu („Czas minął” + „Poproś ponownie”)
      case "przebieg.zgoda": n = { ...b, zgoda: d.zgoda, ...(d.zgoda && d.zgoda.wygasla ? { zgoda_wygasla: d.zgoda } : {}) }; break;
      case "przebieg.koniec": n = { ...b, stan: d.stan, blad: d.blad || null, postep: null }; break;
      default: return przebiegi;
    }
    return { ...przebiegi, [id]: n };
  }

  // przebiegi z odpowiedzi POST wysyłki (widok bez tekst_dotad): nowe dodane, znane zostają ze swoim tekstem i stanem
  // (strumień mógł być szybszy niż odpowiedź); brakujące pola uzupełnione
  function dodajPrzebiegi(przebiegi, lista) {
    let out = przebiegi;
    for (const p of lista || []) {
      if (!p || !p.id) continue;
      const { tekst_dotad, kroki_dotad, seq, ...reszta } = p;
      if (out === przebiegi) out = { ...przebiegi };
      if (out[p.id]) {
        const jest = out[p.id];
        const m = { ...reszta, ...jest };
        if (KONCOWE.has(reszta.stan) && !KONCOWE.has(jest.stan)) {
          m.stan = reszta.stan;
          if (reszta.blad) m.blad = reszta.blad;
          if (reszta.zakonczony_at) m.zakonczony_at = reszta.zakonczony_at;
        } else if (reszta.blad && !jest.blad) {
          m.blad = reszta.blad;
        }
        out[p.id] = m;
      } else {
        out[p.id] = { ...pusty(p.id), ...reszta };
      }
    }
    return out;
  }
  // przebieg z odpowiedzi akcji (stop, zgoda, ponów): stan z serwera wygrywa, tekst i kroki ze strumienia zostają;
  // stan końcowy ze strumienia nie cofa się do wcześniejszego z odpowiedzi, która przyszła później
  function scalPrzebieg(przebiegi, p, dodatki) {
    if (!p || !p.id) return przebiegi;
    const { tekst_dotad, kroki_dotad, seq, ...reszta } = p;
    const jest = przebiegi[p.id] || pusty(p.id);
    const n = { ...jest, ...reszta, ...(dodatki || {}) };
    if (KONCOWE.has(jest.stan) && !KONCOWE.has(reszta.stan)) n.stan = jest.stan;
    return { ...przebiegi, [p.id]: n };
  }

  // ------------------------------------------------------------------------------------------- rozmówcy
  // Rozmówcy omp nie są agentami floty: do mapy agentów trafiają pod kluczem (`s:<wpis>`), żeby nazwa, figurka
  // i żywy dymek przebiegu (agent = klucz) wyglądały jak u agentów Hermesa. Kolejność floty bez zmian.
  function agenciRozmowcow(agenci, rozmowcy) {
    const out = {};
    for (const [k, a] of Object.entries(agenci || {})) if (!a._rozmowca) out[k] = a;
    for (const r of rozmowcy || []) {
      if (r.zaplecze !== "omp" || out[r.klucz]) continue;
      out[r.klucz] = { name: r.klucz, handle: "", nazwa: r.nazwa, nazwa_en: r.nazwa_en, opis: r.opis, pokoj: r.pokoj || "",
        rodzaj: "rozmowca", stan: "aktywny", _rozmowca: true };
    }
    return out;
  }
  const rozmowcaWatku = (rozmowcy, wid) => (rozmowcy || []).find((r) => r.watek_id === wid) || null;
  function rozmowcyZmiana(rozmowcy, klucz, zmiana) {
    let jest = false;
    const out = (rozmowcy || []).map((r) => { if (r.klucz !== klucz) return r; jest = true; return { ...r, ...zmiana }; });
    return jest ? out : rozmowcy;
  }

  // ------------------------------------------------------------------------------------------- zdarzenie → stan
  function zastosujZdarzenie(s, typ, d, kursor) {
    if (!d) return s;
    if (typ.startsWith("przebieg.")) {
      const przebiegi = przebieg(s.przebiegi, typ, d, kursor);
      return przebiegi === s.przebiegi ? s : { ...s, przebiegi };
    }
    switch (typ) {
      case "watek.zmiana": {
        const w = d.watek;
        if (!w || !w.id) return s;
        const watki = s.watki[w.id] ? { ...s.watki, [w.id]: { ...s.watki[w.id], ...w } } : s.watki;
        const r = rozmowcaWatku(s.rozmowcy, w.id);
        if (r) {                                   // wątek rozmówcy: licznik i podgląd w lewej kolumnie, nie w liście
          const zm = {};
          for (const k of ["nieprzeczytane", "podglad", "aktywnosc_at"]) if (k in w) zm[k] = w[k];
          if ("podglad" in w && (w.podglad !== r.podglad || w.podglad_pracy)) zm.podglad_pracy = w.podglad_pracy;
          return { ...s, watki, rozmowcy: rozmowcyZmiana(s.rozmowcy, r.klucz, zm) };
        }
        return { ...s, lista: listaZmiana(s.lista, w), watki };
      }
      case "watek.usuniety": {
        const lista = listaUsun(s.lista, d.id);
        if (!d.id.startsWith("wp_")) return { ...s, lista };
        // Próba znika bez kosza. Usuwamy też kopie trzymane przez tę kartę po zmianie rozmowy.
        const wynik = { ...s, lista };
        for (const nazwa of ["watki", "wysylane", "szkice", "os"]) {
          if (!s[nazwa]?.[d.id]) continue;
          wynik[nazwa] = { ...s[nazwa] };
          delete wynik[nazwa][d.id];
        }
        wynik.przebiegi = Object.fromEntries(Object.entries(s.przebiegi).filter(([, p]) => p.watek_id !== d.id));
        return wynik;
      }
      case "watek.wpis": {
        const os = s.os[d.watek_id];
        if (!d.wpis) return s;
        const przebiegi = ciecie(s.przebiegi, d.wpis);
        return os || przebiegi !== s.przebiegi ? { ...s, przebiegi, os: os ? { ...s.os, [d.watek_id]: osWpis(os, d.wpis) } : s.os } : s;
      }
      case "rozmowca.stan": {
        const zm = {};
        for (const k of ["stan", "stan_od", "czeka", "inne", "powod", "terminal_od", "limit_do"]) if (k in d) zm[k] = d[k];
        const rozmowcy = rozmowcyZmiana(s.rozmowcy, d.klucz, zm);
        return rozmowcy === s.rozmowcy ? s : { ...s, rozmowcy };
      }
      case "rozmowcy.lista": {
        const rozmowcy = d.rozmowcy || [];
        return { ...s, rozmowcy, agenci: agenciRozmowcow(s.agenci, rozmowcy) };
      }
      case "hello": {
        const stan = { ...s, wersja: d.wersja || s.wersja, silnik: d.silnik || s.silnik };
        if (d.stany_omp && s.rozmowcy?.length) {
          stan.rozmowcy = s.rozmowcy.map((r) => {
            const aktualny = d.stany_omp[r.klucz];
            if (!aktualny || aktualny.stan_od <= r.stan_od) return r;
            return { ...r, ...aktualny };
          });
        }
        return stan;
      }
      case "aktualizacja": return { ...s, aktualizacja: d };
      // Aktualizacje: nowy raport podbija `wersja` (otwarty widok wczytuje się na nowo), licznik z innej karty; po
      // zmianie na liście spraw (`lista`) też `wersja`: telefon i komputer pokazują to samo
      case "raporty.nowe": return { ...s, raporty: { nieprzeczytane: d.nieprzeczytane || 0, wersja: s.raporty.wersja + 1 } };
      case "raporty.licznik": return { ...s, raporty: { nieprzeczytane: d.nieprzeczytane || 0, wersja: s.raporty.wersja + (d.lista ? 1 : 0) } };
      default: return s;
    }
  }

  // ------------------------------------------------------------------------------------------- widok osi
  // Pozycje do pokazania: w trybie Prosty kolejne grupy kroków jednego agenta sklejone w jedną, a kroki tuż przed
  // odpowiedzią tego agenta (ten sam przebieg) dołączone do niej (`kroki` pozycji agenta); pozycje trwającej
  // tury (w_toku) przebiegu z dymkiem schowane, bo pokazuje je żywy dymek ({rodzaj: "zywy", przebieg}). Wiadomość
  // oddana w trakcie tury (`oddane`) dzieli ją po kolei: pozycje tury do ostatniej takiej wiadomości stoją na osi (kroki
  // sprzed niej nad nią, jak po końcu tury), a dymek pod nią pokazuje tylko dalszą pracę. Trwająca praca
  // to jeden dymek na agenta, zawsze na samym dole wątku (28.11 właściciel: „jeden wskaźnik pisania, zawsze na dole”);
  // przebieg, który bez treści czeka (kolejka, skrzynka sesji za trwającą turą, cudza tura), nie ma własnego dymka,
  // tylko linię „W kolejce” pod swoją wiadomością (`czekaWiadomosc`, 32-wiadomosc.js), a gdy agent nie ma innej pracy,
  // jego dymek jest wskaźnikiem pisania na dole. Dymek zakończonego przebiegu stoi pod ostatnią wiadomością właściciela
  // sprzed końca (tam stanie odpowiedź na osi, po czasie) i znika, gdy oś ma już jego odpowiedź (pozycję agenta z tym
  // przebieg_id i bez w_toku); tura omp oddana partią (kilka przebiegów, ten sam tekst) to jeden dymek.
  // Wiadomości w drodze (`oczekujace`, optymistyczne dymki właściciela) stoją za osią, a znikają, gdy oś ma wpis
  // z tym samym kluczem. Nieudany przebieg zostaje dymkiem z „Ponów”, dopóki nie ma odpowiedzi ani ponowienia.
  // Budzenia przekazanych kart pokazuje zespół Jarva. Dla kart bez grupy ostatnie „completed” zostaje
  // jako `koniec` („<agent> · skończone”), a karta z taką wiadomością dostaje `koniec_nizej`. Karty stoją
  // pod wiadomością agenta, która je zapowiada (kroki tury idą do niej), a w trwającej turze od razu pod żywym dymkiem.
  // Zatrzymany przebieg (Stop właściciela), którego odpowiedź jest już na osi: ostatnia pozycja agenta z tym
  // przebiegiem dostaje `zatrzymany` (linia „Zatrzymane · Ponów” pod nią, spec §9.1), dopóki nie ma ponowienia;
  // zatrzymany przed pierwszym słowem (żadnej pozycji agenta) zostaje pustym dymkiem z tą linią.
  function widok(pozycje, przebiegiWatku, { szczegoly = false, oczekujace = null } = {}) {
    const lista = przebiegiWatku || [];
    // Strumień może już znać następną turę, choć w pamięci wciąż jest poprzednia z „Ponów”.
    const aktualny = (p) => p && p.mozna_ponowic !== false && (p.mozna_ponowic || PONOWIALNE.has(p.stan)) && lista.some((q) => q.agent === p.agent && q.rola === "rozmowa"
      && q.utworzony_at > p.utworzony_at && q.stan !== "wlaczony" && q.stan !== "anulowane" && q.dopisany_do !== (p.przebieg_id || p.id))
      ? { ...p, mozna_ponowic: false } : p;
    // odpowiedź sesji omp na partię wiadomości panelu niesie wszystkie ich przebiegi (`przebiegi`); tura z dopiskami
    // kończy się odpowiedzią z przebiegiem ostatniego dopisku, więc jest też odpowiedzią przebiegu, do którego go
    // dopisano (24.11: dymek tury stał z odpowiedzią nad dopiskami, choć oś miała ją pod nimi)
    const dopiskiDo = new Map();
    const dodaj = (cel, id) => { if (cel && id) dopiskiDo.set(cel, (dopiskiDo.get(cel) || []).concat(id)); };
    for (const q of lista) dodaj(q.dopisany_do, q.id);
    // po wejściu do tury przebieg dopisku traci `dopisany_do`; zostaje wpis właściciela z `dane.dopisane_do`
    const celWpisu = new Map();
    for (const x of pozycje) if (x.rodzaj === "wlasciciel" && x.wpis && x.wpis.dane && x.wpis.dane.dopisane_do) celWpisu.set(x.id, x.wpis.dane.dopisane_do);
    for (const q of lista) if (q.stan === "wlaczony" && !q.dopisany_do) dodaj(celWpisu.get(q.wpis_id), q.id);
    const ids = (p) => [p.id, ...(dopiskiDo.get(p.id) || [])];
    const jego = (x, p) => ids(p).some((id) => x.przebieg_id === id || (x.przebiegi && x.przebiegi.includes(id)));
    const maOdpowiedz = (p) => pozycje.some((x) => jego(x, p) && !x.w_toku && x.rodzaj === "agent");
    const maSlad = (p) => pozycje.some((x) => jego(x, p) && x.rodzaj === "agent");
    const ponowione = ponowioneTury(lista);
    const zywe = lista.filter((p) => p.zrodlo !== "nadzor" && p.stan !== "dopisany" && !ponowione.has(p.id)
      && (!KONCOWE.has(p.stan) || ((p.tekst || p.blad || (PONOWIALNE.has(p.stan) && (p.stan !== "zatrzymane" || !maSlad(p))))
        && !maOdpowiedz(p))));
    const ukryte = new Set(zywe.map((p) => p.id));
    // trwająca tura z dymkiem: jej pozycje pokazuje dymek. Hermes znaczy je `w_toku`, oś sesji omp nie (plik sesji nie
    // wie o przebiegu), więc tura omp w toku stała dwa razy: dymek „Kernel 17:21” i ta sama odpowiedź na osi (20.11).
    // Pozycje do ostatniej wiadomości oddanej w trakcie tury (`oddanie`) zostają na osi: 17.12 właściciel (zrzut 21:49)
    // widział wiadomość z 21:44 nad blokiem „21:41 Operator, 20 kroków”, a pod nią dalej pisał się tekst
    const trwajace = zywe.filter((p) => !KONCOWE.has(p.stan));
    const oddanie = new Map();             // przebieg → [indeks w `pozycje`, pozycja] ostatniej wiadomości oddanej
    pozycje.forEach((x, i) => {
      if (x.rodzaj === "agent" && x.oddane) for (const p of trwajace) if (jego(x, p)) oddanie.set(p.id, [i, x]);
    });
    const wDymku = (x, i) => {
      const tura = trwajace.find((p) => jego(x, p));
      if (!tura) return x.w_toku && ukryte.has(x.przebieg_id);
      const koniec = oddanie.get(tura.id);
      return !koniec || i > koniec[0];
    };
    const stop = new Map(lista.filter((p) => p.stan === "zatrzymane" && !ponowione.has(p.id) && !ukryte.has(p.id)).map((p) => [p.id, aktualny(p)]));
    // Zlecenie ma numer przebiegu, nie zależy od liczby dopisków właściciela. Ponowienie tej samej karty
    // (nawet z innego przebiegu) należy do pierwszego zlecenia. Końce przychodzą w dowolnej kolejności.
    const karty = kartyWatku(pozycje), ostatniKoniec = new Map(), zespoly = new Map(), przekazane = new Set();
    for (const x of pozycje) {
      const b = x.rodzaj === "budzenie" && x.budzenie;
      if (b && karty.has(b.task_id) && b.status === "completed") ostatniKoniec.set(b.task_id, x);
      const pid = x.przebieg_id;
      if (!pid) continue;
      const karta = x.agent === "jarvo" && x.rodzaj === "przekazanie" && x.karta?.task_id;
      const deleguje = x.kroki?.some((k) => k.narzedzie === "delegate_task");
      if (!deleguje && (!karta || przekazane.has(karta))) continue;
      let z = zespoly.get(pid);
      if (!z) {
        z = { rodzaj: "zespol", id: `zespol:${pid}`, ts: x.ts, karty: [], pidy: [] };
        zespoly.set(pid, z);
      }
      if (deleguje) z.pidy = [...new Set([...z.pidy, ...(x.przebiegi || [pid])])];
      if (karta && !przekazane.has(karta)) {
        przekazane.add(karta);
        z.karty.push({ id: x.id, karta: x.karta, tekst: x.tekst });
      }
    }
    // `/compact` z panelu ma własną linię (KomendaWToku); zdarzenie kompresji z pliku sesji omp w czasie tej komendy
    // to ta sama kompresja, więc nie stoi drugi raz (28.11: trzy pozycje na jeden /compact)
    const kompresjeKomend = [];
    for (const x of pozycje) {
      const d = x.rodzaj === "system" && x.wpis && x.wpis.dane;
      if (d && d.typ === "komenda" && d.komenda === "compact" && d.ok !== false) {
        const ts = d.kompresja?.czas;
        kompresjeKomend.push(ts ? [ts - 1, ts + 1] : [(d.start_at || x.ts || 0) - 5, d.trwa ? Infinity : (d.koniec_at || x.ts || 0) + 120]);
      }
    }
    const out = [];
    for (let i = 0; i < pozycje.length; i++) {
      const x = pozycje[i];
      if (x.rodzaj === "kompresja" && kompresjeKomend.some(([od, doo]) => (x.ts || 0) >= od && (x.ts || 0) <= doo)) continue;
      // karta pracy z trwającej tury stoi od razu pod żywym dymkiem; reszta tury jest w dymku. Wiadomość oddana
      // w trakcie pracy (`oddane`: `jarvo oddaj`, odpowiedź na dopisek, odpowiedź kończąca turę sesji, która pracuje
      // dalej) stoi na osi od razu, ze swoją godziną (9.12: sesja „pracowała sama” od 16:56 i odpowiedzi z 17:12 nie
      // było widać), a z nią kroki i komentarze tury sprzed niej (`wDymku`)
      if (wDymku(x, i) && !(x.rodzaj === "agent" && x.oddane) && !(x.rodzaj === "przekazanie" && x.karta && x.karta.task_id)) continue;
      if (x.rodzaj === "budzenie" && x.budzenie && karty.has(x.budzenie.task_id)) {
        if (!przekazane.has(x.budzenie.task_id) && ostatniKoniec.get(x.budzenie.task_id) === x) out.push({ ...x, rodzaj: "koniec" });
        continue;
      }
      if (x.rodzaj === "przekazanie" && x.karta && !przekazane.has(x.karta.task_id) && ostatniKoniec.has(x.karta.task_id)) {
        out.push({ ...x, koniec_nizej: true });          // wynik pokazuje wiadomość `koniec`, karta zostaje krótka
        continue;
      }
      // błąd tury przebiegu z dymkiem pokazuje sam dymek (z „Ponów”), nie drugi raz na osi; po ponowieniu już żaden
      if (x.rodzaj === "blad_tury" && x.przebieg_id) {
        if (ukryte.has(x.przebieg_id) || ponowione.has(x.przebieg_id)) continue;
        const zatrzymany = stop.get(x.przebieg_id) || aktualny(x.zatrzymany);
        if (zatrzymany) {
          // Linia może stanąć tylko pod własnym tekstem tury, nie pod odpowiedzią na dopisek wysłany osobno.
          if (pozycje.some((y) => y.rodzaj === "agent" && y.przebieg_id === x.przebieg_id)) stop.set(x.przebieg_id, zatrzymany);
          else out.push({ rodzaj: "zywy", id: `z:${x.przebieg_id}`, przebieg: zatrzymany });
          continue;
        }
        out.push(aktualny(x));
        continue;
      }
      const pop = out[out.length - 1];
      if (!szczegoly && x.rodzaj === "kroki" && pop && pop.rodzaj === "kroki" && pop.agent === x.agent
          && (pop.przebieg_id === x.przebieg_id || (!zespoly.has(x.przebieg_id) && !zespoly.has(pop.przebieg_id)))) {
        out[out.length - 1] = { ...pop, kroki: (pop.kroki || []).concat(x.kroki || []) };
        continue;
      }
      // kroki tuż przed odpowiedzią tego samego agenta i przebiegu idą do niej (linia kroków pod nagłówkiem wiadomości)
      if (x.rodzaj === "agent" && pop && pop.rodzaj === "kroki" && pop.agent === x.agent && (pop.przebieg_id || null) === (x.przebieg_id || null)) {
        out[out.length - 1] = { ...x, kroki: (pop.kroki || []).concat(x.kroki || []) };
        continue;
      }
      out.push(x);
    }
    // wiadomość, która zapowiada karty, nad nimi: [kroki?, przekazanie…, agent] tego agenta → [agent (+kroki), przekazanie…]
    for (let i = 0; i < out.length; i++) {
      const a = out[i];
      if (a.rodzaj !== "agent") continue;
      let j = i - 1;
      while (j >= 0 && out[j].rodzaj === "przekazanie" && out[j].agent === a.agent && !out[j].w_toku
        && (out[j].przebieg_id || null) === (a.przebieg_id || null)) j--;
      if (j === i - 1) continue;
      const kartyTury = out.slice(j + 1, i), k = j >= 0 ? out[j] : null;
      if (!szczegoly && k && k.rodzaj === "kroki" && k.agent === a.agent && (k.przebieg_id || null) === (a.przebieg_id || null)) {
        out.splice(j, i - j + 1, { ...a, kroki: (k.kroki || []).concat(a.kroki || []) }, ...kartyTury);
      } else out.splice(j + 1, i - j, a, ...kartyTury);
    }
    if (!szczegoly) zlozTury(out);
    if (stop.size) {
      const ostatnia = new Map();
      out.forEach((x, i) => {
        if (x.rodzaj !== "agent") return;
        // W partii omp głównym numerem odpowiedzi bywa ostatni dopisek, a Stop dotyczy całej tury.
        const pid = stop.has(x.przebieg_id) ? x.przebieg_id : x.przebiegi?.findLast((id) => stop.has(id));
        if (pid) ostatnia.set(pid, i);
      });
      for (const [pid, i] of ostatnia) out[i] = { ...out[i], zatrzymany: stop.get(pid) };
    }
    // Brama mogła zostawić część odpowiedzi bez failed_turn. Zachowaj tekst i dopisz tylko powód,
    // chyba że inna strona przyniosła już wiersz błędu tej tury.
    for (const p of lista) {
      if (!urwanaTura(p) || p.zrodlo === "nadzor" || ponowione.has(p.id) || ukryte.has(p.id)) continue;
      if (out.some((x) => x.rodzaj === "blad_tury" && x.przebieg_id === p.id)) continue;
      const i = out.findLastIndex((x) => x.rodzaj === "agent" && jego(x, p));
      if (i >= 0) out.splice(i + 1, 0, { rodzaj: "blad_tury", id: `b:${p.id}`, przebieg_id: p.id, agent: p.agent,
        ts: p.zakonczony_at || out[i].ts, stan: p.stan, blad: p.blad, mozna_ponowic: aktualny(p).mozna_ponowic });
    }
    for (const o of oczekujaceWidoczne(pozycje, oczekujace)) out.push({ rodzaj: "wlasciciel", id: `o:${o.klucz}`, ts: o.ts, tekst: o.tekst, oczekuje: o });
    // dopiski do trwającej tury tną jej dymek (`ciecia`): odcinek j stoi pod swoją kotwicą (wpis tury, potem kolejne
    // dopiski), jak na osi po końcu tury; żywy jest tylko ostatni. Po wiadomości oddanej w trakcie tury pierwszą
    // kotwicą jest ona: wcześniejsze odcinki stoją już na osi jako pozycje tury
    const wybrane = new Map();             // agent → przebieg z dymkiem trwającej pracy
    const ranga = (p) => (!czeka(p) ? 0 : p.stan === "kolejka" ? 2 : 1);
    for (const p of zywe) {
      const r = ranga(p);
      if (KONCOWE.has(p.stan) || r === 2) continue;      // kolejka panelu bez pracy agenta: tylko linia przy wiadomości
      const jest = wybrane.get(p.agent);
      if (!jest || r < ranga(jest) || (r === ranga(jest) && start(p) < start(jest))) wybrane.set(p.agent, p);
    }
    const teksty = new Set();
    const pokazane = zywe.filter((p) => {
      if (!KONCOWE.has(p.stan)) return wybrane.get(p.agent) === p;
      const k = `${p.agent}\n${p.tekst || ""}`;
      if (p.tekst && teksty.has(k)) return false;
      teksty.add(k);
      return true;
    });
    // skończony: pod ostatnią wiadomością właściciela sprzed końca, nie wyżej niż kotwica; bez kotwicy na końcu.
    // Tura sesji bez wiadomości z panelu (`tlo`) nie ma wpisu właściciela: jej pierwszy odcinek stoi tuż nad pierwszym
    // dopiskiem (`przedWpisem`)
    const przedWpisem = (wpis, z) => { const i = out.findIndex((x) => x.id === wpis); out.splice(i < 0 ? out.length : i, 0, z); };
    const wstaw = (kotwica, z, koniec) => {
      let i = out.findIndex((x) => x.id === kotwica);
      if (i < 0) { out.push(z); return; }
      if (koniec !== undefined) for (let j = i + 1; j < out.length; j++) if (out[j].rodzaj === "wlasciciel" && (out[j].ts || 0) <= koniec) i = j;
      while (i + 1 < out.length && out[i + 1].rodzaj === "zywy") i++;
      out.splice(i + 1, 0, z);
    };
    const naDole = [];
    const dymek = (p, z, kotwica) => {
      if (!KONCOWE.has(p.stan)) naDole.push(z);
      else wstaw(kotwica, z, p.zakonczony_at || Infinity);
    };
    for (const przebieg of pokazane) {
      const p = aktualny(przebieg);
      const tekst = p.tekst || "", kroki = p.kroki || [], o = oddanie.get(p.id);
      const gdzie = (id) => out.findIndex((x) => x.id === id);
      let ciecia = (p.ciecia || []).filter((c) => out.some((x) => x.id === c.wpis));
      // początki odcinków (`od` null = start tury) i ich kotwice
      let starty = [null, ...ciecia], kotwice = [p.wpis_id, ...ciecia.map((c) => c.wpis)];
      const iO = o ? gdzie(o[1].id) : -1;
      if (iO >= 0) {
        const przed = ciecia.filter((c) => gdzie(c.wpis) < iO);
        ciecia = ciecia.filter((c) => gdzie(c.wpis) > iO);
        const pocz = przed.length ? Math.min(przed[przed.length - 1].tekst, tekst.length) : 0;
        // tekst za wiadomością: nad dalszym dopiskiem z granic szkieletu (sprzed ostatniego cięcia), w ostatnim
        // odcinku liczy go dymek z granic przebiegu w sklepie (`oddane`, od `pocz`)
        const od = ciecia.length ? zaOddaniem(p.granice, o[1].ts, pocz, Math.min(ciecia[0].tekst, tekst.length)) : pocz;
        starty = [{ tekst: od, ts: o[1].ts, oddane: true }, ...ciecia];
        kotwice = [o[1].id, ...ciecia.map((c) => c.wpis)];
      }
      if (!starty[0] && kotwice.length === 1) {
        dymek(p, { rodzaj: "zywy", id: `z:${p.id}`, przebieg: p }, p.wpis_id);
        continue;
      }
      kotwice.forEach((kotwica, j) => {
        const od = starty[j], d = starty[j + 1] || null, ostatni = j === kotwice.length - 1;
        const pocz = od ? Math.min(od.tekst, tekst.length) : 0;
        // ostatni odcinek trwającej tury: dymek bierze tekst i kroki od `od` / `odTs` z przebiegu w sklepie (żywe)
        const odcinek = {
          tekst: tekst.slice(pocz, d ? Math.min(d.tekst, tekst.length) : tekst.length), od: pocz, odTs: od ? od.ts : null,
          kroki: kroki.filter((k) => (!od || (k.ts || 0) >= od.ts) && (!d || (k.ts || 0) < d.ts)),
          ostatni, ...(od && od.oddane ? { oddane: true } : {}),
        };
        const z = { rodzaj: "zywy", id: kotwice.length > 1 ? `z:${p.id}:${j}` : `z:${p.id}`, przebieg: p, odcinek };
        if (ostatni) dymek(p, z, kotwica);
        else if (odcinek.tekst.trim() || odcinek.kroki.length) (kotwica ? wstaw(kotwica, z) : przedWpisem(d.wpis, z));
      });
    }
    // trwająca praca na samym dole (po kolei od startu), nad kartami pracy swojej tury (karta stoi od razu pod dymkiem)
    naDole.sort((a, b) => start(a.przebieg) - start(b.przebieg));
    for (const z of naDole) {
      let i = out.length;
      while (i > 0 && out[i - 1].rodzaj === "przekazanie" && jego(out[i - 1], z.przebieg)) i--;
      out.splice(i, 0, z);
    }
    if (!zespoly.size) return out;
    // Dopiero po złożeniu tury wiadomo, gdzie jest zapowiedź zlecenia lub żywy dymek. Nie przesuwaj
    // pozostałych wiadomości. W grupie bez kart kotwicą jest wiadomość z narzędziem albo jego kroki.
    const wynik = [];
    for (const x of out) {
      const pid = x.przebieg_id || x.przebieg?.id, z = zespoly.get(pid);
      const karta = x.rodzaj === "przekazanie" && przekazane.has(x.karta?.task_id);
      if (!karta) wynik.push(x);
      if (!z || (z.karty.length ? z.karty[0].id !== x.id
        : !(x.rodzaj === "zywy" || x.kroki?.some((k) => k.narzedzie === "delegate_task")))) continue;
      for (const p of z.karty) p.wynik = ostatniKoniec.get(p.karta.task_id)?.budzenie.wynik;
      wynik.push(z);
      zespoly.delete(pid);
    }
    return wynik;
  }

  // Szkielet przebiegu dla Os.widok w wątku (31-watek.js): bez tekstu i kroków, które zmienia każda delta, więc oś
  // (Os.widok, Os.stabilny, Watek) nie liczy się na nowo przy każdym tokenie; żywy dymek czyta przebieg ze sklepu po id
  // (32-wiadomosc.js). Widok potrzebuje z tekstu i kroków tylko: czy są (znacznik), tekstu skończonego przebiegu (ta
  // sama tura omp partią) i części sprzed ostatniego cięcia dopiskiem, z granicami tekstu (odcinki nad dopiskami, także
  // zaczęte wiadomością oddaną w trakcie tury; już się nie zmieniają).
  const ZNAK_KROKU = Object.freeze({ ts: Infinity, znacznik: true });
  const ZMIENNE = new Set(["tekst", "kroki", "granice", "postep", "postep_at", "ostatnie_zdarzenie_at", "_kursor"]);
  function szkielet(p) {
    if (KONCOWE.has(p.stan)) return p;
    const c = p.ciecia || [], tekst = p.tekst || "", kroki = p.kroki || [];
    let t0 = 0, ts0 = -Infinity;
    for (const x of c) { t0 = Math.max(t0, x.tekst); ts0 = Math.max(ts0, x.ts); }
    const st = c.length ? kroki.filter((k) => (k.ts || 0) < ts0) : [];
    const out = {};
    for (const k of Object.keys(p)) if (!ZMIENNE.has(k)) out[k] = p[k];
    out.tekst = tekst.slice(0, t0) + (tekst.length > t0 ? "…" : "");
    out.kroki = st.length < kroki.length ? st.concat([ZNAK_KROKU]) : st;
    if (c.length) out.granice = (p.granice || []).filter((g) => g[1] < ts0);
    return out;
  }
  const rowneTablice = (a, b) => a.length === b.length && a.every((x, i) => Object.is(x, b[i]));
  const rowneSzkielety = (a, b) => {
    const ka = Object.keys(a);
    return ka.length === Object.keys(b).length && ka.every((k) => Object.is(a[k], b[k])
      || (Array.isArray(a[k]) && Array.isArray(b[k]) && rowneTablice(a[k], b[k])));
  };
  // szkielety przebiegów wątku: ten sam obiekt, dopóki szkielet się nie zmienił (wybór useSklep z `plytko`)
  const szkieletyPamiec = new Map();         // id → {p, s}
  function szkielety(przebiegi, wid) {
    const out = [];
    for (const p of Object.values(przebiegi)) {
      if (p.watek_id !== wid) continue;
      const jest = szkieletyPamiec.get(p.id);
      if (jest && jest.p === p) { out.push(jest.s); continue; }
      let s = szkielet(p);
      if (jest && rowneSzkielety(s, jest.s)) s = jest.s;
      szkieletyPamiec.set(p.id, { p, s });
      out.push(s);
    }
    if (szkieletyPamiec.size > 500) for (const k of [...szkieletyPamiec.keys()].slice(0, 250)) szkieletyPamiec.delete(k);
    return out;
  }

  // przebieg bez treści, który czeka: kolejka panelu, wysyłka, skrzynka sesji omp za trwającą turą, cudza tura Hermesa
  const CZEKA = new Set(["kolejka", "wysylanie", "przyjety", "czeka_na_ture"]);
  const bezTresci = (p) => !p.tekst && !(p.kroki || []).length && !p.blad && !p.zgoda;
  // Po przerwaniu tury wiadomość wraca do skrzynki ze swoimi wcześniejszymi krokami i tekstem.
  const wSkrzynce = (p) => p.stan === "przyjety" && (p.powod === "kolejka" || p.powod === "terminal");
  const czeka = (p) => wSkrzynce(p) || (CZEKA.has(p.stan) && bezTresci(p));
  const start = (p) => p.przyjety_at || p.utworzony_at || 0;
  // linia „W kolejce” pod wiadomością właściciela (zamiast pustego dymka agenta): kolejka panelu, cudza tura, skrzynka
  // sesji (przyjęta z powodem `kolejka` albo `terminal`); krótka wysyłka i przyjęcie przez bramę bez linii
  const czekaWiadomosc = (p) => !!p && czeka(p) && (p.stan === "kolejka" || p.stan === "czeka_na_ture"
    || (p.stan === "przyjety" && !!p.powod));

  // ostatnia granica w tekście odcinka (indeks od początku odcinka, 0 = brak): tekst przed nią to komentarze w krokach
  // i już się nie zmienia, więc żywy dymek dzieli tylko ją (podzialDymka) zamiast całego tekstu przy każdej delcie
  function ostatniaGranica(granice, od, dl) {
    let g = 0;
    for (const x of granice || []) if (x[0] - od > 0 && x[0] - od <= dl && x[0] - od > g) g = x[0] - od;
    return g;
  }
  // początek dalszej pracy w tekście przebiegu (nie wcześniej niż `od`) po wiadomości oddanej w trakcie tury, która na
  // osi ma czas `ts`: granica startu narzędzia tuż za jej tekstem (skrzynka omp pisze tekst wiadomości, a jej narzędzie
  // rusza kilka ms po czasie wpisu w pliku sesji). Bez takiej granicy (start narzędzia jeszcze nie doszedł) `dl`, czyli
  // koniec tekstu: wiadomość stoi już na osi, więc dymek pod nią nie pisze jej drugi raz
  function zaOddaniem(granice, ts, od, dl) {
    for (const g of granice || []) if (g[0] >= od && g[1] >= ts) return Math.min(g[0], dl);
    return dl;
  }
  // Dymek trwającej tury jak wiadomość na osi po jej końcu (28.11 „po chwili przeskok”): tekst sprzed kolejnych narzędzi
  // (granice z serwera: [indeks w tekście przebiegu, ts narzędzia]) to komentarze w krokach, w treści zostaje tylko tekst
  // po ostatnim narzędziu. `od`: początek odcinka (cięcia dopisków) w tekście przebiegu.
  function podzialDymka(tekst, kroki, granice, od = 0, poDopisku = false) {
    const t = String(tekst || ""), k = kroki || [];
    const g = (granice || []).filter((x) => x[0] - od > 0 && x[0] - od <= t.length);
    if (!g.length) return { tekst: t, kroki: k, oddane: [] };
    const kom = [], oddane = [];
    let poz = 0, odpowiedz = poDopisku;
    for (const [i, ts] of g) {
      const c = t.slice(poz, i - od).trim();
      // tekst z [[oddaj]] (skończona sprawa) i pierwszy tekst po dopisku właściciela (`poDopisku`: odpowiedź na niego)
      // to wiadomości, nie komentarze: stoją w dymku od razu, ze swoją godziną (`ts`), nie w zwiniętych krokach
      if (c) {
        if (c.includes(ZNACZNIK_ODDAJ) || odpowiedz) oddane.push({ tekst: c.split(ZNACZNIK_ODDAJ).join("").trim(), ts });
        else kom.push({ ts, komentarz: c });
        odpowiedz = false;
      }
      poz = i - od;
    }
    const razem = k.concat(kom).map((x, n) => [x, n]);
    razem.sort((a, b) => (a[0].ts || 0) - (b[0].ts || 0) || (b[0].komentarz != null) - (a[0].komentarz != null) || a[1] - b[1]);
    return { tekst: t.slice(poz), kroki: razem.map((x) => x[0]), oddane };
  }
  // Tura agenta Hermesa po kolei: teksty do właściciela napisane między narzędziami (`komentarz` bez `mysl`) stoją
  // w wiadomości widoczne, a praca między nimi to zwinięte grupy kroków → [{ kroki } | { tekst, ts }]. 21.12 właściciel:
  // „daje mi niby odpowiedź, ale nie odpisuje jej w chacie, a tylko w kroku”. Myśli zostają w krokach.
  function czesciTury(kroki) {
    const out = [];
    for (const k of kroki || []) {
      if (k.komentarz != null && !k.mysl) {
        if (String(k.komentarz).trim()) out.push({ tekst: k.komentarz, ts: k.ts });
      } else if (out.length && out[out.length - 1].kroki) out[out.length - 1].kroki.push(k);
      else out.push({ kroki: [k] });
    }
    return out;
  }
  const pierwszyTekst = (kroki) => czesciTury(kroki).find((c) => c.tekst != null) || null;
  // „[Automat Operatora, nie JARO] …”, „[Strażnik CPU serwera, nie właściciel] …”: meldunek programu → { zdanie, tekst }
  // albo null; ten sam wzór ma omp_sesje.automat
  function automat(tekst) {
    const m = /^\s*\[[^\]\n]{1,80}?,?[ \t]+(?:nie (?:JARO|właściciel)|not (?:the )?owner)\]\s*/i.exec(tekst || "");
    if (!m) return null;
    const t = tekst.slice(m[0].length).trim();
    return { zdanie: (/^.*?[.!?](?=\s|$)|^.*/.exec(t) || [""])[0], tekst: t };
  }
  const ZNACZNIK_ODDAJ = "[[oddaj]]";
  // prośba agenta o zgodę na płatność (komputer/zgoda_karty.py PROSBA_PLATNOSCI): [[zgoda-platnosc: kwota | domena]]
  const PROSBA_PLATNOSCI = /\[\[zgoda-platnosc:\s*([^|\]\n]{1,120}?)\s*\|\s*([^|\]\s]{4,253})\s*\]\]/;
  const DOMENA = /^(?=.{4,253}$)[a-z0-9](?:[a-z0-9-]*[a-z0-9])?(?:\.[a-z0-9](?:[a-z0-9-]*[a-z0-9])?)+$/;
  function prosbaPlatnosci(tekst) {
    const t = String(tekst || "");
    const m = PROSBA_PLATNOSCI.exec(t);
    if (!m || t.indexOf("[[zgoda-platnosc:") !== t.lastIndexOf("[[zgoda-platnosc:")) return null;
    const odbiorca = m[2].trim().toLowerCase().replace(/^www\./, ""), kwota = m[1].split(/\s+/).filter(Boolean).join(" ");
    return DOMENA.test(odbiorca) && /\d/.test(kwota) ? { kwota, odbiorca } : null;
  }
  const PROSBA_PLATNOSCI_G = new RegExp(PROSBA_PLATNOSCI.source, "g");
  // wiadomość z przyciskami decyzji (serwer nie ustawia `czeka_na_tak` przy prośbie o płatność ani u agentów Hermesa)
  const pyta = (x) => !!(x.czeka_na_tak || String(x.tekst || "").includes("[[czeka-na-tak]]") || prosbaPlatnosci(x.tekst));

  // karty kanbana przekazane w wątku (pozycje `przekazanie` z task_id), w kolejności osi
  function kartyWatku(pozycje) {
    const ids = new Set();
    for (const x of pozycje || []) if (x.rodzaj === "przekazanie" && x.karta && x.karta.task_id) ids.add(x.karta.task_id);
    return ids;
  }

  function oczekujaceWidoczne(pozycje, oczekujace) {
    if (!oczekujace || !oczekujace.length) return [];
    const klucze = new Set();
    for (const x of pozycje) if (x.wpis && x.wpis.klucz) klucze.add(x.wpis.klucz);
    return oczekujace.filter((o) => !klucze.has(o.klucz));
  }

  // Granica okna wypada między całymi dymkami, już po złożeniu tur. Na jednym ekranie mieści się
  // kilka krótkich odpowiedzi, ale z długiego raportu zwykle tylko końcówka. Reszta strony zostaje
  // w pamięci na przewinięcie w górę. Nie odcinaj kontekstu nad pierwszą nieprzeczytaną wiadomością.
  const OKNA = { start: [8, 1800], zapas: [4, 1000], pilne: [24, 6400] };
  function poczatekOkna(pozycje, koniec, granica, tryb = "start") {
    const g = granica ? pozycje.findIndex((x) => x.id === granica) : -1;
    const [ile, limit] = OKNA[tryb];
    let i = g < 0 ? koniec : Math.min(g, koniec), znaki = 0;
    for (let n = 0; i > 0 && n < ile && znaki < limit; n++) znaki += (pozycje[--i].tekst || "").length;
    return i;
  }

  // „Nowe od tąd”: przed n-tą od końca pozycją od agentów (n = nieprzeczytane przy otwarciu); nie dalej niż do
  // ostatniej wiadomości właściciela (po niej wszystko jest nowe). Kroki się nie liczą. Zwraca id pozycji albo null.
  const NOWE = new Set(["agent", "rutyna", "blad_tury", "obca", "budzenie", "dostawa", "przekazanie", "koniec"]);
  function noweOdTad(pozycje, n) {
    if (!(n > 0)) return null;
    let id = null, ile = 0;
    for (let i = pozycje.length - 1; i >= 0 && ile < n; i--) {
      const x = pozycje[i];
      if (x.rodzaj === "wlasciciel") break;
      if (NOWE.has(x.rodzaj)) { id = x.id; ile++; }
    }
    return id;
  }

  // zgoda: zdanie o ryzyku z klucza wzorca i opisu (jak przebiegi.ryzyko na serwerze), klucz tekstu `zgoda.r_*`;
  // natywnie także polecenia Windows i macOS oraz zapis pliku z wtyczki zgód (docs/NATYWNIE.md W17)
  const RYZYKA = [[/rm\b|(?<!reg )(?<!reg\.exe )delet|remov|unlink|rmdir|shred|\bdel\b|\berase\b|\brd\s+\/s/i, "usun"],
    [/sudo|root|chmod|chown|privileg|icacls|takeown|\breg(?:\.exe)?\s+(?:delete|add)\b|set-executionpolicy|runas|diskutil/i, "admin"],
    [/git.?push|force.?push|publish|deploy/i, "wysyla"], [/curl|wget|network|http|ssh|scp|invoke-webrequest|\biwr\b/i, "siec"],
    [/kill|shutdown|reboot|systemctl|stop-process|restart-computer|launchctl/i, "restart"],
    [/:write_file:|:patch:|write_file|\bpatch\b/i, "zapis"]];
  // „platnosc” i „konto” poznajemy po opisie wtyczki zgód (przebiegi.py PLATNOSC_RE, USUNIECIE_KONTA_RE): w turze rozmowy
  // klucz reguły nie dochodzi. Inne prośby: null.
  function rodzajZgody(zgoda) {
    const m = /^jarvo-zgody \([^)]*\): (?:zapłata: |płatność albo zakup \(|(usunięcie konta \())/.exec((zgoda && zgoda.opis) || "");
    return m && (m[1] ? "konto" : "platnosc");
  }
  const OPIS_PLATNOSCI = /^jarvo-zgody \([^)]*\): zapłata: (.*?)(?:, ilość: (.*?))?, odbiorca: (.*?)(?:, za: (.*?))?(?: \(narzędzie ([^()]*)\)(?:\. Zgoda = .*)?)?$/s;
  // {kwota, ilosc, odbiorca, za, narzedzie} z prośby o płatność; null, gdy wtyczka nie zna kwoty i odbiorcy. Wtyczka ucina
  // długi opis, więc końcówki może nie być.
  function opisPlatnosci(zgoda) {
    const m = OPIS_PLATNOSCI.exec((zgoda && zgoda.opis) || "");
    return m && { kwota: m[1], ilosc: m[2] || "", odbiorca: m[3], za: m[4] || "", narzedzie: m[5] || "" };
  }
  function ryzyko(zgoda) {
    const rodzaj = rodzajZgody(zgoda);
    if (rodzaj) return rodzaj;
    const t = `${(zgoda && zgoda.klucz_wzorca) || ""} ${(zgoda && zgoda.opis) || ""}`;
    const r = RYZYKA.find(([w]) => w.test(t));
    return r ? r[1] : "inne";
  }
  // Wywołania naraz pytają naraz: najstarsza prośba to `zgoda`, reszta `zgoda.nastepne` (przebiegi.prosby)
  const prosby = (zgoda) => (zgoda && !zgoda.wygasla ? [zgoda, ...(zgoda.nastepne || [])] : []);
  function bezProsby(zgoda, rid) {
    const [z, ...nastepne] = prosby(zgoda).filter((x) => x.request_id !== rid);
    return z ? { ...z, nastepne } : null;
  }
  // odpowiedzi właściciela na prośby jednego kroku; odpowiedź na późniejszą, osobną prośbę zastępuje wcześniejsze
  function dodajOdpowiedz(odpowiedzi, zgoda, z, wybor) {
    const dotad = odpowiedzi || [], inne = prosby(zgoda).some((x) => x.request_id !== z.request_id);
    const grupa = dotad.length > 0 && dotad[dotad.length - 1].inne;
    const d = opisPlatnosci(z);
    return [...(grupa ? dotad : []), { wybor, request_id: z.request_id, inne,
      czego: grupa || inne ? (d ? `${d.kwota}, ${d.odbiorca}` : z.polecenie || z.co || "") : "" }];
  }
  // przyciski zgody: dokładnie wybory zdarzenia w ich kolejności; „always” tylko pod „Więcej”
  function wyboryZgody(wybory) {
    const w = (wybory && wybory.length) ? wybory : ["once", "deny"];
    return { widoczne: w.filter((x) => x !== "always"), wiecej: w.filter((x) => x === "always") };
  }

  // kroki: liczba, czas (suma czasów narzędzi, bez nich rozpiętość znaczników), błędy, ostatni krok
  // komentarze tury (`komentarz` w krokach) nie są krokami: licznik i „teraz” liczą tylko narzędzia
  function krokiPodsumowanie(kroki) {
    const k = kroki || [];
    let ms = 0, bledy = 0, n = 0, ostatni = null;
    for (const x of k) {
      if (x.komentarz != null) continue;
      n++; ostatni = x;
      if (x.czas_ms > 0) ms += x.czas_ms;
      if (x.blad) bledy++;
    }
    const rozpietosc = k.length > 1 ? Math.max(0, (k[k.length - 1].ts || 0) - (k[0].ts || 0)) : 0;
    return { n, sekundy: Math.round(ms ? ms / 1000 : rozpietosc), ms, bledy, ostatni };
  }

  // Prosty: jedna tura agenta = jedna wiadomość (19.11 właściciel: tura z Telegrama wyglądała jak 15 odpowiedzi).
  // Hermes zapisuje każdy komentarz między narzędziami („Sprawdzam…”, „Działa. Testuję…”) jako osobną wiadomość
  // asystenta; kolejne wiadomości tego samego agenta i przebiegu (z krokami i kartami między nimi, bez niczego od
  // właściciela czy systemu) składają się w jedną: kroki z komentarzami po kolei (`{ts, komentarz}`), tekst = ostatnia
  // odpowiedź, czas nagłówka = godzina tej odpowiedzi (9.12: wiadomość napisana o 16:00 w turze od 14:49 stała pod
  // godziną 14:49), pliki ze wszystkich; karty przekazane w turze stoją pod nią. Kroki po
  // ostatnim tekście (tura w toku) też idą do niej. Raport rutyny i Szczegóły zostają osobno. Zmienia `out` w miejscu.
  // Dwa wydania długiego raportu w jednej turze. Nie kasuj wcześniejszych liczb ani nie łącz różnych decyzji.
  function aktualizacjaRaportu(a, b) {
    if (!a.oddane || !a.przebieg_id || !b || b.rodzaj !== "agent" || b.agent !== a.agent ||
        b.przebieg_id !== a.przebieg_id || b.czeka_na_tak || a.pliki?.length || b.pliki?.length ||
        !a.tekst || a.tekst.length < 400 || !b.tekst || b.tekst.length < 400 ||
        a.tekst.includes("[[") || b.tekst.includes("[[") || a.tekst.includes("```") || b.tekst.includes("```")) return false;
    const slowa = (t) => new Set(t.toLowerCase().match(/[\p{L}\d]{4,}|\d+/gu) || []);
    const pierwsza = slowa(a.tekst), druga = slowa(b.tekst);
    if (pierwsza.size < 25 || druga.size < 25) return false;
    let wspolne = 0;
    for (const s of pierwsza) if (druga.has(s)) wspolne++;
    return wspolne >= pierwsza.size * 0.75 && wspolne >= druga.size * 0.5;
  }

  function zlozTury(out) {
    const tura = (a, x) => a.agent === x.agent && (a.przebieg_id || null) === (x.przebieg_id || null);
    const komentarz = (a, ts) => (String(a.tekst || "").trim() ? [{ ts, komentarz: a.tekst }] : []);
    let i = 0;
    while (i < out.length) {
      const a = out[i];
      if (a.rodzaj !== "agent" || pyta(a)) { i++; continue; }
      if (aktualizacjaRaportu(a, out[i + 1])) {
        const b = out[i + 1];
        out.splice(i, 2, { ...b, poprzedniRaport: { tekst: a.tekst, ts: a.ts },
          kroki: (a.kroki || []).concat(b.kroki || []) });
        i++;
        continue;
      }
      let m = a, j = i + 1, tsTekstu = a.ts;
      const karty = [];
      // skończona sprawa oddana w trakcie tury (`oddane`, znacznik [[oddaj]]) zamyka swoją wiadomość: następne teksty
      // i kroki tej tury idą do kolejnej, więc każda oddana sprawa stoi jako osobna odpowiedź (29.11 właściciel)
      while (j < out.length && !m.oddane) {
        const x = out[j];
        if (x.rodzaj === "przekazanie" && tura(a, x) && !x.w_toku) { karty.push(x); j++; continue; }
        if (x.rodzaj === "kroki" && tura(a, x)) { m = { ...m, kroki: (m.kroki || []).concat(x.kroki || []) }; j++; continue; }
        if (x.rodzaj === "agent" && tura(a, x) && !pyta(x)) {
          m = { ...x, kroki: (m.kroki || []).concat(komentarz(m, tsTekstu), x.kroki || []),
            pliki: (m.pliki || []).concat((x.pliki || []).filter((p) => !(m.pliki || []).some((q) => q.path === p.path))) };
          tsTekstu = x.ts;
          j++; continue;
        }
        break;
      }
      if (j > i + 1) {
        // po czasie, komentarz przed narzędziami ze swojej wiadomości (Hermes zapisuje je w jednym wierszu)
        const k = (m.kroki || []).map((x, n) => [x, n]);
        k.sort((p, q) => (p[0].ts || 0) - (q[0].ts || 0) || (q[0].komentarz != null) - (p[0].komentarz != null) || p[1] - q[1]);
        out.splice(i, j - i, { ...m, kroki: k.map((p) => p[0]) }, ...karty);
      }
      i += 1 + karty.length;
    }
  }

  // Widok liczony na nowo przy każdym zdarzeniu (delta, krok, watek.os) skleja tury w nowe obiekty, więc memo pozycji
  // osi nic nie dawało: cała historia rysowała się i parsowała Markdown co zdarzenie. Pozycja równa poprzedniej
  // (pola, tablice i ich obiekty płytko) wraca jako ten sam obiekt; `stare`: poprzedni wynik (id → pozycja).
  const rowne = (a, b, g) => Object.is(a, b) || (g > 0 && a && b && typeof a === "object" && typeof b === "object"
    && Array.isArray(a) === Array.isArray(b) && Object.keys(a).length === Object.keys(b).length
    && Object.keys(a).every((k) => rowne(a[k], b[k], g - 1)));
  const stabilny = (nowe, stare) => nowe.map((x) => (stare && stare.has(x.id) && rowne(x, stare.get(x.id), 3) ? stare.get(x.id) : x));
  // przebiegi do zatrzymania: równe, gdy te same id i stany (pasek pracy, Esc Esc); tekst z delt ich nie zmienia
  const rowneAktywne = (a, b) => a.length === b.length && a.every((p, i) => ["id", "stan", "powod", "agent", "przyjety_at"].every((k) => p[k] === b[i][k]));
  // przebiegi wątku, które Stop (i Esc Esc) zatrzymuje: także nadzór i wysyłane
  const doZatrzymania = (przebiegiWatku) => (przebiegiWatku || []).filter((p) => DO_ZATRZYMANIA.has(p.stan));
  // przebieg, który pasek pracy pokazuje (kto, krok, czas): ten, który pracuje, przed czekającymi w skrzynce sesji
  // (30.11 właściciel: wiadomość czekała za trwającą turą, a pasek liczył czas czekania zamiast pokazać jej kroki)
  const wiodacy = (aktywne) => aktywne.find((p) => p.stan === "pracuje") || aktywne.find((p) => p.stan !== "czeka_na_zgode") || aktywne[0];
  // trwająca praca tego samego agenta w wątku, za którą czeka wiadomość `p` (linia „W kolejce” pod nią pokazuje jej
  // ostatni krok i czas od startu); także tura sesji omp bez wiadomości z panelu (`tlo`). Null = nikt przed nią nie pracuje
  const PRACUJACE = new Set(["pracuje", "czeka_na_zgode", "zatrzymywanie"]);
  function pracaPrzed(przebiegi, p) {
    let q = null;
    for (const x of Object.values(przebiegi || {})) {
      if (x.id === p.id || x.watek_id !== p.watek_id || x.agent !== p.agent || x.zrodlo === "nadzor" || !PRACUJACE.has(x.stan)) continue;
      if (!q || start(x) < start(q)) q = x;
    }
    return q ? { id: q.id, od: start(q), krok: krokiPodsumowanie(q.kroki).ostatni } : null;
  }

  // błąd przebiegu → co pokazać: brak klucza i model prowadzą do Połączeń, reszta do „Ponów”
  function klasaBledu(blad) {
    const kod = (blad && blad.kod) || "";
    if (kod === "brak_logowania") return { rodzaj: "brak_logowania", sekcja: "model", pod: null, ponow: true };
    if (kod === "klucz") return { rodzaj: "klucz", sekcja: "model", pod: "klucze", ponow: false };
    if (kod === "model") return { rodzaj: "model", sekcja: "model", pod: "modele", ponow: true };
    if (kod === "pusta_odpowiedz" || kod === "rozmowa_za_duza") return { rodzaj: "model", sekcja: "model", pod: null, ponow: true };
    if (kod === "lokalny_pamiec" || kod === "lokalny_serwer") {
      return { rodzaj: "lokalny", sekcja: "model", pod: null, ponow: true, uruchomModel: true };
    }
    if (kod.startsWith("lokalny_")) return { rodzaj: "lokalny", sekcja: "model", pod: null, ponow: true };
    if (kod === "brama_niedostepna" || kod === "limit_bramy") return { rodzaj: "brama", ponow: true };
    return { rodzaj: "inny", ponow: true };
  }

  // formatowanie liczby tokenów z odstępem tysięcy (PL) albo przecinkiem (EN)
  function formatLiczbe(n) {
    const v = Math.round(Number(n) || 0);
    const sep = isPL() ? " " : ",";
    return String(v).replace(/\B(?=(\d{3})+(?!\d))/g, sep);
  }

  // postęp czytania promptu z odczytu `/reactor` (`llm`): zdanie do dymka pracy i paska albo null poza prefillem
  function postepCzytania(llm) {
    // dwa zapytania naraz na tym samym serwerze (np. omp i Jarvo): postęp może być cudzy, więc go nie pokazujemy
    if (!llm || llm.phase !== "prefill" || llm.zapytania > 1) return null;
    const ile = typeof llm.prefill_n === "number" && isFinite(llm.prefill_n) && llm.prefill_n > 0 ? Math.round(llm.prefill_n) : 0;
    let razem = typeof llm.prefill_total === "number" && isFinite(llm.prefill_total) && llm.prefill_total > 0 ? Math.round(llm.prefill_total) : 0;
    if (!razem && ile > 0 && typeof llm.prefill_progress === "number" && isFinite(llm.prefill_progress) && llm.prefill_progress > 0.01) {
      razem = Math.max(ile, Math.round(ile / llm.prefill_progress));
    }
    if (ile > 0 && razem >= ile) return T("przebieg.czyta_tokeny", { ile: formatLiczbe(ile), razem: formatLiczbe(razem) });
    if (ile > 0) return T("przebieg.czyta_ile", { ile: formatLiczbe(ile) });
    return T("przebieg.czyta");
  }

  // wynik delegate_task w tle (JSON `status: dispatched`, `count`, `goals`, często ucięty w podglądzie): zdanie i lista
  // celów zamiast surowego JSON-a (12.12 właściciel: „co tam się odpierdala”); null = to nie zlecenie w tle albo wynik
  // z błędem lub z wynikami podagentów (wtedy krok pokazuje cały tekst)
  function celeDelegacji(t) {                    // napisy listy `goals` do `]`, ostatni może być ucięty
    const m = /"goals"\s*:\s*\[((?:\s*"(?:[^"\\]|\\.)*(?:"\s*,?|$))*)/.exec(t);
    return m ? [...m[1].matchAll(/"((?:[^"\\]|\\.)*)"?/g)].map(([, c]) => { try { return JSON.parse(`"${c}"`); } catch (_) { return c; } }) : [];
  }
  function wynikDelegacji(tekst) {
    const t = String(tekst || "");
    if (!/^\s*\{/.test(t) || !/"(?:delegation_id|goals)"/.test(t) || /"(?:error|results)"\s*:/.test(t)) return null;
    let d = null;
    try { d = JSON.parse(t); } catch (e) { d = null; }
    const tryb = d ? d.mode : (/"mode"\s*:\s*"(\w+)"/.exec(t) || [])[1];
    const status = d ? d.status : (/"status"\s*:\s*"(\w+)"/.exec(t) || [])[1];
    if (tryb !== "background" && status !== "dispatched") return null;
    const cele = d && Array.isArray(d.goals) ? d.goals.map(String) : celeDelegacji(t);
    const ile = (d && Number(d.count)) || Number((/"count"\s*:\s*(\d+)/.exec(t) || [])[1]) || cele.length;
    return [T("krok.deleg_tlo", { n: ile }), ...cele.map((c, i) => `${i + 1}. ${c.length > 240 ? `${c.slice(0, 239)}…` : c}`)].join("\n");
  }
  const GEN_PLIK = new Set(["write_file", "read_file", "patch"]);
  function szczegolKroku(k) {
    if (!k) return "";
    if (k.detail) return ` ${k.detail}`;
    if (k.generuje) return GEN_PLIK.has(k.narzedzie) ? ` ${T("krok.gen_plik")}` : k.narzedzie === "browser_exec" ? ` ${T("krok.gen_strona")}` : "…";
    return "";
  }
  const tempo = (n) => (n >= 10 ? String(Math.round(n)) : isPL() ? n.toFixed(1).replace(".", ",") : n.toFixed(1));
  function tekstTokenow(g) {
    const ile = formatLiczbe(g.tokeny), n = Number(g.tps) || 0;
    if (n > 0) return T("przebieg.generuje_tokeny_tps", { ile, tps: tempo(n) });
    return T("przebieg.generuje_tokeny", { ile });
  }
  // TEMPO_SWIEZE (s): tempo z własnego strumienia tury (`run.tempo`, model lokalny) pokazywane od razu, póki świeże;
  // bez niego (chmura, cisza) jak wcześniej: po 5 s ciszy postęp z liczników albo sam czas
  const TEMPO_SWIEZE = 3;
  function swiezeTempo(p, teraz) {
    return p.postep?.strumien && p.postep_at && (teraz || 0) - p.postep_at < TEMPO_SWIEZE;
  }
  function tempoPaska(p, teraz) {
    const g = p.postep;
    return g?.tps > 0 && (!g.strumien || swiezeTempo(p, teraz)) ? `${tempo(Number(g.tps))} t/s` : null;
  }
  function czekaNaOdczyt(p) {
    return !!p && (p.stan === "pracuje" || (p.stan === "przyjety" && !p.powod)) && !p.zgoda &&
      !p.postep?.strumien && !p.postep?.tokeny && !trwaMysl(p.kroki) &&
      !(p.kroki || []).some((k) => k.komentarz == null && k.czas_ms == null) &&
      (p.postep?.czyta || (!p.tekst && !p.kroki?.length));
  }
  function mozeCzytacReaktor(p) {
    return !!(p?.lokalny && !p.wspolne_metryki && !p.postep?.prefill_total && czekaNaOdczyt(p));
  }
  function trwaMysl(kroki) {
    const k = kroki && kroki[kroki.length - 1];
    return !!(k && k.mysl && k.trwa);
  }
  function postepGenerowania(p, teraz) {
    if (!p || (p.stan !== "pracuje" && !(p.stan === "przyjety" && !p.powod))) return null;
    const g = p.postep;
    const swieze = swiezeTempo(p, teraz);
    if (trwaMysl(p.kroki)) return swieze && g.tps > 0 ? T("przebieg.mysli_tps", { tps: tempo(Number(g.tps)) }) : T("przebieg.mysli");
    if (p.kroki && p.kroki.some((k) => k.komentarz == null && !k.generuje && k.czas_ms == null)) return null;
    if (swieze && g.tokeny > 0) return tekstTokenow(g);
    if (g?.lokalny && g.czyta && czekaNaOdczyt(p)) return czytaRozmowe(g);
    const ost = p.ostatnie_zdarzenie_at || p.przyjety_at || p.utworzony_at;
    const cisza = ost ? Math.floor((teraz || 0) - ost) : 0;
    if (cisza < 5) return null;
    if (g && !g.strumien && g.tokeny > 0) return tekstTokenow(g);
    if (g && g.czyta) return `${czytaRozmowe(g)} · ${Czas.trwanie(cisza)}`;
    return T("przebieg.generuje_czas", { czas: Czas.trwanie(cisza) });
  }
  // model chmury przed pierwszym słowem tury (`postep.czyta` z rejestru): czyta rozmowę, z jej rozmiarem, gdy znany
  function czytaRozmowe(g) {
    if (!g || !g.czyta) return null;
    if (g.lokalny) return postepCzytania({ ...g, phase: "prefill" });
    const n = Number(g.kontekst) || 0;
    return n >= 1000 ? T("przebieg.czyta_rozmowe", { ile: formatLiczbe(Math.round(n / 1000)) }) : T("przebieg.czyta_mysli");
  }

  // Dopisek dzieli dymek, ale narzędzie sprzed podziału może nadal blokować odpowiedź.
  function odpowiedzNaDopisek(p) {
    if (!p || p.stan !== "pracuje") return "";
    const k = (p.kroki || []).findLast((x) => x.narzedzie && x.komentarz == null && !x.generuje && x.czas_ms == null);
    if (!k) return "";
    const telefon = k.args && k.args.phone;
    return k.narzedzie.startsWith("mcp__phone_") ? T("msg.czeka_telefon", { cel: telefon ? ` (${telefon})` : "" })
      : T("msg.czeka_narzedzie", { nazwa: (isPL() ? k.verb : k.verb_en) || k.narzedzie });
  }

  const probna = (id, w) => !!(id?.startsWith("wp_") || w?.proba);
  return { KONCOWE, PONOWIALNE, DO_ZATRZYMANIA, porownaj, FILTRY, listaStrona, listaZmiana, listaUsun, osStrona, jestDalej, dalszyCiag, osWpis, probna,
    ponowioneTury, stanPonowien, urwanaTura, poczatekOkna, trwaMysl, czekaNaOdczyt, mozeCzytacReaktor, tempoPaska, pyta,
    zWpisu, zMigawki, przebieg, dodajPrzebiegi, scalPrzebieg, zastosujZdarzenie, widok, stabilny, rowneAktywne, kartyWatku,
    noweOdTad, ryzyko, rodzajZgody, opisPlatnosci, prosby, bezProsby, dodajOdpowiedz, wyboryZgody, krokiPodsumowanie, doZatrzymania, klasaBledu, postepCzytania, postepGenerowania, czytaRozmowe,
    szczegolKroku, wynikDelegacji, agenciRozmowcow, rozmowcaWatku, ciecie, odpowiedzNaDopisek,
    podzialDymka, czesciTury, pierwszyTekst, automat, ostatniaGranica, zaOddaniem, szkielety, czekaWiadomosc, wiodacy, pracaPrzed, ZNACZNIK_ODDAJ,
    prosbaPlatnosci, PROSBA_PLATNOSCI_G };
})();

// ------------------------------------------------------------------------------------------------- kompozytor
const Pisanie = (() => {
  // Kto dostanie wiadomość. Wiodąca @wzmianka w tekście wygrywa z wyborem w kompozytorze (serwer czyta ją sam),
  // wybór idzie jako `adresaci` (jedna wiadomość), bez obu: koordynator wątku. `srodek`: wzmianki w środku zdania
  // (podpowiedź: wiadomość i tak trafi do koordynatora), `nieznany`: @słowo na początku, którego nie ma we flocie.
  function adresat(tekst, wybrany, aliasy, koordynator, nazwy) {
    const w = Wzmianki.parsuj(tekst, aliasy || {}, { koordynator, nazwy });
    const srodek = w.ostrzezenia.filter((o) => o.startsWith("srodek:")).map((o) => o.slice(7));
    const nieznany = (w.ostrzezenia.find((o) => o.startsWith("nieznany:")) || "").slice(9) || null;
    // wielu: powyżej WIELU (12-wzmianki.js) adresatów kompozytor pyta przed wysłaniem (ten sam próg co serwer)
    const wielu = w.ostrzezenia.some((o) => o.startsWith("wielu:"));
    if (w.wiodace) return { agenci: w.adresaci, zrodlo: "tekst", adresaci: null, srodek, nieznany, bezposrednio: w.bezposrednio.length > 0, wielu };
    if (wybrany && wybrany !== koordynator) return { agenci: [wybrany], zrodlo: "wybor", adresaci: [wybrany], srodek, nieznany, bezposrednio: true, wielu: false };
    return { agenci: [koordynator], zrodlo: null, adresaci: null, srodek, nieznany, bezposrednio: false, wielu: false };
  }

  // „@fra” tuż przed kursorem, na granicy słowa → {od, do, q}; inaczej null
  function wzmiankaPrzyKursorze(tekst, kursor) {
    const przed = String(tekst || "").slice(0, kursor);
    const m = /(^|[\s,(])@([\p{L}\p{N}_-]{0,24})$/u.exec(przed);
    return m ? { od: kursor - m[2].length - 1, do: kursor, q: m[2] } : null;
  }

  // agenci pasujący do początku uchwytu, aliasu albo nazwy (złożone: „lo” = Łowca); koordynator pierwszy, potem
  // kolejność floty; najwyżej `ile`
  function podpowiedzi(agenci, q, koordynator, ile = 8) {
    const z = Wzmianki.zloz(q);
    const pasuje = (a) => !z || [a.handle, a.name, a.nazwa, a.nazwa_en, ...(a.aliasy || [])]
      .some((x) => x && Wzmianki.zloz(x).startsWith(z));
    const out = (agenci || []).filter((a) => a && a.name && a.stan !== "archiwum" && pasuje(a));
    out.sort((a, b) => (b.name === koordynator) - (a.name === koordynator));
    return out.slice(0, ile);
  }

  // wstawienie wybranej wzmianki: „@fra” → „@uchwyt ” i kursor za spacją
  function wstawWzmianke(tekst, miejsce, uchwyt) {
    const t = String(tekst || ""), wstawka = `@${uchwyt} `;
    const reszta = t.slice(miejsce.do).replace(/^\s+/, "");
    return { tekst: t.slice(0, miejsce.od) + wstawka + reszta, kursor: miejsce.od + wstawka.length };
  }

  // klucz wysyłki dla serwera (^[A-Za-z0-9_-]{1,64}$): 16 losowych bajtów w base64url
  function klucz(losowe) {
    const b = losowe || new Uint8Array(16);
    let s = "";
    for (const x of b) s += "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_"[x & 63];
    return s;
  }

  // „Zwykła rozmowa” w wyborze „Do:” (docs/HQ.md „Zwykła rozmowa”): znacznik w miejscu agenta (nie pasuje do nazwy
  // profilu). `zapamietany`: ostatni wybór „Do:” nowej rozmowy z tego urządzenia, gdy nadal ma sens (zwykła rozmowa
  // albo agent floty); inaczej null, czyli koordynator (świeża instalacja, agent zniknął)
  const CZAT = "~czat";
  const zapamietany = (m, agenci) => (m === CZAT || (agenci || []).some((a) => a && a.name === m) ? m : null);

  const kluczPola = (id, proba) => id || (proba ? "wp_nowa" : "nowa");
  return { adresat, wzmiankaPrzyKursorze, podpowiedzi, wstawWzmianke, klucz, CZAT, zapamietany, kluczPola };
})();
