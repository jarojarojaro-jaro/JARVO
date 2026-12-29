// Oś floty (#/os[/<dzień>], docs/HQ.md „Oś floty”, 28.11 JARO): każde zlecenie floty jako jedna linia od chwili
// zlecenia do końca, dzień po dniu. Na górze w toku i PYTANIE (od najstarszego startu), niżej reszta dnia od najnowszej;
// linia: godzina startu, „kto → komu”, tytuł, stan (etykieta .j-st jak u rozmówców), urządzenia, czas trwania albo
// „od HH:MM” z upływem tykającym co minutę, wynik skrótem. Klik rozwija pełny wpis (GET /flota/os/{id}: prompt, wynik
// w Markdown, kanał, wywołania, „Otwórz rozmowę”). Wpisy z `rodzic` wcięte pod rodzicem, filtr agentów chipami (po
// stronie przeglądarki, więc chipy pokazują wszystkich agentów dnia). Zdarzenie `flota.os` scala wpisy po id bez
// przeładowania. Dzień z ‹ › i ←/→ po dniach z wpisami (`dni` z serwera), kalendarz z boku jak w Aktualizacjach.
// Szukanie (JARO 28.11: „szukać wiadomości wysłanych”): pole nad filtrami, fraza w adresie (#/os?q=) po 250 ms bez
// pisania, serwer szuka we wszystkich dniach po treści zlecenia, tytule i wyniku (bez wielkości liter i polskich
// znaków), filtr agentów idzie wtedy na serwer; wyniki to te same linie z dniem nad godziną, trafienia podświetlone,
// fragment promptu albo wyniku pod linią. Esc albo × czyści i wraca do dnia.
// Pakiet `osfloty` (ten plik) ładuje się po wejściu w widok razem z pakietem `raporty` (kalendarz, daty i ich style);
// własne style w bloku „@@pakiet osfloty” style.css. Dane: GET /flota/os?dzien= albo ?q=, GET /flota/os/{id}.

// ------------------------------------------------------------------------------------------------- teksty
// Teksty widoku idą z pakietem (28.11: rdzeń ponad budżetem gzip); w rdzeniu (04-i18n.js) zostaje tylko „osf.tytul”
// pozycji paska. Oba języki tutaj: pakiet „en” ich nie ma. Testy kluczy czytają te bloki razem z 04-i18n.js.
Object.assign(SLOWNIK.pl, {
  "osf.teraz": "Teraz", "osf.reszta": "Reszta dnia", "osf.caly_dzien": "Zadania dnia",
  "osf.st_czeka": "czeka w kolejce", "osf.st_w_toku": "w toku", "osf.st_pytanie": "pytanie", "osf.st_gotowe": "gotowe", "osf.st_przerwane": "przerwane", "osf.st_blad": "błąd", "osf.st_nieznany": "wynik nieznany",
  "osf.od": "od {godz}", "osf.chwila": "<1 min", "osf.min": "{n} min", "osf.godz": "{h} h {m} min",
  "osf.z_telefon": "telefon {nazwa}", "osf.z_komputer": "komputer", "osf.z_pulpit": "pulpit", "osf.rutyna": "rutyna", "osf.wlasciciel": "Ty",
  "osf.rodzaj": "Rodzaj", "osf.r_panel": "rozmowa w panelu", "osf.r_karta": "karta", "osf.r_rutyna": "rutyna",
  "osf.r_omp": "sesja terminala (omp)", "osf.r_podagent": "podagent", "osf.r_praca": "praca w tle",
  "osf.kanal": "Kanał", "osf.k_panel": "panel", "osf.k_lista": "lista zadań",
  "osf.k_cron": "harmonogram (cron)", "osf.k_terminal": "terminal",
  "osf.start": "Start", "osf.koniec": "Koniec", "osf.wywolania": "Wywołania", "osf.urzadzenia": "Urządzenia",
  "osf.prompt": "Prompt", "osf.zlecenie": "Zlecenie", "osf.calosc": "Cała wiadomość z wklejonym cytatem", "osf.wynik": "Wynik", "osf.brak_wyniku": "Jeszcze bez wyniku.", "osf.otworz": "Otwórz rozmowę",
  "osf.pod": "podzadanie", "osf.dzien_ma": "{dzien}: są zadania",
  "osf.odwolaj": "Odwołaj zadanie", "osf.odwolaj_pewno": "Na pewno odwołać?", "osf.odwolaj_nie": "Nie odwołuj",
  "osf.odwolaj_trwa": "Odwołuję…",
  "osf.odwolane": "Zadanie odwołane. Zatrzymane przebiegi: {n}; żaden proces zadania nie działa.",
  "osf.odwolane_zywe": "Zadanie odwołane, ale jego procesy nadal działają ({zywe}). Zatrzymane przebiegi: {n}. Spróbuj jeszcze raz.",
  "osf.odwolane_nieznane": "Zadanie odwołane, ale nie wiem, czy jego procesy jeszcze działają: system nie odpowiada na to pytanie. Dostały sygnał końca. Spróbuj jeszcze raz.",
  "osf.odwolane_lista": "Procesy zadania zatrzymane (przebiegi: {n}), ale lista zadań nie przyjęła archiwum. Spróbuj jeszcze raz.",
  "osf.agenci": "Agenci", "osf.wszyscy": "Wszyscy", "osf.dzis": "Dziś",
  "osf.poprzedni": "Poprzedni dzień z zadaniami (←)", "osf.nastepny": "Następny dzień z zadaniami (→)",
  "osf.pusto": "Tego dnia flota nie miała zadań.", "osf.pusto_filtr": "Wybrani agenci nie mieli tego dnia zadań.",
  "osf.szukaj": "Szukaj w zleceniach", "osf.szukaj_etyk": "Szukaj w treści zleceń, tytułach i wynikach wszystkich dni",
  "osf.wyczysc": "Wyczyść szukanie (Esc)", "osf.wyniki": "Wyniki szukania", "osf.pole_prompt": "zlecenie",
  "osf.pole_wynik": "wynik", "osf.najnowsze": "Pokazane {n} najnowszych z {m}.",
  "osf.pusto_szukaj": "Nic nie znaleziono dla „{q}”.",
  "osf.trafienia": { one: "{n} trafienie", few: "{n} trafienia", many: "{n} trafień", other: "{n} trafienia" },
  "osf.zadania": { one: "{n} zadanie", few: "{n} zadania", many: "{n} zadań", other: "{n} zadania" },
  "osf.w_toku_n": { one: "{n} w toku", few: "{n} w toku", many: "{n} w toku", other: "{n} w toku" },
  "osf.pytania_n": { one: "{n} pytanie", few: "{n} pytania", many: "{n} pytań", other: "{n} pytania" },
});
Object.assign(SLOWNIK.en, {
  "osf.teraz": "Now", "osf.reszta": "Rest of the day", "osf.caly_dzien": "Tasks of the day",
  "osf.st_czeka": "queued", "osf.st_w_toku": "in progress", "osf.st_pytanie": "question", "osf.st_gotowe": "done", "osf.st_przerwane": "stopped", "osf.st_blad": "error", "osf.st_nieznany": "result unknown",
  "osf.od": "since {godz}", "osf.chwila": "<1 min", "osf.min": "{n} min", "osf.godz": "{h} h {m} min",
  "osf.z_telefon": "phone {nazwa}", "osf.z_komputer": "computer", "osf.z_pulpit": "desktop", "osf.rutyna": "routine", "osf.wlasciciel": "You",
  "osf.rodzaj": "Kind", "osf.r_panel": "panel conversation", "osf.r_karta": "card", "osf.r_rutyna": "routine",
  "osf.r_omp": "terminal session (omp)", "osf.r_podagent": "subagent", "osf.r_praca": "background job",
  "osf.kanal": "Channel", "osf.k_panel": "panel", "osf.k_lista": "task list",
  "osf.k_cron": "schedule (cron)", "osf.k_terminal": "terminal",
  "osf.start": "Start", "osf.koniec": "End", "osf.wywolania": "Calls", "osf.urzadzenia": "Devices",
  "osf.prompt": "Prompt", "osf.zlecenie": "Request", "osf.calosc": "Whole message with the pasted quote", "osf.wynik": "Result", "osf.brak_wyniku": "No result yet.", "osf.otworz": "Open conversation",
  "osf.pod": "subtask", "osf.dzien_ma": "{dzien}: has tasks",
  "osf.odwolaj": "Cancel task", "osf.odwolaj_pewno": "Really cancel?", "osf.odwolaj_nie": "Keep it",
  "osf.odwolaj_trwa": "Cancelling…",
  "osf.odwolane": "Task cancelled. Runs stopped: {n}; no task process is running.",
  "osf.odwolane_zywe": "Task cancelled, but its processes are still running ({zywe}). Runs stopped: {n}. Try again.",
  "osf.odwolane_nieznane": "Task cancelled, but I can't tell whether its processes are still running: the system is not answering. They were told to end. Try again.",
  "osf.odwolane_lista": "Task processes stopped (runs: {n}), but the task list refused to archive it. Try again.",
  "osf.agenci": "Agents", "osf.wszyscy": "All", "osf.dzis": "Today",
  "osf.poprzedni": "Previous day with tasks (←)", "osf.nastepny": "Next day with tasks (→)",
  "osf.pusto": "The fleet had no tasks on this day.", "osf.pusto_filtr": "The selected agents had no tasks on this day.",
  "osf.szukaj": "Search tasks", "osf.szukaj_etyk": "Search task prompts, titles and results of all days",
  "osf.wyczysc": "Clear search (Esc)", "osf.wyniki": "Search results", "osf.pole_prompt": "prompt",
  "osf.pole_wynik": "result", "osf.najnowsze": "Showing the {n} newest of {m}.",
  "osf.pusto_szukaj": "Nothing found for “{q}”.",
  "osf.trafienia": { one: "{n} match", other: "{n} matches" },
  "osf.zadania": { one: "{n} task", other: "{n} tasks" },
  "osf.w_toku_n": { one: "{n} in progress", other: "{n} in progress" },
  "osf.pytania_n": { one: "{n} question", other: "{n} questions" },
});

// trasy osi przy widoku, nie w 10-api.js (28.11: rdzeń ponad budżetem gzip)
const osfApi = {
  lista: (p) => zadanie("GET", `/flota/os${zapytanieUrl(p)}`),     // {dzien, agent} → {dzien, dni, zadania}; {q, agent} → szukanie
  odwolaj: (id) => zadanie("POST", `/flota/os/${kodujUrl(id)}/odwolaj`),   // → {odwolanie: {ok, zatrzymane, zywe, lista_ok}}
  wpis: (id) => zadanie("GET", `/flota/os/${kodujUrl(id)}`),       // → {zadanie}
  teraz: () => zadanie("GET", "/flota/teraz"),                     // → {at, maszyny, prace}
};

// ------------------------------------------------------------------------------------------------- wpisy (czyste)
// stan wpisu → klasa etykiety `.j-st` (kolory stanów rozmówców: czerwień pracy, pomarańczowe pulsujące pytanie)
const OSF_STANY = { w_toku: "pracuje", pytanie: "czeka", czeka: "przerwane", gotowe: "wolny", przerwane: "przerwane", blad: "blad", nieznany: "przerwane" };
const OSF_ZASOBY = ["telefon", "komputer", "pulpit"];
const OSF_KANALY = ["panel", "lista", "cron", "terminal"];
const OSF_RODZAJE = ["panel", "karta", "rutyna", "omp", "podagent", "praca"];
const osfZSesji = (w) => w.rodzaj === "podagent" || w.rodzaj === "praca";
const osfAktywny = (w) => w.stan === "w_toku" || w.stan === "pytanie";
// rutyna nie ma startu: jej chwilą jest koniec
const osfStart = (w) => w.start_at || w.koniec_at || 0;

// zasoby wpisu: lista z serwera (albo jej zapis JSON) → ["telefon:first", …]
function osfZasoby(w) {
  let z = w && w.zasoby;
  if (typeof z === "string") { try { z = JSON.parse(z); } catch (_) { z = []; } }
  return Array.isArray(z) ? z.filter((x) => typeof x === "string" && x) : [];
}
// "telefon:first" → „telefon first”, "pulpit" → „pulpit”, "model:claude-opus-5-6" → „opus-5-6”; nieznany zostaje jak jest
function osfNazwaZasobu(z) {
  const i = z.indexOf(":"), rodzaj = i < 0 ? z : z.slice(0, i), nazwa = i < 0 ? "" : z.slice(i + 1);
  if (rodzaj === "model") return krotkiModel(nazwa);
  return OSF_ZASOBY.includes(rodzaj) ? T(`osf.z_${rodzaj}`, { nazwa }).trim() : z.replace(":", " ");
}

// 40 s → „<1 min”, 1500 s → „25 min”, 3900 s → „1 h 05 min”
function osfTrwanie(sekundy) {
  const s = Math.max(0, Math.floor(sekundy || 0));
  if (s < 60) return T("osf.chwila");
  if (s < 3600) return T("osf.min", { n: Math.floor(s / 60) });
  return T("osf.godz", { h: Math.floor(s / 3600), m: String(Math.floor((s % 3600) / 60)).padStart(2, "0") });
}
// czas wpisu w linii: w toku „od 14:02 · 23 min”, skończony sam czas trwania, rutyna (start = koniec) nic
function osfCzas(w, teraz) {
  if (osfAktywny(w)) return w.start_at ? `${T("osf.od", { godz: Czas.godzina(w.start_at) })} · ${osfTrwanie(teraz - w.start_at)}` : "";
  return w.start_at && w.koniec_at && w.koniec_at > w.start_at ? osfTrwanie(w.koniec_at - w.start_at) : "";
}

// kolejność serwera: w toku i pytanie od najstarszego startu, potem reszta od najnowszej (remis: id, stała kolejność)
const osfPorownaj = (a, b) => {
  const x = osfAktywny(a), y = osfAktywny(b);
  if (x !== y) return x ? -1 : 1;
  const d = x ? osfStart(a) - osfStart(b) : osfStart(b) - osfStart(a);
  return d || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0);
};
function osfPorzadek(zadania) {
  return (zadania || []).slice().sort(osfPorownaj);
}

// Lista do rysowania: [{w, poziom, aktywna}] w kolejności osi. Wpis, którego rodzic jest na liście, stoi pod nim
// (dzieci od najstarszego startu, poziom + 1); rodzica spoza listy (inny dzień, filtr agenta) nie ma, więc dziecko jest
// zwykłą linią. Grupa (rodzic z potomkami) z czymkolwiek w toku albo z pytaniem idzie na górę cała, bo aktywne dziecko
// pod skończonym rodzicem inaczej ginęłoby w reszcie dnia. Pętla rodziców (błąd danych) nie gubi wpisów.
function osfDrzewo(zadania) {
  const wg = new Map((zadania || []).map((w) => [w.id, w]));
  const wPetli = (w) => {
    const byly = new Set([w.id]);
    for (let r = wg.get(w.rodzic); r; r = wg.get(r.rodzic)) {
      if (r.id === w.id) return true;
      if (byly.has(r.id)) return false;
      byly.add(r.id);
    }
    return false;
  };
  const dzieci = new Map(), korzenie = [];
  for (const w of wg.values()) {
    if (w.rodzic && w.rodzic !== w.id && wg.has(w.rodzic) && !wPetli(w)) {
      if (!dzieci.has(w.rodzic)) dzieci.set(w.rodzic, []);
      dzieci.get(w.rodzic).push(w);
    } else korzenie.push(w);
  }
  const aktywnaGrupa = (w, byly = new Set()) => {
    if (byly.has(w.id)) return false;
    byly.add(w.id);
    return osfAktywny(w) || (dzieci.get(w.id) || []).some((d) => aktywnaGrupa(d, byly));
  };
  const grupy = korzenie.map((w) => ({ w, aktywna: aktywnaGrupa(w) }));
  grupy.sort((a, b) => (a.aktywna !== b.aktywna ? (a.aktywna ? -1 : 1)
    : (a.aktywna ? osfStart(a.w) - osfStart(b.w) : osfStart(b.w) - osfStart(a.w)) || osfPorownaj(a.w, b.w)));
  const out = [], widziane = new Set();
  const dodaj = (w, poziom, aktywna) => {
    if (widziane.has(w.id)) return;
    widziane.add(w.id);
    out.push({ w, poziom, aktywna });
    const d = (dzieci.get(w.id) || []).slice().sort((a, b) => osfStart(a) - osfStart(b) || (a.id < b.id ? -1 : 1));
    for (const x of d) dodaj(x, poziom + 1, aktywna);
  };
  for (const g of grupy) dodaj(g.w, 0, g.aktywna);
  return out;
}

// Zdarzenie `flota.os` ({zadania: [skrót…]}): znany wpis podmieniony po id (starsza zmiana nie cofa nowszej), nowy
// dopisany, gdy należy do oglądanego dnia (wpis w toku i w kolejce zawsze na dzisiejszym widoku). Bez zmian: ta sama tablica;
// wpis bez żadnej zmienionej wartości zostaje tym samym obiektem (linia pomija render).
const osfTakieSame = (a, b) => a === b || (a && b && typeof a === "object" && typeof b === "object" && JSON.stringify(a) === JSON.stringify(b));
function osfScal(zadania, nowe, { dzien, dzis }) {
  const wg = new Map((zadania || []).map((w) => [w.id, w]));
  let zmiana = false;
  for (const n of nowe || []) {
    if (!n || !n.id) continue;
    const byl = wg.get(n.id);
    if (byl) {
      if ((n.zmieniono_at || 0) < (byl.zmieniono_at || 0)) continue;
      if (Object.keys(n).every((k) => osfTakieSame(n[k], byl[k]))) continue;
      wg.set(n.id, { ...byl, ...n });
      zmiana = true;
    } else if ((osfStart(n) ? kluczDnia(osfStart(n)) : dzis) === dzien || (dzien === dzis && (osfAktywny(n) || n.stan === "czeka"))) {
      wg.set(n.id, n);
      zmiana = true;
    }
  }
  return zmiana ? osfPorzadek([...wg.values()]) : zadania;
}

// sąsiednie dni dla ‹ › i ←/→: dni z wpisami (serwer, malejąco) i dziś; {poprzedni, nastepny} albo null
function osfSasiedzi(dni, dzien, dzis) {
  const wszystkie = [...new Set([...(dni || []), dzis])].filter((k) => k <= dzis).sort();
  return { poprzedni: wszystkie.filter((k) => k < dzien).pop() || null, nastepny: wszystkie.find((k) => k > dzien) || null };
}

// Zdarzenie `flota.os` przy wynikach szukania: znane wpisy podmienione po id (stan, wynik), nowych nie dopisuje (nie
// wiadomo, czy pasują do frazy). Bez zmian: ta sama tablica.
function osfOdswiez(zadania, nowe) {
  const wg = new Map((nowe || []).filter((n) => n && n.id).map((n) => [n.id, n]));
  let zmiana = false;
  const out = (zadania || []).map((w) => {
    const n = wg.get(w.id);
    if (!n || (n.zmieniono_at || 0) < (w.zmieniono_at || 0)) return w;
    zmiana = true;
    return { ...w, ...n };
  });
  return zmiana ? out : zadania;
}

// ------------------------------------------------------------------------------------------------- szukanie (czyste)
// Tekst do szukania jak normuj() w hq/plugin/os_floty.py: małe litery, NFD bez znaków łączących U+0300–U+036F, litery
// bez rozkładu (ł, đ, ø, ı) wprost; „Żółw” → „zolw”, długość zwykle ta sama (osfPodswietl liczy pozycje na oryginale).
const OSF_BEZ_ROZKLADU = { "ł": "l", "đ": "d", "ø": "o", "ı": "i" };
const osfNormuj = (t) => String(t || "").toLowerCase().replace(/[łđøı]/g, (z) => OSF_BEZ_ROZKLADU[z])
  .normalize("NFD").replace(/[\u0300-\u036f]/g, "");
// słowa frazy jak slowa_frazy() serwera: znormalizowane, bez powtórzeń, ≤ 8; [] = bez szukania
const osfSlowa = (q) => [...new Set(osfNormuj(String(q || "").slice(0, 200)).split(/\s+/).filter(Boolean))].slice(0, 8);

// tekst → [[kawałek, trafiony], …]: wystąpienia słów (bez wielkości liter i znaków) zaznaczone, sąsiednie scalone
function osfPodswietl(tekst, slowa) {
  const t = String(tekst || "");
  let n = osfNormuj(t), mapa = null;
  if (n.length !== t.length) {             // znak rozłożony inaczej (np. „e” i akcent osobno): pozycje znak po znaku
    n = ""; mapa = [];
    for (let i = 0; i < t.length; i++) for (const z of osfNormuj(t[i])) { n += z; mapa.push(i); }
  }
  const traf = new Array(t.length).fill(false);
  for (const s of slowa || []) {
    for (let i = s ? n.indexOf(s) : -1; i >= 0; i = n.indexOf(s, i + s.length)) {
      let od = i, koniec = i + s.length;
      if (mapa) {
        od = mapa[i];
        koniec = mapa[i + s.length - 1] + 1;
        while (koniec < t.length && !osfNormuj(t[koniec])) koniec++;   // znaki łączące za trafieniem
      }
      traf.fill(true, od, koniec);
    }
  }
  const out = [];
  for (let i = 0; i < t.length;) {
    let j = i;
    while (j < t.length && traf[j] === traf[i]) j++;
    out.push([t.slice(i, j), traf[i]]);
    i = j;
  }
  return out;
}

// dzień wyniku szukania nad godziną: „27.11” (inny rok „27.11.25”; en-GB „27/11”); format Intl z pamięci (formatDnia
// z Aktualizacji), sto wyników to sto dat na render
function osfDzienKrotki(ts, teraz = Date.now() / 1000) {
  const d = new Date(ts * 1000), o = { day: "2-digit", month: "2-digit" };
  if (d.getFullYear() !== new Date(teraz * 1000).getFullYear()) o.year = "2-digit";
  return formatDnia(isPL() ? "pl-PL" : "en-GB", o).format(d);
}

// kto zlecił: właściciel imieniem, Operator wprost, rutyna słowem, agent nazwą w bieżącym języku
// („JARO” to stały znacznik właściciela w bazie osi: na ekranie jego imię z pierwszego spotkania)
// agent albo sesja omp: jej wpis w rozmówcach ma klucz „s:<nazwa>” („op” → „Operator”)
const osfAgent = (a) => nazwaAgenta(sklep.stan().agenci[`s:${a}`] ? `s:${a}` : a);
const osfKto = (z) => {
  if (z === "JARO") { const w = sklep.stan().wlasciciel; return (w && w.imie) || T("osf.wlasciciel"); }
  return !z || z === "Operator" ? z || "" : z === "rutyna" ? T("osf.rutyna") : osfAgent(z);
};
const osfSlowo = (znane, przedrostek, v) => (znane.includes(v) ? T(`${przedrostek}${v}`) : v || "");

// ------------------------------------------------------------------------------------------------- linia i rozwinięcie
// pełne wpisy w pamięci karty po id: ponowne rozwinięcie niezmienionego wpisu rysuje się od razu i bez zapytania
const OSF_PELNE = new Map();

// Odwołanie zadania z listy zadań (plan naprawy 1.3): karta, która czeka, jest w toku albo z pytaniem, ma w rozwinięciu „Odwołaj zadanie”.
// Drugi klik w tym samym miejscu („Na pewno odwołać?”, najwcześniej po 0,5 s, żeby podwójny klik nie potwierdzał)
// woła POST /flota/os/{id}/odwolaj (to samo co `jarvo flota stop`); wynik albo błąd zostaje w wierszu, także gdy
// strumień zmieni już stan wpisu. Żywe procesy albo odmowa listy zadań: przycisk zostaje do ponowienia.
const osfDoOdwolania = (w) => !!w && (osfAktywny(w) || w.stan === "czeka") && /^k:t_[0-9a-f]{2,32}$/.test(w.id || "")
  && (!w.rodzaj || w.rodzaj === "karta");
function osfWynikOdwolania(o) {
  const n = (o && o.zatrzymane) || 0, zywe = ((o && o.zywe) || []).length;
  if (o && o.nieznane) return T("osf.odwolane_nieznane");
  if (zywe) return T("osf.odwolane_zywe", { n, zywe });
  return T(o && o.lista_ok === false ? "osf.odwolane_lista" : "osf.odwolane", { n });
}
const OSF_ODWOLANE = new Map();      // id zadania → stan odwołania (trwa, gotowe, blad) do końca sesji karty
function OsfOdwolaj({ w }) {
  // wynik zostaje w OSF_ODWOLANE: po odwołaniu wiersz przechodzi z sekcji TERAZ do reszty dnia i montuje się od nowa
  const [s, setS0] = useState(() => OSF_ODWOLANE.get(w.id) || { etap: "start" });   // start → pytam → trwa → gotowe albo blad
  const setS = (n) => { if (n.etap === "gotowe" || n.etap === "blad" || n.etap === "trwa") OSF_ODWOLANE.set(w.id, n); setS0(n); };
  const zywy = useRef(true);
  useEffect(() => () => { zywy.current = false; }, []);
  // wiersz zamontowany od nowa w trakcie odwołania: odpowiedź dostała poprzednia instancja, wynik bierzemy z pamięci
  useEffect(() => {
    if (s.etap !== "trwa") return undefined;
    const t = setInterval(() => { const n = OSF_ODWOLANE.get(w.id); if (n && n.etap !== "trwa") setS0(n); }, 400);
    return () => clearInterval(t);
  }, [s.etap, w.id]);
  const klik = () => {
    if (s.etap === "trwa") return;
    if (s.etap !== "pytam") { setS({ etap: "pytam", od: Date.now() }); return; }
    if (Date.now() - s.od < 500) return;
    setS({ etap: "trwa" });
    const koniec = (n) => { OSF_ODWOLANE.set(w.id, n); if (zywy.current) setS0(n); };
    osfApi.odwolaj(w.id).then((d) => koniec({ etap: "gotowe", o: (d && d.odwolanie) || {} }),
      (e) => koniec({ etap: "blad", blad: e.message || String(e) }));
  };
  const przycisk = osfDoOdwolania(w) && !(s.etap === "gotowe" && s.o.ok !== false);
  const komunikat = s.etap === "gotowe" ? osfWynikOdwolania(s.o) : s.etap === "blad" ? s.blad : "";
  if (!przycisk && !komunikat && s.etap !== "trwa") return null;
  return html`<p class="j-osf-akcje j-osf-odwolaj">
    ${(przycisk || s.etap === "trwa") && html`<${Przycisk} maly disabled=${s.etap === "trwa"} onClick=${klik}>
      ${T(s.etap === "pytam" ? "osf.odwolaj_pewno" : s.etap === "trwa" ? "osf.odwolaj_trwa" : "osf.odwolaj")}</${Przycisk}>`}
    ${przycisk && s.etap === "pytam" && html` <${Przycisk} rodzaj="cichy" maly
      onClick=${() => setS({ etap: "start" })}>${T("osf.odwolaj_nie")}</${Przycisk}>`}
    ${komunikat && html` <span role=${s.etap === "blad" ? "alert" : "status"}>${komunikat}</span>`}
  </p>`;
}
function OsfPelny({ w, id }) {
  const zPamieci = () => { const p = OSF_PELNE.get(w.id); return p && p.zmieniono_at === w.zmieniono_at ? p : null; };
  const [pelny, setPelny] = useState(zPamieci);
  const [blad, setBlad] = useState(null);
  // pełny wpis przy rozwinięciu i po każdej zmianie wpisu (stan, wynik) ze strumienia
  useEffect(() => {
    if (zPamieci()) { setPelny(zPamieci()); return undefined; }
    let zywy = true;
    osfApi.wpis(w.id).then((d) => {
      const z = (d && d.zadanie) || null;
      if (z) { if (OSF_PELNE.size > 200) OSF_PELNE.clear(); OSF_PELNE.set(w.id, { ...z, zmieniono_at: w.zmieniono_at }); }
      if (zywy) { setPelny(z); setBlad(null); }
    }, (e) => { if (zywy) setBlad(e.message || String(e)); });
    return () => { zywy = false; };
  }, [w.id, w.zmieniono_at]);
  const p = { ...w, ...(pelny || {}) };
  const zasoby = osfZasoby(p);
  const kiedy = (ts) => (ts ? `${Czas.data(ts)}, ${new Date(ts * 1000).toLocaleTimeString(isPL() ? "pl-PL" : "en-GB")}` : "");
  const wynik = p.wynik_pelny || p.wynik || "";
  return html`<div class="j-osf-pelny" id=${id}>
    <dl class="j-osf-dane">
      <dt>${T("osf.rodzaj")}</dt><dd>${osfSlowo(OSF_RODZAJE, "osf.r_", p.rodzaj)}</dd>
      <dt>${T("osf.kanal")}</dt><dd>${osfSlowo(OSF_KANALY, "osf.k_", p.kanal)}</dd>
      ${p.start_at && html`<dt>${T("osf.start")}</dt><dd>${kiedy(p.start_at)}</dd>`}
      ${p.koniec_at && !osfAktywny(p) && html`<dt>${T("osf.koniec")}</dt><dd>${kiedy(p.koniec_at)}</dd>`}
      ${p.wywolania != null && html`<dt>${T("osf.wywolania")}</dt><dd>${p.wywolania}</dd>`}
      ${zasoby.length > 0 && html`<dt>${T("osf.urzadzenia")}</dt><dd>${zasoby.map(osfNazwaZasobu).join(", ")}</dd>`}
      <dt>Id</dt><dd><code>${p.id}</code></dd>
    </dl>
    ${p.watek_id && html`<p class="j-osf-akcje"><a class="j-link" href=${Trasa.zbuduj({ widok: "watek", watek: p.watek_id })}>${T("osf.otworz")} →</a></p>`}
    <${OsfOdwolaj} w=${p}/>
    <h4 class="j-osf-h">${T(p.wlasne ? "osf.zlecenie" : "osf.prompt")}</h4>
    ${pelny ? html`<pre class="j-osf-prompt">${p.wlasne || p.prompt || p.tytul}</pre>
      ${p.wlasne && html`<h4 class="j-osf-h">${T("osf.calosc")}</h4><pre class="j-osf-prompt">${p.prompt}</pre>`}`
      : blad ? html`<p class="j-pasek-pusto" role="alert">${blad}</p>` : html`<p class="j-pasek-pusto"><${Spinner}/></p>`}
    <h4 class="j-osf-h">${T("osf.wynik")}</h4>
    ${wynik ? html`<${TrescMd} tekst=${wynik} klasa="j-msg-t"/>` : html`<p class="j-osf-brak">${T("osf.brak_wyniku")}</p>`}
  </div>`;
}

// tekst z trafieniami frazy w <mark>
const OsfTekst = ({ t, slowa }) => osfPodswietl(t, slowa).map(([k, traf], i) => (traf ? html`<mark key=${i} class="j-osf-traf">${k}</mark>` : k));

// `slowa` (wyniki szukania): dzień nad godziną, trafienia podświetlone, fragment promptu albo wyniku pod linią.
// React.memo: zdarzenie `flota.os` (co 5 s), rozwinięcie innej linii, litera w polu szukania i tyknięcie minuty
// (tylko linie w toku) nie składają od nowa całej listy; linia tego samego wpisu ma ten sam obiekt (osfScal)
const osfTaSamaLinia = (a, b) => a.r.w === b.r.w && a.r.poziom === b.r.poziom && a.otwarty === b.otwarty && a.przelacz === b.przelacz && a.pl === b.pl
  && a.slowa === b.slowa && (a.teraz === b.teraz || (!osfAktywny(a.r.w) && !a.slowa));
const OsfWiersz = (React.memo || ((f) => f))(function OsfWierszW({ r, otwarty, przelacz, teraz, slowa }) {
  const w = r.w, id = `j-osf-p-${w.id.replace(/[^A-Za-z0-9_-]/g, "_")}`;
  const zasoby = osfZasoby(w).map(osfNazwaZasobu).join(", ");
  const st = OSF_STANY[w.stan] || "przerwane";
  // „kto” mówi już, który program to napisał: w tytule sama treść meldunku
  const meldunek = !slowa && Os.automat(w.tytul), tytul = meldunek ? meldunek.tekst || w.tytul : w.tytul;
  const tekst = (t) => (slowa ? html`<${OsfTekst} t=${t} slowa=${slowa}/>` : t);
  return html`<li class=${cx("j-osf-w", `is-${st}`, r.poziom > 0 && "is-dziecko", otwarty && "is-otwarty")} data-zadanie=${w.id}
      style=${r.poziom > 0 ? { "--j-osf-poziom": Math.min(r.poziom, 4) } : undefined}>
    <button type="button" class="j-osf-l" aria-expanded=${String(otwarty)} aria-controls=${id} onClick=${() => przelacz(w.id)}>
      <time class="j-osf-godz" datetime=${osfStart(w) ? new Date(osfStart(w) * 1000).toISOString() : undefined}>
        ${slowa && osfStart(w) ? html`<span class="j-osf-dz">${osfDzienKrotki(osfStart(w), teraz)}</span>` : null}
        ${r.poziom > 0 && html`<span class="j-sr">${T("osf.pod")}: </span>`}${osfStart(w) ? Czas.godzina(osfStart(w)) : ""}</time>
      <span class="j-osf-kto">${osfZSesji(w) ? osfAgent(w.agent) : `${osfKto(w.zlecil)} → ${osfAgent(w.agent)}`}</span>
      <span class="j-osf-tytul" title=${w.tytul}>${tekst(tytul)}</span>
      <em class=${`j-st is-${st}`}>${osfSlowo(Object.keys(OSF_STANY), "osf.st_", w.stan)}</em>
      <span class="j-osf-zas">${zasoby}</span>
      <span class="j-osf-czas">${osfCzas(w, teraz)}</span>
      <span class="j-osf-wynik" title=${w.wynik || undefined}>${tekst(slowa ? w.wynik : bezZnakowMd(w.wynik))}</span>
      ${slowa && w.trafienie && html`<span class="j-osf-frag"><b>${T(w.trafienie.pole === "wynik" ? "osf.pole_wynik" : "osf.pole_prompt")}</b>
        ${tekst(w.trafienie.tekst)}</span>`}
    </button>
    ${otwarty && html`<${OsfPelny} w=${w} id=${id}/>`}
  </li>`;
}, osfTaSamaLinia);

// Pierwszy ekran bez czekania na setki niewidocznych wierszy. React dołącza resztę
// w tle, bez zmiany kolejności i bez warunku przewinięcia (także dla szukania w stronie).
function OsfWiersze({ lista, otwarte, przelacz, teraz, slowa, pl }) {
  const pelna = React.useDeferredValue(true, lista.length <= 24);
  const widoczne = pelna ? lista : lista.slice(0, 24);
  return widoczne.map((r) => html`<${OsfWiersz} key=${r.w.id} r=${r} otwarty=${otwarte.has(r.w.id)} przelacz=${przelacz}
    teraz=${teraz} slowa=${slowa} pl=${pl}/>`);
}

// kalendarz miesiąca wybranego dnia (siatka i style z Aktualizacji): dzień z zadaniami jasny z kropką; React.memo:
// rysuje się tylko przy zmianie dnia albo listy dni, nie przy każdym zdarzeniu osi
const OsfKalendarz = (React.memo || ((f) => f))(function OsfKalendarzW({ wybrany, dni, dzis, idzDo }) {
  const [r, m] = wybrany.split("-").map(Number);
  const komorki = useMemo(() => siatkaMiesiaca(r, m - 1), [r, m]);
  const ma = useMemo(() => new Set(dni), [dni]);
  const tytul = tytulMiesiaca(r, m - 1);
  return html`<div class="j-kal" role="group" aria-label=${T("rap.kalendarz")}>
    <div class="j-kal-g"><b class="j-kal-t" aria-live="polite">${tytul}</b></div>
    <div class="j-kal-siatka">
      ${DNI_TYGODNIA[isPL() ? "pl" : "en"].map((n) => html`<span key=${n} class="j-kal-dt" aria-hidden="true">${n}</span>`)}
      ${komorki.map((c) => html`<button type="button" key=${c.klucz} data-dzien=${c.klucz} disabled=${c.klucz > dzis}
          class=${cx("j-kal-d", !c.wMiesiacu && "is-obok", c.klucz === wybrany && "is-wybrany", c.klucz === dzis && "is-dzis", ma.has(c.klucz) && "is-ma")}
          aria-pressed=${String(c.klucz === wybrany)} aria-current=${c.klucz === dzis ? "date" : undefined}
          aria-label=${ma.has(c.klucz) ? T("osf.dzien_ma", { dzien: nazwaDnia(c.klucz).pod || c.klucz }) : nazwaDnia(c.klucz).pod || c.klucz}
          onClick=${() => idzDo(c.klucz)}>
        <span>${c.dzien}</span><i class="j-kal-kropki" aria-hidden="true">${ma.has(c.klucz) && html`<b class="j-osf-kropka"></b>`}</i>
      </button>`)}
    </div>
  </div>`;
});

// ------------------------------------------------------------------------------------------------- widok
// ostatnio oglądane dni w pamięci karty: ponowne wejście w oś i powrót do dnia rysują listę od razu, a świeża lista
// z serwera podmienia ją w tle (wpisy z tym samym id zostają tymi samymi obiektami, więc linie bez zmian stoją)
const OSF_DNI = new Map();
function osfPoczatekDnia(dzien, dni = []) {
  const z = OSF_DNI.get(dzien);
  return z ? { ...z, laduje: true, blad: null } : { zadania: [], dni, laduje: true, blad: null, dzien };
}
function OsFloty({ trasa }) {
  const dzis = kluczDnia(Date.now() / 1000);
  const dzien = trasa.dzien || dzis;
  const [wynikDnia, setSt] = useState(() => osfPoczatekDnia(dzien));
  // Już w pierwszej klatce pod nową datą pokazujemy tylko jej zadania. Kalendarz zostaje.
  const st = wynikDnia.dzien === dzien ? wynikDnia : osfPoczatekDnia(dzien, wynikDnia.dni);
  const [otwarte, setOtwarte] = useState(() => new Set());
  const [agenci, setAgenci] = useState(() => new Set());        // filtr: puste = wszyscy
  const [teraz, setTeraz] = useState(() => Date.now() / 1000);
  const [kalOtwarty, setKalOtwarty] = useState(false);
  const [obraz, setObraz] = useState(false);                    // góra „Teraz” ma dane (65-os-teraz.js)
  const [rozwiniete, setRozwiniete] = useState("");             // otwarta zwinięta grupa dnia: sesje albo automaty
  const zywy = useRef(true);
  const lista = useRef(null);
  const numer = useRef(0);                 // ostatnie zapytanie: spóźniona odpowiedź poprzedniego dnia nie wygrywa
  useEffect(() => () => { zywy.current = false; }, []);
  const q = trasa.q || "";
  const slowa = useMemo(() => osfSlowa(q), [q]);
  const szukanie = slowa.length > 0;
  const [fraza, setFraza] = useState(q);                        // pole; adres dostaje ją po 250 ms bez pisania
  const [szuk, setSzuk] = useState({ wynik: null, laduje: false, blad: null });
  const numerSzuk = useRef(0);
  const wyslana = useRef(q);               // ostatnia fraza wpisana do adresu przez pole (inna zmiana adresu = z zewnątrz)

  const wczytaj = async () => {
    const n = ++numer.current, cel = dzien;
    setSt((s) => (s.dzien !== cel ? st : s.laduje ? s : { ...s, laduje: true, blad: null }));
    try {
      const d = await osfApi.lista({ dzien: trasa.dzien || undefined });
      if (!zywy.current || n !== numer.current) return;
      setSt((s) => {
        // wpisy bez zmian z poprzedniej listy tego dnia zostają tymi samymi obiektami (linie pomijają render)
        const byly = new Map(s.dzien === cel ? s.zadania.map((w) => [w.id, w]) : []);
        const zadania = osfPorzadek((d.zadania || []).map((w) => {
          const b = byly.get(w.id);
          return b && Object.keys(w).every((k) => osfTakieSame(w[k], b[k])) && Object.keys(b).length === Object.keys(w).length ? b : w;
        }));
        return { zadania, dni: d.dni || [], laduje: false, blad: null, dzien: cel };
      });
      setTeraz(Date.now() / 1000);
    } catch (e) {
      if (zywy.current && n === numer.current) setSt((s) => ({ ...s, laduje: false, blad: e.message || String(e) }));
    }
  };
  useEffect(() => { wczytaj(); }, [dzien]);
  // pamięć dnia idzie za listą (także za zdarzeniami `flota.os`)
  useEffect(() => { if (!st.laduje && !st.blad && st.dzien) OSF_DNI.set(st.dzien, { zadania: st.zadania, dni: st.dni, dzien: st.dzien }); }, [st]);
  useEffect(() => { if (lista.current) lista.current.scrollTop = 0; }, [trasa.dzien, q]);

  // szukanie: fraza → adres po 250 ms (pierwsza dokłada wpis historii, kolejne go podmieniają), adres → wyniki
  const szukajTeraz = (f) => {
    wyslana.current = f;
    Trasa.idz({ widok: "os", dzien: trasa.dzien, q: f || undefined }, { zastap: !!q || !f });
  };
  const wyczysc = () => { setFraza(""); szukajTeraz(""); };
  useEffect(() => { if (q !== wyslana.current) { wyslana.current = q; setFraza(q); } }, [q]);
  useEffect(() => {
    if (fraza.trim() === q.trim()) return undefined;
    const t = setTimeout(() => szukajTeraz(fraza.trim()), 250);
    return () => clearTimeout(t);
  }, [fraza, q, trasa.dzien]);
  const agenciKlucz = [...agenci].sort().join(",");
  const wczytajSzukanie = () => {
    const n = ++numerSzuk.current;
    if (!szukanie) { setSzuk({ wynik: null, laduje: false, blad: null }); return; }
    setSzuk((s) => ({ ...s, laduje: true, blad: null }));
    osfApi.lista({ q, agent: agenciKlucz || undefined }).then((d) => {
      if (!zywy.current || n !== numerSzuk.current) return;
      setSzuk({ wynik: d, laduje: false, blad: null });
      setTeraz(Date.now() / 1000);
    }, (e) => { if (zywy.current && n === numerSzuk.current) setSzuk((s) => ({ ...s, laduje: false, blad: e.message || String(e) })); });
  };
  useEffect(() => { wczytajSzukanie(); }, [q, agenciKlucz]);
  const klawiszSzukania = (e) => {
    if (e.key === "Escape" && (fraza || q)) { e.preventDefault(); wyczysc(); }
    else if (e.key === "Enter") {
      e.preventDefault();
      if (fraza.trim() !== q.trim()) szukajTeraz(fraza.trim());
      if (window.matchMedia && matchMedia("(pointer: coarse)").matches) e.currentTarget.blur();   // klawiatura telefonu w dół
    }
  };

  // żywa oś: zmienione wpisy scalone po id; po ponownym połączeniu strumienia (hello) dzień od nowa, bo zdarzenia
  // z przerwy nie doszły
  const biezacy = useRef({});
  biezacy.current = { dzien, dzis, wczytaj, wczytajSzukanie };
  useEffect(() => {
    const zdejmij = [
      Strumien.naZdarzenie("flota.os", (d) => setSt((s) => {
        const b = biezacy.current;
        if (s.laduje && !s.zadania.length) return s;
        const zadania = osfScal(s.zadania, d && d.zadania, { dzien: b.dzien, dzis: b.dzis });
        if (zadania === s.zadania) return s;
        return { ...s, zadania, dni: s.dni.includes(b.dzien) ? s.dni : [b.dzien, ...s.dni] };
      })),
      Strumien.naZdarzenie("flota.os", (d) => setSzuk((s) => {
        if (!s.wynik) return s;
        const zadania = osfOdswiez(s.wynik.zadania, d && d.zadania);
        return zadania === s.wynik.zadania ? s : { ...s, wynik: { ...s.wynik, zadania } };
      })),
      Strumien.naZdarzenie("hello", () => { biezacy.current.wczytaj(); biezacy.current.wczytajSzukanie(); }),
    ];
    return () => zdejmij.forEach((f) => f && f());
  }, []);

  // upływ zadań w toku tyka co minutę
  const saAktywne = st.zadania.some(osfAktywny);
  useEffect(() => {
    if (!saAktywne) return undefined;
    const t = setInterval(() => setTeraz(Date.now() / 1000), 60000);
    return () => clearInterval(t);
  }, [saAktywne]);

  const idzDo = useCallback((k) => { setKalOtwarty(false); Trasa.idz({ widok: "os", dzien: k === dzis ? undefined : k }); }, [dzis]);
  const { poprzedni, nastepny } = osfSasiedzi(st.dni, dzien, dzis);
  // ←/→ poprzedni / następny dzień jak w Aktualizacjach, Esc kończy szukanie (nie w polach tekstowych, menu i oknach;
  // pole szukania obsługuje Esc samo)
  const sasiedzi = useRef({});
  sasiedzi.current = { poprzedni, nastepny, idzDo, szukanie, wyczysc };
  useEffect(() => {
    const klawisz = (e) => {
      if (e.defaultPrevented || e.altKey || e.ctrlKey || e.metaKey || e.shiftKey) return;
      if (e.target.closest && e.target.closest("input, textarea, select, [contenteditable], [role=menu], [role=listbox], [role=dialog]")) return;
      const s = sasiedzi.current, cel = e.key === "ArrowLeft" ? s.poprzedni : e.key === "ArrowRight" ? s.nastepny : null;
      if (e.key === "Escape" && s.szukanie) { e.preventDefault(); s.wyczysc(); return; }
      if (cel) { e.preventDefault(); s.idzDo(cel); }
    };
    document.addEventListener("keydown", klawisz);
    return () => document.removeEventListener("keydown", klawisz);
  }, []);

  // chipy: agenci dnia od najczęstszego; przy szukaniu agenci trafień (serwer, od najczęstszego)
  const agenciDnia = useMemo(() => {
    const ile = new Map();
    for (const w of st.zadania) ile.set(w.agent, (ile.get(w.agent) || 0) + 1);
    return [...ile].sort((a, b) => b[1] - a[1] || String(a[0]).localeCompare(String(b[0]))).map(([a]) => a);
  }, [st.zadania]);
  const agenciChipy = szukanie ? Object.keys((szuk.wynik && szuk.wynik.agenci) || {}) : agenciDnia;
  const wyniki = useMemo(() => ((szuk.wynik && szuk.wynik.zadania) || []).map((w) => ({ w, poziom: 0, aktywna: false })), [szuk.wynik]);
  const widoczne = useMemo(() => osfDrzewo(agenci.size ? st.zadania.filter((w) => agenci.has(w.agent)) : st.zadania), [st.zadania, agenci]);
  // dziś pracę w toku pokazuje obraz „teraz”; lista dnia ma wtedy tylko to, co skończone albo czeka w kolejce
  const zObrazem = obraz && dzien === dzis && !szukanie;
  const naGorze = zObrazem ? [] : widoczne.filter((r) => r.aktywna);
  const reszta = (zObrazem ? widoczne.filter((r) => !osfAktywny(r.w)) : widoczne.filter((r) => !r.aktywna));
  // zlecenia widać od razu, a podagenci z pracami w tle i meldunki programów stoją zwinięte pod nimi
  const grupa = (r) => (osfZSesji(r.w) ? "sesje" : Os.automat(r.w.tytul) ? "automaty" : "zlecenia");
  const zlecenia = reszta.filter((r) => grupa(r) === "zlecenia");
  const zwiniete = ["sesje", "automaty"].map((g) => [g, reszta.filter((r) => grupa(r) === g)]).filter(([, l]) => l.length);
  const przelacz = useCallback((id) => setOtwarte((o) => { const n = new Set(o); if (n.has(id)) n.delete(id); else n.add(id); return n; }), []);
  const wybierz = (a) => setAgenci((s) => { const n = new Set(s); if (n.has(a)) n.delete(a); else n.add(a); return n; });

  const nd = nazwaDnia(dzien);
  const wToku = st.zadania.filter((w) => w.stan === "w_toku").length, pytania = st.zadania.filter((w) => w.stan === "pytanie").length;
  const opis = szukanie ? (szuk.wynik ? T("osf.trafienia", { n: szuk.wynik.trafien }) : null)
    : st.zadania.length ? [T("osf.zadania", { n: st.zadania.length }), !zObrazem && wToku > 0 && T("osf.w_toku_n", { n: wToku }),
      pytania > 0 && T("osf.pytania_n", { n: pytania })].filter(Boolean).join(" · ") : null;
  const pl = isPL();
  const wiersze = (rz, sl) => html`<${OsfWiersze} lista=${rz} otwarte=${otwarte} przelacz=${przelacz} teraz=${teraz} slowa=${sl} pl=${pl}/>`;
  return html`<section class="j-rap j-osf" aria-label=${T("osf.tytul")}>
    <${NaglowekWidoku} ikona=${IKONY_WIDOKOW.os} tytul=${T("osf.tytul")} opis=${opis}>
      <div class="j-rap-nawig">
        ${dzien !== dzis && html`<${Przycisk} rodzaj="cichy" maly klasa="j-rap-najnowsze" onClick=${() => idzDo(dzis)}>${T("osf.dzis")}</${Przycisk}>`}
        <${Przycisk} rodzaj="cichy" ikona="back" etykieta=${T("osf.poprzedni")} disabled=${!poprzedni} onClick=${() => idzDo(poprzedni)}/>
        <button type="button" class="j-rap-data" aria-expanded=${String(kalOtwarty)} aria-controls="jarvo-os-floty-bok" onClick=${() => setKalOtwarty(!kalOtwarty)}>
          <b>${nd.glowna}</b>${nd.pod && html`<small>${nd.pod}</small>`}<${Ikona} n="down" r=${14} klasa="j-rap-data-i"/></button>
        <${Przycisk} rodzaj="cichy" ikona="right" etykieta=${T("osf.nastepny")} disabled=${!nastepny} onClick=${() => idzDo(nastepny)}/>
      </div>
    </${NaglowekWidoku}>
    <div class="j-rap-tresc" ref=${lista}><div class="j-rap-uklad">
      <div class="j-osf-lista">
        ${dzien === dzis && !szukanie && html`<${OsfTeraz} zadania=${st.zadania} dziala=${setObraz}/>`}
        <div class="j-osf-szukaj" role="search">
          <label class="j-szukaj"><${Ikona} n="search" r=${16}/>
            <input type="search" enterkeyhint="search" autocomplete="off" spellcheck="false" maxLength="200" value=${fraza}
              placeholder=${T("osf.szukaj")} aria-label=${T("osf.szukaj_etyk")} onInput=${(e) => setFraza(e.currentTarget.value)}
              onKeyDown=${klawiszSzukania}/></label>
          ${fraza && html`<${Przycisk} rodzaj="cichy" ikona="x" etykieta=${T("osf.wyczysc")} onClick=${wyczysc}/>`}
        </div>
        ${(agenciChipy.length > 1 || agenci.size > 0) && html`<div class="j-osf-filtr" role="group" aria-label=${T("osf.agenci")}>
          <${Chip} wybrany=${!agenci.size} onClick=${() => setAgenci(new Set())}>${T("osf.wszyscy")}</${Chip}>
          ${[...agenciChipy, ...[...agenci].filter((a) => !agenciChipy.includes(a))].map((a) => html`<${Chip} key=${a} wybrany=${agenci.has(a)}
            onClick=${() => wybierz(a)}>${osfAgent(a)}</${Chip}>`)}
        </div>`}
        ${szukanie ? html`
          ${szuk.wynik && html`<p class="j-sr" role="status">${opis}</p>`}
          ${wyniki.length > 0 && html`<h2 class="j-osf-sekcja">${T("osf.wyniki")} · ${opis}</h2>
            <ul class=${cx("j-osf-ul", "is-szukanie", szuk.laduje && "is-laduje")}>${wiersze(wyniki, slowa)}</ul>`}
          ${szuk.wynik && szuk.wynik.trafien > wyniki.length && html`<p class="j-osf-wiecej">${T("osf.najnowsze", { n: wyniki.length, m: szuk.wynik.trafien })}</p>`}
          ${szuk.blad && html`<p class="j-pasek-pusto" role="alert">${szuk.blad}
            <button type="button" class="j-link" onClick=${() => wczytajSzukanie()}>${T("ui.ponow")}</button></p>`}
          ${!szuk.blad && !szuk.laduje && szuk.wynik && !wyniki.length && html`<${Pusto} ikona="search" tytul=${T("osf.pusto_szukaj", { q: q.trim() })}/>`}
          ${szuk.laduje && !wyniki.length && html`<p class="j-pasek-pusto"><${Spinner}/></p>`}` : html`
          ${naGorze.length > 0 && html`<h2 class="j-osf-sekcja">${T("osf.teraz")}</h2><ul class="j-osf-ul">${wiersze(naGorze)}</ul>`}
          ${zlecenia.length > 0 && html`<h2 class="j-osf-sekcja">${T(dzien === dzis ? "osf.reszta" : "osf.caly_dzien")}</h2><ul class="j-osf-ul">${wiersze(zlecenia)}</ul>`}
          ${zwiniete.map(([g, l]) => html`<div key=${g}><button type="button" class="j-ost-zwin" aria-expanded=${String(rozwiniete === g)}
              onClick=${() => setRozwiniete(rozwiniete === g ? "" : g)}><${Ikona} n="right" r=${12}/>${T(`osf.dnia_${g}`)} · ${l.length}</button>
            ${rozwiniete === g && html`<ul class="j-osf-ul">${wiersze(l)}</ul>`}</div>`)}
          ${st.blad && html`<p class="j-pasek-pusto" role="alert">${st.blad}
            <button type="button" class="j-link" onClick=${() => wczytaj()}>${T("ui.ponow")}</button></p>`}
          ${!st.blad && !st.laduje && !widoczne.length && html`<${Pusto} ikona=${IKONY_WIDOKOW.os} tytul=${T(agenci.size ? "osf.pusto_filtr" : "osf.pusto")}/>`}
          ${st.laduje && !st.zadania.length && html`<p class="j-pasek-pusto"><${Spinner}/></p>`}`}
      </div>
      <aside class=${cx("j-rap-bok", kalOtwarty && "is-otwarty")} id="jarvo-os-floty-bok">
        <${OsfKalendarz} wybrany=${dzien} dni=${st.dni} dzis=${dzis} idzDo=${idzDo} pl=${pl}/>
      </aside>
    </div></div>
  </section>`;
}

// rdzeń montuje widok przez Zasoby.wez("OsFloty") po wczytaniu pakietu (docs/HQ.md „Pakiety”)
if (typeof Zasoby !== "undefined" && Zasoby.daj) Zasoby.daj({ OsFloty, osfPorzadek, osfDrzewo, osfScal, osfSasiedzi });
