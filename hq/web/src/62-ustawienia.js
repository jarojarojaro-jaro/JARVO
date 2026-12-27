// Strona Ustawień (centrum §2.4, docs/HQ.md „Aplikacja”): #/ustawienia[/<sekcja>[/<pod>]], wejście kołem zębatym,
// Ctrl/⌘+, i pozycją pod rozmówcami. Sekcje: Rozmówcy (kafle), Model (Klucze i Modele jako
// osadzone strony Hermesa), Użycie (konta modeli i ich limity), Powiadomienia, Dostęp (panel w sieci, tylko odczyt),
// Wygląd (motyw i palety Fosforu), Język,
// Zespół, Eksport (rozmowy do pobrania) i System (aktualizacja, wylogowanie, klasyczny panel, wersja, skróty).
// Szeroko: nawigacja z lewej i treść; na telefonie (390 px) lista sekcji, potem sekcja z „Wróć”.

Object.assign(SLOWNIK.pl, {
  "ui.otworz": "Otwórz", "szuflada.tytul": "Ustawienia", "szuflada.konto": "Konto", "szuflada.pelne_okno": "Otwórz w pełnym oknie",
  "szuflada.motyw": "Motyw", "szuflada.jezyk_opis": "Język zmienia się też w klasycznym panelu. Agenci przełączą się po zakończeniu bieżącej pracy.", "szuflada.wyloguj": "Wyloguj",
  "szuflada.wyloguj_opis": "Kończy sesję w tej przeglądarce", "szuflada.bez_logowania": "Bez logowania na tym komputerze",
  "szuflada.bez_logowania_opis": "Połączenie lokalne nie wymaga hasła ani wylogowania.",
  "szuflada.klasyczny": "Klasyczny panel", "szuflada.klasyczny_opis": "Starsze, techniczne widoki: sesje, logi, konfiguracja",
  "szuflada.skroty": "Skróty klawiszowe", "szuflada.wersja": "Wersja Jarva", "szuflada.wersja_opis": "Przyda się, gdy zgłaszasz problem.",
  "szuflada.skroty_pokaz": "Pokaż skróty klawiszowe", "akt.tytul": "Aktualizacja", "akt.aktualna": "Masz najnowszą wersję.",
  "akt.galaz": "Gałąź {galaz}: {z} → {na}", "akt.aktualizuj": "Aktualizuj", "akt.teraz": "Aktualizuj teraz",
  "akt.gdy_skoncza": "Zaktualizuj, gdy skończą", "akt.anuluj_czekanie": "Anuluj czekanie", "akt.okno_t": "Agenci pracują",
  "akt.okno_co_dalej": "„Zaktualizuj, gdy skończą”: Jarvo poczeka, aż agenci skończą, i sam zacznie aktualizację. Czekanie możesz anulować w Ustawienia › System.",
  "akt.ostatnia_proba": "Ostatnia próba: {opis}",
  "akt.pracuje": { one: "Pracuje {n} agent, aktualizacja przerwie jego pracę.", few: "Pracują {n} agenci, aktualizacja przerwie ich pracę.", many: "Pracuje {n} agentów, aktualizacja przerwie ich pracę.", other: "Pracuje {n} agenta, aktualizacja przerwie ich pracę." },
  "akt.czeka_opis": "Jarvo zaktualizuje się sam, gdy przez pół minuty nikt nie będzie pracował. Nowe wiadomości możesz wysyłać jak zwykle.",
  "akt.utknela": "Pomocnik aktualizacji nie odzywa się od {min} min (zamknięty terminal albo WSL, restart komputera). Poprzednia wersja dalej działa. Uruchom go poleceniem poniżej i kliknij „Spróbuj ponownie”.",
  "akt.offline": "Pomocnik aktualizacji nie działa, więc Jarvo nie sprawdzi nowych wersji. Uruchom go poleceniem poniżej.",
  "akt.na_serwerze": "Na serwerze", "akt.zrobiona": "Zaktualizowano do {wersja}. Odśwież stronę, gdy skończysz pisać.",
});
Object.assign(SLOWNIK.en, {
  "ui.otworz": "Open", "szuflada.tytul": "Settings", "szuflada.konto": "Account", "szuflada.pelne_okno": "Open in a full window",
  "szuflada.motyw": "Theme", "szuflada.jezyk_opis": "The classic dashboard switches language too. Agents switch after they finish their current work.", "szuflada.wyloguj": "Log out",
  "szuflada.wyloguj_opis": "Ends the session in this browser", "szuflada.bez_logowania": "No sign-in on this computer",
  "szuflada.bez_logowania_opis": "This local connection needs no password or logout.",
  "szuflada.klasyczny": "Classic dashboard", "szuflada.klasyczny_opis": "Older technical views: sessions, logs, configuration",
  "szuflada.skroty": "Keyboard shortcuts", "szuflada.wersja": "Jarvo version", "szuflada.wersja_opis": "Useful when you report a problem.",
  "szuflada.skroty_pokaz": "Show keyboard shortcuts", "akt.tytul": "Update", "akt.aktualna": "You have the latest version.",
  "akt.galaz": "Branch {galaz}: {z} → {na}", "akt.aktualizuj": "Update", "akt.teraz": "Update now",
  "akt.gdy_skoncza": "Update when they finish", "akt.anuluj_czekanie": "Cancel waiting", "akt.okno_t": "Agents are working",
  "akt.okno_co_dalej": "“Update when they finish”: Jarvo waits until the agents finish and then updates by itself. You can cancel the wait in Settings › System.",
  "akt.ostatnia_proba": "Last attempt: {opis}",
  "akt.pracuje": { one: "{n} agent is working, the update will interrupt that work.", other: "{n} agents are working, the update will interrupt their work." },
  "akt.czeka_opis": "Jarvo updates itself once nobody has been working for half a minute. You can keep sending messages as usual.",
  "akt.utknela": "The update helper has been silent for {min} min (closed terminal or WSL, a reboot). The previous version keeps running. Start it with the command below and click “Try again”.",
  "akt.offline": "The update helper is not running, so Jarvo cannot check for new versions. Start it with the command below.",
  "akt.na_serwerze": "On a server", "akt.zrobiona": "Updated to {wersja}. Reload the page when you finish typing.",
});

/* === Teksty Ustawień w obu językach z pakietem „ustawienia” (28.11: poza rdzeniem, budżet gzip) === */
Object.assign(SLOWNIK.pl, {
  "zespol.p1": "Piszesz do Jarva. On rozdziela pracę między agentów i pilnuje, żeby była zrobiona.", "zespol.p2": "Chcesz napisać prosto do agenta? Zacznij wiadomość od @uchwytu albo wybierz go w „Do:”. To działa na jedną wiadomość, następna idzie znowu do Jarva.", "zespol.p3": "Gdy agent potrzebuje Twojej zgody, zobaczysz kartę w rozmowie i na ekranie startu w „Czeka na Ciebie”.",
  "zespol.agenci": "Agenci", "zespol.napisz": "Napisz", "zespol.napisz_do": "Napisz do: {agent}",
  "ust.rozmowcy": "Rozmówcy", "ust.rozmowcy_opis": "Stałe rozmowy z lewej kolumny.",
  "ust.model": "Model", "ust.model_opis": "Klucze dostawców i modele, na których pracują agenci.",
  "ust.mozg": "Mózg floty", "ust.mozg_opis": "Konto ChatGPT, klucz API dowolnego dostawcy albo własne narzędzie z subskrypcją. Cała flota przejdzie na wybrany model.",
  "ust.mozg_gotowy": "Zapisano dostawcę: {nazwa}",
  "ust.powiadomienia": "Powiadomienia", "ust.powiadomienia_opis": "Gdy rozmówca czeka na Ciebie albo kończy długą pracę.",
  "ust.dostep": "Dostęp", "ust.dostep_opis": "Panel w sieci prywatnej (Tailscale): adres i stan nasłuchu.",
  "ust.wyglad": "Wygląd", "ust.wyglad_opis": "Motyw i paleta kolorów panelu na tym urządzeniu.",
  "ust.jezyk": "Język", "ust.jezyk_opis": "Język panelu i klasycznych stron.",
  "ust.jezyk_blad": "Agenci nie przeszli na język {jezyk}. Spróbuj ponownie.",
  "ust.jezyk_czeka": "Agenci czekają na przejście na język {jezyk}.",
  "ust.jezyk_na_pl": "polski", "ust.jezyk_na_en": "angielski",
  "ust.zespol": "Zespół", "ust.zespol_opis": "Kto co robi i jak pisać do agenta wprost.",
  "ust.system": "System", "ust.system_opis": "Aktualizacja, konto, klasyczny panel, wersja i skróty.",
  "ust.zaplecze_omp": "terminal (omp)", "ust.zaplecze_hermes": "Hermes",
  "ust.powiadomienia_przegladarki": "Powiadomienia przeglądarki",
  "ust.zgoda_default": "Przeglądarka zapyta o zgodę po włączeniu.", "ust.zgoda_granted": "Zgoda przeglądarki jest.",
  "ust.zgoda_denied": "Przeglądarka blokuje powiadomienia. Zezwól w ustawieniach strony.", "ust.zgoda_brak": "Ta przeglądarka nie ma powiadomień.",
  "ust.dzwiek": "Dźwięk", "ust.dzwiek_opis": "Krótki sygnał, gdy przychodzi odpowiedź.",
  "ust.podglad_sam": "Otwieraj podgląd sam",
  "ust.podglad_sam_opis": "Gdy agent pracuje na telefonie albo w Komputerze, podgląd na żywo otwiera się bez klikania.",
  "ust.dostep_ok": "Panel w sieci działa", "ust.dostep_wyl": "Panel w sieci wyłączony", "ust.dostep_blad": "Panel w sieci: błąd",
  "ust.dostep_czeka": "Panel w sieci uruchamia się", "ust.dostep_brak": "Brak danych o dostępie",
  "ust.dostep_klucz": "Klucz jednorazowy do logowania z telefonu wydasz poleceniem:",
  "ust.paleta": "Paleta", "ust.paleta_opis": "Fosfor to monochromatyczny terminal z 1982 roku: jeden kolor na ciemnym tle.",
  "ust.uzycie": "Użycie", "ust.uzycie_opis": "Podłączone konta modeli i ile limitu już zużyły.",
  "uz.wczytuje": "Sprawdzam konta…", "uz.sprawdzone": "Stan z {godzina}", "uz.bez_liczb": "Podłączone, dostawca nie podaje zużycia.", "uz.nie_dziala": "Konto nie działa: {powod}.",
  "uz.blad_odczytu": "Nie udało się odczytać zużycia ({powod}). Odśwież, aby sprawdzić ponownie.",
  "uz.zalogowany": "Zalogowany, model {model}. Dostawca nie podaje zużycia.", "uz.brak": "Nie widzę podłączonego konta modelu. Podłączysz je w sekcji Model.",
  "uz.blad": "Nie udało się sprawdzić kont. Spróbuj odświeżyć.", "uz.uwaga": "Pasek limitu pod rozmową pokazuje konto, na którym pracuje ten rozmówca.",
  "ust.eksport": "Eksport", "ust.eksport_opis": "Rozmowy do pobrania jako pliki Markdown.",
  "eks.kogo": "Czyje rozmowy", "eks.tylko_jarvo": "Tylko Jarvo", "eks.wszyscy": "Wszyscy", "eks.rozmowca": "stała rozmowa",
  "eks.agent": "rozmowy, w których brał udział", "eks.pozostale": "Także pozostałe rozmowy",
  "eks.pozostale_opis": "Rozmowy spoza stałych rozmówców, także z Archiwum. Kosz zostaje.", "eks.pobierz": "Pobierz",
  "eks.trwa": "Przygotowuję plik…", "eks.wynik": "Jedna rozmowa to plik .md, kilka to archiwum ZIP z plikiem .md na każdą rozmowę.",
  "eks.nic": "Zaznacz przynajmniej jedną pozycję.",
  "agent.nowy": "Nowy agent", "agent.dodaj": "Nowy agent",
  "agent.opis": "Agent dostaje własną stałą rozmowę w lewej kolumnie, swoją wiedzę i sprawy. Jarvo może też zlecać mu zadania. Zapis zostaje w Twoich danych i przetrwa aktualizacje.",
  "agent.nazwa": "Nazwa", "agent.rola": "Rola jednym zdaniem", "agent.rola_przyklad": "np. prowadzi kanał YouTube o technologii",
  "agent.instrukcja": "Instrukcja (opcjonalnie)", "agent.instrukcja_opis": "Jak ma pracować, czego unikać, przykłady. Możesz też wczytać plik.",
  "agent.z_pliku": "Instrukcja z pliku (.md, .txt)", "agent.plik_blad": "Nie udało się przeczytać pliku.",
  "agent.utworz": "Utwórz agenta", "agent.tworze": "Tworzę…",
  "agent.stan_czeka": "Agent zapisany. Jarvo doda go do zespołu, gdy agenci skończą bieżącą pracę.",
  "agent.stan_wdraza": "Dodaję agenta do zespołu. Panel za chwilę odświeży się sam.",
  "agent.stan_gotowe": "Gotowe: agent ma swoją rozmowę w lewej kolumnie.",
  "agent.stan_blad": "Nie udało się dodać agenta. Spróbuj jeszcze raz albo zapytaj Jarva.",
});
Object.assign(SLOWNIK.en, {
  "zespol.p1": "You write to Jarvo. He splits the work between the agents and makes sure it gets done.", "zespol.p2": "Want to write straight to an agent? Start the message with @handle or pick the agent in “To:”. It works for one message, the next one goes to Jarvo again.", "zespol.p3": "When an agent needs your approval, you'll see a card in the conversation and on the start screen under “Waiting for you”.",
  "zespol.agenci": "Agents", "zespol.napisz": "Write", "zespol.napisz_do": "Write to: {agent}",
  "ust.rozmowcy": "Partners", "ust.rozmowcy_opis": "Standing conversations from the left column.",
  "ust.model": "Model", "ust.model_opis": "Provider keys and the models the agents work on.",
  "ust.mozg": "Fleet brain", "ust.mozg_opis": "A ChatGPT account, an API key of any provider or your own tool with a subscription. The whole fleet moves to the chosen model.",
  "ust.mozg_gotowy": "Provider saved: {nazwa}",
  "ust.powiadomienia": "Notifications", "ust.powiadomienia_opis": "When a partner is waiting for you or finishes long work.",
  "ust.dostep": "Access", "ust.dostep_opis": "Panel on your private network (Tailscale): address and listener state.",
  "ust.wyglad": "Appearance", "ust.wyglad_opis": "Theme and colour palette of the panel on this device.",
  "ust.jezyk": "Language", "ust.jezyk_opis": "Language of the panel and the classic pages.",
  "ust.jezyk_blad": "The agents couldn't switch to {jezyk}. Try again.",
  "ust.jezyk_czeka": "The agents are waiting to switch to {jezyk}.",
  "ust.jezyk_na_pl": "Polish", "ust.jezyk_na_en": "English",
  "ust.zespol": "Team", "ust.zespol_opis": "Who does what and how to write to an agent directly.",
  "ust.system": "System", "ust.system_opis": "Update, account, classic panel, version and shortcuts.",
  "ust.zaplecze_omp": "terminal (omp)", "ust.zaplecze_hermes": "Hermes",
  "ust.powiadomienia_przegladarki": "Browser notifications",
  "ust.zgoda_default": "The browser will ask for permission when you turn this on.", "ust.zgoda_granted": "The browser allows notifications.",
  "ust.zgoda_denied": "The browser blocks notifications. Allow them in the site settings.", "ust.zgoda_brak": "This browser has no notifications.",
  "ust.dzwiek": "Sound", "ust.dzwiek_opis": "A short chime when a reply arrives.",
  "ust.podglad_sam": "Open the live view by itself",
  "ust.podglad_sam_opis": "When an agent works on a phone or the Computer, the live view opens without a click.",
  "ust.dostep_ok": "Panel on the network is up", "ust.dostep_wyl": "Panel on the network is off", "ust.dostep_blad": "Panel on the network: error",
  "ust.dostep_czeka": "Panel on the network is starting", "ust.dostep_brak": "No access data",
  "ust.dostep_klucz": "Issue a one-time key for signing in from a phone with:",
  "ust.paleta": "Palette", "ust.paleta_opis": "Phosphor is a monochrome 1982 terminal: one colour on a dark background.",
  "ust.uzycie": "Usage", "ust.uzycie_opis": "Connected model accounts and how much of their limit is used.",
  "uz.wczytuje": "Checking accounts…", "uz.sprawdzone": "As of {godzina}", "uz.bez_liczb": "Connected, the provider does not report usage.", "uz.nie_dziala": "This account is not working: {powod}.",
  "uz.blad_odczytu": "Could not read usage ({powod}). Refresh to check again.",
  "uz.zalogowany": "Signed in, model {model}. The provider does not report usage.", "uz.brak": "No connected model account. Connect one in the Model section.",
  "uz.blad": "Could not check the accounts. Try refreshing.", "uz.uwaga": "The limit bar under a conversation shows the account that partner works on.",
  "ust.eksport": "Export", "ust.eksport_opis": "Conversations to download as Markdown files.",
  "eks.kogo": "Whose conversations", "eks.tylko_jarvo": "Jarvo only", "eks.wszyscy": "Everyone", "eks.rozmowca": "standing conversation",
  "eks.agent": "conversations they took part in", "eks.pozostale": "Other conversations too",
  "eks.pozostale_opis": "Conversations outside the standing partners, Archive included. Trash stays out.", "eks.pobierz": "Download",
  "eks.trwa": "Preparing the file…", "eks.wynik": "One conversation is an .md file, several are a ZIP archive with an .md file per conversation.",
  "eks.nic": "Select at least one item.",
  "agent.nowy": "New agent", "agent.dodaj": "New agent",
  "agent.opis": "The agent gets its own standing conversation in the left column, its own knowledge and matters. Jarvo can hand it tasks too. It is saved in your data and survives updates.",
  "agent.nazwa": "Name", "agent.rola": "Role in one sentence", "agent.rola_przyklad": "e.g. runs a YouTube channel about technology",
  "agent.instrukcja": "Instructions (optional)", "agent.instrukcja_opis": "How it should work, what to avoid, examples. You can also load a file.",
  "agent.z_pliku": "Instructions from a file (.md, .txt)", "agent.plik_blad": "Could not read the file.",
  "agent.utworz": "Create agent", "agent.tworze": "Creating…",
  "agent.stan_czeka": "Agent saved. Jarvo will add it to the team when the agents finish their current work.",
  "agent.stan_wdraza": "Adding the agent to the team. The panel will refresh by itself in a moment.",
  "agent.stan_gotowe": "Done: the agent has its own conversation in the left column.",
  "agent.stan_blad": "Could not add the agent. Try again or ask Jarvo.",
});
/* === koniec Ustawień === */

const SEKCJE_USTAWIEN = [
  { id: "rozmowcy", ikona: "msg" },
  { id: "model", ikona: "cpu" },
  { id: "uzycie", ikona: "bolt" },
  { id: "powiadomienia", ikona: "alert" },
  { id: "dostep", ikona: "globe" },
  { id: "wyglad", ikona: "palette" },
  { id: "jezyk", ikona: "book" },
  { id: "zespol", ikona: "users" },
  { id: "eksport", ikona: "dl" },
  { id: "system", ikona: "wrench" },
];
// palety Fosforu z branding/fosfor/palettes.yaml (test pilnuje zgodności); kolory dają zmienne --j-* w style.css
const PALETY = [
  { id: "jarvo", kolor: "#F5F4F0", pl: "TARS · grafit", en: "TARS · graphite" },
  { id: "fosfor", kolor: "#89cff0", pl: "Fosfor · błękit", en: "Phosphor · blue" },
  { id: "fosfor-bursztyn", kolor: "#ffb000", pl: "Fosfor · bursztyn", en: "Phosphor · amber" },
  { id: "fosfor-zielen", kolor: "#41ff7a", pl: "Fosfor · zieleń", en: "Phosphor · green" },
  { id: "fosfor-biel", kolor: "#eef3ff", pl: "Fosfor · biel", en: "Phosphor · white" },
];
const ZALADOWANO_S = Date.now() / 1000;
const OSADZONE = { klucze: "/env", modele: "/models" };

// strona Hermesa w ramce (data-jarvo-embed: bez menu Hermesa); Esc w ramce wraca do sekcji
function Osadzona({ sciezka, tytul, onEsc }) {
  const ref = useRef(null);
  const zaladowana = () => {
    try {
      ref.current.contentDocument.addEventListener("keydown", (e) => { if (e.key === "Escape") onEsc(); });
    } catch (_) { /* inna domena: bez mostu Esc */ }
  };
  return html`<iframe class="j-osadzona" ref=${ref} src=${basePath() + sciezka} title=${tytul} data-jarvo-embed="" onLoad=${zaladowana}></iframe>`;
}

const Wiersz = ({ ikona, tytul, opis, children }) => html`<div class="j-wiersz">
  ${ikona && html`<span class="j-wiersz-i"><${Ikona} n=${ikona}/></span>`}
  <span class="j-wiersz-t"><b>${tytul}</b>${opis && html`<small>${opis}</small>`}</span>${children}</div>`;

function Wybor({ etykieta, wartosc, opcje, onWybierz, disabled = false }) {
  return html`<div class="j-wybor" role="group" aria-label=${etykieta}>${opcje.map(([v, tekst]) => html`<button type="button"
    key=${v} aria-pressed=${String(v === wartosc)} disabled=${disabled} onClick=${() => onWybierz(v)}>${tekst}</button>`)}</div>`;
}
// Zespół: krótko, jak to działa, i lista agentów (figurka, rola, @uchwyt, „Napisz” = nowa rozmowa z tym agentem)
function SekcjaZespol() {
  const agenci = useSklep((s) => s.agenci);
  const kolejnosc = useSklep((s) => s.kolejnosc);
  const wlasni = useSklep((s) => !!(s.funkcje && s.funkcje.agenci_wlasni));
  const lista = kolejnosc.map((n) => agenci[n]).filter((a) => a && a.stan !== "archiwum");
  // nowa rozmowa (wyjście ze strony Ustawień); fokus w kompozytorze startu, „Do:” ten agent (Jarvo też: inaczej
  // zapamiętana „Zwykła rozmowa” wzięłaby wiadomość do Jarva)
  const napisz = (a) => { Fokus.odloz("kompozytor"); Trasa.idz({ widok: "nowa", agent: a.name }); };
  return html`<h3>${T("ust.zespol")}</h3><p class="j-sz-lead">${T("zespol.p1")}</p>
    <p class="j-sz-uwaga">${T("zespol.p2")}</p><p class="j-sz-uwaga">${T("zespol.p3")}</p>
    <p class="j-sz-sub">${T("zespol.agenci")}</p>
    <ul class="j-karta j-zespol-l">${lista.map((a) => html`<li key=${a.name} data-agent=${a.name}>
      <${Awatar} agent=${a} r=${30}/><span class="j-zespol-t"><b>${nazwaAgenta(a.name)}${a.handle ? html` <small>@${a.handle}</small>` : ""}</b>
      <small>${rolaAgenta(a)}</small></span>
      <${Przycisk} maly rodzaj="cichy" etykieta=${T("zespol.napisz_do", { agent: nazwaAgenta(a.name) })} onClick=${() => napisz(a)}>${T("zespol.napisz")}</${Przycisk}></li>`)}</ul>
    ${wlasni && html`<${NowyAgent}/>`}`;
}

// Nowy agent (1.12, GET i POST /app/agenci, rust/jarvo-logika-instalacji/src/agenci.rs): nazwa, rola i instrukcja (tekst albo plik .md/.txt).
// Serwer zapisuje agenta w danych właściciela i zleca wdrożenie floty; stan odświeżany co 10 s, dopóki trwa.
const AGENT_PUSTY = { nazwa: "", rola: "", instrukcja: "" };
const trwaWdrozenie = (d) => !!(d && d.wdrozenie && ["czeka", "wdraza"].includes(d.wdrozenie.stan));
function NowyAgent() {
  const [d, setD] = useState(null);
  const [f, setF] = useState(AGENT_PUSTY);
  const [wysyla, setWysyla] = useState(false);
  const [blad, setBlad] = useState("");
  const wczytaj = () => zadanie("GET", "/app/agenci").then(setD, () => {});
  useEffect(() => { wczytaj(); }, []);
  useEffect(() => {
    if (!trwaWdrozenie(d)) return undefined;
    const t = setTimeout(wczytaj, 10000);
    return () => clearTimeout(t);
  }, [d]);
  const pole = (k) => (e) => setF({ ...f, [k]: e.currentTarget.value });
  const plik = (e) => {
    const p = e.currentTarget.files && e.currentTarget.files[0];
    if (p) p.text().then((t) => setF((x) => ({ ...x, instrukcja: t })), () => setBlad(T("agent.plik_blad")));
  };
  const utworz = async (e) => {
    e.preventDefault();
    setWysyla(true); setBlad("");
    try { setD(await zadanie("POST", "/app/agenci", f)); setF(AGENT_PUSTY); } catch (er) { setBlad(er.tekst ? er.tekst() : String(er)); }
    setWysyla(false);
  };
  const w = (d && d.wdrozenie) || {};
  return html`<p class="j-sz-sub">${T("agent.nowy")}</p>
    <form class="j-karta j-agent-f" onSubmit=${utworz}>
      <p class="j-sz-uwaga">${T("agent.opis")}</p>
      <label><span>${T("agent.nazwa")}</span><input type="text" maxlength="40" required value=${f.nazwa} onInput=${pole("nazwa")}
        placeholder="FutureDoze"/></label>
      <label><span>${T("agent.rola")}</span><input type="text" maxlength="200" required value=${f.rola} onInput=${pole("rola")}
        placeholder=${T("agent.rola_przyklad")}/></label>
      <label><span>${T("agent.instrukcja")}</span><textarea rows="6" value=${f.instrukcja} onInput=${pole("instrukcja")}
        placeholder=${T("agent.instrukcja_opis")}></textarea></label>
      <label class="j-agent-plik"><span>${T("agent.z_pliku")}</span><input type="file" accept=".md,.txt,text/plain,text/markdown" onChange=${plik}/></label>
      ${blad && html`<p class="j-agent-blad" role="alert">${blad}</p>`}
      <div><${Przycisk} type="submit" disabled=${wysyla}>${T(wysyla ? "agent.tworze" : "agent.utworz")}</${Przycisk}></div>
    </form>
    ${d && d.agenci && d.agenci.length > 0 && html`<ul class="j-karta j-agent-l">${d.agenci.map((a) => html`<li key=${a.name}>
      <b>${a.title} <small>@${a.handle}</small></b><small>${a.rola}</small></li>`)}</ul>`}
    ${w.stan && html`<p class="j-sz-uwaga" role="status">${T(`agent.stan_${w.stan}`)}${w.opis ? ` (${w.opis})` : ""}</p>`}`;
}
// „Kopiuj” do schowka (polecenia pomocnika, adres panelu w Dostępie)
function KopiujKod({ kod }) {
  const [ok, setOk] = useState(false);
  const kopiuj = async () => {
    try { await copyText(kod); setOk(true); setTimeout(() => setOk(false), 1500); } catch (_) { /* bez schowka */ }
  };
  return html`<${Przycisk} maly rodzaj="cichy" onClick=${kopiuj}>${T(ok ? "md.skopiowano" : "md.kopiuj")}</${Przycisk}>`;
}
// polecenie do skopiowania (pomocnik aktualizacji): opis, kod, „Kopiuj”
const Polecenie = ({ etykieta, kod }) => html`<div class="j-polecenie"><small>${etykieta}</small><code>${kod}</code>
  <${KopiujKod} kod=${kod}/></div>`;
// rada serwera, gdy pomocnik aktualizacji nie odpowiada: zdanie i polecenie do skopiowania
const RadaPomocnika = ({ rada }) => rada && html`<div class="j-polecenia">
  <${Polecenie} etykieta=${L(rada.komunikat, rada.komunikat_en)} kod=${rada.polecenie}/></div>`;

// ---- System › Aktualizacja (spec §15.3). Przy pracy agentów (praca.json silnika) „Aktualizuj” pyta w oknie: „Zaktualizuj,
// gdy skończą” (domyślny fokus; update-request dopiero po 30 s bez pracy), „Aktualizuj teraz” albo „Anuluj”. Okno stoi
// w korzeniu aplikacji (sklep.okno_aktualizacji, 90-app.js), bo pod oknem cały układ z tym widokiem dostaje inert.
// Czekająca aktualizacja ma „Aktualizuj teraz” i „Anuluj czekanie”; karta kanbana w toku zamienia „teraz” na czekanie
// (POST /update odpowiada gdy: wolne). Odmowa albo błąd ostatniej próby (update.json `error`) stoi pod stanem.
// Nowa wersja: pasek „Odśwież”; sama odświeża się tylko karta schowana i bezczynna (useNowaWersja w 90-app.js).
function OknoAktualizacji() {
  const a = useSklep((s) => s.aktualizacja) || {};
  const praca = { aktywne: 0, opis: [], ...(a.praca || {}) };
  const zamknij = () => sklep.ustaw({ okno_aktualizacji: false });
  const wybierz = (gdy) => { zamknij(); akcje.aktualizuj("update", gdy); };
  return html`<${Okno} tytul=${T("akt.okno_t")} onZamknij=${zamknij} klasa="j-okno-akt" stopka=${html`
      <${Przycisk} rodzaj="cichy" data-akcja="anuluj" onClick=${zamknij}>${T("ui.anuluj")}</${Przycisk}>
      <${Przycisk} data-akcja="teraz" onClick=${() => wybierz("teraz")}>${T("akt.teraz")}</${Przycisk}>
      <${Przycisk} rodzaj="mocny" data-fokus="" data-akcja="wolne" onClick=${() => wybierz("wolne")}>${T("akt.gdy_skoncza")}</${Przycisk}>`}>
    <p class="j-okno-p" data-praca=${praca.aktywne}>${T("akt.pracuje", { n: praca.aktywne })}</p>
    ${praca.opis.length > 0 && html`<ul class="j-akt-opis">${praca.opis.map((o, i) => html`<li key=${i}>${o}</li>`)}</ul>`}
    <p class="j-okno-p">${T("akt.okno_co_dalej")}</p>
  </${Okno}>`;
}

function Aktualizacja() {
  const a = useSklep((s) => s.aktualizacja) || {};
  const [trwa, setTrwa] = useState(false);
  useEffect(() => { akcje.wczytajAktualizacje(); }, []);
  const praca = { aktywne: 0, opis: [], ...(a.praca || {}) };
  const teraz = async () => { setTrwa(true); await akcje.aktualizuj("update", "teraz"); setTrwa(false); };
  // świeży stan przed decyzją: liczba pracujących z praca.json (silnik odświeża go przy każdej zmianie)
  const aktualizuj = async () => {
    setTrwa(true);
    await akcje.wczytajAktualizacje();
    setTrwa(false);
    const st = sklep.stan().aktualizacja || {};
    if (((st.praca || {}).aktywne || 0) > 0) sklep.ustaw({ okno_aktualizacji: true });
    else teraz();
  };
  const odwolaj = async () => { setTrwa(true); await akcje.aktualizuj("cancel"); setTrwa(false); };
  const aktualizuje = a.state === "updating" || (a.pending && !["done", "stalled", "failed"].includes(a.state));
  const zrobiona = a.state === "done" && (a.finished_at || 0) > ZALADOWANO_S;
  let stan, akcjeSekcji = null;
  if (aktualizuje) stan = html`<p class="j-akt-stan is-trwa" role="status"><${Spinner}/><span>${T("akt.trwa")}</span></p>`;
  else if (a.po_pracy) {
    stan = html`<p class="j-akt-stan is-czeka" role="status"><${Ikona} n="alert" r=${16}/><span>${T("akt.czeka", { n: praca.aktywne })}</span></p>
      <p class="j-sz-uwaga">${T("akt.czeka_opis")}</p>`;
    akcjeSekcji = html`<${Przycisk} data-akcja="teraz" disabled=${trwa} onClick=${teraz}>${T("akt.teraz")}</${Przycisk}>
      <${Przycisk} rodzaj="cichy" data-akcja="nie" disabled=${trwa} onClick=${odwolaj}>${T("akt.anuluj_czekanie")}</${Przycisk}>`;
  } else if (zrobiona) stan = html`<p class="j-akt-stan is-ok" role="status"><${Ikona} n="check" r=${16}/><span>${T("akt.zrobiona", { wersja: a.current || "" })}</span></p>`;
  else if (a.state === "stalled" || a.state === "failed") {
    stan = html`<p class="j-akt-stan is-zle" role="status"><${Ikona} n="alert" r=${16}/><span>${a.state === "stalled"
      ? T("akt.utknela", { min: Math.round((a.silent_for || 0) / 60) }) : T("akt.nieudana")}</span></p>
      ${a.state === "stalled" && html`<${RadaPomocnika} rada=${a.rada}/>`}`;
    akcjeSekcji = html`<${Przycisk} rodzaj="mocny" data-akcja="aktualizuj" disabled=${trwa} onClick=${aktualizuj}>${T("ui.ponow")}</${Przycisk}>`;
  } else if (!a.online) stan = html`<p class="j-akt-stan" role="status"><span>${T("akt.offline")}</span></p><${RadaPomocnika} rada=${a.rada}/>`;
  else if ((a.behind || 0) > 0) {
    stan = html`<p class="j-akt-stan is-nowa" role="status"><${Ikona} n="up" r=${16}/><span>${T("akt.dostepna", { n: a.behind })}</span></p>
      ${a.branch && a.current && a.latest && a.current !== a.latest && html`<p class="j-sz-uwaga">${T("akt.galaz", { galaz: a.branch, z: a.current, na: a.latest })}</p>`}`;
    akcjeSekcji = html`<${Przycisk} rodzaj="mocny" data-akcja="aktualizuj" disabled=${trwa} onClick=${aktualizuj}>${T("akt.aktualizuj")}</${Przycisk}>`;
  } else stan = html`<p class="j-akt-stan is-ok" role="status"><${Ikona} n="check" r=${16}/><span>${T("akt.aktualna")}</span></p>`;
  return html`
<p class="j-sz-sub">${T("akt.tytul")}</p>
    <div class="j-karta j-akt" data-stan=${a.po_pracy ? "czeka" : aktualizuje ? "trwa" : a.state || "brak"}>${stan}
      ${a.error && !aktualizuje && html`<p class="j-sz-uwaga" data-blad="">${T("akt.ostatnia_proba", { opis: (!isPL() && a.error_en) || a.error })}</p>`}
      ${akcjeSekcji && html`<div class="j-sz-akcje">${akcjeSekcji}</div>`}</div>`;
}

// przełącznik wł./wył. (role=switch: Spacja i Enter z przycisku)
function Przelacznik({ wl, etykieta, onZmien, ...reszta }) {
  return html`<button type="button" role="switch" class="j-ust-sw" aria-checked=${String(!!wl)} aria-label=${etykieta}
    onClick=${() => onZmien(!wl)} ...${reszta}><span aria-hidden="true"></span></button>`;
}

const Naglowek = ({ id }) => html`<h3 tabindex="-1">${T(`ust.${id}`)}</h3><p class="j-sz-lead">${T(`ust.${id}_opis`)}</p>`;

// Rozmówcy: kafel na rozmówcę (stan, zaplecze)
function SekcjaRozmowcy() {
  const rozmowcy = useSklep((s) => s.rozmowcy) || [];
  const wlasni = useSklep((s) => !!(s.funkcje && s.funkcje.agenci_wlasni));
  return html`<${Naglowek} id="rozmowcy"/>
    ${wlasni && html`<div><${Przycisk} maly ikona="plus" onClick=${() => Trasa.idz({ widok: "ustawienia", sekcja: "zespol" })}>
      ${T("agent.dodaj")}</${Przycisk}></div>`}
    ${rozmowcy.length === 0 ? html`<p class="j-sz-uwaga">${T("rozm.brak")}</p>` : html`<ul class="j-ust-kafle">${rozmowcy.map((r) => html`
      <li key=${r.klucz} class=${cx("j-ust-kafel", `is-${stanRozmowcy(r)}`)} data-rozmowca=${r.klucz}>
        <a class="j-ust-kafel-t" href=${Trasa.zbuduj({ widok: "rozmowca", rozmowca: r.klucz })}>
          <b>${nazwaRozmowcy(r)}</b><small>${slowoStanu(r)} · ${r.zaplecze === "omp" ? T("ust.zaplecze_omp") : T("ust.zaplecze_hermes")}</small></a>
      </li>`)}</ul>`}`;
}

// Model: Klucze i Modele (osadzone strony Hermesa) i karta „Mózg floty” (ta sama co w pierwszym spotkaniu, pakiet
// „poznajmy”: ChatGPT, klucz API dowolnego dostawcy Hermesa, własne narzędzie z subskrypcją); klasaBledu (15-os.js)
// prowadzi tu z błędu klucza albo modelu
function PotwierdzenieMozgu({ mozg, zmien, idz }) {
  const ref = useRef(null);
  const [plan, setPlan] = useState(null);
  useEffect(() => {
    ref.current.focus({ preventScroll: true });
    ref.current.scrollIntoView({ block: "center" });
    let trwa = true;
    const id = mozg.dostawca === "commandcode-anthropic" ? "commandcode" : mozg.dostawca;
    Zasoby.wez("limityPoZapisie")?.(null);
    api.limity(true).then((r) => {
      if (!trwa) return;
      Zasoby.wez("limityPoZapisie")?.(r);
      setPlan(r.plany?.hermes?.[id] || "");
    }, () => { if (trwa) setPlan(""); });
    return () => { trwa = false; };
  }, [mozg]);
  return html`<div class="j-sz-zapis" ref=${ref} tabIndex="-1">
    <div role="status"><strong><${Ikona} n="check" r=${18}/>${T("ust.mozg_gotowy", { nazwa: mozg.nazwa })}</strong>
      <p>${plan === null ? L("Sprawdzam plan Hermesa…", "Checking the Hermes plan…")
        : plan ? L(`Plan Hermesa: ${plan}`, `Hermes plan: ${plan}`)
        : L("Hermes: brak potwierdzenia planu. Zapis nie potwierdza dostępności kredytów.", "Hermes: plan unconfirmed. Saving does not confirm available credits.")}</p></div>
    <div class="j-sz-akcje"><${Przycisk} maly onClick=${() => idz("uzycie")}>${L("Sprawdź użycie", "Check usage")}</${Przycisk}>
      <${Przycisk} maly onClick=${zmien}>${L("Zmień dostawcę", "Change provider")}</${Przycisk}></div>
  </div>`;
}

function SekcjaModel({ pod, idz, zamknij }) {
  const [mozg, setMozg] = useState(null);
  if (OSADZONE[pod]) {
    return html`<div class="j-sz-osadzona">
      <div class="j-sz-pasek"><button type="button" class="j-link" onClick=${() => idz("model")}>
        <${Ikona} n="back" r=${16}/>${T("ust.model")}</button>
        <a class="j-link" href=${basePath() + OSADZONE[pod]} target="_blank" rel="noopener">${T("szuflada.pelne_okno")}<${Ikona} n="ext" r=${14}/></a></div>
      <${Osadzona} key=${pod} sciezka=${OSADZONE[pod]} tytul=${T(`szuflada.${pod}`)} onEsc=${zamknij}/></div>`;
  }
  return html`<${Naglowek} id="model"/>
    <div class="j-karta">
      ${["klucze", "modele"].map((p) => html`<${Wiersz} key=${p} ikona=${p === "klucze" ? "plug" : "cpu"} tytul=${T(`szuflada.${p}`)} opis=${T(`szuflada.${p}_opis`)}>
        <${Przycisk} maly data-pod=${p} onClick=${() => idz("model", p)}>${T("ui.otworz")}</${Przycisk}></${Wiersz}>`)}
    </div>
    <div class="j-karta" data-mozg-floty="">
      <${Wiersz} ikona="cpu" tytul=${T("ust.mozg")} opis=${T("ust.mozg_opis")}/>
      ${mozg ? html`<${PotwierdzenieMozgu} mozg=${mozg} zmien=${() => setMozg(null)} idz=${idz}/>`
        : html`<${Leniwy} pakiet="poznajmy" nazwa="KartaMozgu" bezLokalnego=${true} gotowe=${setMozg} zastepczy=${html`<${Spinner}/>`}/>`}
    </div>
    <div class="j-karta" data-model-lokalny-karta="">
      <${Leniwy} pakiet="kluczomp" nazwa="ModelLokalny" zastepczy=${html`<${Spinner}/>`}
        onRozmawiaj=${(m) => {
          // jawny wybór rozmowy z modelem zamyka otwarte pierwsze spotkanie (90-app.js: #/nowa samo go nie otwiera)
          sklep.ustaw({ poznanie: null, ...(m && m.model ? { model_startu: { model: m.model, provider: m.provider || "local-ai" } } : {}) });
          Fokus.odloz("kompozytor");
          Trasa.idz({ widok: "nowa" });
          Komunikaty.pokaz(L(`Wybrano model ${m.nazwa || m.model} na nową rozmowę.`, `Selected ${m.nazwa || m.model} for a new conversation.`));
        }}/>
    </div>`;
}

// Powiadomienia: dźwięk i powiadomienia przeglądarki („czeka na Ciebie”, koniec długiej pracy; 30-pasek.js)
function SekcjaPowiadomienia() {
  const u = useSklep((s) => s.ustawienia);
  const wspiera = typeof window !== "undefined" && "Notification" in window;
  const [zgoda, setZgoda] = useState(wspiera ? Notification.permission : "brak");
  useEffect(() => {
    if (!wspiera) return;
    const odswiez = () => setZgoda(Notification.permission);
    window.addEventListener("focus", odswiez);
    return () => window.removeEventListener("focus", odswiez);
  }, [wspiera]);
  const powiadomienia = async (v) => {
    sklep.zmien("ustawienia", { powiadomienia: v, zapytano_o_powiadomienia: true });
    if (v && wspiera && Notification.permission === "default") setZgoda(await Notification.requestPermission());
  };
  return html`<${Naglowek} id="powiadomienia"/>
    <div class="j-karta">
      <${Wiersz} ikona="alert" tytul=${T("ust.powiadomienia_przegladarki")} opis=${T(`ust.zgoda_${zgoda}`)}>
        <${Przelacznik} wl=${u.powiadomienia && zgoda === "granted"} disabled=${!wspiera || zgoda === "denied"} etykieta=${T("ust.powiadomienia_przegladarki")}
          onZmien=${powiadomienia}/></${Wiersz}>
      <${Wiersz} ikona="play" tytul=${T("ust.dzwiek")} opis=${T("ust.dzwiek_opis")}>
        <${Przelacznik} wl=${u.dzwiek} etykieta=${T("ust.dzwiek")} onZmien=${(v) => sklep.zmien("ustawienia", { dzwiek: v })}/></${Wiersz}>
      <${Wiersz} ikona="phone" tytul=${T("ust.podglad_sam")} opis=${T("ust.podglad_sam_opis")}>
        <${Przelacznik} wl=${u.podglad_sam} etykieta=${T("ust.podglad_sam")} onZmien=${(v) => sklep.zmien("ustawienia", { podglad_sam: v })}/></${Wiersz}>
    </div>`;
}

// Dostęp (tylko odczyt, GET /app `dostep`): panel w sieci; adres raz, pod tytułem (długi łamie się), z „Kopiuj”;
// klucz jednorazowy wydaje `jarvo panel klucz`
function adresPanelu(d) {
  if (!d || !(d.nazwa || d.adres)) return "";
  // Tailscale Serve przyjmuje HTTPS na nazwie MagicDNS, port nasłuchu dotyczy tylko HTTP.
  if (d.https && d.nazwa) return `https://${d.nazwa}`;
  return `http://${d.nazwa || d.adres}${d.port ? `:${d.port}` : ""}`;
}

function SekcjaDostep() {
  const d = useSklep((s) => s.dostep);
  const adres = adresPanelu(d);
  const stan = !d ? "brak" : !d.wlaczony ? "wyl" : d.blad ? "blad" : d.nasluch ? "ok" : "czeka";
  return html`<${Naglowek} id="dostep"/>
    <div class="j-karta" data-stan=${stan}>
      <${Wiersz} ikona="globe" tytul=${T(`ust.dostep_${stan}`)} opis=${d && d.blad ? String(d.blad) : adres}>
        ${adres && stan === "ok" && html`<${KopiujKod} kod=${adres}/>`}</${Wiersz}>
    </div>
    <p class="j-sz-uwaga">${T("ust.dostep_klucz")}</p>
    <${Polecenie} etykieta=${T("akt.na_serwerze")} kod="jarvo panel klucz"/>`;
}

function SekcjaWyglad() {
  const motyw = useSklep((s) => s.ustawienia.motyw);
  const paleta = useSklep((s) => s.ustawienia.paleta) || "jarvo";
  return html`<${Naglowek} id="wyglad"/>
    <p class="j-sz-sub">${T("szuflada.motyw")}</p>
    <${Wybor} etykieta=${T("szuflada.motyw")} wartosc=${motyw} onWybierz=${(m) => sklep.zmien("ustawienia", { motyw: m })}
      opcje=${Motyw.WYBORY.map((m) => [m, T(`motyw.${m}`)])}/>
    <p class="j-sz-sub">${T("ust.paleta")}</p>
    <div class="j-wybor j-ust-palety" role="radiogroup" aria-label=${T("ust.paleta")}>${PALETY.map((p) => html`<button type="button"
      key=${p.id} role="radio" aria-checked=${String(p.id === paleta)} data-paleta=${p.id}
      onClick=${() => sklep.zmien("ustawienia", { paleta: p.id })}><span class="j-ust-probka" style=${{ background: p.kolor }}></span>${isPL() ? p.pl : p.en}</button>`)}</div>
    <p class="j-sz-uwaga">${T("ust.paleta_opis")}</p>`;
}

function SekcjaJezyk() {
  const [zapis, setZapis] = useState(false);
  const [stan, setStan] = useState(null);
  useEffect(() => {
    if (zapis) return undefined;
    let zywy = true, timer;
    const odczyt = async () => {
      try {
        const wynik = await zadanie("GET", "/app/jezyk");
        if (!zywy) return;
        setStan(wynik);
        if (wynik.wdrozenie === "czeka") timer = setTimeout(odczyt, 10000);
      } catch (e) {
        if (zywy) Komunikaty.pokaz(e.tekst ? e.tekst() : T("blad.siec"), { rodzaj: "blad" });
      }
    };
    odczyt();
    return () => { zywy = false; clearTimeout(timer); };
  }, [zapis]);
  // `interfejs` = false: ponowienie dla agentów, język tego urządzenia zostaje, jaki był
  const wybierz = async (jezyk, interfejs = true) => {
    if (zapis) return;
    setZapis(true);
    try {
      if (interfejs && jezyk === "en") await Zasoby.wczytaj("en");
      const wynik = await zadanie("POST", "/app/jezyk", { jezyk });
      if (wynik.jezyk !== jezyk) {
        Komunikaty.pokaz(T("blad.ogolny"), { rodzaj: "blad" });
        return;
      }
      setStan(wynik);
      if (interfejs) await ustawJezyk(wynik.jezyk);
    } catch (e) {
      Komunikaty.pokaz(e.tekst ? e.tekst() : T("blad.siec"), { rodzaj: "blad" });
    } finally { setZapis(false); }
  };
  // konto może mieć inny język niż to urządzenie, więc zdanie nazywa język agentów
  const doJezyka = stan && { jezyk: T(`ust.jezyk_na_${stan.jezyk}`) };
  return html`<${Naglowek} id="jezyk"/>
    <${Wybor} etykieta=${T("ust.jezyk")} wartosc=${isPL() ? "pl" : "en"} onWybierz=${(j) => wybierz(j)} disabled=${zapis} opcje=${[["pl", "Polski"], ["en", "English"]]}/>
    <p class="j-sz-uwaga">${T("szuflada.jezyk_opis")}</p>
    ${stan?.wdrozenie === "czeka" && html`<p class="j-sz-uwaga" role="status">${T("ust.jezyk_czeka", doJezyka)}</p>`}
    ${stan?.wdrozenie === "blad" && html`<p class="j-agent-blad" role="alert">${T("ust.jezyk_blad", doJezyka)}</p>
      <${Przycisk} maly disabled=${zapis} onClick=${() => wybierz(stan.jezyk, false)}>${T("ui.ponow")}</${Przycisk}>`}`;
}

// System: aktualizacja, konto (wylogowanie), klasyczny panel, wersja i skróty pod „Pokaż”. Wersja: kod Jarva z GET
// /update (`current`, ten sam skrót co `jarvo status`), w podpowiedzi także skrót paczki panelu
function SekcjaSystem() {
  const program = (useSklep((s) => s.aktualizacja) || {}).current || "";
  return html`<${Naglowek} id="system"/>
    <${Aktualizacja}/>
    <p class="j-sz-sub">${T("szuflada.konto")}</p>
    <div class="j-karta">
      ${bezLogowania()
        ? html`<${Wiersz} ikona="logout" tytul=${T("szuflada.bez_logowania")} opis=${T("szuflada.bez_logowania_opis")}/>`
        : html`<${Wiersz} ikona="logout" tytul=${T("szuflada.wyloguj")} opis=${T("szuflada.wyloguj_opis")}>
          <${Przycisk} maly data-akcja="wyloguj" onClick=${() => api.wyloguj()}>${T("szuflada.wyloguj")}</${Przycisk}></${Wiersz}>`}
      <${Wiersz} ikona="ext" tytul=${T("szuflada.klasyczny")} opis=${T("szuflada.klasyczny_opis")}>
        <a class="j-btn j-btn-zwykly is-maly" data-akcja="klasyczny" href=${`${basePath()}/sessions`}>${T("ui.otworz")}</a></${Wiersz}>
      <${Wiersz} ikona="spark" tytul=${T("szuflada.wersja")} opis=${T("szuflada.wersja_opis")}>
        <code class="j-sz-kod" data-wersja="" title=${[program && `Jarvo ${program}`, WERSJA_PAKIETU && `panel ${WERSJA_PAKIETU}`].filter(Boolean).join(", ")}>
          ${String(program || WERSJA_PAKIETU || "—").slice(0, 10)}</code></${Wiersz}>
    </div>
    <details class="j-sz-det">
      <summary><${Ikona} n="right" r=${16}/>${T("szuflada.skroty_pokaz")}</summary>
      <div class="j-karta j-skroty" aria-label=${T("szuflada.skroty")}>${Skroty.lista().map((s) => html`<div key=${s.komb} class="j-skrot"><span>${T(s.opis)}</span><${Klawisz} k=${s.komb}/></div>`)}</div>
    </details>`;
}

// ---- Użycie (GET /limity `konta`, limity.rs): każde podłączone konto modelu z oknami 5 h i tygodnia
// (procent zużycia, odnowienie), bez liczb jednym zdaniem; „Odśwież” pyta dostawcę (`?swieze=2`). Pasek pod rozmową zostaje
// przy `dostawcy` tej samej odpowiedzi.
const poziomUzycia = (p) => (p >= 95 ? "is-blad" : p >= 80 ? "is-duzo" : "");
// wiersze sekcji z odpowiedzi; serwer sprzed `konta` daje same `dostawcy`. Gdy odczyt u dostawcy padł, wiersz ma błąd,
// a obok ostatnie liczby z godziną ich odczytu (`stan_z`)
function wierszeUzycia(d) {
  return ((d && (d.konta || d.dostawcy)) || []).map((k) => ({
    nazwa: k.nazwa || k.id, szczegol: [k.plan, k.konto, Czas.resetUzyty(k.reset_uzyty), k.stan_z && T("uz.sprawdzone", { godzina: Czas.godzina(k.stan_z) })].filter(Boolean).join(" · "),
    bez: k.blad ? T("uz.nie_dziala", { powod: k.blad }) : k.blad_odczytu ? T("uz.blad_odczytu", { powod: k.blad_odczytu })
      : (k.okna || []).length ? "" : T(k.model ? "uz.zalogowany" : "uz.bez_liczb", { model: k.model }),
    blad: !!(k.blad || k.blad_odczytu),
    okna: (k.okna || []).map((o) => ({ id: o.id, p: Math.round(o.procent), poziom: poziomUzycia(o.procent), etykieta: T(`limity.${o.id}_pelna`),
      reset: o.reset ? T("limity.reset", { kiedy: `${Czas.data(o.reset)}, ${Czas.godzina(o.reset)}` }) : "" })),
  }));
}

function SekcjaUzycie() {
  const [d, setD] = useState(() => Zasoby.wez("ostatnieLimity")?.() || null);
  const [trwa, setTrwa] = useState(true);
  const wczytaj = async () => {
    setTrwa(true);
    try { setD(await api.limity(2, setD)); } catch (_) { setD((x) => x || { blad: true }); }
    setTrwa(false);
  };
  useEffect(() => { wczytaj(); }, []);
  const wiersze = wierszeUzycia(d);
  return html`<${Naglowek} id="uzycie"/>
    <div class="j-sz-akcje"><${Przycisk} maly ikona="repeat" data-akcja="odswiez" disabled=${trwa} onClick=${wczytaj}>${T("ui.odswiez")}</${Przycisk}>
      <span class="j-uz-stan" role="status">${trwa ? T("uz.wczytuje") : d && d.czas ? T("uz.sprawdzone", { godzina: Czas.godzina(d.czas) }) : ""}</span></div>
    ${d && !wiersze.length ? html`<p class="j-sz-uwaga">${T(d.blad ? "uz.blad" : "uz.brak")}</p>`
      : html`<ul class="j-karta j-uz">${wiersze.map((k, i) => html`<li key=${i} class="j-uz-k">
        <span class="j-uz-n"><b>${k.nazwa}</b>${k.szczegol && html`<small>${k.szczegol}</small>`}</span>
        ${k.bez && html`<p class=${cx("j-uz-bez", k.blad && "is-blad")} role=${k.blad ? "alert" : null}>${k.bez}</p>`}${k.okna.map((o) => html`<div key=${o.id} class=${cx("j-uz-o", o.poziom)}>
          <span>${o.etykieta}</span><b>${o.p}%</b>
          <span class="j-uz-pasek" role="meter" aria-label=${`${k.nazwa}: ${o.etykieta}`} aria-valuemin="0" aria-valuemax="100"
            aria-valuenow=${o.p}><i style=${{ width: `${Math.min(100, o.p)}%` }}></i></span>${o.reset && html`<small>${o.reset}</small>`}</div>`)}
      </li>`)}</ul>`}
    <p class="j-sz-uwaga">${T("uz.uwaga")}</p>`;
}

// ---- Eksport (GET /eksport/rozmowy, hq/plugin/trasy_rozmow.py): rozmówcy (ich stałe rozmowy) i agenci spoza
// rozmówców (zwykłe rozmowy z nimi) z danych instalacji, skróty „Tylko Jarvo” (koordynator floty) i „Wszyscy”,
// „Także pozostałe rozmowy”; jedna rozmowa = plik .md, więcej = ZIP z plikiem .md na rozmowę, jednym pobraniem
function pozycjeEksportu(rozmowcy, agenci) {
  const koord = new Set(agenci.filter((a) => a.rodzaj === "orchestrator").map((a) => a.name));
  const cele = new Set(rozmowcy.filter((r) => r.zaplecze !== "omp").map((r) => r.cel));
  return [...rozmowcy.map((r) => ({ klucz: `r:${r.klucz}`, r, jarvo: r.zaplecze !== "omp" && koord.has(r.cel) })),
    ...agenci.filter((a) => !a.test && a.stan !== "archiwum" && !cele.has(a.name)).map((a) => ({ klucz: `a:${a.name}`, a, jarvo: koord.has(a.name) }))];
}
const zapytanieEksportu = (wybrane, pozostale) => {
  const z = (p) => [...wybrane].filter((k) => k.startsWith(p)).map((k) => k.slice(2)).join(",");
  return { rozmowcy: z("r:"), agenci: z("a:"), pozostale: pozostale ? 1 : null };
};

function SekcjaEksport() {
  const rozmowcy = useSklep((s) => s.rozmowcy) || [];
  const agenci = useSklep((s) => s.agenci);
  const kolejnosc = useSklep((s) => s.kolejnosc);
  const pozycje = pozycjeEksportu(rozmowcy, kolejnosc.map((n) => agenci[n]).filter(Boolean));
  const [wybor, setWybor] = useState(null);         // null = wszyscy (lista mogła jeszcze nie przyjść)
  const [pozostale, setPozostale] = useState(true);
  const [trwa, setTrwa] = useState(false);
  const [bezRozmow, setBezRozmow] = useState(false);
  useEffect(() => { setBezRozmow(false); }, [wybor, pozostale]);
  const wybrane = wybor || new Set(pozycje.map((p) => p.klucz));
  const zmien = (k, v) => { const n = new Set(wybrane); if (v) n.add(k); else n.delete(k); setWybor(n); };
  const tylkoJarvo = () => { setWybor(new Set(pozycje.filter((p) => p.jarvo).map((p) => p.klucz))); setPozostale(false); };
  const pusto = !pozostale && !pozycje.some((p) => wybrane.has(p.klucz));
  const pobierz = async () => {
    setTrwa(true);
    setBezRozmow(false);
    try {
      const r = await api.rozmowy.eksportWielu(zapytanieEksportu(wybrane, pozostale));
      if (r) pobierzBlob(r.blob, r.nazwa);
      else setBezRozmow(true);
    } catch (e) { akcje._blad(e); }
    finally { setTrwa(false); }
  };
  const pole = (klucz, wl, onZmien, tytul, opis) => html`<li key=${klucz}><label class="j-eks-l">
    <input type="checkbox" checked=${wl} onChange=${(e) => onZmien(e.currentTarget.checked)}/><span><b>${tytul}</b><small>${opis}</small></span></label></li>`;
  return html`<${Naglowek} id="eksport"/>
    <p class="j-sz-sub">${T("eks.kogo")}</p>
    <div class="j-sz-akcje"><${Przycisk} maly rodzaj="cichy" data-akcja="jarvo" onClick=${tylkoJarvo}>${T("eks.tylko_jarvo")}</${Przycisk}>
      <${Przycisk} maly rodzaj="cichy" data-akcja="wszyscy" onClick=${() => setWybor(null)}>${T("eks.wszyscy")}</${Przycisk}></div>
    <ul class="j-karta j-eks">${pozycje.map((p) => pole(p.klucz, wybrane.has(p.klucz), (v) => zmien(p.klucz, v),
      p.r ? nazwaRozmowcy(p.r) : nazwaAgenta(p.a.name), T(p.r ? "eks.rozmowca" : "eks.agent")))}
      ${pole("pozostale", pozostale, setPozostale, T("eks.pozostale"), T("eks.pozostale_opis"))}</ul>
    <div class="j-sz-akcje"><${Przycisk} rodzaj="mocny" ikona="dl" data-akcja="pobierz" disabled=${trwa || pusto} onClick=${pobierz}>
      ${T(trwa ? "eks.trwa" : "eks.pobierz")}</${Przycisk}></div>
    <p class="j-sz-uwaga" role="status">${bezRozmow
      ? L("W tym wyborze nie ma rozmów do pobrania.", "There are no conversations to download for this selection.")
      : T(pusto ? "eks.nic" : "eks.wynik")}</p>`;
}

function Ustawienia({ trasa }) {
  const sekcje = SEKCJE_USTAWIEN;
  const sekcja = sekcje.some((s) => s.id === trasa.sekcja) ? trasa.sekcja : null;   // null: lista (telefon)
  const aktywna = sekcja || "rozmowcy";
  const waski = useWaskiEkran();
  const osadzona = aktywna === "model" && OSADZONE[trasa.pod];
  const idz = (s, pod) => Trasa.idz({ widok: "ustawienia", sekcja: s, pod }, { zastap: !waski });
  const wyjdz = () => Trasa.idz({ widok: "start" });
  // telefon: lista sekcji i sekcja to dwa ekrany; fokus na nagłówek sekcji, a po „Wróć” na jej przycisk
  const wejdz = (s) => { Fokus.odloz(".j-sz-tresc h3"); idz(s); };
  const wroc = () => { Fokus.odloz(`.j-sz-p[data-sekcja="${aktywna}"]`); Trasa.idz({ widok: "ustawienia" }); };
  // strzałki góra/dół (Home/End) po liście sekcji
  const klawisz = (e) => {
    const p = [...e.currentTarget.querySelectorAll(".j-sz-p")];
    const i = p.indexOf(document.activeElement);
    const j = { ArrowDown: i + 1, ArrowUp: i - 1, Home: 0, End: p.length - 1 }[e.key];
    if (i < 0 || j == null) return;
    e.preventDefault();
    p[(j + p.length) % p.length].focus();
  };
  // Esc (poza oknem i ramką) wychodzi ze strony; w osadzonej stronie wraca do sekcji Model
  const esc = (e) => { if (e.key === "Escape" && !e.defaultPrevented && !e.target.closest(".j-okno")) { e.preventDefault(); osadzona ? idz("model") : wyjdz(); } };
  const tresc = {
    rozmowcy: html`<${SekcjaRozmowcy}/>`,
    model: html`<${SekcjaModel} pod=${trasa.pod} idz=${idz} zamknij=${() => idz("model")}/>`,
    uzycie: html`<${SekcjaUzycie}/>`,
    powiadomienia: html`<${SekcjaPowiadomienia}/>`,
    dostep: html`<${SekcjaDostep}/>`,
    wyglad: html`<${SekcjaWyglad}/>`,
    jezyk: html`<${SekcjaJezyk}/>`,
    zespol: html`<${SekcjaZespol}/>`,
    eksport: html`<${SekcjaEksport}/>`,
    system: html`<${SekcjaSystem}/>`,
  }[aktywna];
  const tytul = T("szuflada.tytul");
  return html`<section class=${cx("j-ust", osadzona && "is-szeroka")} data-widok=${sekcja ? "sekcja" : "lista"} data-region="ustawienia" aria-label=${tytul} onKeyDown=${esc}>
    <${NaglowekWidoku} ikona=${IKONY_WIDOKOW.ustawienia} tytul=${tytul} opis=${waski && !sekcja ? null : T(`ust.${aktywna}`)} klasa="j-ust-gora">
      <${Przycisk} rodzaj="cichy" ikona="x" etykieta=${T("ui.zamknij")} klasa="j-na-telefonie" onClick=${wyjdz}/>
    </${NaglowekWidoku}>
    <nav class="j-sz-nav" aria-label=${tytul} onKeyDown=${klawisz}>
      ${sekcje.map((s) => html`<button type="button"
        key=${s.id} class="j-sz-p" data-sekcja=${s.id} aria-current=${s.id === aktywna ? "true" : undefined} data-fokus=${s.id === aktywna ? "" : undefined}
        onClick=${() => wejdz(s.id)}><${Ikona} n=${s.ikona}/><span>${T(`ust.${s.id}`)}</span><${Ikona} n="right" r=${16} klasa="j-sz-dalej"/></button>`)}
    </nav>
    <div class="j-sz-glowna">
      <div class="j-sz-mgora j-na-telefonie"><button type="button" class="j-sz-wroc" onClick=${wroc}>
        <${Ikona} n="back"/>${tytul}</button></div>
      <div key=${aktywna} class=${cx("j-sz-tresc", osadzona && "is-osadzona")}>${tresc}</div>
    </div>
  </section>`;
}

Zasoby.daj({ Ustawienia, OknoAktualizacji });
