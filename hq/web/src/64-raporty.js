// Aktualizacje (docs/HQ.md „Aktualizacje”), najpierw pod telefon (390 px).
// - Lista (#/aktualizacje, domyślna): sprawy ułożone przez redaktora (redaktor.py i aktualizacje.py), najwyżej 7 na wierzchu:
//   najpierw pytania do właściciela, potem zmiany i wyniki. „Odpowiedz” otwiera wybór albo pole wiadomości.
//   Dotknięcie nazwy agenta otwiera rozmowę, „Szczegóły i historia” pokazują pliki i wpisy, z których
//   karta powstała. Odpowiedź idzie do rozmowy agenta po 5 s, do tego czasu działa „Cofnij”.
// - Brief (#/aktualizacje/<dzień>/brief, 64-brief.js): brief z tego dnia jako ekrany; najnowszy nieprzejrzany czeka
//   przed listą.
// - Historia (#/aktualizacje/historia, #/aktualizacje/<dzień>[/<rodzaj>]): „Brief dnia” i wszystkie wpisy dnia z filtrem
//   agenta; powtórki stoją zwinięte na dole. Kalendarz oznacza dni z briefem; szeroko stoi z boku jak w Osi floty, a od
//   1360 px okna wpisy mają listę po lewej i treść wybranego po prawej. ‹ › i ←/→ skaczą po dniach z wpisami.
// Dane: GET /aktualizacje, /aktualizacje/<id>/wpisy, /aktualizacje/brief/<dzień>, /raporty, /raporty/kalendarz. Pakiet `raporty` (ten plik) ładuje
// się po wejściu w widok albo w tle po starcie; style w bloku „@@pakiet raporty” style.css.

// Teksty widoku w obu językach idą z pakietem (28.11: poza rdzeniem, budżet gzip); w rdzeniu (04-i18n.js) zostaje nazwa
// w pasku („rap.tytul”), licznik kart („rap.do_przejrzenia”) i znacznik rutyny na osi rozmowy („rap.rutyna”)
Object.assign(SLOWNIK.pl, {
  "rap.filtr": "Agent", "rap.wszystkie": "Wszystkie", "rap.nowy": "nowy", "rap.blad": "rutyna się nie udała",
  "rap.odpowiedz": "Odpowiedz", "rap.odpowiedz_tip": "Otwiera rozmowę z: {kto}, z cytatem tego raportu w polu wiadomości",
  "rap.calosc": "Całość", "rap.zwin": "Zwiń",
  "rap.pusto": "Jeszcze nie ma raportów. Pierwszy przyjdzie z najbliższą rutyną.",
  "rap.dzien_pusto": "Tego dnia nikt nic nie napisał.", "rap.dzien_pusto_rodzaj": "Tego dnia ten agent nic nie napisał.",
  "rap.najnowsze": "Najnowsze", "rap.najnowsze_tip": "Ostatni dzień z wpisami",
  "rap.poprzedni": "Poprzedni dzień z wpisami (←)", "rap.nastepny": "Następny dzień z wpisami (→)",
  "rap.kalendarz": "Kalendarz", "rap.poranny": "PORANNY BRIEF", "rap.prace": "{kto}: prace w tle", "rap.kal_blad": "rutyna się nie udała", "rap.kal_wpisy": "wpisy, kolor to agent",
  "rap.w_dniu": { one: "{n} wpis", few: "{n} wpisy", many: "{n} wpisów", other: "{n} wpisu" },
  "rap.cytat": "Odpowiadam na",
  "rap.powtorki": { one: "{n} powtórka", few: "{n} powtórki", many: "{n} powtórek", other: "{n} powtórki" },
  "rap.stan_problem": "Problem", "rap.stan_ok": "OK", "rap.pytania": "Pytania do odpowiedzi",
  "rap.decyzje": { one: "{n} pytanie", few: "{n} pytania", many: "{n} pytań", other: "{n} pytania" },
  "rap.wczesniejsze": { one: "+{n} wcześniejszy", few: "+{n} wcześniejsze", many: "+{n} wcześniejszych", other: "+{n} wcześniejszego" },
  "rap.wczesniejsze_zwin": "Zwiń wcześniejsze",
  "rap.nowe": { one: "{n} nowy wpis", few: "{n} nowe wpisy", many: "{n} nowych wpisów", other: "{n} nowego wpisu" },
  "rap.historia": "Historia", "rap.historia_tip": "Wszystkie wpisy, dzień po dniu", "rap.lista_tip": "Wróć do listy",
  "akt.n_decyzje": { one: "{n} pytanie czeka na Ciebie", few: "{n} pytania czekają na Ciebie", many: "{n} pytań czeka na Ciebie", other: "{n} pytania czeka na Ciebie" },
  "akt.n_zepsute": { one: "{n} rzecz nie działa", few: "{n} rzeczy nie działają", many: "{n} rzeczy nie działa", other: "{n} rzeczy nie działa" },
  "akt.n_gotowe": { one: "{n} dobra wiadomość", few: "{n} dobre wiadomości", many: "{n} dobrych wiadomości", other: "{n} dobrej wiadomości" },
  "akt.n_w_toku": { one: "{n} rzecz się robi", few: "{n} rzeczy się robią", many: "{n} rzeczy się robi", other: "{n} rzeczy się robi" },
  "akt.nic": "Nic nie czeka na Ciebie.", "akt.nic_pod": "Gdy coś będzie wymagało Ciebie, pojawi się tutaj.",
  "akt.przejrzane": { one: "Dziś {n} wpis od agentów", few: "Dziś {n} wpisy od agentów", many: "Dziś {n} wpisów od agentów", other: "Dziś {n} wpisu od agentów" },
  "akt.w_tym": "w tym {n}", "akt.ulozone": "Sprawdzone {kiedy}",
  "akt.w_toku": "Robi się", "akt.zlecone": "Agenci rozstrzygają sami", "akt.zlecone_pod": "O to agenci chcieli Cię zapytać. Twoje zasady już na to odpowiadają, więc nic nie musisz robić.", "akt.zlecone_pod_otwarte": "O to agenci chcieli Cię zapytać, a Twoje zasady już na to odpowiadają. Przy niedokończonych stoi, co wyszło i do kiedy.", "akt.decyzja": "Czeka na Ciebie", "akt.zepsute": "Nie działa", "akt.gotowe": "Dobre wiadomości", "akt.wiedz": "Warto wiedzieć",
  "akt.tak": "Tak", "akt.zrobione": "Zrobione", "akt.gdzie": "Zrób to na {gdzie}", "akt.wyslane": "Wysłane do: {kto}", "akt.nie": "Nie", "akt.napisz": "Napisz", "akt.podaj": "Podaj", "akt.podaj_razem": "Potrzebne od Ciebie, w jednej wiadomości:", "akt.radzi": "radzi {kto}", "akt.wyslij": "Wyślij", "akt.anuluj": "Anuluj",
  "akt.pole": "Twoja odpowiedź", "akt.wysylam": "Wyślę za chwilę do: {kto}", "akt.cofnij": "Cofnij",
  "akt.za_dluga": "Skróć odpowiedź do 4000 znaków. Tekst zostaje w polu.",
  "akt.pelna_kolejka": "Nie wysłano. Dokończ poprzednie wysyłki i spróbuj ponownie.",
  "akt.po_tak": "Po „Tak”: {co}", "akt.po_podaniu": "Gdy podasz: {co}", "akt.po_zrobieniu": "Gdy zrobisz: {co}", "akt.pr_czeka": "{kto} zaraz zacznie", "akt.pr_pracuje": "{kto} już to robi, od {g}",
  "akt.pr_gotowe": "{kto} skończył {g}", "akt.pr_blad": "{kto} przerwał pracę. Zajrzyj do rozmowy.", "akt.odpowiedzial": "Twoja odpowiedź: {odp}",
  "akt.pozniej": "Później",
  "akt.otworz": "Otwórz", "akt.mam": "Przeczytane", "akt.napraw": "Napraw to", "akt.napraw_tekst": "Napraw to i napisz mi, gdy będzie działać.",
  "akt.odloz": "Odłóż", "akt.jutro": "Do jutra rano", "akt.tydzien": "Na tydzień", "akt.zmiana": "Aż będzie coś nowego",
  "akt.wycisz": "Nie pokazuj takich spraw", "akt.wyciszone": "Takich spraw już tu nie pokażę", "akt.odlozone_do": "Odłożone do {kiedy}", "akt.odlozone_zmiana": "Odłożone, aż będzie coś nowego", "akt.zalatwione_ok": "Przeczytane",
  "akt.przywroc": "Wróć na listę", "akt.zrodla": "Szczegóły i historia", "akt.zrodla_zwin": "Zwiń", "akt.rozmowa": "Otwórz rozmowę", "akt.rozmowa_tip": "Otwórz rozmowę: {kto}",
  "akt.do": "do {kiedy}", "akt.nowa": "Nieprzeczytane", "akt.zespol": "Po stronie zespołu. Nic nie musisz robić.",
  "akt.dzis": "dziś {g}", "akt.jutro_g": "jutra {g}", "akt.dzis_do": "dziś {g}", "akt.wczoraj": "wczoraj {g}",
  "akt.dawno": "Starsze", "akt.odlozone": "Odłożone", "akt.zalatwione": "Załatwione",
  "akt.cytat": "Aktualizacje",
  "akt.cytat_naglowek": "cytat z wcześniejszej rozmowy:",
});
Object.assign(SLOWNIK.en, {
  "rap.filtr": "Agent", "rap.wszystkie": "All", "rap.nowy": "new", "rap.blad": "routine failed",
  "rap.odpowiedz": "Reply", "rap.odpowiedz_tip": "Opens the conversation with {kto}, with this report quoted in the message box",
  "rap.calosc": "Full report", "rap.zwin": "Collapse",
  "rap.pusto": "No reports yet. The first one arrives with the next routine.",
  "rap.dzien_pusto": "No posts on this day.", "rap.dzien_pusto_rodzaj": "No posts from this agent on this day.",
  "rap.najnowsze": "Latest", "rap.najnowsze_tip": "Last day with posts",
  "rap.poprzedni": "Previous day with posts (←)", "rap.nastepny": "Next day with posts (→)",
  "rap.kalendarz": "Calendar", "rap.poranny": "MORNING BRIEF", "rap.prace": "{kto}: background work", "rap.kal_blad": "a routine failed", "rap.kal_wpisy": "posts, colour means the agent",
  "rap.w_dniu": { one: "{n} post", other: "{n} posts" },
  "rap.cytat": "Replying to",
  "rap.powtorki": { one: "{n} repeat", other: "{n} repeats" },
  "rap.stan_problem": "Problem", "rap.stan_ok": "OK", "rap.pytania": "Questions to answer",
  "rap.decyzje": { one: "{n} question", other: "{n} questions" },
  "rap.wczesniejsze": { one: "+{n} earlier", other: "+{n} earlier" },
  "rap.wczesniejsze_zwin": "Hide earlier",
  "rap.nowe": { one: "{n} new post", other: "{n} new posts" },
  "rap.historia": "History", "rap.historia_tip": "All posts, day by day", "rap.lista_tip": "Back to the list",
  "akt.n_decyzje": { one: "{n} question is waiting for you", other: "{n} questions are waiting for you" },
  "akt.n_zepsute": { one: "{n} thing is broken", other: "{n} things are broken" },
  "akt.n_gotowe": { one: "{n} piece of good news", other: "{n} pieces of good news" },
  "akt.n_w_toku": { one: "{n} thing in progress", other: "{n} things in progress" },
  "akt.nic": "Nothing is waiting for you.", "akt.nic_pod": "When something needs you, it will show up here.",
  "akt.przejrzane": { one: "{n} post from your agents today", other: "{n} posts from your agents today" },
  "akt.w_tym": "including {n}", "akt.ulozone": "Checked {kiedy}",
  "akt.w_toku": "In progress", "akt.zlecone": "Agents decide these themselves", "akt.zlecone_pod": "Agents wanted to ask you this. Your rules already answer it, so there is nothing for you to do.", "akt.zlecone_pod_otwarte": "Agents wanted to ask you this and your rules already answer it. Unfinished ones say what came of them and the deadline.", "akt.decyzja": "Waiting for you", "akt.zepsute": "Not working", "akt.gotowe": "Good news", "akt.wiedz": "Good to know",
  "akt.tak": "Yes", "akt.zrobione": "Done", "akt.gdzie": "Do it at {gdzie}", "akt.wyslane": "Sent to: {kto}", "akt.nie": "No", "akt.napisz": "Write", "akt.podaj": "Tell them", "akt.podaj_razem": "Needed from you, in one message:", "akt.radzi": "{kto} suggests", "akt.wyslij": "Send", "akt.anuluj": "Cancel",
  "akt.pole": "Your answer", "akt.wysylam": "Sending shortly to: {kto}", "akt.cofnij": "Undo",
  "akt.za_dluga": "Shorten your answer to 4000 characters. Your text stays in the field.",
  "akt.pelna_kolejka": "Not sent. Wait for the previous replies to finish sending and try again.",
  "akt.po_tak": "After “Yes”: {co}", "akt.po_podaniu": "Once you answer: {co}", "akt.po_zrobieniu": "Once done: {co}", "akt.pr_czeka": "{kto} is about to start", "akt.pr_pracuje": "{kto} is on it since {g}",
  "akt.pr_gotowe": "{kto} finished {g}", "akt.pr_blad": "{kto} stopped. Check the conversation.", "akt.odpowiedzial": "Your answer: {odp}",
  "akt.pozniej": "Later",
  "akt.otworz": "Open", "akt.mam": "Got it", "akt.napraw": "Fix it", "akt.napraw_tekst": "Fix this and write to me when it works.",
  "akt.odloz": "Later", "akt.jutro": "Tomorrow morning", "akt.tydzien": "In a week", "akt.zmiana": "Until there is news",
  "akt.wycisz": "Don't show things like this", "akt.wyciszone": "I won't show things like this again", "akt.odlozone_do": "Saved for {kiedy}", "akt.odlozone_zmiana": "Saved until there is news", "akt.zalatwione_ok": "Read",
  "akt.przywroc": "Back to the list", "akt.zrodla": "Details and history", "akt.zrodla_zwin": "Hide", "akt.rozmowa": "Open conversation", "akt.rozmowa_tip": "Open conversation: {kto}",
  "akt.do": "by {kiedy}", "akt.nowa": "Unread", "akt.zespol": "This is for the team. No action needed from you.",
  "akt.dzis": "today {g}", "akt.jutro_g": "tomorrow {g}", "akt.dzis_do": "today {g}", "akt.wczoraj": "yesterday {g}",
  "akt.dawno": "Older", "akt.odlozone": "For later", "akt.zalatwione": "Done",
  "akt.cytat": "Updates",
  "akt.cytat_naglowek": "quote from an earlier conversation:",
});

const DZIEN_MAKS = 100;                 // raportów jednego dnia na jedną odpowiedź (rutyny dają kilka dziennie)
// poranny brief to główny raport dnia: pierwszy na liście dnia (po decyzjach i problemach) i w filtrach
const RODZAJ_GLOWNY = "jarvo-daily-brief";
const PUNKTY_KARTY_MAKS = 3;
const briefNajpierw = (lista, klucz) => lista.slice().sort((a, b) => (klucz(b) === RODZAJ_GLOWNY) - (klucz(a) === RODZAJ_GLOWNY));
// krótka nazwa karty i rutyny: agent wersalikami (HACKER, STEVEJOBS, WORKOUT…), u Jarva „PORANNY BRIEF” dla briefu
function nazwaRaportu(profil, rodzaj) {
  if (rodzaj === RODZAJ_GLOWNY) return T("rap.poranny");
  const p = String(profil || "").trim().replace(/^jarvo-/, "");
  return (p || String(rodzaj || "JARVO")).toUpperCase();
}
// krótkie imię rozmówcy: po angielsku nazwa bywa z opisem („steveJOBS: remote work for the owner”)
const imieRozmowcy = (r) => nazwaRozmowcy(r).split(":")[0].trim();
// nazwa agenta wersalikami w Historii, w języku widoku; `techniczny`: końce prac pomocników sesji omp
const etykietaAgenta = (profil, rodzaj, techniczny) => (rodzaj === RODZAJ_GLOWNY || profil === RODZAJ_GLOWNY ? T("rap.poranny") : techniczny ? T("rap.prace", { kto: imieAgenta(profil) }).toUpperCase() : imieAgenta(profil || rodzaj).toUpperCase());
const kluczGrupy = (r) => (r.rodzaj === RODZAJ_GLOWNY ? RODZAJ_GLOWNY : r.profil || r.rodzaj);
// punkt streszczenia skrócony wielokropkiem: jego pełne zdanie jest w treści
const uciete = (r) => (r.punkty || []).some((p) => /…$/.test(p.wartosc));
const maCalosc = (r) => Boolean(String(r.szczegoly ?? r.tekst ?? "").trim());

// ------------------------------------------------------------------------------------------------- daty (czyste)
const dwa = (n) => String(n).padStart(2, "0");
// dzień kalendarzowy w strefie przeglądarki: "RRRR-MM-DD"
function kluczDnia(ts) {
  const d = new Date(ts * 1000);
  return `${d.getFullYear()}-${dwa(d.getMonth() + 1)}-${dwa(d.getDate())}`;
}
// granice dnia w sekundach: {od: północ, przed: następna północ} (zmiana czasu: Date liczy sam)
function granicyDnia(klucz) {
  const [r, m, d] = klucz.split("-").map(Number);
  return { od: new Date(r, m - 1, d).getTime() / 1000, przed: new Date(r, m - 1, d + 1).getTime() / 1000 };
}
// siatka miesiąca od poniedziałku: pełne tygodnie, dni sąsiednich miesięcy z wMiesiacu = false
function siatkaMiesiaca(rok, miesiac) {
  const pierwszy = new Date(rok, miesiac, 1);
  const przesuniecie = (pierwszy.getDay() + 6) % 7;
  const dniWMiesiacu = new Date(rok, miesiac + 1, 0).getDate();
  const tygodnie = Math.ceil((przesuniecie + dniWMiesiacu) / 7);
  const komorki = [];
  for (let i = 0; i < tygodnie * 7; i++) {
    const d = new Date(rok, miesiac, 1 - przesuniecie + i);
    komorki.push({ klucz: `${d.getFullYear()}-${dwa(d.getMonth() + 1)}-${dwa(d.getDate())}`, dzien: d.getDate(), wMiesiacu: d.getMonth() === miesiac });
  }
  return komorki;
}
// wpisy kalendarza [{ts, rodzaj, nowy, blad}] → {klucz dnia: {liczba, nowe, blad, rodzaje: [rodzaj…] bez powtórzeń}}
function dniKalendarza(wpisy, rodzaj, przeczytaneDo = 0) {
  const dni = {};
  for (const w of wpisy || []) {
    if (rodzaj ? w.rodzaj !== rodzaj : w.techniczny) continue;
    const k = kluczDnia(w.ts);
    const d = dni[k] || (dni[k] = { liczba: 0, nowe: 0, blad: false, rodzaje: [] });
    d.liczba += 1;
    if (w.nowy && w.ts > przeczytaneDo) d.nowe += 1;
    if (w.blad) d.blad = true;
    if (!d.rodzaje.includes(w.rodzaj)) d.rodzaje.push(w.rodzaj);
  }
  return dni;
}
// kolory rodzajów (--j-barwa-N) w stałej kolejności wyraźnie różnych barw: rodzaje po id alfabetycznie, więc ten sam
// rodzaj ma ten sam kolor w kalendarzu, filtrze i raporcie, a kilka rodzajów nigdy nie dostaje dwóch zieleni
const BARWY_RODZAJOW = [5, 1, 3, 7, 2, 4, 6, 8, 9];
function koloryRodzajow(rodzaje) {
  const mapa = {};
  [...new Set(rodzaje || [])].sort().forEach((r, i) => { mapa[r] = `var(--j-barwa-${BARWY_RODZAJOW[i % BARWY_RODZAJOW.length]})`; });
  return mapa;
}
const DNI_TYGODNIA = { pl: ["pn", "wt", "śr", "cz", "pt", "so", "nd"], en: ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"] };
// tekst do pola wiadomości po „Odpowiedz”: rodzaj, numer briefu (po nim rutyna rozpoznaje odpowiedź) i czas, bez
// treści raportu (24.11 właściciel: „bez tego dzień dobry, stan floty, nieestetyczne”)
function cytatRaportu(r, teraz = Date.now() / 1000) {
  const nazwa = r.profil || r.rodzaj ? nazwaRaportu(r.profil, r.rodzaj) : r.nazwa;
  const numer = (String(r.tekst || "").match(/\b[BT]-\d{4}-(?:\d{2}-\d{2}|W\d{2})\b/) || [])[0];
  const kiedy = kluczDnia(r.ts) === kluczDnia(teraz) ? Czas.godzina(r.ts) : `${Czas.data(r.ts)}, ${Czas.godzina(r.ts)}`;
  return `> ${T("rap.cytat")} „${nazwa}”${numer ? ` ${numer}` : ""} (${kiedy})\n\n`;
}

// nagłówek dnia: Dziś / Wczoraj, dalej dzień tygodnia z datą (rok tylko poza bieżącym). Wynik zapamiętany na język,
// dzień i dzisiejszą datę, formaty Intl raz na opcje: kalendarz woła to dwa razy na komórkę przy każdym renderze, a
// toLocaleDateString buduje formatter od nowa (28.11 profil osi floty na telefonie: 95 ms na zdarzenie `flota.os`)
const DNI_NAZWY = new Map(), DNI_FORMATY = new Map();
const formatDnia = (loc, o) => {
  const k = `${loc}|${JSON.stringify(o)}`;
  let f = DNI_FORMATY.get(k);
  if (!f) DNI_FORMATY.set(k, (f = new Intl.DateTimeFormat(loc, o)));
  return f;
};
function nazwaDnia(klucz, teraz = Date.now() / 1000) {
  const loc = isPL() ? "pl-PL" : "en-GB", pamiec = `${loc}|${klucz}|${kluczDnia(teraz)}`;
  const byla = DNI_NAZWY.get(pamiec);
  if (byla) return byla;
  const { od } = granicyDnia(klucz);
  const g = Czas.grupa(od + 3600, teraz);
  const d = new Date(od * 1000);
  const rok = d.getFullYear() !== new Date(teraz * 1000).getFullYear() ? { year: "numeric" } : {};
  const duza = (s) => s.charAt(0).toUpperCase() + s.slice(1);
  // inny dzień też w dwóch liniach jak „Dziś”: dzień tygodnia nad datą (jedna wysokość i szerokość w nawigacji)
  const wynik = g === "dzis" || g === "wczoraj"
    ? { glowna: T(`grupa.${g}`), pod: formatDnia(loc, { weekday: "long", day: "numeric", month: "long", ...rok }).format(d) }
    : { glowna: duza(formatDnia(loc, { weekday: "long" }).format(d)), pod: formatDnia(loc, { day: "numeric", month: "long", ...rok }).format(d) };
  if (DNI_NAZWY.size > 500) DNI_NAZWY.clear();
  DNI_NAZWY.set(pamiec, wynik);
  return wynik;
}

// Układ raportu w motywie TARS (tylko wygląd, treść ta sama): linia „Etykieta: treść” (krótka etykieta na początku
// linii, np. „Gotowe od wczoraj:”, „W toku:”) staje się osobnym akapitem z etykietą pogrubioną (style robią z niej
// kolumnę sekcji), sama etykieta („Czeka na Ciebie (5 decyzji):”) małym nagłówkiem nad listą, a w punktach listy
// numerowanej (decyzje) pytanie do pierwszego „?” (albo „:”) jest pogrubione i „Rekomenduję …” wyróżnione. Bloki kodu
// i punkty z własnym pogrubieniem zostają bez zmian.
const ETYKIETA_RAPORTU = /^([A-ZĄĆĘŁŃÓŚŹŻ][^:*`#>|\n·]{1,44}):(?:\s+(.*))?$/u;
const PUNKT_DECYZJI = /^(\s*\d+[.)]\s+)(.+)$/;
function ukladRaportu(tekst) {
  let kod = false;
  const wyj = [];
  for (const linia of String(tekst || "").split("\n")) {
    if (/^\s*(```|~~~)/.test(linia)) kod = !kod;
    // „**Etykieta (44)**: treść”: pogrubiona etykieta z dwukropkiem za pogrubieniem; dwukropek nie trafia do treści
    const b = !kod && /^\*\*([^*\n:]{1,60}?)\*\*:(?:\s+(.*))?$/.exec(linia);
    const e = b ? [linia, b[1], b[2]] : !kod && ETYKIETA_RAPORTU.exec(linia);
    const p = !kod && !e && PUNKT_DECYZJI.exec(linia);
    if (e && e[1].trim().split(/\s+/).length <= 5) {
      wyj.push("", e[2] ? `**${e[1].trim()}:** ${e[2]}` : `#### ${e[1].trim()}:`, "");
    } else if (p && !p[2].includes("**")) {
      const t = p[2], q = t.search(/\?(\s|$)/), i = q > 0 ? q : t.search(/:(\s|$)/);
      const pytanie = i > 0 && i < 220 ? `**${t.slice(0, i + 1)}**${t.slice(i + 1)}` : t;
      wyj.push(p[1] + pytanie.replace(/(Rekomenduj[eę][^.,;:)]*)/u, "*$1*"));
    } else wyj.push(linia);
  }
  return wyj.join("\n").replace(/\n{3,}/g, "\n\n").trim();
}

// ------------------------------------------------------------------------------------------------- odpowiedź
// „Odpowiedz”: cytat raportu na początek szkicu rozmowy (bez dubla przy drugim kliknięciu), potem rozmowa z kursorem
function odpowiedzNaRaport(r, rozmowca) {
  const k = rozmowca.watek_id || "nowa";
  const cytat = cytatRaportu(r);
  sklep.ustaw((s) => {
    const byl = s.szkice[k] || {};
    const tekst = String(byl.tekst || "");
    if (tekst.startsWith(cytat)) return s;
    return { ...s, szkice: { ...s.szkice, [k]: { tekst: cytat + tekst, pliki: byl.pliki || [], ts: Date.now() / 1000 } } };
  });
  Fokus.odloz("kompozytor");
  Trasa.idz({ widok: "rozmowca", rozmowca: rozmowca.klucz });
}

// ------------------------------------------------------------------------------------------------- dzień (czyste)
// stan raportu ze streszczenia zaplecza (raporty.py): decyzja, problem, ok, info; bez streszczenia z flagi błędu
const stanRaportu = (r) => r.stan || (r.blad ? "problem" : "info");
const WAGA_STANU = { decyzja: 0, problem: 1 };
// Kolor i filtr są po agencie, historia po zadaniu. W „karta/id/czas” i „profil/rutyna/czas” zmienia się czas.
// Każda praca „praca/klucz” jest osobna. W grupie [{rodzaj, r: najnowszy, starsze: [...]}]: decyzja i problem
// na górze dnia, potem poranny brief, potem od najnowszego; stan grupy to stan najnowszego raportu
function grupyDnia(raporty) {
  const mapa = new Map();
  for (const r of (raporty || []).slice().sort((a, b) => b.ts - a.ts)) {
    const k = r.rodzaj === "praca" ? r.id : r.rodzaj === "karta" ? r.id.slice(0, r.id.lastIndexOf("/")) : `${r.profil}/${r.rodzaj}`;
    const g = mapa.get(k);
    if (g) g.starsze.push(r);
    else mapa.set(k, { temat: k, rodzaj: kluczGrupy(r), r, starsze: [] });
  }
  const waga = (g) => WAGA_STANU[stanRaportu(g.r)] ?? 2;
  return [...mapa.values()].sort((a, b) => waga(a) - waga(b)
    || (b.rodzaj === RODZAJ_GLOWNY) - (a.rodzaj === RODZAJ_GLOWNY) || b.r.ts - a.r.ts);
}
// wartość punktu z wyróżnionymi liczbami: [{t, liczba}]
function czesciLiczb(tekst) {
  const s = String(tekst ?? ""), out = [];
  let i = 0;
  // cyfry w środku słowa („Qwen4”, „w314-c2”) to nie liczby
  for (const m of s.matchAll(/(?<![\p{L}\p{N}_-])[+-]?\d+(?:[.,:/]\d+)*%?(?![\p{L}\p{N}_-])/gu)) {
    if (m.index > i) out.push({ t: s.slice(i, m.index), liczba: false });
    out.push({ t: m[0], liczba: true });
    i = m.index + m[0].length;
  }
  if (i < s.length) out.push({ t: s.slice(i), liczba: false });
  return out;
}

// ------------------------------------------------------------------------------------------------- raport
function ZnakStanuRaportu({ r }) {
  const s = stanRaportu(r);
  if (s === "decyzja") return html`<span class="j-rap-stan is-decyzja">${T("rap.decyzje", { n: Math.max(1, r.decyzje || 0) })}</span>`;
  if (s === "problem") return html`<span class="j-rap-stan is-problem" title=${T("rap.blad")}><${Ikona} n="alert" r=${14}/>${T("rap.stan_problem")}</span>`;
  if (s === "ok") return html`<span class="j-rap-stan is-ok"><${Ikona} n="check" r=${14}/>${T("rap.stan_ok")}</span>`;
  return null;
}

const NaglowekRaportu = ({ r, id }) => html`<header class="j-rap-r-g">
  <h3 id=${id}>${r.profil || r.rodzaj ? etykietaAgenta(r.profil, r.rodzaj) : r.nazwa}</h3>
  <time datetime=${new Date(r.ts * 1000).toISOString()} title=${`${Czas.data(r.ts)}, ${Czas.godzina(r.ts)}`}>${Czas.godzina(r.ts)}</time>
  ${r.nowy && html`<span class="j-rap-nowy">${T("rap.nowy")}</span>`}
  <${ZnakStanuRaportu} r=${r}/>
</header>`;

// punkty streszczenia (najwyżej 3): etykieta małym tekstem, wartość mocno, liczby wyróżnione
function Punkty({ punkty }) {
  const lista = (punkty || []).slice(0, PUNKTY_KARTY_MAKS);
  if (!lista.length) return null;
  return html`<dl class="j-rap-punkty">${lista.map((p, i) => html`<div key=${i}><dt>${p.etykieta}</dt>
    <dd>${czesciLiczb(p.wartosc).map((c, j) => (c.liczba ? html`<b key=${j}>${c.t}</b>` : c.t))}</dd></div>`)}</dl>`;
}

// pytania raportu, który czeka na decyzję: widoczne bez rozwijania (styl decyzji z pełnej treści)
const Pytania = ({ r }) => (r.losy ? html`
    ${r.czeka.length > 0 && html`<section class="j-rap-r-t j-rap-pytania" aria-label=${T("rap.pytania")}><${TrescMd} klasa="j-msg-t" tekst=${ukladRaportu(r.czeka.map(({ p }, i) => `${i + 1}. ${p.calosc}`).join("\n"))}/></section>`}
    ${r.losy.length > r.czeka.length && html`<ul class="j-rap-losy">${r.losy.filter((y) => !r.czeka.includes(y)).map(({ p, x }, i) => html`<li key=${i}><span>${jezykAkt(p.tresc)}</span>
      <b class=${ZAMKNIETE.includes(x.los) ? "is-ok" : ""}><${Ikona} n=${ikonaLosu(x)} r=${14}/>${zdanieLosu(p, x, r.profil)}</b></li>`)}</ul>`}`
  : stanRaportu(r) === "decyzja" && (r.pytania || []).length
  ? html`<section class="j-rap-r-t j-rap-pytania" aria-label=${T("rap.pytania")}>
      <${TrescMd} klasa="j-msg-t" tekst=${ukladRaportu(r.pytania.map((p, i) => `${i + 1}. ${p}`).join("\n"))}/></section>`
  : null);

// wpis z uciętym punktem czyta się w całości jak w briefie, a każdy inny ma układ i nagłówki agenta
const TrescRaportu = ({ r }) => html`<div class="j-rap-r-t"><${TrescMd} tekst=${ukladRaportu(uciete(r) ? doCzytania(r.szczegoly ?? r.tekst) : r.szczegoly ?? r.tekst)} klasa="j-msg-t"/></div>`;

function useKopiuj(tekst) {
  const [ok, setOk] = useState(false);
  const kopiuj = async () => {
    try { await copyText(tekst); setOk(true); setTimeout(() => setOk(false), 1500); } catch (e) { Komunikaty.pokaz(e.message || String(e), { rodzaj: "blad" }); }
  };
  return html`<${Przycisk} rodzaj="cichy" ikona=${ok ? "check" : "copy"} etykieta=${T(ok ? "md.skopiowano" : "msg.kopiuj")} klasa="j-rap-kopiuj" onClick=${kopiuj}/>`;
}

// na raport, którego pytania są już zamknięte, nie ma czego odpowiadać
const PrzyciskOdpowiedz = ({ r, rozmowca }) => rozmowca && !r.zamkniete && html`<${Przycisk} rodzaj=${stanRaportu(r) === "decyzja" ? "glowny" : "zwykly"} ikona="turn" data-odpowiedz=""
  etykieta=${T("rap.odpowiedz_tip", { kto: imieRozmowcy(rozmowca) })} onClick=${() => odpowiedzNaRaport(r, rozmowca)}>${T("rap.odpowiedz")}</${Przycisk}>`;

// Raport zwinięty (sedno, punkty, pytania przy decyzji); „Całość” rozwija treść w miejscu, a szeroko wybiera raport do
// prawej kolumny. Starsze raporty tej rutyny z dnia pod „+N wcześniejszych”. React.memo: przełączenie kalendarza czy
// odświeżenie dnia nie składa od nowa każdego raportu (testy node mają React bez memo).
const Raport = (React.memo || ((f) => f))(function RaportW({ r, rozmowca, kolor, szeroki, wybranyId, onWybierz, starsze }) {
  const [caly, setCaly] = useState(false);
  const [wczesniejsze, setWczesniejsze] = useState(false);
  const kopiuj = useKopiuj(r.tekst);
  const id = `j-rap-r-${r.id}`, wybrany = szeroki && wybranyId === r.id, rozwiniety = caly && !szeroki, calosc = maCalosc(r);
  const wybierz = (e) => { if (szeroki && !e.target.closest("button, a")) onWybierz(r.id); };
  return html`<article class=${cx("j-rap-r", `is-${stanRaportu(r)}`, r.nowy && "is-nowy", rozwiniety && "is-caly", wybrany && "is-wybrany")}
      data-raport=${r.id} style=${{ "--j-rap-kolor": kolor }} aria-labelledby=${id} aria-current=${wybrany ? "true" : undefined} onClick=${szeroki ? wybierz : undefined}>
    <${NaglowekRaportu} r=${r} id=${id}/>
    <p class="j-rap-sedno">${r.sedno || nazwaRaportu(r.profil, r.rodzaj)}</p>
    <${Punkty} punkty=${r.punkty}/>
    ${!szeroki && html`<${Pytania} r=${r}/>`}
    ${rozwiniety && calosc && html`<${TrescRaportu} r=${r}/>`}
    <footer class="j-rap-r-s">
      ${(szeroki || calosc) && html`<${Przycisk} rodzaj="cichy" klasa="j-rap-calosc" aria-expanded=${szeroki ? undefined : String(caly)}
        aria-pressed=${szeroki ? String(wybrany) : undefined} onClick=${() => (szeroki ? onWybierz(r.id) : setCaly(!caly))}>
        ${T(rozwiniety ? "rap.zwin" : "rap.calosc")}<${Ikona} n=${szeroki ? "right" : "down"} r=${16} klasa="j-rap-calosc-i"/></${Przycisk}>`}
      ${!szeroki && html`<${PrzyciskOdpowiedz} r=${r} rozmowca=${rozmowca}/>`}
      ${!szeroki && kopiuj}
    </footer>
    ${starsze && starsze.length > 0 && html`<div class="j-rap-starsze">
      <${Przycisk} rodzaj="cichy" klasa="j-rap-starsze-b" aria-expanded=${String(wczesniejsze)} onClick=${() => setWczesniejsze(!wczesniejsze)}>
        ${wczesniejsze ? T("rap.wczesniejsze_zwin") : T("rap.wczesniejsze", { n: starsze.length })}</${Przycisk}>
      ${wczesniejsze && starsze.map((s) => html`<${Raport} key=${s.id} r=${s} rozmowca=${rozmowca} kolor=${kolor} szeroki=${szeroki}
        wybranyId=${wybranyId} onWybierz=${onWybierz}/>`)}
    </div>`}
  </article>`;
});

// szeroko: pełna treść wybranego raportu w prawej kolumnie
function RaportPelny({ r, rozmowca, kolor }) {
  const kopiuj = useKopiuj(r.tekst);
  return html`<article class=${cx("j-rap-pelny", `is-${stanRaportu(r)}`)} style=${{ "--j-rap-kolor": kolor }} aria-labelledby="rap-pelny-tytul" aria-live="polite">
    <${NaglowekRaportu} r=${r} id="rap-pelny-tytul"/><${Oryginal} tekst=${r.tekst}/>
    <p class="j-rap-sedno">${r.sedno || nazwaRaportu(r.profil, r.rodzaj)}</p>
    ${!(uciete(r) && maCalosc(r)) && html`<${Punkty} punkty=${r.punkty}/>`}
    <${Pytania} r=${r}/>
    <footer class="j-rap-r-s"><${PrzyciskOdpowiedz} r=${r} rozmowca=${rozmowca}/>${kopiuj}</footer>
    ${maCalosc(r) && html`<${TrescRaportu} r=${r}/>`}
  </article>`;
}

// „Listopad 2026”: nagłówek kalendarza miesiąca (Aktualizacje i Oś floty)
const tytulMiesiaca = (rok, miesiac) => formatDnia(isPL() ? "pl-PL" : "en-GB", { month: "long", year: "numeric" })
  .format(new Date(rok, miesiac, 1)).replace(/^./, (z) => z.toUpperCase());

// ------------------------------------------------------------------------------------------------- kalendarz
// dzień z briefem: „tak” przejrzany (znak ✓), „nie” czeka (pełny kwadrat), „arch” sprzed zapisywania briefów (pusty kwadrat)
const ZnakBriefu = ({ stan }) => html`<i class=${`j-kal-brief is-${stan}`} aria-hidden="true">${stan === "tak" && html`<${Ikona} n="check" r=${12}/>`}</i>`;
// Bez własnych strzałek miesiąca (19.11 właściciel: „dwa sety strzałek, po co miesiące”): miesiąc kalendarza idzie
// za wybranym dniem, a dni zmieniają ‹ › w nagłówku i ←/→; jedyne strzałki w widoku to te dzienne.
function Kalendarz({ miesiac, wybrany, dni, briefy, idzDo, dzis, kolory }) {
  const komorki = useMemo(() => siatkaMiesiaca(miesiac.r, miesiac.m), [miesiac.r, miesiac.m]);
  const tytul = tytulMiesiaca(miesiac.r, miesiac.m);
  const naglowki = DNI_TYGODNIA[isPL() ? "pl" : "en"];
  return html`<div class="j-kal" role="group" aria-label=${T("rap.kalendarz")}>
    <div class="j-kal-g"><b class="j-kal-t" aria-live="polite">${tytul}</b></div>
    <div class="j-kal-siatka">
      ${naglowki.map((n) => html`<span key=${n} class="j-kal-dt" aria-hidden="true">${n}</span>`)}
      ${komorki.map((c) => {
        const d = dni[c.klucz];
        const przyszly = c.klucz > dzis, brief = briefy && briefy[c.klucz];
        const nazwa = nazwaDnia(c.klucz);
        let opis = nazwa.pod || nazwa.glowna;
        if (d) {
          opis += `: ${T("rap.w_dniu", { n: d.liczba })}`;
          if (d.nowe) opis += `, ${T("rap.nowe", { n: d.nowe })}`;
          if (d.blad) opis += `, ${T("rap.kal_blad")}`;
        }
        if (brief) opis += `, ${T(`brief.kal_${brief}`)}`;
        return html`<button type="button" key=${c.klucz} data-dzien=${c.klucz} disabled=${przyszly}
          class=${cx("j-kal-d", !c.wMiesiacu && "is-obok", c.klucz === wybrany && "is-wybrany", c.klucz === dzis && "is-dzis",
            d && "is-ma", d && d.nowe > 0 && "is-nowe", d && d.blad && "is-blad")}
          aria-pressed=${String(c.klucz === wybrany)} aria-current=${c.klucz === dzis ? "date" : undefined} aria-label=${opis}
          onClick=${() => idzDo(c.klucz)}>
          ${brief && html`<${ZnakBriefu} stan=${brief}/>`}
          <span>${c.dzien}</span>
          <i class="j-kal-kropki" aria-hidden="true">${d && d.rodzaje.slice(0, 3).map((x) => html`<b key=${x} style=${{ background: kolory[x] }}></b>`)}</i>
        </button>`;
      })}
    </div>
    <p class="j-kal-opis">${briefy && ["nie", "tak", "arch"].map((x) => html`<${ZnakBriefu} key=${x} stan=${x}/><span key=${`${x}-t`}>${T(`brief.kal_${x}`)}</span>`)}
      <i class="j-kal-brief is-blad" aria-hidden="true"></i><span>${T("rap.kal_blad")}</span><i class="j-kal-kropki" aria-hidden="true"><b></b><b></b></i><span>${T("rap.kal_wpisy")}</span></p>
  </div>`;
}

// filtr agenta (Chip w jednym rzędzie przewijanym w bok): zostaje na wybranym dniu, gdy ten dzień ma raport agenta;
// inaczej idzie na ostatni dzień tego agenta. Wybrany filtr wjeżdża w widok rzędu.
function Rodzaje({ rodzaje, rodzaj, dzien, wpisy, kolory }) {
  const ul = useRef(null);
  useEffect(() => {
    const el = ul.current && ul.current.querySelector('[aria-pressed="true"]');
    if (el && el.parentElement.offsetLeft) ul.current.scrollLeft = Math.max(0, el.parentElement.offsetLeft - 16);
  }, [rodzaj]);
  const pozycja = (wartosc, nazwa, techniczny) => {
    const tu = (rodzaj || null) === wartosc;
    const wybierz = () => {
      // Szukamy też wpisów ukrytych w bieżącym filtrze, w tym prac w tle.
      const zostan = !wartosc || wpisy.some((w) => w.rodzaj === wartosc && kluczDnia(w.ts) === dzien);
      Trasa.idz({ widok: "aktualizacje", historia: true, dzien: zostan ? dzien : undefined, rodzaj: wartosc || undefined });
    };
    return html`<li key=${wartosc || "*"}><${Chip} wybrany=${tu} klasa=${cx("j-rap-f", tu && "is-aktywny", techniczny && "is-techniczny")}
      style=${wartosc ? { "--j-rap-kolor": kolory[wartosc] } : undefined} onClick=${wybierz}>
      <i class=${cx("j-rap-kropka", !wartosc && "is-wszystkie")} aria-hidden="true"></i><span>${nazwa}</span></${Chip}></li>`;
  };
  return html`<nav class="j-rap-rodzaje" aria-label=${T("rap.filtr")}><ul ref=${ul}>
    ${pozycja(null, T("rap.wszystkie"))}${rodzaje.map((x) => pozycja(x.rodzaj, etykietaAgenta(x.rodzaj, x.rodzaj, x.techniczny), x.techniczny))}</ul></nav>`;
}

// ------------------------------------------------------------------------------------------------- lista (czyste)
const GRUPY_AKT = ["decyzja", "zepsute", "wiedz", "w_toku", "gotowe"];
const stanPoOdpowiedzi = (k) => k.prace && k.prace.at(-1)?.stan;
const grupaPracy = (k) => ({ gotowe: "gotowe", blad: "zepsute" }[stanPoOdpowiedzi(k)] || "w_toku");
const MIES_PL = "stycznia lutego marca kwietnia maja czerwca lipca sierpnia września października listopada grudnia".split(" "), MIES_EN = "January February March April May June July August September October November December".split(" ");
// termin słowami tak jak na znaczku: „do 24 grudnia 17:00” w dniu 24 grudnia to „do dziś 17:00”, dzień wcześniej „do jutra 17:00”
function terminSlowem(t) {
  if (!/\d/.test(t)) return t;
  for (const [za, pl, en] of [[0, "dziś", "today"], [1, "jutra", "tomorrow"]]) {
    const d = new Date(); d.setDate(d.getDate() + za);
    const n = d.getDate(), pm = MIES_PL[d.getMonth()], em = MIES_EN[d.getMonth()], r = `(?:,? ${d.getFullYear()})?(?: r\\.)?`;
    t = t.replace(new RegExp(`\\bdo ${n} ${pm}${r}(?![\\wąćęłńóśźż])`, "g"), `do ${pl}`).replace(new RegExp(`\\bby (?:${em} ${n}|${n} ${em})\\b${r}`, "g"), `by ${en}`);
  }
  return t;
}
const jezykAkt = (t) => (t ? terminSlowem((isPL() ? t.pl : t.en) || t.pl || "") : "");
const dniMiedzy = (a, b) => Math.round((granicyDnia(kluczDnia(b)).od - granicyDnia(kluczDnia(a)).od) / 86400);
// jedno zdanie na górę: „2 sprawy czekają na Ciebie, 1 rzecz nie działa.”
function zdanieListy(d) {
  const ile = (r) => d.wierzch.filter((x) => x.rodzaj === r).length + (d.w_toku || []).filter((x) => grupaPracy(x) === r).length;
  // każde otwarte pytanie, także na starszych kartach; fakty z jednej karty podaje się razem, więc to jedno
  const pytania = [...d.wierzch, ...(d.dawno || [])].reduce((n, k) => n + razemAkt(otwarteAkt(k)).length, 0);
  const cz = [["akt.n_decyzje", pytania], ["akt.n_zepsute", ile("zepsute")], ["akt.n_w_toku", ile("w_toku")], ["akt.n_gotowe", ile("gotowe")]].filter(([, n]) => n);
  const nic = !cz.some(([k]) => k === "akt.n_decyzje");
  return `${cz.length ? `${cz.map(([k, n]) => T(k, { n })).join(", ")}. ` : ""}${nic ? T("akt.nic") : ""}`.trim();
}
// kiedy: „dziś 09:06”, „wczoraj 09:06”, „12 gru”; termin tak samo, tylko w przód
function kiedyAkt(ts, teraz = Date.now() / 1000) {
  const dni = dniMiedzy(ts, teraz), g = Czas.godzina(ts);
  return dni === 0 ? T("akt.dzis", { g }) : dni === 1 ? T("akt.wczoraj", { g }) : Czas.data(ts, teraz);
}
function terminAkt(ts, teraz = Date.now() / 1000) {
  const dni = dniMiedzy(teraz, ts), g = Czas.godzina(ts) === "23:59" ? "" : Czas.godzina(ts);
  const kiedy = dni <= 0 ? T("akt.dzis_do", { g }) : dni === 1 ? T("akt.jutro_g", { g }) : `${Czas.data(ts, teraz)} ${g}`;
  return T("akt.do", { kiedy: kiedy.trim() });
}
const niedokonczoneZlecenie = (x) => ["wlasciciel", "nie_wyszlo"].includes((x.los || {}).stan);
const jutroRano = (teraz = Date.now() / 1000) => granicyDnia(kluczDnia(teraz)).przed + 7 * 3600;
// wiadomość do agenta: cytat sprawy i pytania, pod nim odpowiedź
// ruch jego ręką kończy „Zrobione”, a nie „Tak”: „Tak” na „Czy podłączysz telefon?” brzmiało jak obietnica
const slowoAkt = (p, odp) => (odp === "tak" ? T(p && p.powod === "reka" ? "akt.zrobione" : "akt.tak") : odp === "nie" ? T("akt.nie") : odp);
// pierwsza linia to nagłówek wklejki (wklejki.py): po nim pamięć odróżnia pytanie z karty od słów właściciela
// tytuł i pytanie pisze model z cudzych treści: nowa linia w środku wyszłaby poza cytat i udawała słowa właściciela
const liniaAkt = (x) => jezykAkt(x).replace(/\s*[\r\n\u2028\u2029]+\s*/g, " ");
const tekstOdpowiedzi = (k, p, odp) => `> ${T("akt.cytat_naglowek")}\n> ${T("akt.cytat")}: ${liniaAkt(k.tytul)}\n${[].concat(p || []).map((x) => `> ${liniaAkt(x)}\n`).join("")}\n${slowoAkt([].concat(p || [])[0], odp)}${odp === "tak" || odp === "nie" ? "." : ""}`;
// obrazek z dysku ma podgląd na karcie; link do strony, także do obrazka, otwiera się przyciskiem
const obrazekAkt = (l) => /\.(png|jpe?g|webp|gif|avif)$/i.test(l || "") && !/^https?:/.test(l);
const ObrazekAkt = ({ link }) => obrazekAkt(link) && html`<div class="j-pliki"><${KartaPliku} plik=${fileFromPath(link)}/></div>`;

// ------------------------------------------------------------------------------------------------- lista
// Odpowiedzi w drodze: 5 s na „Cofnij”, potem jedno żądanie z wiadomością do agenta i zapisem na karcie. Żyją poza
// widokiem, więc przejście gdzie indziej ich nie gubi, a schowanie albo zamknięcie karty przeglądarki wysyła je od razu.
// Ślad: sprawa, którą właściciel właśnie załatwił, zostaje na swoim miejscu jedną linią (co się z nią stało i jak to
// cofnąć), aż wyjdzie z listy. Bez dymków: zasłaniały następne pytanie.
const Slady = {
  mapa: new Map(),
  dodaj(k, slad) {
    const l = this.wstaw(k.rodzaj, ((ListaAkt.dane || {}).wierzch || []).filter((x) => x.rodzaj === k.rodzaj));
    this.mapa.set(k.id, { k, nr: Math.max(0, l.findIndex((x) => x.k.id === k.id)), ...slad });
  },
  // karty grupy razem ze śladami, każdy na miejscu swojej karty
  wstaw(grupa, karty) {
    const l = karty.map((k) => ({ k }));
    [...this.mapa.values()].filter((s) => s.k.rodzaj === grupa && !karty.some((k) => k.id === s.k.id)).sort((a, b) => a.nr - b.nr)
      .forEach((s) => l.splice(Math.min(s.nr, l.length), 0, { slad: s, k: s.k }));
    return l;
  },
};
// pytanie poznaje się po treści: jego miejsce na karcie zmienia się, gdy redaktor ją przepisze
const kluczAkt = (k, nry) => JSON.stringify([k.id, nry && nry.map((i) => k.pytania[i].pl)]);
// zaczęte odpowiedzi: przeżywają odświeżenie listy, wejście briefu i przejście na inny ekran
const SzkiceAkt = new Map();
const Odpowiedzi = (() => {
  // Nieudane wysyłki: wiadomość mogła dojść do agenta, a zawiódł dopiero zapis na karcie. Ponowiona w 10 min ta sama
  // odpowiedź idzie z tym samym kluczem i tekstem, więc panel nie wysyła jej drugi raz.
  const CZAS_MS = 5000, PONOWIENIE_MS = 600000, wDrodze = new Map(), nieudane = new Map(), sluchacze = new Set();
  const powiadom = () => sluchacze.forEach((f) => f());
  async function wyslij(klucz) {
    const w = wDrodze.get(klucz);
    if (!w || w.idzie) return;
    clearTimeout(w.t);
    w.idzie = true;
    const { k, nry, odp, p } = w;
    const poszla = await zmienSprawe(k.id, p.zmiana);
    if (poszla) nieudane.delete(klucz); else nieudane.set(klucz, p);
    if (!poszla && nry && odp !== "tak" && odp !== "nie") SzkiceAkt.set(klucz, odp);     // wpisana treść wraca do pola
    wDrodze.delete(klucz);
    powiadom();
  }
  if (typeof document !== "undefined" && document.addEventListener) document.addEventListener("visibilitychange", () => { if (document.hidden) [...wDrodze.keys()].forEach(wyslij); });
  // `nry`: numery pytań karty, na które idzie ta odpowiedź; bez nich odpowiedź dotyczy całej karty („Napraw to”)
  return {
    daj: (k, nry) => wDrodze.get(kluczAkt(k, nry)),
    dodaj(k, nry, odp, rozmowca) {
      const klucz = kluczAkt(k, nry), watek = rozmowca.watek_id;
      if (wDrodze.has(klucz)) return false;
      let p = nieudane.get(klucz);
      if (!p || p.odp !== odp || p.zmiana.wiadomosc.watek !== watek || Date.now() - p.kiedy > PONOWIENIE_MS) {
        const pytania = nry && nry.map((i) => k.pytania[i]);
        const wiadomosc = pytania && odp !== "tak" && odp !== "nie"
          ? { watek, cytat: tekstOdpowiedzi(k, pytania, "") } : { watek, tekst: tekstOdpowiedzi(k, pytania, odp) };
        const zmiana = { ...(pytania ? { akcja: "odpowiedz", pytanie: pytania.map((q) => q.pl), odp,
          widziane: pytania.map((q) => [q.od, q.en, q.termin, q.odp, q.odp_at]) } : { akcja: "zalatwione" }),
          klucz: Pisanie.klucz(crypto.getRandomValues(new Uint8Array(16))), wiadomosc };
        p = { odp, kiedy: Date.now(), zmiana, bajty: new Blob([JSON.stringify(zmiana)]).size };
      }
      // Wszystkie odpowiedzi, także te już wysyłane, dzielą limit przeglądarki po zamknięciu karty.
      let bajty = p.bajty;
      for (const inna of wDrodze.values()) bajty += inna.p.bajty;
      if (bajty >= 60000) {
        Komunikaty.pokaz(T("akt.pelna_kolejka"), { rodzaj: "blad" });
        return false;
      }
      wDrodze.set(klucz, { k, nry, odp, p, t: setTimeout(() => wyslij(klucz), CZAS_MS) });
      powiadom();
      return true;
    },
    // „Cofnij” oddaje wpisaną odpowiedź do pola
    cofnij(k, nry) { const klucz = kluczAkt(k, nry), w = wDrodze.get(klucz); if (!w || w.idzie) return; clearTimeout(w.t); wDrodze.delete(klucz); if (nry && w.odp !== "tak" && w.odp !== "nie") SzkiceAkt.set(klucz, w.odp); powiadom(); },
    sluchaj(f) { sluchacze.add(f); return () => sluchacze.delete(f); },
  };
})();

// ostatnia lista w pamięci karty: wejście w widok rysuje ją od razu, świeża podmienia ją w tle
const ListaAkt = { dane: null, sluchacze: new Set() };
function ustawListe(d) { ListaAkt.dane = d; ListaAkt.sluchacze.forEach((f) => f(d)); }
function useListaAkt() {
  const [d, setD] = useState(ListaAkt.dane);
  useEffect(() => { ListaAkt.sluchacze.add(setD); setD(ListaAkt.dane); return () => ListaAkt.sluchacze.delete(setD); }, []);
  return d;
}
// Spóźniony GET nie może przywrócić pytania po zapisie odpowiedzi ani przesłonić nowszej listy.
let odczytAkt = 0;
const wczytajListe = async () => {
  const nr = ++odczytAkt, d = await api.aktualizacje.lista();
  if (nr !== odczytAkt) return null;
  ustawListe(d);
  return d;
};
// `przed`: ślad po karcie, zapisany jeszcze przy starej liście (zna jej miejsce)
async function zmienSprawe(id, zmiana, przed) {
  try { const d = await api.aktualizacje.zmien(id, zmiana); odczytAkt++; if (przed) przed(); ustawListe(d); return true; }
  catch (e) { Komunikaty.pokaz(e.tekst ? e.tekst() : String(e), { rodzaj: "blad" }); wczytajListe().catch(() => {}); return false; }
}

// pytanie po terminie bez odpowiedzi znika z karty (zostaje we wpisach agenta)
const zyjePytanie = (p, teraz = Date.now() / 1000) => p.odp || !p.termin || p.termin >= teraz;
const otwarteAkt = (k) => k.pytania.map((p, i) => [p, i]).filter(([p]) => !p.odp && zyjePytanie(p));

// pytania o fakty jedno po drugim: jedna odpowiedź na wszystkie zamiast czterech razy „Podaj”
function razemAkt(pytania) {
  const fakty = pytania.filter(([p]) => p.dane && p.powod !== "reka"), wspolne = fakty.filter(([p]) => p.odp === fakty[0][0].odp && p.odp_at === fakty[0][0].odp_at);
  const razem = wspolne.length > 1 ? wspolne.map(([, i]) => i) : [];
  return pytania.filter(([, i]) => !razem.includes(i) || i === razem[0]).map(([, i]) => (i === razem[0] ? razem : [i]));
}

function PytanieAkt({ k, nry, rozmowca, kto, termin, zwiniete }) {
  const p = k.pytania[nry[0]], wDrodze = Odpowiedzi.daj(k, nry), odp = wDrodze ? wDrodze.odp : p.odp;
  const klucz = kluczAkt(k, nry), [, odswiez] = useState(0), pisze = SzkiceAkt.has(klucz), tekst = SzkiceAkt.get(klucz) ?? "";
  const setTekst = (t) => { SzkiceAkt.set(klucz, t); odswiez((n) => n + 1); };
  const setPisze = (tak) => { if (tak) SzkiceAkt.set(klucz, tekst); else SzkiceAkt.delete(klucz); odswiez((n) => n + 1); };
  const pole = useRef(null);
  useEffect(() => { if (pisze && pole.current) pole.current.focus(); }, [pisze]);
  const gotowa = tekst.trim(), zaDluga = gotowa.length > 4000 && (gotowa.length > 8000 || [...gotowa].length > 4000);
  const daj = (o) => { if (Odpowiedzi.dodaj(k, nry, o, rozmowca)) setPisze(false); };
  const wyslij = (e) => { e.preventDefault(); if (gotowa && !zaDluga) daj(gotowa); };
  const id = `akt-p-${k.id}-${nry[0]}`, potem = p.po_tak && jezykAkt(p.po_tak);
  return html`<div class=${cx("j-akt-p", odp && "is-odp")} role="group" aria-labelledby=${id}>
    ${nry.length > 1 ? html`<div id=${id} class="j-akt-razem"><p>${T("akt.podaj_razem")}</p><ul>${nry.map((i) => html`<li key=${i}>${jezykAkt(k.pytania[i])}</li>`)}</ul></div>`
      : html`<p id=${id}>${jezykAkt(p)}${termin && p.termin && !odp ? html` <span class="j-akt-termin">${terminAkt(p.termin)}</span>` : ""}</p>`}
    ${odp ? html`<p class=${cx("j-akt-odp", odp === "tak" && "is-tak")} role="status"><${Ikona} n=${odp === "tak" ? "check" : odp === "nie" ? "x" : "pen"} r=${16}/><b>${slowoAkt(p, odp)}</b>
        ${rozmowca && html`<small>${T(wDrodze ? "akt.wysylam" : "akt.wyslane", { kto: imieRozmowcy(rozmowca) })}</small>`}
        ${wDrodze && html`<${Przycisk} rodzaj="cichy" onClick=${() => Odpowiedzi.cofnij(k, nry)}>${T("akt.cofnij")}</${Przycisk}>`}</p>`
      : html`${potem && html`<p class="j-akt-potem">${T(p.dane ? "akt.po_podaniu" : p.powod === "reka" ? "akt.po_zrobieniu" : "akt.po_tak", { co: potem })}</p>`}
      ${!zwiniete && p.link && html`<p class="j-akt-gdzie"><a href=${p.link} target="_blank" rel="noopener noreferrer">${T("akt.gdzie", { gdzie: p.link.replace(/^https?:\/\/(?:www\.)?([^/?#:]*).*$/, "$1") })}<${Ikona} n="ext" r=${14}/></a></p>`}
      ${pisze ? html`<form class="j-akt-pisz" onSubmit=${wyslij}>
          <textarea ref=${pole} rows=${nry.length + 1} aria-label=${T("akt.pole")} aria-invalid=${zaDluga} placeholder=${T("akt.pole")} value=${tekst} onInput=${(e) => setTekst(e.target.value)}
            onKeyDown=${(e) => { if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) wyslij(e); if (e.key === "Escape") { e.stopPropagation(); setPisze(false); } }}></textarea>
          ${zaDluga && html`<p class="j-akt-potem" role="alert">${T("akt.za_dluga")}</p>`}
          <div><${Przycisk} rodzaj="cichy" onClick=${() => setPisze(false)}>${T("akt.anuluj")}</${Przycisk}>
            <${Przycisk} rodzaj="glowny" type="submit" disabled=${!gotowa || zaDluga}>${T("akt.wyslij")}</${Przycisk}></div></form>`
      : rozmowca && !zwiniete && html`<div class="j-akt-pb">
          ${p.dane && html`<${Przycisk} rodzaj="glowny" ikona="pen" onClick=${() => setPisze(true)}>${T("akt.podaj")}</${Przycisk}>`}
          ${(p.dane ? ["nie"] : ["tak", "nie"]).map((o) => html`<${Przycisk} key=${o} rodzaj=${p.radzi === o ? "glowny" : "zwykly"} data-odp=${o} onClick=${() => daj(o)}>
            ${slowoAkt(p, o)}${p.radzi === o && html`<small>${T("akt.radzi", { kto })}</small>`}</${Przycisk}>`)}
          ${!p.dane && html`<${Przycisk} rodzaj="zwykly" onClick=${() => setPisze(true)}>${T("akt.napisz")}</${Przycisk}>`}</div>`}`}
  </div>`;
}

const LinkAkt = ({ link, rodzaj }) => (/^https?:/.test(link)
  ? html`<a class=${`j-btn j-btn-${rodzaj}`} href=${link} target="_blank" rel="noopener noreferrer"><${Ikona} n="ext" r=${18}/>${T("akt.otworz")}</a>`
  : html`<${Przycisk} rodzaj=${rodzaj} ikona="ext" onClick=${() => akcje.podglad(fileFromPath(link))}>${T("akt.otworz")}</${Przycisk}>`);

// wpisy, z których powstała karta: pełny tekst agenta, od najnowszego
function ZrodlaAkt({ id }) {
  const [st, setSt] = useState({ wpisy: null, blad: null });
  const [wszystkie, setWszystkie] = useState(false);       // sprawa ciągnąca się tygodniami ma ich kilkanaście
  useEffect(() => {
    let zywe = true;
    setSt({ wpisy: null, blad: null });
    api.aktualizacje.wpisy(id).then((w) => zywe && setSt({ wpisy: w, blad: null }), (e) => zywe && setSt({ wpisy: null, blad: e.tekst ? e.tekst() : String(e) }));
    return () => { zywe = false; };
  }, [id]);
  if (st.blad) return html`<p class="j-pasek-pusto" role="alert">${st.blad}</p>`;
  if (!st.wpisy) return html`<p class="j-pasek-pusto"><${Spinner}/></p>`;
  return html`<div class="j-akt-zr">${(wszystkie ? st.wpisy : st.wpisy.slice(0, 2)).map((r) => html`<article key=${r.id}>
    <h4>${nazwaRaportu(r.profil, r.rodzaj)}<time datetime=${new Date(r.ts * 1000).toISOString()}>${kiedyAkt(r.ts)}</time></h4>
    <div class="j-rap-r-t"><${TrescMd} tekst=${ukladRaportu(r.tekst)} klasa="j-msg-t"/></div></article>`)}
    ${!wszystkie && st.wpisy.length > 2 && html`<${Przycisk} rodzaj="cichy" onClick=${() => setWszystkie(true)}>${T("rap.wczesniejsze", { n: st.wpisy.length - 2 })}</${Przycisk}>`}</div>`;
}

// Palcem w lewo po karcie: odłożona do jutra rana (na liście zostaje ślad z „Cofnij”). Pionowe przewijanie ma
// pierwszeństwo, a gest zaczęty na przycisku albo w polu nim nie jest.
const PROG_GESTU = 96, BEZ_GESTU_AKT = "button, a, textarea, .j-akt-zr, .j-akt-wynik";     // tabele i kod w źródle przewijają się same w bok
function useWLewo(onWLewo) {
  const [dx, setDx] = useState(0);
  const g = useRef(null);
  if (!onWLewo) return [0, {}];
  return [dx, {
    onTouchStart: (e) => { g.current = e.touches.length === 1 && !e.target.closest(BEZ_GESTU_AKT) ? { x: e.touches[0].clientX, y: e.touches[0].clientY, os: null } : null; },
    onTouchMove: (e) => {
      const s = g.current; if (!s) return;
      const x = e.touches[0].clientX - s.x, y = e.touches[0].clientY - s.y;
      if (!s.os && Math.hypot(x, y) > 10) s.os = Math.abs(x) > 1.6 * Math.abs(y) ? "x" : "y";
      if (s.os === "x") setDx(Math.min(0, Math.max(x, -1.6 * PROG_GESTU)));
    },
    onTouchEnd: () => { const poszlo = g.current && g.current.os === "x" && dx <= -PROG_GESTU; g.current = null; setDx(0); if (poszlo) onWLewo(); },
    onTouchCancel: () => { g.current = null; setDx(0); },
  }];
}

// Pierwsze zdanie wyniku; pomiary i ścieżki pozostają w pełnym tekście.
function sednoAkt(tekst) {
  const t = tekst.trim();
  for (const m of t.matchAll(/\n|(?<=[.!?…])[^\S\n]+/gu)) {
    const przed = t.slice(0, m.index).trimEnd();
    if (m[0] !== "\n" && przed.endsWith(".")) {
      if (/(?<!\p{L})(?:nr|np|dr|prof|ul|vs|approx|e\.g|i\.e|mr|mrs|ms)\.$/iu.test(przed)) continue;
      // „5 min. później”, ale „5 min. Szczegóły…”; kod waluty w „5 tys. PLN” nie zaczyna zdania.
      if (/(?<!\p{L})(?:tys|mln|mld|godz|min|ok|a\.m|p\.m)\.$/iu.test(przed)) {
        const po = t.slice(m.index + m[0].length);
        if (!/^\p{Lu}/u.test(po) || (/(?:tys|mln|mld)\.$/iu.test(przed) && /^[A-Z]{3,4}(?!\p{L})/u.test(po))) continue;
      }
    }
    return `${przed.replace(/[.…]+$/, "")}…`;
  }
  return t;
}
const CzasAkt = ({ ts, nowa }) => html`<time datetime=${new Date(ts * 1000).toISOString()}>${kiedyDokladnie(ts)} · ${T(nowa ? "akt.nowa" : "akt.zalatwione_ok")}</time>`;
const RozwinAkt = ({ otwarte, ustaw }) => html`<${Przycisk} rodzaj="cichy" aria-expanded=${String(otwarte)} onClick=${() => ustaw(!otwarte)}>${T(otwarte ? "akt.zrodla_zwin" : "akt.zrodla")}<${Ikona} n=${otwarte ? "up" : "down"} r=${14}/></${Przycisk}>`;

// `wBriefie`: przejście dalej znaczy „przeczytane”, więc wiadomość bez pytania nie ma tego przycisku, a pełny raport stoi
// pod kartą zamiast pod „Źródło”. `cicha`: grupa zwinięta pod listą („odlozone” albo „zalatwione”)
function KartaAkt({ k, rozmowca, cicha, wBriefie }) {
  const [zrodla, setZrodla] = useState(false);
  const [odpowiedz, setOdpowiedz] = useState(false);
  const [menu, setMenu] = useState(null);
  const agent = useSklep((s) => s.agenci[k.profil]);
  const teraz = Date.now() / 1000, naprawa = Odpowiedzi.daj(k, null);
  const kto = imieAgenta(k.profil);
  const zmien = async (zmiana, tekst) => { await zmienSprawe(k.id, zmiana, () => Slady.dodaj(k, { tekst })); };
  const odloz = (ts) => zmien({ akcja: "odloz", do: ts }, ts ? T("akt.odlozone_do", { kiedy: `${Czas.data(ts, teraz)} ${Czas.godzina(ts)}` }) : T("akt.odlozone_zmiana"));
  const [dx, gest] = useWLewo(cicha || wBriefie ? null : () => odloz(jutroRano()));
  const id = `akt-${k.id}`;
  // Starsze karty bez modelu mogły zawierać pytanie także przy awarii.
  const pytania = cicha !== "zalatwione" ? razemAkt(otwarteAkt(k)) : [];
  const awaria = k.rodzaj === "zepsute" && !pytania.length;
  const zwiniete = !odpowiedz && !wBriefie && !pytania.some((nry) => SzkiceAkt.has(kluczAkt(k, nry)) || Odpowiedzi.daj(k, nry));
  const pelna = wBriefie || zrodla;
  return html`<article class=${cx("j-akt", `is-${k.rodzaj}`, k.nowa && "is-nowa", dx < 0 && "is-gest", dx <= -PROG_GESTU && "is-prog")} aria-labelledby=${id} data-sprawa=${k.id}
    style=${dx < 0 ? { transform: `translateX(${dx}px)` } : undefined} ...${gest}>
    ${dx < 0 && html`<span class="j-akt-gest" aria-hidden="true">${T("akt.pozniej")}</span>`}
    <header>
      ${rozmowca ? html`<a class="j-akt-kto" href=${Trasa.zbuduj({ widok: "rozmowca", rozmowca: rozmowca.klucz })} title=${T("akt.rozmowa_tip", { kto })}>
          <${Awatar} agent=${agent || { name: agentRozmowcy(rozmowca) }} r=${22}/>${kto}<${Ikona} n="right" r=${14}/></a>`
        : html`<span class="j-akt-kto">${kto}</span>`}
      <${CzasAkt} ts=${k.zmieniona} nowa=${k.nowa}/>
    </header>
    <h3 id=${id}>${jezykAkt(k.tytul)}</h3>${k.tytul.pl === k.tytul.en && html`<${Oryginal} tekst=${k.pytania.map((p) => p.pl).join(" ") || k.tytul.pl}/>`}
    ${k.zdania.map((z, i) => {
      const t = jezykAkt(z);
      if (!pelna && (i > 1 || /\S+\.(?:md|csv|pdf|json|txt|zip|log)\b|(?:^|\s)\/\S+\//i.test(t))) return null;
      return html`<p key=${i} class="j-akt-z">${pelna ? t : sednoAkt(t)}</p>`;
    })}
    ${awaria && html`<p class="j-akt-potem">${T("akt.zespol")}</p>`}
    ${pytania.length > 0 && k.prace?.map((p, i) => html`<${PracaAkt} key=${k.praca[i].klucz} praca=${p} profil=${k.profil} rozmowca=${rozmowca} skrot=${!pelna}/>`)}
    ${pelna && ObrazekAkt({ link: k.link })}
    ${pytania.length > 0 && html`<div class="j-akt-pyt">${pytania.map((nry) => html`<${PytanieAkt} key=${kluczAkt(k, nry)} k=${k} nry=${nry} rozmowca=${rozmowca} kto=${kto} termin=${true} zwiniete=${zwiniete}/>`)}</div>`}
    <footer>
      ${pytania.length > 0 && rozmowca && zwiniete && html`<${Przycisk} rodzaj="glowny" ikona="turn" onClick=${() => setOdpowiedz(true)}>${T("rap.odpowiedz")}</${Przycisk}>`}
      ${pelna && k.link && !obrazekAkt(k.link) && html`<${LinkAkt} link=${k.link} rodzaj=${k.rodzaj === "decyzja" ? "zwykly" : "glowny"}/>`}
      ${awaria && rozmowca && cicha !== "zalatwione" && (pelna || naprawa) && (naprawa ? html`<span class="j-akt-naprawa" role="status">${T("akt.wysylam", { kto })}</span><${Przycisk} rodzaj="cichy" onClick=${() => Odpowiedzi.cofnij(k, null)}>${T("akt.cofnij")}</${Przycisk}>`
        : html`<${Przycisk} rodzaj="glowny" ikona="wrench" onClick=${() => Odpowiedzi.dodaj(k, null, T("akt.napraw_tekst"), rozmowca)}>${T("akt.napraw")}</${Przycisk}>`)}
      ${!pytania.length && k.rodzaj !== "decyzja" && cicha !== "zalatwione" && !(wBriefie && !awaria && !k.pytania.length) && html`<${Przycisk} rodzaj="zwykly" ikona="check" onClick=${() => zmien({ akcja: "zalatwione" }, T("akt.zalatwione_ok"))}>${T("akt.mam")}</${Przycisk}>`}
      ${cicha ? k.wraca && html`<${Przycisk} rodzaj="cichy" onClick=${() => zmienSprawe(k.id, { akcja: "przywroc" })}>${T("akt.przywroc")}</${Przycisk}>`
        : pelna && html`<${Przycisk} rodzaj="cichy" aria-haspopup="menu" aria-expanded=${String(!!menu)} onClick=${(e) => setMenu(menu ? null : e.currentTarget)}>${T("akt.odloz")}<${Ikona} n="down" r=${14}/></${Przycisk}>`}
      ${!wBriefie && html`<${RozwinAkt} otwarte=${zrodla} ustaw=${setZrodla}/>`}
    </footer>
    ${zrodla && k.wpisy.length > 0 && html`<${ZrodlaAkt} key=${k.zmieniona} id=${k.id}/>`}
    ${menu && html`<${Menu} kotwica=${menu} etykieta=${T("akt.odloz")} onZamknij=${() => setMenu(null)} pozycje=${[
      { tekst: T("akt.jutro"), akcja: () => odloz(jutroRano()) }, { tekst: T("akt.tydzien"), akcja: () => odloz(jutroRano() + 6 * 86400) },
      { tekst: T("akt.zmiana"), akcja: () => odloz(null) }, { oddzielnik: true },
      { tekst: T("akt.wycisz"), akcja: () => zmien({ akcja: "wycisz" }, T("akt.wyciszone")) }]}/>`}
  </article>`;
}

// kto robi to, na co odpowiedział: agent z pracy, a zanim ktoś ją weźmie, rozmówca, do którego poszła odpowiedź
function useRobi(praca, profil, rozmowca) {
  const zPracy = useSklep((s) => s.rozmowcy).find((x) => praca.kto && x.cel === praca.kto), robi = zPracy || rozmowca;
  const cel = praca.kto || (rozmowca && rozmowca.cel) || profil, agent = useSklep((s) => s.agenci[cel]);
  return { robi, agent: agent || (robi && { name: agentRozmowcy(robi) }) || { name: cel }, kto: robi ? imieRozmowcy(robi) : imieAgenta(cel) };
}
function PracaAkt({ praca, profil, rozmowca, skrot }) {
  const { kto } = useRobi(praca, profil, rozmowca), stan = praca.stan;
  const g = stan === "gotowe" ? kiedyAkt(praca.do || praca.od) : praca.od ? Czas.godzina(praca.od) : "";
  return html`<p class=${cx("j-akt-praca", `is-${stan}`)} role="status">${stan === "gotowe" ? html`<${Ikona} n="check" r=${16}/>` : stan === "blad" ? html`<${Ikona} n="x" r=${16}/>` : html`<${Spinner}/>`}${T(`akt.pr_${stan}`, { kto, g })}</p>
    ${stan === "gotowe" && praca.wynik && html`<div class="j-akt-wynik"><${TrescMd} tekst=${skrot ? sednoAkt(praca.wynik) : praca.wynik} klasa="j-msg-t"/></div>`}`;
}
// Po odpowiedzi ta sama karta pokazuje, kto ją robi, a potem wynik jego słowami, aż do „Przeczytane”
function KartaWToku({ k, rozmowca }) {
  const [historia, setHistoria] = useState(false);
  const praca = k.prace[k.prace.length - 1] || { stan: "czeka" }, { robi, agent, kto } = useRobi(praca, k.profil, rozmowca), stan = praca.stan;
  const id = `akt-${k.id}`, ts = praca.do || praca.od || k.zmieniona;
  return html`<article class=${cx("j-akt", "is-w_toku", `is-${stan}`)} aria-labelledby=${id} data-sprawa=${k.id}>
    <header><span class="j-akt-kto"><${Awatar} agent=${agent} r=${22}/>${kto}</span><${CzasAkt} ts=${ts} nowa=${k.nowa}/></header>
    <h3 id=${id}>${jezykAkt(k.tytul)}</h3>
    <${PracaAkt} praca=${praca} profil=${k.profil} rozmowca=${rozmowca} skrot=${!historia}/>
    ${historia && k.pytania.filter((p) => p.odp).map((p) => html`<p key=${p.pl} class="j-akt-z is-odp">${jezykAkt(p)} <b>${slowoAkt(p, p.odp)}</b></p>`)}
    ${historia && k.wpisy.length > 0 && html`<${ZrodlaAkt} key=${k.zmieniona} id=${k.id}/>`}
    <footer>
      ${stan === "gotowe" && html`<${Przycisk} rodzaj="zwykly" ikona="check" onClick=${() => zmienSprawe(k.id, { akcja: "zalatwione" }, () => Slady.dodaj(k, { tekst: T("akt.zalatwione_ok") }))}>${T("akt.mam")}</${Przycisk}>`}
      ${robi && html`<${Przycisk} rodzaj="cichy" onClick=${() => Trasa.idz({ widok: "rozmowca", rozmowca: robi.klucz })}>${T("akt.rozmowa")}</${Przycisk}>`}
      <${RozwinAkt} otwarte=${historia} ustaw=${setHistoria}/>
    </footer>
  </article>`;
}

function SladAkt({ s }) {
  const cofnij = () => { Slady.mapa.delete(s.k.id); zmienSprawe(s.k.id, { akcja: "przywroc" }); };
  return html`<p class="j-akt-slad" role="status"><${Ikona} n="check" r=${16}/><span><b>${jezykAkt(s.k.tytul)}</b>${s.tekst}</span>
    <${Przycisk} rodzaj="cichy" onClick=${cofnij}>${T("akt.cofnij")}</${Przycisk}></p>`;
}

const LadujeAkt = () => html`<p class="j-akt-laduje" role="status"><${Spinner} r=${22}/></p>`;
const BladAkt = ({ blad, onPonow }) => html`<p class="j-pasek-pusto" role="alert">${blad} <button type="button" class="j-link" onClick=${onPonow}>${T("ui.ponow")}</button></p>`;
// Zamknięte sekcje nie wstrzymują pierwszej klatki listy. Zawartość pojawia się też bez
// rozwinięcia, żeby wyszukiwanie w przeglądarce nadal znajdowało starsze sprawy.
function Zwiniete({ tytul, children }) {
  const gotowe = React.useDeferredValue(true, false);
  return html`<details class="j-rap-system">
    <summary><${Ikona} n="right" r=${14} klasa="j-rap-system-i"/><b>${tytul}</b></summary>${gotowe && children}</details>`;
}

// `dzienBriefu`: adres otwiera brief z tego dnia; bez niego nieprzejrzany najnowszy czeka przed listą
function Lista({ dzienBriefu }) {
  const wersja = useSklep((s) => s.raporty.wersja);
  const rozmowcy = useSklep((s) => s.rozmowcy);
  const d = useListaAkt();
  const [blad, setBlad] = useState(null);
  const [, odswiez] = useState(0);
  useEffect(() => Odpowiedzi.sluchaj(() => odswiez((n) => n + 1)), []);
  useEffect(() => () => Slady.mapa.clear(), []);
  const wczytaj = () => wczytajListe().then((n) => {
    if (!n) return;
    setBlad(null);
  }, (e) => setBlad(e.tekst ? e.tekst() : String(e)));
  // stan agenta zmienia się w trakcie pracy, którą zlecił z listy: karta ma to pokazać od razu
  const wToku = d && d.w_toku ? d.w_toku : [];
  const praceKart = d && [wToku, d.wierzch, d.dawno];
  const trwaPraca = praceKart?.some((lista) => lista.some((k) => k.prace?.some((p) => p.stan === "czeka" || p.stan === "pracuje")));
  const praca = trwaPraca ? rozmowcy.map((r) => `${r.cel}:${r.stan}`).join() : "";
  useEffect(() => { wczytaj(); }, [wersja, praca]);
  // lista zna z briefu tylko miejsce i pytania; raporty i losy pytań przychodzą z otwartym briefem, a potem tylko po zmianie
  const najnowszy = d && d.brief, zAdresu = dzienBriefu && !(najnowszy && najnowszy.dzien === dzienBriefu), czeka = !!najnowszy && !najnowszy.koniec && !najnowszy.archiwum;
  const otwarty = dzienBriefu || (czeka && dniaBrief.lista !== najnowszy.dzien ? najnowszy.dzien : null);
  useEffect(() => {
    if (!d || otwarty || !d.wierzch.some((k) => k.nowa)) return;
    let zywa = true;
    const potwierdz = () => {
      if (document.hidden) return;
      document.removeEventListener("visibilitychange", potwierdz);
      api.aktualizacje.obejrzane(d.wierzch.filter((k) => k.nowa).map((k) => [k.id, k.zmieniona])).then((l) => {
        if (zywa) sklep.zmien("raporty", { nieprzeczytane: l.nieprzeczytane });
      }, () => {});
    };
    if (document.hidden) document.addEventListener("visibilitychange", potwierdz);
    else potwierdz();
    return () => { zywa = false; document.removeEventListener("visibilitychange", potwierdz); };
  }, [d, otwarty]);
  // miejsce w briefie (`krok`, `koniec`) nic w nim nie zmienia; skład z pierwszego kroku poznaje się po nowym `od`
  const znak = d && otwarty ? JSON.stringify([najnowszy && { ...najnowszy, krok: null, koniec: null },
    praceKart.flatMap((lista) => lista.filter((k) => k.prace).map((k) => [k.id, k.prace]))]) : null;
  const [caly, setCaly] = useState(null);
  const [proba, setProba] = useState(0);
  const [bezBriefu, setBezBriefu] = useState(null);       // {dzien, blad}: cały brief się nie wczytał
  useEffect(() => {
    if (!znak) return;
    let zywe = true;
    api.aktualizacje.briefDnia(otwarty).then((b) => { if (zywe) { setCaly({ dzien: otwarty, b }); setBezBriefu(null); } }, (e) => zywe && setBezBriefu({ dzien: otwarty, blad: e.tekst ? e.tekst() : String(e) }));
    return () => { zywe = false; };
  }, [znak, otwarty, proba]);
  const bladBriefu = bezBriefu && bezBriefu.dzien === otwarty ? bezBriefu.blad : null;
  const ponow = () => { setBezBriefu(null); setProba((n) => n + 1); wczytaj(); };
  useEffect(() => {
    if (!trwaPraca) return;
    const t = setInterval(wczytaj, 15000);
    return () => clearInterval(t);
  }, [d]);
  // rozmowa agenta karty; agent bez własnej rozmowy odpowiada przez Jarva
  const rozmowcaKarty = (k) => rozmowcy.find((x) => x.cel === k.profil && x.watek_id) || rozmowcy.find((x) => x.cel === "jarvo" && x.watek_id) || null;
  const karta = (k, cicha) => html`<${KartaAkt} key=${k.id} k=${k} cicha=${cicha} rozmowca=${rozmowcaKarty(k)}/>`;
  const grupy = d ? GRUPY_AKT.map((g) => {
    const wpisy = Slady.wstaw(g, d.wierzch.filter((k) => k.rodzaj === g));
    for (const k of wToku) if (grupaPracy(k) === g) wpisy.push({ k, praca: true });
    return [g, wpisy];
  }).filter(([, l]) => l.length) : [];
  const grupa = ([g, l]) => html`<section key=${g} class="j-akt-g" aria-label=${T(`akt.${g}`)}>
    ${grupy.length > 1 && html`<h2 class=${`is-${g}`}>${T(`akt.${g}`)}</h2>`}${l.map((x) => (x.slad ? html`<${SladAkt} key=${x.k.id} s=${x.slad}/>` : x.praca ? html`<${KartaWToku} key=${x.k.id} k=${x.k} rozmowca=${rozmowcaKarty(x.k)}/>` : karta(x.k, false)))}</section>`;
  // poranny brief: czeka do „Gotowe”, chyba że woli dziś zwykłą listę
  const brief = briefDoWidoku(zAdresu ? null : najnowszy, caly && caly.dzien === otwarty ? caly.b : null);
  // brief z archiwum raportów nie ma ekranów, tylko stronę dnia
  const archiwalny = !!dzienBriefu && !!brief && !!brief.archiwum;
  useEffect(() => { if (archiwalny) Trasa.idz({ widok: "aktualizacje", dzien: dzienBriefu }, { zastap: true }); }, [archiwalny, dzienBriefu]);
  if (d && brief && !archiwalny && (dzienBriefu || (czeka && dniaBrief.lista !== brief.dzien))) {
    const karta = (x) => { const { m, k, g } = x, slad = !brief.koniec && Slady.mapa.get(m.id);
      return slad && g !== "wierzch" ? html`<${SladAkt} key=${m.id} s=${slad}/>` : !k ? html`<${KartaZBriefu} key=${m.id} x=${x} b=${brief} d=${d}/>`
        : g === "w_toku" ? html`<${KartaWToku} key=${m.id} k=${k} rozmowca=${rozmowcaKarty(k)}/>` : html`<${KartaAkt} key=${m.id} k=${k} wBriefie=${true} rozmowca=${rozmowcaKarty(k)}/>`; };
    // starszy brief zamyka się sam: najnowszy dalej czeka z gazetą
    const naListe = () => { if (najnowszy && !zAdresu) dniaBrief.lista = najnowszy.dzien; if (dzienBriefu) Trasa.idz({ widok: "aktualizacje" }); odswiez((n) => n + 1); };
    const naDzien = () => Trasa.idz({ widok: "aktualizacje", dzien: brief.dzien });
    return html`<section class="j-rap is-lista is-brief" aria-label=${T("rap.tytul")}>
      <${NaglowekWidoku} ikona=${IKONY_WIDOKOW.aktualizacje} tytul=${T("rap.tytul")} opis=${dzienBriefu ? nazwaDnia(brief.dzien).pod : null}><div class="j-rap-nawig">
        ${dzienBriefu ? html`<${Przycisk} rodzaj="cichy" ikona="x" etykieta=${T("rap.lista_tip")} data-lista="" onClick=${naListe}/>
          <${Przycisk} rodzaj="cichy" klasa="j-rap-najnowsze" onClick=${naDzien}>${T("brief.strona_dnia")}</${Przycisk}>`
          : html`<${Przycisk} rodzaj="cichy" klasa="j-rap-najnowsze" onClick=${naListe}>${T("brief.lista")}</${Przycisk}>`}</div></${NaglowekWidoku}>
      <${Brief} key=${brief.dzien} b=${brief} d=${d} karta=${karta} powitanie=${!dzienBriefu} blad=${bladBriefu} onPonow=${ponow}
        pytanie=${(k, nry) => { const r = rozmowcaKarty(k); return html`<${PytanieAkt} k=${k} nry=${nry} rozmowca=${r} kto=${r ? imieRozmowcy(r) : nazwaRaportu(k.profil)} termin=${true}/>`; }} onLista=${naListe} onKoniec=${dzienBriefu && brief.koniec ? naDzien : naListe}/>
    </section>`;
  }
  const dwie = grupy.length > 1;
  const reszta = d ? [["dawno", false], ["odlozone", "odlozone"], ["zalatwione", "zalatwione"]].filter(([n]) => d[n].length) : [];
  return html`<section class="j-rap is-lista" aria-label=${T("rap.tytul")}>
    <${NaglowekWidoku} ikona=${IKONY_WIDOKOW.aktualizacje} tytul=${T("rap.tytul")} opis=${d && d.ulozone_at ? T("akt.ulozone", { kiedy: kiedyAkt(d.ulozone_at) }) : null}>
      <div class="j-rap-nawig"><${Przycisk} rodzaj="cichy" klasa="j-rap-najnowsze" podpowiedz=${T("rap.historia_tip")} data-historia=""
        onClick=${() => Trasa.idz({ widok: "aktualizacje", historia: true })}>${T("rap.historia")}</${Przycisk}></div>
    </${NaglowekWidoku}>
    <div class="j-rap-tresc">
      ${(blad || (zAdresu && bladBriefu)) && html`<${BladAkt} blad=${blad || bladBriefu} onPonow=${ponow}/>`}
      ${(!d || archiwalny || (zAdresu && !(caly && caly.dzien === dzienBriefu))) && !blad && !bladBriefu && html`<${LadujeAkt}/>`}
      ${d && zAdresu && caly && caly.dzien === dzienBriefu && !caly.b && html`<${Pusto} ikona="repeat" tytul=${T("brief.brak_dnia")}/>`}
      ${d && !dzienBriefu && html`<div class="j-akt-lista">
          <p class="j-akt-zdanie">${zdanieListy(d)}</p>
          ${brief && html`<p class="j-akt-brief"><button type="button" class="j-link" onClick=${() => { if (!czeka) return Trasa.idz(trasaBriefu(brief.dzien)); dniaBrief.lista = null; odswiez((n) => n + 1); }}>${T(czeka ? "brief.wroc" : "brief.jeszcze_raz")}</button>${d.na_rano > 0 && html`<span>${T("brief.na_rano", { n: d.na_rano })}</span>`}</p>`}
          <${NieprzejrzaneAkt} dni=${d.nieprzejrzane}/>
          ${!grupy.length && html`<p class="j-akt-pod">${T("akt.nic_pod")}</p>`}
          <div class=${cx("j-akt-kol", dwie && "is-dwie")}>
            <div>${grupy.slice(0, 1).map(grupa)}</div>
            <div>${grupy.slice(1).map(grupa)}
              ${reszta.map(([n, cicha]) => html`<${Zwiniete} key=${n} tytul=${`${T(`akt.${n}`)} (${d[n].length})`}><div class="j-akt-w">${d[n].map((k) => karta(k, cicha))}</div></${Zwiniete}>`)}
  ${(d.zlecone || []).length > 0 && html`<${Zwiniete} tytul=${`${T("akt.zlecone")} (${d.zlecone.length})`}><p class="j-akt-zlec">${T(d.zlecone.some(niedokonczoneZlecenie) ? "akt.zlecone_pod_otwarte" : "akt.zlecone_pod")}</p><ul class="j-akt-zlec-l">${d.zlecone.map((x, i) => html`<li key=${i}>
                <time datetime=${new Date(x.at * 1000).toISOString()}>${kiedyAkt(x.at)}</time><span><b>${imieAgenta(x.profil).toUpperCase()}</b>${x.pytanie}
                ${niedokonczoneZlecenie(x) && html`<em>${zdanieLosu(null, { los: "niedokonczone", sprawa: x.los }, x.profil)}${x.los.co?.length ? `: ${x.los.co.join(" ")}` : ""}</em>`}</span></li>`)}</ul></${Zwiniete}>`}
              <a class="j-akt-stopka" href=${Trasa.zbuduj({ widok: "aktualizacje", historia: true })}>${T("akt.przejrzane", { n: d.dzis.wpisy })}${d.dzis.powtorki > 0 ? `, ${T("akt.w_tym", { n: T("rap.powtorki", { n: d.dzis.powtorki }) })}` : ""} →</a></div>
          </div>
        </div>`}
    </div>
  </section>`;
}

// ------------------------------------------------------------------------------------------------- widok
// ostatni dzień z raportami (tego rodzaju przy filtrze), gdy adres nie ma dnia
// bez filtra to ostatni dzień z briefem, a gdy nie było żadnego, z wpisem agenta floty
function ostatniDzienRaportow(rodzaje, rodzaj, ostatniBrief) {
  if (!rodzaj && ostatniBrief) return ostatniBrief;
  const zrodlo = rodzaje.filter((x) => (rodzaj ? x.rodzaj === rodzaj : !x.techniczny));
  const ts = zrodlo.reduce((m, x) => Math.max(m, x.ostatni || 0), 0);
  return ts ? kluczDnia(ts) : null;
}
// Ostatnie odpowiedzi w pamięci karty (miesiąc kalendarza, dzień z rodzajem): ponowne wejście w Aktualizacje i powrót
// do oglądanego dnia rysują się od razu z pamięci, świeże dane z serwera podmieniają je w tle
const RAP_PAMIEC = { kal: new Map(), dzien: new Map() };
const RAP_KAL_PUSTY = { wpisy: [], briefy: [], ostatniBrief: null, rodzaje: [], wczytany: false };

function Historia({ trasa }) {
  // Dzień potrzebuje bieżących odpowiedzi. Samo załadowanie pakietu (np. kalendarz Osi)
  // nie otwiera listy. Na ekranie listy robi to już efekt zależny od wersji raportów.
  useEffect(() => { if (!ListaAkt.dane) wczytajListe().catch(() => {}); }, []);
  const rodzaj = trasa.rodzaj || null;
  const wersja = useSklep((s) => s.raporty.wersja);
  const rozmowcy = useSklep((s) => s.rozmowcy);
  const dzis = kluczDnia(Date.now() / 1000);
  const start = trasa.dzien || dzis;
  const [miesiac, setMiesiac] = useState(() => { const [r, m] = start.split("-").map(Number); return { r, m: m - 1 }; });
  const [kal, setKal] = useState(() => RAP_PAMIEC.kal.get(`${miesiac.r}-${miesiac.m}`) || RAP_KAL_PUSTY);
  const [st, setSt] = useState(() => {
    const d0 = trasa.dzien || (kal.wczytany ? ostatniDzienRaportow(kal.rodzaje, rodzaj, kal.ostatniBrief) || dzis : null);
    return (d0 && RAP_PAMIEC.dzien.get(`${d0}|${rodzaj || ""}`)) || { raporty: [], brief: null, poprzedni: null, nastepny: null, laduje: true, blad: null, dzien: null };
  });
  const [kalOtwarty, setKalOtwarty] = useState(false);       // kalendarz pod przyciskiem z datą
  const [wybranyId, setWybranyId] = useState(null);          // szeroko: raport w prawej kolumnie
  const szeroki = useMedia("(min-width: 1360px)");
  const odczytDnia = useRef(0);
  const lista = useRef(null);

  const ostatni = useMemo(() => ostatniDzienRaportow(kal.rodzaje, rodzaj, kal.ostatniBrief), [kal.rodzaje, rodzaj, kal.ostatniBrief]);
  const dzien = trasa.dzien || (kal.wczytany ? ostatni || dzis : null);

  // kalendarz miesiąca widoku (z dniami sąsiednich miesięcy w siatce)
  useEffect(() => {
    let aktualny = true;
    const kom = siatkaMiesiaca(miesiac.r, miesiac.m);
    const od = granicyDnia(kom[0].klucz).od, przed = granicyDnia(kom[kom.length - 1].klucz).przed;
    api.raporty.kalendarz({ od, do: przed }).then((d) => {
      if (!aktualny) return;
      const k = { wpisy: d.wpisy || [], briefy: d.briefy || [], ostatniBrief: d.ostatni_brief || null, rodzaje: d.rodzaje || [], wczytany: true };
      RAP_PAMIEC.kal.set(`${miesiac.r}-${miesiac.m}`, k);
      setKal(k);
    }, (e) => {
      if (!aktualny) return;
      setKal((k) => ({ ...k, wczytany: true }));
      setSt((s) => ({ ...s, blad: e.message || String(e) }));
    });
    return () => { aktualny = false; };
  }, [miesiac.r, miesiac.m, wersja]);

  // wybrany dzień spoza miesiąca kalendarza (‹ ›, strzałki, adres): kalendarz idzie za nim
  useEffect(() => {
    if (!dzien) return;
    const [r, m] = dzien.split("-").map(Number);
    if (r !== miesiac.r || m - 1 !== miesiac.m) setMiesiac({ r, m: m - 1 });
  }, [dzien]);

  // raporty dnia
  const wczytajDzien = async () => {
    if (!dzien) return;
    const nr = ++odczytDnia.current;
    const klucz = `${dzien}|${rodzaj || ""}`, zPamieci = RAP_PAMIEC.dzien.get(klucz);
    setSt((s) => (zPamieci && s.dzien !== dzien ? { ...zPamieci, laduje: true } : { ...s, laduje: true, blad: null }));
    try {
      const { od, przed } = granicyDnia(dzien);
      // brief i wpisy razem, żeby strona dnia nie skakała; bez briefu wpisy i tak stoją, a pod nimi błąd z „Ponów”
      let blad = null;
      const [d, brief] = await Promise.all([api.raporty.lista({ od, przed, rodzaj: rodzaj || undefined, limit: DZIEN_MAKS }),
        api.aktualizacje.briefDnia(dzien).catch((e) => { blad = e.tekst ? e.tekst() : e.message || String(e); return null; })]);
      if (nr !== odczytDnia.current) return;
      const nowy = { raporty: czekajacePytania(d.raporty || [], brief), brief: rodzaj ? null : brief, przeczytaneDo: d.przeczytane_do,
        poprzedni: d.poprzedni || null, nastepny: d.nastepny || null, laduje: false, blad, dzien };
      if (!blad) RAP_PAMIEC.dzien.set(klucz, nowy);
      setSt(nowy);
      sklep.zmien("raporty", { nieprzeczytane: d.nieprzeczytane || 0 });
      // dzień bez filtra pokazuje wszystko z tego dnia: jego najnowszy raport = przeczytane do tej chwili
      const naj = (d.raporty || [])[0];
      if (!rodzaj && naj && naj.ts > (d.przeczytane_do || 0)) akcje.raportyPrzeczytane(naj.ts);
    } catch (e) {
      if (nr === odczytDnia.current) setSt((s) => ({ ...s, laduje: false, blad: e.message || String(e) }));
    }
  };
  useEffect(() => {
    wczytajDzien();
    return () => { odczytDnia.current++; };
  }, [dzien, rodzaj, wersja]);
  useEffect(() => { if (lista.current) lista.current.scrollTop = 0; }, [dzien, rodzaj]);

  const idzDo = (k, zastap = false) => { setKalOtwarty(false); Trasa.idz({ widok: "aktualizacje", historia: true, dzien: k, rodzaj: rodzaj || undefined }, { zastap }); };
  const poprzedni = st.dzien === dzien && st.poprzedni ? kluczDnia(st.poprzedni) : null;
  const nastepny = st.dzien === dzien && st.nastepny ? kluczDnia(st.nastepny) : null;
  // ←/→ poprzedni / następny dzień z raportami, gdy widok jest otwarty (na całym dokumencie: po wejściu fokus nie
  // stoi w widoku, a strzałki działają od razu), ale nie w polach tekstowych, menu i oknach
  const sasiedzi = useRef({});
  sasiedzi.current = { poprzedni, nastepny, idzDo };
  useEffect(() => {
    const klawisz = (e) => {
      if (e.defaultPrevented || e.altKey || e.ctrlKey || e.metaKey || e.shiftKey) return;
      if (e.target.closest && e.target.closest("input, textarea, select, [contenteditable], [role=menu], [role=listbox], [role=dialog]")) return;
      const s = sasiedzi.current, cel = e.key === "ArrowLeft" ? s.poprzedni : e.key === "ArrowRight" ? s.nastepny : null;
      if (cel) { e.preventDefault(); s.idzDo(cel); }
    };
    document.addEventListener("keydown", klawisz);
    return () => document.removeEventListener("keydown", klawisz);
  }, []);

  const dni = useMemo(() => dniKalendarza(kal.wpisy, rodzaj, st.przeczytaneDo), [kal.wpisy, rodzaj, st.przeczytaneDo]);
  const briefy = useMemo(() => Object.fromEntries(kal.briefy.map((b) => [b.dzien, b.przejrzany == null ? "arch" : b.przejrzany ? "tak" : "nie"])), [kal.briefy]);
  const kolory = useMemo(() => koloryRodzajow(kal.rodzaje.map((x) => x.rodzaj).concat(st.raporty.map(kluczGrupy))), [kal.rodzaje, st.raporty]);
  const rodzaje = useMemo(() => briefNajpierw(kal.rodzaje.slice().sort((a, b) => !!a.techniczny - !!b.techniczny || b.liczba - a.liczba || a.nazwa.localeCompare(b.nazwa)), (x) => x.rodzaj), [kal.rodzaje]);
  const widoczne = useMemo(() => grupyDnia(st.raporty.filter((r) => r.los !== "powtorka")), [st.raporty]);
  const powtorki = useMemo(() => st.raporty.filter((r) => r.los === "powtorka"), [st.raporty]);
  // szeroko: wybrany raport (także wcześniejszy z grupy) albo pierwszy widoczny
  const wybrany = (szeroki && (widoczne.flatMap((g) => [g.r, ...g.starsze]).find((r) => r.id === wybranyId) || (widoczne[0] || {}).r)) || null;
  const rozmowcaRaportu = (r) => rozmowcy.find((x) => x.zaplecze === "hermes" && x.cel === r.profil) || null;
  const nd = dzien ? nazwaDnia(dzien) : null;
  const nowe = st.raporty.filter((r) => r.nowy).length;
  const pusto = !kal.rodzaje.length && kal.wczytany;

  // pierwsze wejście: brief, filtry i wpisy stają razem; przy zmianie dnia poprzedni stoi, aż przyjdzie następny
  const gotowy = (kal.wczytany && st.dzien) || st.blad;
  const podsumowanie = st.dzien === dzien && st.raporty.length
    ? `${T("rap.w_dniu", { n: st.raporty.length })}${nowe > 0 ? ` · ${T("rap.nowe", { n: nowe })}` : ""}` : null;
  return html`<section class="j-rap is-historia" aria-label=${T("rap.tytul")}>
    <${NaglowekWidoku} ikona=${IKONY_WIDOKOW.aktualizacje} tytul=${T("rap.tytul")} opis=${podsumowanie}>
      ${nd && html`<div class="j-rap-nawig">
        <${Przycisk} rodzaj="cichy" ikona="x" etykieta=${T("rap.lista_tip")} data-lista="" onClick=${() => Trasa.idz({ widok: "aktualizacje" })}/>
        ${trasa.dzien && trasa.dzien !== ostatni && html`<${Przycisk} rodzaj="cichy" maly klasa="j-rap-najnowsze" podpowiedz=${T("rap.najnowsze_tip")}
          onClick=${() => Trasa.idz({ widok: "aktualizacje", historia: true, rodzaj: rodzaj || undefined })}>${T("rap.najnowsze")}</${Przycisk}>`}
        <${Przycisk} rodzaj="cichy" ikona="back" etykieta=${T("rap.poprzedni")} disabled=${!poprzedni} onClick=${() => idzDo(poprzedni)}/>
        <button type="button" class="j-rap-data" aria-expanded=${String(kalOtwarty)} aria-controls="jarvo-aktualizacje-bok" onClick=${() => setKalOtwarty(!kalOtwarty)}>
          <b>${nd.glowna}</b>${nd.pod && html`<small>${nd.pod}</small>`}<${Ikona} n="down" r=${14} klasa="j-rap-data-i"/></button>
        <${Przycisk} rodzaj="cichy" ikona="right" etykieta=${T("rap.nastepny")} disabled=${!nastepny} onClick=${() => idzDo(nastepny)}/>
      </div>`}
    </${NaglowekWidoku}>
    <div class="j-rap-tresc" ref=${lista}><div class="j-rap-uklad"><div class="j-rap-glowna">
      ${gotowy && st.brief && html`<${BriefDnia} key=${st.dzien} b=${st.brief}/><h2 class="j-rap-wpisy">${T("brief.wpisy")}<${Oryginal} tekst=${st.raporty.map((r) => r.sedno).join(" ")}/></h2>`}
      ${gotowy && rodzaje.length > 0 && html`<div class="j-rap-gora"><${Rodzaje} rodzaje=${rodzaje} rodzaj=${rodzaj} dzien=${dzien} wpisy=${kal.wpisy} kolory=${kolory}/></div>`}
      ${!gotowy ? html`<${LadujeAkt}/>` : html`<div class=${cx("j-rap-dzien", szeroki && "is-szeroki")}>
        <div class="j-rap-lista">
          ${widoczne.map((g) => html`<${Raport} key=${g.temat} r=${g.r} starsze=${g.starsze} rozmowca=${rozmowcaRaportu(g.r)} kolor=${kolory[g.rodzaj]}
            szeroki=${szeroki} wybranyId=${wybrany && wybrany.id} onWybierz=${setWybranyId}/>`)}
          ${powtorki.length > 0 && html`<${Zwiniete} tytul=${T("rap.powtorki", { n: powtorki.length })}>
            <ul>${powtorki.map((r) => html`<li key=${r.id}><time>${Czas.godzina(r.ts)}</time><span><b>${nazwaRaportu(r.profil, r.rodzaj)}</b>${r.sedno || ""}</span></li>`)}</ul></${Zwiniete}>`}
          ${st.blad && html`<p class="j-pasek-pusto" role="alert">${st.blad}
            <button type="button" class="j-link" onClick=${() => wczytajDzien()}>${T("ui.ponow")}</button></p>`}
          ${!st.blad && !st.laduje && !st.raporty.length && (pusto
            ? html`<${Pusto} ikona="repeat" tytul=${T("rap.pusto")}/>`
            : html`<${Pusto} ikona="repeat" tytul=${T(rodzaj ? "rap.dzien_pusto_rodzaj" : "rap.dzien_pusto")}>
                ${ostatni && ostatni !== dzien && html`<button type="button" class="j-link" onClick=${() => Trasa.idz({ widok: "aktualizacje", historia: true, rodzaj: rodzaj || undefined })}>${T("rap.najnowsze_tip")} →</button>`}
              </${Pusto}>`)}
          ${st.laduje && !st.raporty.length && html`<p class="j-pasek-pusto"><${Spinner}/></p>`}
        </div>
        ${wybrany && html`<${RaportPelny} key=${wybrany.id} r=${wybrany} rozmowca=${rozmowcaRaportu(wybrany)} kolor=${kolory[kluczGrupy(wybrany)]}/>`}
      </div>`}
    </div>
      <aside class=${cx("j-rap-bok", kalOtwarty && "is-otwarty")} id="jarvo-aktualizacje-bok">
        <${Kalendarz} miesiac=${miesiac} wybrany=${dzien} dni=${dni} briefy=${rodzaj ? null : briefy} idzDo=${idzDo} dzis=${dzis} kolory=${kolory}/></aside>
    </div></div>
  </section>`;
}

const Aktualizacje = ({ trasa }) => (!trasa.historia && trasa.dzien && trasa.rodzaj === "brief" ? html`<${Lista} key="brief" dzienBriefu=${trasa.dzien}/>` : trasa.historia || trasa.dzien || trasa.rodzaj ? html`<${Historia} trasa=${trasa}/>` : html`<${Lista}/>`);

// rdzeń montuje widok przez Zasoby.wez("Aktualizacje") po wczytaniu pakietu (docs/HQ.md „Pakiety”)
if (typeof Zasoby !== "undefined" && Zasoby.daj) Zasoby.daj({ Aktualizacje, kluczDnia, granicyDnia, siatkaMiesiaca, dniKalendarza, cytatRaportu });
