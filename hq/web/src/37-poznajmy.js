// Pierwsze spotkanie (docs/HQ.md „Pierwsze spotkanie”): rozmowa z Jarvem bez modelu, zaraz po instalacji, na całym
// ekranie (bez paska rozmów i górnej belki, 90-app.js). Jarvo mówi (36-glos.js), pyta o imię, firmę, linki i cel,
// a z odpowiedzi rośnie zdanie z czerwonymi podkreśleniami i notkami („Bohater: Kuba.”). Zapis: POST /app/poznanie →
// USER.md (pola skillu onboarding-interview), więc cała flota wie, dla kogo pracuje. Potem „Brakuje mi tylko mózgu”
// w tej samej karcie: konto ChatGPT (kod urządzenia przez trasy Hermesa) albo klucz API (POST /app/klucz, dostawca
// po przedrostku). W chwili podłączenia: „Mam mózg. Zaczynam pierwszą sesję.” i przejście do wątku „Pierwsza sesja”
// (POST /app/pierwsza-sesja, raz na instalację); gdy rutyny Jarva działają (gotowosc.rutyny: włączają się same po
// podłączeniu mózgu), pod spodem stoi jedno zdanie o porannym briefie i o tym, jak to wyłączyć, a wątek otwiera się
// po 6 s zamiast 1,6 s, żeby dało się je przeczytać. Pokazuje się sam, dopóki USER.md nie ma imienia i właściciel nie
// kliknął „Pomiń”; z linii gotowości na starcie otwiera się od razu na kroku „mózg” (sklep.poznanie = "mozg").

// Teksty pierwszego spotkania i głosu idą z pakietem (30.11: rdzeń ponad budżetem gzip); w rdzeniu (04-i18n.js)
// zostaje tylko „poz.etykieta”. Oba języki tutaj: pakiet „en” ich nie ma.
Object.assign(SLOWNIK.pl, {
  "poz.kicker": "Pierwsze spotkanie", "poz.arkusz": "Co Jarvo już o Tobie wie", "poz.bohater": "Bohater:",
  "poz.zdanie_puste": "Tu zapiszę, co mi powiesz.", "poz.witaj1": "Cześć. Jestem Jarvo.", "poz.imie": "Jak się nazywasz?",
  "poz.imie_przyklad": "np. Kuba", "poz.intro_czesc": "Cześć.", "poz.intro_jestem": "Jestem", "poz.intro_dalej": "Kliknij albo naciśnij Enter",
  "poz.milo": "Miło mi, {imie}.", "poz.firma": "Czym się zajmujesz? Podaj nazwę firmy i powiedz w skrócie, co robicie.",
  "poz.firma_nazwa": "Nazwa firmy", "poz.firma_przyklad": "np. Pizzeria Kometa", "poz.zajecie": "Czym się zajmujecie",
  "poz.zajecie_przyklad": "np. pizzeria w Krakowie, dowóz i sala na 40 osób",
  "poz.linki": "Gdzie Cię znajdę? Wklej stronę, Instagram albo link do Map Google.", "poz.linki_przyklad": "np. kometapizza.pl @kometa.pizza",
  "poz.cele": "Na czym Ci najbardziej zależy?", "poz.cel.klienci": "Więcej klientów", "poz.cel.rolki": "Rolki i filmy",
  "poz.cel.strona": "Nowa strona", "poz.cel.reklamy": "Reklamy w sieci", "poz.cel.papiery": "Mniej papierologii", "poz.cel_inny": "Coś innego",
  "poz.cel_inny_przyklad": "np. pełna sala w tygodniu", "poz.zapisane": "Zapisałem. Teraz wiem, dla kogo pracuję.",
  "poz.mozg": "Brakuje mi tylko mózgu. Możesz pobrać model na ten komputer za darmo, zalogować się kontem ChatGPT albo wkleić klucz API.",
  "poz.gotowe": "Mam już mózg. Możemy zaczynać.", "poz.mam_mozg": "Mam mózg. Zaczynam pierwszą sesję.", "poz.otwieram": "Otwieram pierwszą sesję…",
  "poz.rutyny": "Od teraz codziennie rano piszę Ci brief i sam pilnuję pracy, a wyłączysz to poleceniem jarvo rutyny off.",
  "poz.mozg_wybor": "Jak podłączyć mózg", "poz.ponow": "Spróbuj jeszcze raz", "poz.chatgpt_zaloguj": "Zaloguj się",
  "poz.chatgpt_jak": "Otworzy się strona OpenAI. Wpiszesz tam kod, który tu pokażę.", "poz.chatgpt_krok1": "1. Otwórz stronę logowania OpenAI",
  "poz.chatgpt_otworz": "Otwórz stronę", "poz.chatgpt_krok2": "2. Wpisz ten kod", "poz.chatgpt_kopiuj": "Kopiuj",
  "poz.chatgpt_skopiowane": "Skopiowano", "poz.chatgpt_czekam": "Czekam, aż się zalogujesz…", "poz.chatgpt_laczy": "Zalogowano. Podłączam zespół…",
  "poz.chatgpt_wygasl": "Kod wygasł. Spróbuj jeszcze raz.", "poz.chatgpt_blad": "Logowanie się nie udało. Spróbuj jeszcze raz.",
  "poz.klucz_etykieta": "Klucz API", "poz.klucz_przyklad": "sk-…", "poz.klucz_podlacz": "Podłącz",
  "poz.klucz_sprawdzam": "Sprawdzam klucz u {nazwa}…",
  "poz.klucz_nieznany": "Nie poznaję tego klucza po początku. Wybierz dostawcę z listy poniżej.",
  "poz.klucz_dostawca": "Dostawca", "poz.klucz_wybierz": "Wybierz dostawcę",
  "poz.kupon_cli": "Własne narzędzie z subskrypcją", "poz.kupon_cli_o": "Zewnętrzny agent: pracuje własnymi narzędziami, bez narzędzi floty (terminal Jarva, telefony, Komputer, lista zadań)",
  "poz.cli_jak": "Hermes będzie pytał ten program o każdą odpowiedź. Program musi być zalogowany na tym komputerze.",
  "poz.cli_uwaga": "Zewnętrzny agent: pracuje własnymi narzędziami, bez narzędzi floty (terminal Jarva, telefony, Komputer, lista zadań)",
  "poz.cli_potw": "Przełączyć flotę na {nazwa}?", "poz.cli_potw_tak": "Tak, przełącz", "poz.cli_potw_nie": "Anuluj",
  "poz.cli_podlacz": "Podłącz {nazwa}", "poz.cli_sprawdzam": "Sprawdzam {nazwa}…",
  "poz.cli_dziala": "Działa i jest zalogowany.",
  "poz.klucz_brak": "Nie masz klucza? Najprościej założyć go na", "poz.kupon_chatgpt": "Zaloguj się kontem ChatGPT",
  "poz.kupon_chatgpt_o": "Korzystasz z abonamentu, który już masz.", "poz.kupon_klucz": "Wklej klucz API",
  "poz.kupon_klucz_o": "Command Code, OpenRouter, OpenAI, Anthropic i inni. Płacisz za użycie.",
  "poz.kupon_lokalny": "Model na tym komputerze (za darmo)",
  "poz.kupon_lokalny_o": "Działa prywatnie u Ciebie, bez abonamentu i opłat za tokeny.",
  "poz.lokalny_pobierz": "Pobierz", "poz.lokalny_uruchom": "Uruchom model lokalny",
  "poz.lokalny_podlacz": "Podłącz działający model", "poz.lokalny_sprawdzam": "Sprawdzam sprzęt…",
  "poz.lokalny_slaby_krotko": "Sprzęt za słaby na model lokalny. Wybierz opcję w chmurze.",
  "poz.lokalny_krok_silnik": "Pobieram silnik", "poz.lokalny_krok_model": "Pobieram model",
  "poz.lokalny_krok_uruchamianie": "Uruchamiam", "poz.lokalny_krok_podpinanie": "Podpinam",
  "poz.lokalny_z": "{pob} z {raz}",
  "poz.lokalny_eta_s": "zostało ok. {s} s", "poz.lokalny_eta_m": "zostało ok. {m} min",
  "poz.lokalny_eta_ms": "zostało ok. {m} min {s} s", "poz.lokalny_eta_h": "zostało ok. {h} godz.",
  "poz.lokalny_eta_hm": "zostało ok. {h} godz. {m} min",
  "poz.hf_etykieta": "Link do modelu (Hugging Face)",
  "poz.hf_przyklad": "np. Qwen/Qwen3-8B-GGUF albo link z huggingface.co",
  "poz.hf_podpowiedz": "Adres repo (GGUF albo MLX), link do pliku .gguf albo autor/repo:Q4_K_M.",
  "poz.hf_sprawdz": "Sprawdź", "poz.hf_lista": "Kwantyzacje modelu", "poz.hf_wizja": "z wizją",
  "poz.hf_pobierz": "Pobierz {kwant} ({rozmiar})",
  "poz.hf_za_duzy": "Ten wariant może nie zmieścić się w pamięci tego komputera.",
  "poz.hf_blad": "Nie udało się sprawdzić linku Hugging Face.",
  "poz.pozniej": "Zrobię to później", "poz.do_pracy": "Do pracy",
  "poz.dalej": "Dalej", "poz.zapisz": "Zapisz", "poz.pomin": "Pomiń", "poz.pomin_pytanie": "Pomiń to pytanie",
  "poz.blad_zapisu": "Nie udało się zapisać. Spróbuj jeszcze raz.", "poz.postep": "Krok {n} z {z}", "poz.notka.imie": "imię",
  "poz.notka.firma": "firma", "poz.notka.zajecie": "czym się zajmuję", "poz.notka.strona": "strona", "poz.notka.instagram": "Instagram",
  "poz.notka.facebook": "Facebook", "poz.notka.tiktok": "TikTok", "poz.notka.youtube": "YouTube", "poz.notka.linkedin": "LinkedIn",
  "poz.notka.mapy": "Mapy Google", "poz.notka.inne": "link", "poz.notka.cel": "cel", "glos.zmien": "Zmień mój głos", "glos.glos": "Głos",
  "glos.meski": "Męski", "glos.damski": "Damski", "glos.tempo": "Tempo", "glos.spokojnie": "Spokojnie", "glos.normalnie": "Normalnie",
  "glos.zwawo": "Żwawo", "glos.wycisz": "Wycisz", "glos.wlacz": "Włącz głos", "glos.probka": "Tak brzmię teraz. Pasuje?",
  "glos.info": "Głos powstaje na Twoim komputerze. Tekst nie wychodzi do sieci.",
  "glos.brak": "Lokalny lektor nie jest zainstalowany (doinstaluj: jarvo dodatki lektor). Działa głos przeglądarki.",
});
Object.assign(SLOWNIK.en, {
  "poz.kicker": "First meeting", "poz.arkusz": "What Jarvo knows about you", "poz.bohater": "Starring:",
  "poz.zdanie_puste": "I'll write down what you tell me here.", "poz.witaj1": "Hi. I'm Jarvo.", "poz.imie": "What's your name?",
  "poz.imie_przyklad": "e.g. Kuba", "poz.intro_czesc": "Hi.", "poz.intro_jestem": "I'm", "poz.intro_dalej": "Click or press Enter",
  "poz.milo": "Nice to meet you, {imie}.", "poz.firma": "What do you do? Give me your business name and a few words about it.",
  "poz.firma_nazwa": "Business name", "poz.firma_przyklad": "e.g. Kometa Pizza", "poz.zajecie": "What you do",
  "poz.zajecie_przyklad": "e.g. a pizzeria in Kraków, delivery and 40 seats",
  "poz.linki": "Where can I find you? Paste your website, Instagram or a Google Maps link.",
  "poz.linki_przyklad": "e.g. kometapizza.pl @kometa.pizza", "poz.cele": "What matters most to you?", "poz.cel.klienci": "More customers",
  "poz.cel.rolki": "Reels and videos", "poz.cel.strona": "A new website", "poz.cel.reklamy": "Online ads", "poz.cel.papiery": "Less paperwork",
  "poz.cel_inny": "Something else", "poz.cel_inny_przyklad": "e.g. a full house on weekdays", "poz.zapisane": "Saved. Now I know who I work for.",
  "poz.mozg": "All I need now is a brain. Download a free model on this computer, sign in with ChatGPT, or paste an API key.",
  "poz.gotowe": "I have a brain now. Let's get started.", "poz.mam_mozg": "I have a brain. Starting the first session.",
  "poz.rutyny": "From now on I write you a brief every morning and keep an eye on the work myself, and you can turn this off with the command jarvo rutyny off.",
  "poz.otwieram": "Opening the first session…", "poz.mozg_wybor": "How to connect a brain", "poz.ponow": "Try again",
  "poz.chatgpt_zaloguj": "Sign in", "poz.chatgpt_jak": "An OpenAI page will open. You'll type in the code I show here.",
  "poz.chatgpt_krok1": "1. Open the OpenAI sign-in page", "poz.chatgpt_otworz": "Open the page", "poz.chatgpt_krok2": "2. Enter this code",
  "poz.chatgpt_kopiuj": "Copy", "poz.chatgpt_skopiowane": "Copied", "poz.chatgpt_czekam": "Waiting for you to sign in…",
  "poz.chatgpt_laczy": "Signed in. Connecting the team…", "poz.chatgpt_wygasl": "The code expired. Try again.",
  "poz.chatgpt_blad": "Sign-in failed. Try again.", "poz.klucz_etykieta": "API key", "poz.klucz_przyklad": "sk-…", "poz.klucz_podlacz": "Connect",
  "poz.klucz_sprawdzam": "Checking the key with {nazwa}…",
  "poz.klucz_nieznany": "I don't recognise this key by its prefix. Pick the provider from the list below.",
  "poz.klucz_dostawca": "Provider", "poz.klucz_wybierz": "Pick a provider",
  "poz.kupon_cli": "Your own tool with a subscription", "poz.kupon_cli_o": "External agent: works with its own tools, without fleet tools (Jarvo terminal, phones, Computer, task list)",
  "poz.cli_jak": "Hermes will ask this program for every answer. The program must be signed in on this computer.",
  "poz.cli_uwaga": "External agent: works with its own tools, without fleet tools (Jarvo terminal, phones, Computer, task list)",
  "poz.cli_potw": "Switch the fleet to {nazwa}?", "poz.cli_potw_tak": "Yes, switch", "poz.cli_potw_nie": "Cancel",
  "poz.cli_podlacz": "Connect {nazwa}", "poz.cli_sprawdzam": "Checking {nazwa}…",
  "poz.cli_dziala": "Works and is signed in.",
  "poz.klucz_brak": "No key? The easiest place to get one is", "poz.kupon_chatgpt": "Sign in with ChatGPT",
  "poz.kupon_chatgpt_o": "Uses the plan you already have.", "poz.kupon_klucz": "Paste an API key",
  "poz.kupon_klucz_o": "Command Code, OpenRouter, OpenAI, Anthropic and others. Pay per use.",
  "poz.kupon_lokalny": "Model on this computer (free)",
  "poz.kupon_lokalny_o": "Runs privately on your machine, with no subscription or token fees.",
  "poz.lokalny_pobierz": "Download", "poz.lokalny_uruchom": "Start local model",
  "poz.lokalny_podlacz": "Connect running model", "poz.lokalny_sprawdzam": "Checking hardware…",
  "poz.lokalny_slaby_krotko": "Hardware is too weak for a local model. Pick a cloud option.",
  "poz.lokalny_krok_silnik": "Downloading engine", "poz.lokalny_krok_model": "Downloading model",
  "poz.lokalny_krok_uruchamianie": "Starting", "poz.lokalny_krok_podpinanie": "Connecting",
  "poz.lokalny_z": "{pob} of {raz}",
  "poz.lokalny_eta_s": "about {s} s left", "poz.lokalny_eta_m": "about {m} min left",
  "poz.lokalny_eta_ms": "about {m} min {s} s left", "poz.lokalny_eta_h": "about {h} h left",
  "poz.lokalny_eta_hm": "about {h} h {m} min left",
  "poz.hf_etykieta": "Model link (Hugging Face)",
  "poz.hf_przyklad": "e.g. Qwen/Qwen3-8B-GGUF or huggingface.co link",
  "poz.hf_podpowiedz": "Repo URL (GGUF or MLX), .gguf file link, or owner/repo:Q4_K_M.",
  "poz.hf_sprawdz": "Check", "poz.hf_lista": "Model quantizations", "poz.hf_wizja": "vision",
  "poz.hf_pobierz": "Download {kwant} ({rozmiar})",
  "poz.hf_za_duzy": "This quantization may not fit in this computer's memory.",
  "poz.hf_blad": "Could not check the Hugging Face link.",
  "poz.pozniej": "I'll do it later", "poz.do_pracy": "Get to work",
  "poz.dalej": "Next", "poz.zapisz": "Save", "poz.pomin": "Skip", "poz.pomin_pytanie": "Skip this question",
  "poz.blad_zapisu": "Could not save. Try again.", "poz.postep": "Step {n} of {z}", "poz.notka.imie": "name", "poz.notka.firma": "business",
  "poz.notka.zajecie": "what I do", "poz.notka.strona": "website", "poz.notka.instagram": "Instagram", "poz.notka.facebook": "Facebook",
  "poz.notka.tiktok": "TikTok", "poz.notka.youtube": "YouTube", "poz.notka.linkedin": "LinkedIn", "poz.notka.mapy": "Google Maps",
  "poz.notka.inne": "link", "poz.notka.cel": "goal", "glos.zmien": "Change my voice", "glos.glos": "Voice", "glos.meski": "Male",
  "glos.damski": "Female", "glos.tempo": "Pace", "glos.spokojnie": "Calm", "glos.normalnie": "Normal", "glos.zwawo": "Brisk", "glos.wycisz": "Mute",
  "glos.wlacz": "Turn on voice", "glos.probka": "This is how I sound now. Good?",
  "glos.info": "The voice is made on your computer. The text never leaves it.",
  "glos.brak": "Local voice is not installed (install: jarvo dodatki lektor). Using browser voice.",
});

const POZNANIE_KROKI = ["witaj", "imie", "firma", "linki", "cele", "mozg"];
const POZNANIE_CELE = ["klienci", "rolki", "strona", "reklamy", "papiery"];

// czyste pomocniki (testy: tests/js/hq_front.test.cjs)
const Poznanie = {
  // rodzaj linku z wpisu: @konto = Instagram, domeny serwisów, Mapy Google, inna domena = strona; null = nie link
  link(wpis) {
    const w = String(wpis || "").trim().replace(/^[<(]+|[>),.;]+$/g, "");
    if (!w || w.length > 200 || /\s/.test(w)) return null;
    if (/^@[A-Za-z0-9._]{2,30}$/.test(w)) return { rodzaj: "instagram", wartosc: w };
    const bez = w.replace(/^https?:\/\//i, "").replace(/^www\./i, "").replace(/\/+$/, "");
    const [host, ...reszta] = bez.split("/");
    const h = host.toLowerCase();
    if (!/^[a-z0-9ąćęłńóśźż-]+(\.[a-z0-9ąćęłńóśźż-]+)*\.[a-z]{2,}$/.test(h)) return null;
    const sciezka = reszta.join("/");
    const konto = (reszta[0] || "").replace(/^@/, "");
    if (/(^|\.)instagram\.com$/.test(h)) return { rodzaj: "instagram", wartosc: konto ? `@${konto}` : bez };
    if (/(^|\.)tiktok\.com$/.test(h)) return { rodzaj: "tiktok", wartosc: konto ? `@${konto}` : bez };
    if (/(^|\.)(facebook\.com|fb\.com)$/.test(h)) return { rodzaj: "facebook", wartosc: bez };
    if (/(^|\.)(youtube\.com|youtu\.be)$/.test(h)) return { rodzaj: "youtube", wartosc: bez };
    if (/(^|\.)linkedin\.com$/.test(h)) return { rodzaj: "linkedin", wartosc: bez };
    if (/^(maps\.app\.goo\.gl|goo\.gl|g\.page|maps\.google\.[a-z.]+)$/.test(h) || (/^google\.[a-z.]+$/.test(h) && /^maps/.test(sciezka)))
      return { rodzaj: "mapy", wartosc: bez };
    return { rodzaj: "strona", wartosc: bez };
  },
  // wszystkie linki z tekstu (spacje, przecinki, nowe linie), bez powtórek, najwyżej 6
  linki(tekst) {
    const out = [];
    for (const k of String(tekst || "").split(/[\s,;]+/)) {
      const l = Poznanie.link(k);
      if (l && !out.some((x) => x.wartosc.toLowerCase() === l.wartosc.toLowerCase())) out.push(l);
      if (out.length >= 6) break;
    }
    return out;
  },
  // dostawca klucza API zgadnięty po przedrostku (lista [[przedrostek, id]] z GET /app/klucz, ta sama co
  // mozg.PRZEDROSTKI na serwerze): id dostawcy albo null (zły kształt, nieznany przedrostek)
  dostawca(klucz, przedrostki = []) {
    const k = String(klucz || "").trim();
    if (!/^[A-Za-z0-9_.-]{16,300}$/.test(k)) return null;
    const p = przedrostki.find(([pr]) => k.startsWith(pr));
    return p ? p[1] : null;
  },
  // jedna linia: bez znaków sterujących, spacje złączone, przycięta
  pole(s, maks = 80) { return String(s || "").replace(/[\u0000-\u001f\u007f]/g, " ").replace(/\s+/g, " ").trim().slice(0, maks).trim(); },
  imie(s) { return Poznanie.pole(s, 40).replace(/[.,;:!?]+$/, ""); },
  // „a”, „a i b”, „a, b i c”
  wyliczenie(lista, i) { return lista.length < 2 ? lista.join("") : `${lista.slice(0, -1).join(", ")} ${i} ${lista[lista.length - 1]}`; },
  // rosnące zdanie: kawałki {t} (zwykły tekst) i {t, notka} (podkreślone, z notką pod spodem)
  zdanie(d, pl = true) {
    const W = pl ? { hej: "Cześć, jestem ", firma: "Mam firmę ", zaj: "Zajmuję się: ", linki: "Znajdziesz mnie tu: ", cele: "Zależy mi na: ", i: "i" }
      : { hej: "Hi, I'm ", firma: "I run ", zaj: "What I do: ", linki: "Find me at: ", cele: "What matters most: ", i: "and" };
    const k = [];
    if (!d.imie) return k;
    k.push({ t: W.hej }, { t: d.imie, notka: "imie" }, { t: ". " });
    if (d.firma) {
      k.push({ t: W.firma }, { t: d.firma, notka: "firma" });
      if (d.zajecie) k.push({ t: ": " }, { t: d.zajecie, notka: "zajecie" });
      k.push({ t: ". " });
    } else if (d.zajecie) k.push({ t: W.zaj }, { t: d.zajecie, notka: "zajecie" }, { t: ". " });
    const lista = (napis, el) => {
      if (!el.length) return;
      k.push({ t: napis });
      el.forEach((e, n) => {
        if (n > 0) k.push({ t: n === el.length - 1 ? ` ${W.i} ` : ", " });
        k.push(e);
      });
      k.push({ t: ". " });
    };
    lista(W.linki, (d.linki || []).map((l) => ({ t: l.wartosc, notka: l.rodzaj })));
    lista(W.cele, (d.cele || []).map((c) => ({ t: c, notka: "cel" })));
    if (k.length) k[k.length - 1] = { t: k[k.length - 1].t.trimEnd() };
    return k;
  },
};

// kwestie Jarva na każdy krok (to samo idzie na ekran i do lektora)
function kwestiePoznania(krok, d, n) {
  if (krok === "witaj") return [T("poz.witaj1"), `${T("poz.intro_zespol", { n })}.`];
  if (krok === "imie") return [T("poz.imie")];
  if (krok === "firma") return [T("poz.milo", { imie: d.imie }), T("poz.firma")];
  if (krok === "linki") return [T("poz.linki")];
  if (krok === "cele") return [T("poz.cele")];
  if (krok === "mozg") {
    if (d.start) return [T("poz.mam_mozg")];
    if (d.model) return [T("poz.gotowe")];
    return d.zapisane ? [T("poz.zapisane"), T("poz.mozg")] : [T("poz.mozg")];
  }
  return [];
}

// ---- karta „Mózg”: konto ChatGPT (kod urządzenia: otwórz stronę, wpisz kod, czekamy na zalogowanie), klucz API
// dowolnego dostawcy z rejestru Hermesa albo własne narzędzie z subskrypcją (agy, omp: dostawca Hermesa przez ACP).
// Klucz idzie tylko do POST /app/klucz (pole hasła, bez podpowiedzi przeglądarki) i nie zostaje w stanie po wysłaniu.
function MozgChatgpt({ gotowe, wejscie }) {
  const [st, setSt] = useState({ etap: "start", kod: "", url: "", sid: "", co: 5, blad: null });
  const [skopiowane, setSkopiowane] = useState(false);
  const sid = useRef("");
  useEffect(() => () => { if (sid.current) api.chatgpt.anuluj(sid.current).catch(() => {}); }, []);
  // czekamy na zalogowanie: odpytanie co `poll_interval` s; zatwierdzone = flota na ChatGPT, potem pierwsza sesja
  useEffect(() => {
    if (st.etap !== "czeka") return undefined;
    let stop = false, t = 0;
    const krok = async () => {
      if (stop) return;
      try {
        const r = await api.chatgpt.stan(st.sid);
        if (stop) return;
        if (r.status === "approved") {
          sid.current = "";
          setSt((x) => ({ ...x, etap: "laczy" }));
          const mozg = await api.mozgChatgpt();
          if (!stop) gotowe(mozg);
          return;
        }
        if (r.status !== "pending") { sid.current = ""; setSt((x) => ({ ...x, etap: "blad", blad: T(r.status === "expired" ? "poz.chatgpt_wygasl" : "poz.chatgpt_blad") })); return; }
      } catch (e) {
        if (stop) return;
        if (e.status === 404) { sid.current = ""; setSt((x) => ({ ...x, etap: "blad", blad: T("poz.chatgpt_wygasl") })); return; }
        if (e.status && e.status !== 0) { setSt((x) => ({ ...x, etap: "blad", blad: e.tekst() })); return; }
      }
      t = setTimeout(krok, Math.max(3, st.co) * 1000);
    };
    t = setTimeout(krok, Math.max(3, st.co) * 1000);
    return () => { stop = true; clearTimeout(t); };
  }, [st.etap, st.sid]);
  const zacznij = async () => {
    setSt({ etap: "startuje", kod: "", url: "", sid: "", co: 5, blad: null });
    try {
      const r = await api.chatgpt.start();
      sid.current = r.session_id;
      setSt({ etap: "czeka", kod: r.user_code, url: r.verification_url, sid: r.session_id, co: r.poll_interval || 5, blad: null });
      try { window.open(r.verification_url, "_blank", "noopener"); } catch (_) { /* blokada okien: zostaje przycisk */ }
    } catch (e) {
      setSt({ etap: "blad", kod: "", url: "", sid: "", co: 5, blad: e.status ? e.tekst() : T("blad.siec") });
    }
  };
  const kopiuj = () => {
    try { navigator.clipboard.writeText(st.kod).then(() => { setSkopiowane(true); setTimeout(() => setSkopiowane(false), 2000); }); } catch (_) { /* brak schowka */ }
  };
  if (st.etap === "start" || st.etap === "startuje") {
    return html`<div class="j-mozg-tresc"><button type="button" class="j-btn j-btn-glowny" ref=${wejscie} onClick=${zacznij}
        disabled=${st.etap === "startuje"}>${st.etap === "startuje" ? html`<${Spinner}/>` : null}${T("poz.chatgpt_zaloguj")}<${Ikona} n="right" r=${16}/></button>
      <p class="j-mozg-o">${T("poz.chatgpt_jak")}</p></div>`;
  }
  if (st.etap === "blad") {
    return html`<div class="j-mozg-tresc"><p class="j-poz-blad" role="alert">${st.blad}</p>
      <button type="button" class="j-btn" ref=${wejscie} onClick=${zacznij}>${T("poz.ponow")}</button></div>`;
  }
  return html`<div class="j-mozg-tresc">
    <ol class="j-mozg-kroki">
      <li><span>${T("poz.chatgpt_krok1")}</span>
        <a class="j-btn" href=${st.url} target="_blank" rel="noopener noreferrer">${T("poz.chatgpt_otworz")}<${Ikona} n="ext" r=${14}/></a></li>
      <li><span>${T("poz.chatgpt_krok2")}</span>
        <span class="j-mozg-kod" data-kod="">${st.kod}</span>
        <button type="button" class="j-btn" onClick=${kopiuj}>${skopiowane ? T("poz.chatgpt_skopiowane") : T("poz.chatgpt_kopiuj")}</button></li>
    </ol>
    <p class="j-mozg-czeka" role="status"><${Spinner}/>${st.etap === "laczy" ? T("poz.chatgpt_laczy") : T("poz.chatgpt_czekam")}</p>
  </div>`;
}

function MozgKlucz({ gotowe, wejscie, lista }) {
  const [klucz, setKlucz] = useState("");
  const [wybrany, setWybrany] = useState("");           // "" = zgadnięty po przedrostku
  const [st, setSt] = useState({ trwa: false, blad: null });
  const dostawcy = (lista && lista.dostawcy) || [];
  const zgadniety = Poznanie.dostawca(klucz, (lista && lista.przedrostki) || []);
  const id = wybrany || zgadniety || "";
  const nazwa = (dostawcy.find((d) => d.id === id) || {}).nazwa || "";
  const ksztalt = /^[A-Za-z0-9_.-]{16,300}$/.test(klucz.trim());
  // bez własnego <form>: karta siedzi w formularzu rozmowy, a zagnieżdżony formularz nie wysyła się w React;
  // Enter w polu robi to samo co „Podłącz” i nie wysyła formularza rozmowy
  const wyslij = async (e) => {
    if (e) e.preventDefault();
    if (!id || !ksztalt || st.trwa) return;
    setSt({ trwa: true, blad: null });
    try {
      const r = await api.klucz(klucz.trim(), id);
      setKlucz("");
      gotowe(r);
    } catch (err) {
      setSt({ trwa: false, blad: err.status ? err.tekst() : T("blad.siec") });
    }
  };
  const rejestracja = (dostawcy.find((d) => d.id === id) || {}).rejestracja;
  return html`<div class="j-mozg-tresc">
    <label class="j-poz-pole"><span class="j-poz-e">${T("poz.klucz_etykieta")}</span>
      <input ref=${wejscie} type="password" value=${klucz} maxLength="400" autoComplete="off" spellCheck="false"
        autoCapitalize="off" placeholder=${T("poz.klucz_przyklad")} data-klucz="" disabled=${st.trwa}
        onInput=${(e) => { setKlucz(e.target.value); setSt({ trwa: false, blad: null }); }}
        onKeyDown=${(e) => { if (e.key === "Enter") wyslij(e); }}/></label>
    <label class="j-poz-pole"><span class="j-poz-e">${T("poz.klucz_dostawca")}</span>
      <select value=${id} disabled=${st.trwa || !dostawcy.length} data-dostawca=""
        onChange=${(e) => { setWybrany(e.currentTarget.value); setSt({ trwa: false, blad: null }); }}>
        <option value="">${T("poz.klucz_wybierz")}</option>
        ${dostawcy.map((d) => html`<option key=${d.id} value=${d.id}>${d.nazwa}</option>`)}</select></label>
    <p class="j-mozg-o" aria-live="polite">${klucz.trim()
      ? (nazwa ? html`<span class="j-poz-znacznik"><${Ikona} n="check" r=${13}/>${nazwa}</span>` : T("poz.klucz_nieznany"))
      : (rejestracja
        ? html`${T("poz.klucz_brak")} <a href=${rejestracja} target="_blank" rel="noopener noreferrer">${rejestracja.replace(/^https?:\/\//, "").replace(/\/$/, "")}</a>`
        : html`${T("poz.klucz_brak")} <a href="https://openrouter.ai/keys" target="_blank" rel="noopener noreferrer">openrouter.ai/keys</a>`)}</p>
    ${st.blad && html`<p class="j-poz-blad" role="alert">${st.blad}</p>`}
    <div class="j-poz-akcje"><button type="button" class="j-btn j-btn-glowny" disabled=${!id || !ksztalt || st.trwa} onClick=${wyslij}>
      ${st.trwa ? html`<${Spinner}/>${T("poz.klucz_sprawdzam", { nazwa })}` : T("poz.klucz_podlacz")}${st.trwa ? null : html`<${Ikona} n="right" r=${16}/>`}</button></div>
  </div>`;
}

// własne narzędzie z subskrypcją: tylko programy, z którymi Hermes już zrobił sesję próbną (GET /app/klucz `narzedzia`)
function MozgNarzedzie({ gotowe, narzedzia }) {
  const [st, setSt] = useState({ trwa: "", blad: null });
  const [potw, setPotw] = useState(null);
  const podlacz = async (n) => {
    if (st.trwa) return;
    setPotw(null);
    setSt({ trwa: n.id, blad: null });
    try {
      gotowe(await api.mozgCli(n.id));
    } catch (err) {
      setSt({ trwa: "", blad: err.status ? err.tekst() : T("blad.siec") });
    }
  };
  return html`<div class="j-mozg-tresc">
    <p class="j-mozg-cli-uwaga" role="note">${T("poz.cli_uwaga")}</p>
    <p class="j-mozg-o">${T("poz.cli_jak")}</p>
    ${narzedzia.map((n) => html`<div key=${n.id} class="j-poz-akcje" data-narzedzie=${n.id}>
      ${potw && potw.id === n.id
        ? html`<div class="j-mozg-potw" role="alertdialog" aria-label=${T("poz.cli_potw", { nazwa: n.nazwa })}>
            <p class="j-mozg-potw-t">${T("poz.cli_potw", { nazwa: n.nazwa })}</p>
            <div class="j-mozg-potw-b">
              <button type="button" class="j-btn j-btn-glowny" data-potwierdz-cli=${n.id} disabled=${!!st.trwa} onClick=${() => podlacz(n)}>${T("poz.cli_potw_tak")}</button>
              <button type="button" class="j-btn" onClick=${() => setPotw(null)}>${T("poz.cli_potw_nie")}</button>
            </div>
          </div>`
        : html`<button type="button" class="j-btn j-btn-glowny" disabled=${!!st.trwa} onClick=${() => setPotw(n)}>
            ${st.trwa === n.id ? html`<${Spinner}/>${T("poz.cli_sprawdzam", { nazwa: n.nazwa })}` : T("poz.cli_podlacz", { nazwa: n.nazwa })}</button>
          <small class="j-mozg-o"><code>${n.polecenie}</code> · ${T("poz.cli_dziala")}</small>`}
    </div>`)}
    ${st.blad && html`<p class="j-poz-blad" role="alert">${st.blad}</p>`}
  </div>`;
}

const MOZG_LOKALNY_KROKI = ["silnik", "model", "uruchamianie", "podpinanie"];

function mozgLokalnyEtapIndeks(inst) {
  const etap = String((inst && inst.etap) || "").toLowerCase();
  if (etap === "gotowe") return MOZG_LOKALNY_KROKI.length;
  if (etap === "podpinanie") return 3;
  if (etap === "uruchamianie") return 2;
  if (etap === "model") return 1;
  if (etap === "silnik" || etap === "start") return 0;
  if (etap === "pobieranie") {
    const op = String((inst && (inst.opis || inst.opis_en)) || "").toLowerCase();
    return /(llama|silnik|engine|cudart)/.test(op) ? 0 : 1;
  }
  return 0;
}

function mozgLokalnyGotowy(inst, startowany = false) {
  return !!(inst && inst.etap === "gotowe" && (startowany || !inst.wynik || inst.wynik.domyslny !== false));
}

function mozgLokalnyJednoZdanie(tekst) {
  const cz = String(tekst || "").replace(/\s*[\u2014\u2013]\s*/g, ": ").replace(/\s+/g, " ").trim();
  if (!cz) return "";
  const m = /^(.+?[.!?])(?:\s|$)/.exec(cz);
  const zd = m ? m[1] : cz;
  return zd.length > 180 ? `${zd.slice(0, 177).trimEnd()}…` : zd;
}

function mozgLokalnyPredkosc(bps) {
  const n = Number(bps || 0);
  if (!Number.isFinite(n) || n < 1000) return "";
  if (n >= 1e9) return `${(n / 1e9).toFixed(2).replace(".", isPL() ? "," : ".")} GB/s`;
  if (n >= 1e6) return `${(n / 1e6).toFixed(n >= 1e8 ? 0 : 1).replace(".", isPL() ? "," : ".")} MB/s`;
  return `${Math.round(n / 1e3)} KB/s`;
}

function mozgLokalnyEta(sek) {
  const s = Math.round(Number(sek || 0));
  if (!Number.isFinite(s) || s <= 0) return "";
  if (s < 60) return T("poz.lokalny_eta_s", { s });
  if (s < 3600) {
    const m = Math.floor(s / 60), r = s % 60;
    return r > 0 && m < 10 ? T("poz.lokalny_eta_ms", { m, s: r }) : T("poz.lokalny_eta_m", { m });
  }
  const h = Math.floor(s / 3600), m = Math.round((s % 3600) / 60);
  return m > 0 ? T("poz.lokalny_eta_hm", { h, m }) : T("poz.lokalny_eta_h", { h });
}

function MozgLokalny({ gotowe, wejscie, plan, odswiez, ustawInstalacje, domyslny = true, naChmure }) {
  const [blad, setBlad] = useState("");
  const [laczy, setLaczy] = useState(false);
  const [hfLink, setHfLink] = useState("");
  const [hfLaduje, setHfLaduje] = useState(false);
  const [hfDane, setHfDane] = useState(null);
  const [hfWybrana, setHfWybrana] = useState("");
  const [hfBlad, setHfBlad] = useState("");
  const bylo = useRef(false);
  const startowany = useRef(false);
  const ostatnieCialo = useRef({ domyslny: true });
  const pomiar = useRef({ t: 0, b: 0, v: 0 });
  const inst = (plan && plan.instalacja) || {};
  const trwa = !!inst.trwa;
  const gotowy = mozgLokalnyGotowy(inst, startowany.current);

  useEffect(() => {
    if (!trwa) return undefined;
    const t = setInterval(() => { odswiez().catch(() => {}); }, 1000);
    return () => clearInterval(t);
  }, [trwa]);

  useEffect(() => {
    if (gotowy && !bylo.current) {
      bylo.current = true;
      const w = inst.wynik || {};
      gotowe({ dostawca: "local-ai", nazwa: w.model || "Local AI", gotowosc: w.gotowosc || { rutyny: false } });
    }
  }, [gotowy, inst.etap, inst.wynik]);

  const pobierz = async (cialo = {}) => {
    if (trwa) return;
    const payload = { ...cialo, domyslny: !!domyslny };
    ostatnieCialo.current = payload;
    setBlad("");
    startowany.current = true;
    bylo.current = false;
    pomiar.current = { t: 0, b: 0, v: 0 };
    try {
      const r = await zadanie("POST", "/app/lokalne/zainstaluj", payload);
      if (ustawInstalacje && r && r.instalacja) ustawInstalacje(r.instalacja);
      odswiez().catch(() => {});
    } catch (er) {
      setBlad(er && er.tekst ? er.tekst() : T("blad.siec"));
    }
  };

  const sprawdzHf = async () => {
    const q = hfLink.trim();
    if (!q || hfLaduje || trwa) return;
    setHfLaduje(true);
    setHfBlad("");
    setHfDane(null);
    try {
      const r = await zadanie("GET", `/app/lokalne/hf?link=${encodeURIComponent(q)}`);
      setHfDane(r);
      setHfWybrana(r.wybrana || r.domyslna || (r.kwantyzacje && r.kwantyzacje[0] && r.kwantyzacje[0].id) || "");
    } catch (er) {
      setHfBlad(er && er.tekst ? er.tekst() : T("poz.hf_blad"));
    } finally {
      setHfLaduje(false);
    }
  };

  const wybKwant = hfDane && hfDane.kwantyzacje
    ? (hfDane.kwantyzacje.find((k) => k.id === hfWybrana) || hfDane.kwantyzacje[0] || null)
    : null;

  const pobierzHf = () => {
    const q = hfLink.trim();
    if (!q || trwa) return;
    pobierz({ hf: q, kwantyzacja: wybKwant ? wybKwant.id : "" });
  };

  const podlaczDzialajacy = async (adres) => {
    if (laczy) return;
    setLaczy(true); setBlad("");
    try {
      const r = await zadanie("POST", "/app/lokalne", { adres, domyslny: !!domyslny });
      gotowe({ dostawca: "local-ai", nazwa: r.adres, gotowosc: r.gotowosc || { rutyny: false } });
    } catch (er) {
      setBlad(er && er.tekst ? er.tekst() : T("blad.siec"));
      setLaczy(false);
    }
  };

  if (plan === null) return html`<div class="j-mozg-tresc"><p class="j-mozg-czeka" role="status"><${Spinner}/>${T("poz.lokalny_sprawdzam")}</p></div>`;
  if (gotowy) return html`<div class="j-mozg-tresc j-mozg-lok" data-lokalny-gotowe=""><p class="j-mozg-czeka" role="status"><${Spinner}/>${T("poz.otwieram")}</p></div>`;

  const proc = Math.max(0, Math.min(100, Number(inst.procent || 0)));
  const fmt = (b) => (b >= 1e9 ? `${(b / 1e9).toFixed(1).replace(".", isPL() ? "," : ".")} GB` : b >= 1e6 ? `${Math.round(b / 1e6)} MB` : b >= 1e3 ? `${Math.round(b / 1e3)} KB` : "");
  const tekstBledu = mozgLokalnyJednoZdanie(blad || (inst.etap === "blad" ? (isPL() ? inst.blad : (inst.blad_en || inst.blad)) : ""));
  const serwery = plan.serwery || [];
  const plikiTxt = (n) => (isPL() ? `${n} ${n === 1 ? "plik" : n % 10 >= 2 && n % 10 <= 4 && (n % 100 < 10 || n % 100 >= 20) ? "pliki" : "plików"}`
    : `${n} file${n === 1 ? "" : "s"}`);

  if (trwa) {
    const aktywny = mozgLokalnyEtapIndeks(inst);
    const krokId = MOZG_LOKALNY_KROKI[Math.min(aktywny, MOZG_LOKALNY_KROKI.length - 1)];
    const pobNum = Number(inst.pobrano || 0), razNum = Number(inst.razem || 0);
    const pob = fmt(pobNum), raz = fmt(razNum);
    let bps = Number(inst.predkosc_bps || 0);
    if (bps <= 0 && pobNum > 0 && aktywny <= 1) {
      const teraz = Date.now() / 1000;
      const p = pomiar.current;
      if (p.t > 0 && pobNum > p.b && teraz - p.t >= 0.4) {
        const ch = (pobNum - p.b) / (teraz - p.t);
        p.v = p.v > 0 ? (0.35 * ch + 0.65 * p.v) : ch;
        p.t = teraz; p.b = pobNum;
      } else if (p.t === 0 || pobNum < p.b) {
        p.t = teraz; p.b = pobNum; p.v = 0;
      }
      bps = p.v;
    }
    const eta = inst.eta_s != null ? Number(inst.eta_s) : (bps > 1000 && razNum > pobNum && aktywny <= 1 ? (razNum - pobNum) / bps : 0);
    const meta = [];
    if (raz) meta.push(pob ? T("poz.lokalny_z", { pob, raz }) : raz);
    const predkoscTxt = mozgLokalnyPredkosc(bps);
    if (predkoscTxt && aktywny <= 1) meta.push(predkoscTxt);
    const etaTxt = mozgLokalnyEta(eta);
    if (etaTxt && aktywny <= 1) meta.push(etaTxt);

    return html`<div class="j-mozg-tresc j-mozg-lok" data-instalacja-trwa="">
      <p class="j-mozg-czeka" role="status"><${Spinner}/><span>${T(`poz.lokalny_krok_${krokId}`)}</span><b>${proc}%</b></p>
      <div class="j-mozg-tor" role="progressbar" aria-valuenow=${proc} aria-valuemin="0" aria-valuemax="100">
        <div class="j-mozg-wyp" style=${{ width: `${Math.max(2, proc)}%` }}></div></div>
      ${meta.length > 0 && html`<small class="j-mozg-o j-mozg-meta" data-mozg-meta="">${meta.join(" · ")}</small>`}
      <ol class="j-mozg-kroki-inst" data-mozg-kroki="">
        ${MOZG_LOKALNY_KROKI.map((k, i) => {
          const st = i < aktywny ? "gotowy" : i === aktywny ? "trwa" : "czeka";
          return html`<li key=${k} class=${cx("j-mozg-krok-i", `is-${st}`)} data-krok=${k} data-stan=${st}>
            <span class="j-mozg-krok-zn" aria-hidden="true">${st === "gotowy" ? html`<${Ikona} n="check" r=${13}/>`
              : st === "trwa" ? html`<${Spinner} r=${11}/>` : html`<span class="j-mozg-krok-kropka"></span>`}</span>
            <span>${T(`poz.lokalny_krok_${k}`)}</span>
          </li>`;
        })}
      </ol>
    </div>`;
  }

  const blokBledu = tekstBledu ? html`<div class="j-mozg-blad-blok" role="alert" data-lokalny-blad="">
    <p class="j-poz-blad">${tekstBledu}</p>
    <button type="button" class="j-btn" data-lokalny-ponow="" onClick=${() => pobierz(ostatnieCialo.current)}>${T("poz.ponow")}</button>
  </div>` : null;

  const blokHf = html`<div class="j-mozg-hf" data-hf-sekcja="">
    <label class="j-poz-pole"><span class="j-poz-e">${T("poz.hf_etykieta")}</span>
      <div class="j-mozg-hf-wiersz">
        <input type="text" inputmode="url" value=${hfLink} maxLength="300" autoComplete="off" spellCheck="false"
          autoCapitalize="off" placeholder=${T("poz.hf_przyklad")} data-hf-link=""
          onInput=${(e) => { setHfLink(e.currentTarget.value); setHfBlad(""); }}
          onKeyDown=${(e) => { if (e.key === "Enter") { e.preventDefault(); sprawdzHf(); } }}/>
        <button type="button" class="j-btn" data-hf-sprawdz="" disabled=${!hfLink.trim() || hfLaduje} onClick=${sprawdzHf}>
          ${hfLaduje ? html`<${Spinner}/>` : null}${T("poz.hf_sprawdz")}</button>
      </div></label>
    ${!hfDane && !hfBlad && html`<p class="j-mozg-o">${T("poz.hf_podpowiedz")}</p>`}
    ${hfBlad && html`<p class="j-poz-blad" role="alert" data-hf-blad="">${mozgLokalnyJednoZdanie(hfBlad)}</p>`}
    ${hfDane && html`<div class="j-mozg-hf-wynik" data-hf-wynik="">
      <div class="j-mozg-hf-nagl"><b>${hfDane.repo_id}</b>${(hfDane.format === "mlx" || hfDane.format_etykieta)
        && html`<span class="j-mozg-hf-tag" data-hf-format=${hfDane.format || ""}>${hfDane.format === "mlx"
          ? (hfDane.format_etykieta || "MLX (Apple Silicon)") : hfDane.format_etykieta}</span>`}${hfDane.ma_wizje
        && html`<span class="j-mozg-hf-tag">${T("poz.hf_wizja")}</span>`}</div>
      ${hfDane.obslugiwany === false && html`<p class="j-poz-blad" role="alert" data-hf-nieobslugiwany="">${
        isPL() ? hfDane.powod : (hfDane.powod_en || hfDane.powod)}</p>`}
      <ul class="j-mozg-hf-lista" role="radiogroup" aria-label=${T("poz.hf_lista")} data-hf-lista="">
        ${(hfDane.kwantyzacje || []).map((k) => {
          const wybr = wybKwant && wybKwant.id === k.id;
          const stanKlasa = (k.tryb === "za_duzy" || k.tryb === "nieobslugiwany") ? "is-blad" : k.z_zapasem ? "is-ok" : "is-uwaga";
          return html`<li key=${k.id}><button type="button" role="radio" aria-checked=${wybr} data-hf-kwant=${k.id}
            class=${cx("j-mozg-hf-poz", wybr && "is-wybrany", !k.miesci_sie && "is-za-duzy")}
            onClick=${() => setHfWybrana(k.id)}>
            <span class="j-mozg-hf-k"><b>${k.kwantyzacja}</b>${k.czesci > 1 && html`<small>${plikiTxt(k.czesci)}</small>`}</span>
            <span class="j-mozg-hf-m"><span class="j-mozg-hf-r">${isPL() ? k.rozmiar_tekst : k.rozmiar_tekst_en}</span>
              <span class=${cx("j-mozg-hf-stan", stanKlasa)}>${isPL() ? k.pamiec_tekst : k.pamiec_tekst_en}</span></span>
          </button></li>`;
        })}
      </ul>
      ${hfDane.obslugiwany !== false && wybKwant && !wybKwant.miesci_sie && html`<p class="j-mozg-o" data-hf-uwaga="">${T("poz.hf_za_duzy")}</p>`}
      ${hfDane.obslugiwany !== false && wybKwant && html`<div class="j-poz-akcje"><button type="button" class="j-btn j-btn-glowny" data-pobierz-hf="" onClick=${pobierzHf}>
        ${T("poz.hf_pobierz", { kwant: wybKwant.kwantyzacja, rozmiar: isPL() ? wybKwant.rozmiar_tekst : wybKwant.rozmiar_tekst_en })}<${Ikona} n="right" r=${16}/></button></div>`}
    </div>`}
  </div>`;

  if (!plan.mozliwy && !serwery.length) {
    return html`<div class="j-mozg-tresc j-mozg-lok" data-lokalny-slaby="">
      <p class="j-mozg-o">${isPL() ? (plan.powod || plan.zdanie) : (plan.powod_en || plan.zdanie_en || plan.powod)}</p>
      <div class="j-poz-akcje">
        <button type="button" class="j-btn j-btn-glowny" onClick=${() => naChmure("chatgpt")}>${T("poz.kupon_chatgpt")}</button>
        <button type="button" class="j-btn" onClick=${() => naChmure("klucz")}>${T("poz.kupon_klucz")}</button>
      </div>
      ${blokHf}
      ${blokBledu}
    </div>`;
  }

  return html`<div class="j-mozg-tresc j-mozg-lok" data-lokalny-gotowy="">
    ${plan.mozliwy && html`<p class="j-mozg-o j-mozg-zdanie">${isPL() ? plan.zdanie : (plan.zdanie_en || plan.zdanie)}</p>`}
    <div class="j-poz-akcje">
      ${plan.mozliwy && html`<button type="button" class="j-btn j-btn-glowny" ref=${wejscie} data-pobierz-lokalny="" onClick=${() => pobierz()}>
        ${plan.zainstalowany ? T("poz.lokalny_uruchom") : T("poz.lokalny_pobierz")}<${Ikona} n="right" r=${16}/></button>`}
      ${serwery.length > 0 && html`<button type="button" class="j-btn" disabled=${laczy} onClick=${() => podlaczDzialajacy(serwery[0].adres)}>
        ${laczy ? html`<${Spinner}/>` : null}${T("poz.lokalny_podlacz")} (${serwery[0].nazwa})</button>`}
    </div>
    ${blokHf}
    ${blokBledu}
  </div>`;
}

// `pozniej` tylko w pierwszym spotkaniu; w Ustawieniach › Model karta stoi bez „Zrobię to później” i bez kuponu
// lokalnego (bo pod spodem jest pełna karta ModelLokalny z instalatorem i wykrytymi serwerami).
function KartaMozgu({ gotowe, pozniej, wejscie, bezLokalnego = false }) {
  const [tryb, setTryb] = useState(pozniej && !bezLokalnego ? "lokalny" : null);
  const [lista, setLista] = useState(null);
  const [narzedzia, setNarzedzia] = useState([]);
  const [plan, setPlan] = useState(null);
  const odswiezPlan = () => zadanie("GET", "/app/lokalne/plan").then((r) => { setPlan(r); return r; },
    () => { setPlan({ mozliwy: false, serwery: [], instalacja: {}, powod: T("poz.lokalny_slaby_krotko") }); });
  useEffect(() => {
    let stop = false;
    api.kluczDostawcy().then((r) => { if (!stop) setLista(r); }, () => { if (!stop) setLista({ dostawcy: [], przedrostki: [] }); });
    if (!bezLokalnego) odswiezPlan().catch(() => {});
    // programy z subskrypcją: panel sprawdza je w tle; dopóki pierwszej próby nie ma (`sprawdzam`), pytamy co 3 s,
    // a kupon pokazuje się, gdy wynik dojdzie
    let t = 0;
    const narz = () => api.mozgNarzedzia().then((r) => {
      if (stop) return;
      setNarzedzia(r.narzedzia || []);
      if (r.sprawdzam) t = setTimeout(narz, 3000);
    }, () => {});
    narz();
    return () => { stop = true; clearTimeout(t); };
  }, []);
  const opisLokalny = plan !== null && !plan.mozliwy && !(plan.serwery || []).length
    ? T("poz.lokalny_slaby_krotko")
    : T("poz.kupon_lokalny_o");
  const opcja = (t, tytul, opis, klasa) => html`<button type="button" class=${cx("j-poz-kupon", klasa, tryb === t && "is-wybrany")}
      aria-pressed=${tryb === t} data-kupon=${t} ref=${t === "lokalny" && !tryb ? wejscie : undefined} onClick=${() => setTryb(t)}>
    <b>${tytul}</b><small>${opis}</small></button>`;
  return html`<div class="j-mozg" data-tryb=${tryb || ""}>
    <div class="j-poz-kupony" role="group" aria-label=${T("poz.mozg_wybor")}>
      ${!bezLokalnego && opcja("lokalny", T("poz.kupon_lokalny"), opisLokalny, "is-pierwszy")}
      ${opcja("chatgpt", T("poz.kupon_chatgpt"), T("poz.kupon_chatgpt_o"))}
      ${opcja("klucz", T("poz.kupon_klucz"), T("poz.kupon_klucz_o"))}
      ${narzedzia.length > 0 && opcja("cli", T("poz.kupon_cli"), T("poz.kupon_cli_o"))}
    </div>
    ${tryb === "lokalny" && html`<${MozgLokalny} gotowe=${gotowe} wejscie=${wejscie} plan=${plan} odswiez=${odswiezPlan}
      ustawInstalacje=${(inst) => setPlan((p) => (p ? { ...p, instalacja: inst } : { mozliwy: true, serwery: [], instalacja: inst }))}
      domyslny=${true} naChmure=${setTryb}/>`}
    ${tryb === "chatgpt" && html`<${MozgChatgpt} gotowe=${gotowe} wejscie=${wejscie}/>`}
    ${tryb === "klucz" && html`<${MozgKlucz} gotowe=${gotowe} wejscie=${wejscie} lista=${lista}/>`}
    ${tryb === "cli" && html`<${MozgNarzedzie} gotowe=${gotowe} narzedzia=${narzedzia}/>`}
    ${pozniej && html`<button type="button" class="j-link j-poz-pozniej" onClick=${pozniej}>${T("poz.pozniej")}</button>`}
  </div>`;
}

function ZdaniePoznania({ d }) {
  const k = Poznanie.zdanie(d, isPL());
  if (!k.length) return html`<p class="j-poz-zd is-puste">${T("poz.zdanie_puste")}</p>`;
  // znak po podkreślonym kawałku (dwukropek, kropka, przecinek) idzie razem z nim: sam spadał do osobnej linii, gdy
  // długa nazwa zajęła całą szerokość (telefon)
  const znak = (i) => (k[i] && !k[i].notka && /^[:.,;]+/.exec(k[i].t) || [""])[0];
  return html`<p class="j-poz-zd">${k.map((x, i) => (x.notka
    ? html`<span key=${i} class="j-poz-u" data-notka=${x.notka}>${x.t}${znak(i + 1) && html`<i class="j-poz-zn">${znak(i + 1)}</i>`}<small>${T(`poz.notka.${x.notka}`)}</small></span>`
    : html`<span key=${i}>${i && k[i - 1].notka ? x.t.slice(znak(i).length) : x.t}</span>`))}</p>`;
}

// Powitanie (krok „witaj”): robot i „Cześć. Jestem Jarvo.” wchodzą animacją, a po chwili (albo po kliknięciu,
// Enter, spacji) zjeżdżają w górę i zaczyna się rozmowa od pytania o imię. Bez ruchu (prefers-reduced-motion)
// od razu cały tekst i krótsza pauza.
const INTRO_MS = 3600, INTRO_BEZ_RUCHU_MS = 1200, INTRO_WYJSCIE_MS = 420;
function PoznanieIntro({ n, mowi, dalej }) {
  const ruch = !(window.matchMedia && window.matchMedia("(prefers-reduced-motion: reduce)").matches);
  const [wyjscie, setWyjscie] = useState(false);
  const raz = useRef(false);
  const idz = () => {
    if (raz.current) return;
    raz.current = true;
    Glos.odblokuj();
    setWyjscie(true);
    setTimeout(dalej, ruch ? INTRO_WYJSCIE_MS : 0);
  };
  useEffect(() => {
    const t = setTimeout(idz, ruch ? INTRO_MS : INTRO_BEZ_RUCHU_MS);
    const klawisz = (e) => { if (["Enter", " ", "Escape"].includes(e.key)) { e.preventDefault(); idz(); } };
    window.addEventListener("keydown", klawisz);
    return () => { clearTimeout(t); window.removeEventListener("keydown", klawisz); };
  }, []);
  const slowa = (tekst, od) => tekst.split(" ").map((s, i) => html`<span key=${`${od}:${i}`} class="j-intro-s"
    style=${{ "--i": od + i }}>${s}</span>`);
  const czesc = T("poz.intro_czesc").split(" ");
  return html`<div class=${cx("j-intro", wyjscie && "is-wyjscie")} onClick=${idz} data-intro="">
    <${Robot} r=${132} mowi=${mowi} klasa="j-intro-robot"/>
    <h1 class="j-intro-t">${slowa(czesc.join(" "), 0)}<br/>${slowa(T("poz.intro_jestem"), czesc.length)}${" "}<em
      class="j-intro-s j-intro-imie" style=${{ "--i": czesc.length + 1 }}>Jarvo.</em></h1>
    <p class="j-intro-o">${T("poz.intro_zespol", { n })}</p>
    <p class="j-intro-d">${T("poz.intro_dalej")}</p>
  </div>`;
}

function Poznajmy({ koniec, poczatek = "witaj" }) {
  const got = useSklep((s) => s.gotowosc);
  const wlasciciel = useSklep((s) => s.wlasciciel);
  const ileAgentow = useSklep((s) => s.kolejnosc.filter((n) => n !== "jarvo").length);
  const { mowi } = useGlos();
  const [krok, setKrok] = useState(poczatek);
  const [d, setD] = useState(() => ({ imie: (poczatek === "mozg" && wlasciciel && wlasciciel.imie) || "",
    firma: (poczatek === "mozg" && wlasciciel && wlasciciel.firma) || "", zajecie: "", linki: [], cele: [] }));
  const [zapisane, setZapisane] = useState(false);
  const [sesja, setSesja] = useState({ start: false, blad: null });   // „Mam mózg. Zaczynam pierwszą sesję.”
  const [pole, setPole] = useState("");
  const [pole2, setPole2] = useState("");
  const [inny, setInny] = useState("");
  const [zapis, setZapis] = useState({ trwa: false, blad: null });
  const wejscie = useRef(null);
  const model = !!(got && got.model && got.model.polaczony);
  const bylaSesja = !!(got && got.pierwsza_sesja);
  const rutyny = !!(got && got.rutyny);
  const kwestie = kwestiePoznania(krok, { ...d, model, zapisane, start: sesja.start }, ileAgentow || 9);

  // stałe kwestie do lektora od razu (wsad w tle), żeby grały bez czekania
  useEffect(() => {
    if (poczatek !== "mozg") sklep.ustaw({ poznanie: "trwa" });
    Glos.przygotuj([T("poz.witaj1"), `${T("poz.intro_zespol", { n: ileAgentow || 9 })}.`, T("poz.imie"), T("poz.firma"), T("poz.linki"),
      T("poz.cele"), T("poz.zapisane"), T("poz.mozg"), T("poz.mam_mozg")]);
    return () => Glos.ucisz();
  }, []);
  // każdy krok: Jarvo mówi, fokus na polu odpowiedzi
  useEffect(() => {
    Glos.powiedz(kwestie);
    // bez zabierania kursora z pola, w którym właściciel już pisze (inaczej reszta tekstu wpadłaby do pierwszego pola)
    const t = setTimeout(() => {
      const a = document.activeElement;
      if (wejscie.current && !(a && /^(INPUT|TEXTAREA)$/.test(a.tagName))) wejscie.current.focus({ preventScroll: true });
    }, 60);
    return () => clearTimeout(t);
  }, [krok]);
  // imię wpisane: „Miło mi, Kuba.” robi się w tle, zanim padnie
  useEffect(() => {
    if (krok !== "imie") return undefined;
    const imie = Poznanie.imie(pole);
    if (!imie) return undefined;
    const t = setTimeout(() => Glos.pobierz(T("poz.milo", { imie })).catch(() => {}), 700);
    return () => clearTimeout(t);
  }, [pole, krok]);
  // „Brakuje mi tylko mózgu”: gotowość odświeżana co 5 s (model mógł zostać podłączony w innej karcie albo w panelu)
  useEffect(() => {
    if (krok !== "mozg" || model) return undefined;
    const t = setInterval(() => { if (document.visibilityState !== "hidden") akcje.wczytajAplikacje(); }, 5000);
    return () => clearInterval(t);
  }, [krok, model]);
  // mózg jest, a pierwszej sesji jeszcze nie było: Jarvo mówi „Mam mózg. Zaczynam pierwszą sesję.” i po chwili
  // (lektor zaczyna mówić) przechodzi do wątku; błąd zostawia „Do pracy”. Bez profilu (spotkanie pominięte, mózg
// z linii gotowości) sesji nie ma: serwer chce imienia z USER.md, więc zostaje „Do pracy”.
  const profil = !!(got && got.profil_wlasciciela);
  const zacznijSesje = (zRutynami = rutyny) => {
    if (sesja.start || !profil) return;
    setSesja({ start: true, blad: null });
    setTimeout(() => {
      akcje.zacznijPierwszaSesje().catch((e) => setSesja({ start: false, blad: e.status ? e.tekst() : T("blad.siec") }));
    }, zRutynami ? 6000 : 1600);
  };
  useEffect(() => {
    if (krok !== "mozg" || !model) return;
    if (!bylaSesja && !sesja.blad) zacznijSesje();
  }, [krok, model, profil]);
  useEffect(() => { if (sesja.start) Glos.powiedz([T("poz.mam_mozg")]); }, [sesja.start]);
  const podlaczony = (r) => {
    if (r && r.gotowosc && r.gotowosc.model) {
      sklep.ustaw((s) => ({ ...s, gotowosc: r.gotowosc }));
    } else if (r && r.dostawca) {
      sklep.ustaw((s) => (s.gotowosc ? { ...s, gotowosc: { ...s.gotowosc, model: { dostawca: r.dostawca, polaczony: true, sposob: r.dostawca === "local-ai" ? "lokalny" : "klucz" } } } : s));
    }
    akcje.wczytajAplikacje();
    zacznijSesje(!!(r && r.gotowosc && r.gotowosc.rutyny));
  };

  const dalej = (nastepny, zmiana) => {
    Glos.odblokuj();
    if (zmiana) setD((x) => ({ ...x, ...zmiana }));
    setPole(""); setPole2("");
    setKrok(nastepny);
  };
  const zapisz = async (dane) => {
    Glos.odblokuj();
    setZapis({ trwa: true, blad: null });
    try {
      const w = await api.poznanie({ imie: dane.imie, firma: dane.firma, zajecie: dane.zajecie, linki: dane.linki, cele: dane.cele });
      sklep.ustaw({ wlasciciel: w.wlasciciel || null, gotowosc: w.gotowosc || got });
      setZapis({ trwa: false, blad: null });
      setD(dane);
      setZapisane(true);
      setKrok("mozg");
    } catch (e) {
      setZapis({ trwa: false, blad: e.status ? T("poz.blad_zapisu") : T("blad.siec") });
    }
  };
  const pomin = () => { Pamiec.daj(POZNANIE_POMINIETE, true); Glos.ucisz(); koniec(); };
  const wyslij = (e) => {
    e.preventDefault();
    if (krok === "imie") { const imie = Poznanie.imie(pole); return imie ? dalej("firma", { imie }) : null; }
    if (krok === "firma") return dalej("linki", { firma: Poznanie.pole(pole), zajecie: Poznanie.pole(pole2, 120) });
    if (krok === "linki") return dalej("cele", { linki: Poznanie.linki(pole) });
    if (krok === "cele") {
      const cele = [...d.cele, ...(Poznanie.pole(inny) ? [Poznanie.pole(inny)] : [])].slice(0, 6);
      return zapisz({ ...d, cele });
    }
    return null;
  };
  const przelaczCel = (c) => setD((x) => ({ ...x, cele: x.cele.includes(c) ? x.cele.filter((y) => y !== c) : [...x.cele, c].slice(0, 6) }));
  const nr = POZNANIE_KROKI.indexOf(krok);
  const linkiTeraz = krok === "linki" ? Poznanie.linki(pole) : [];
  const podglad = krok === "linki" ? { ...d, linki: linkiTeraz } : krok === "imie" ? { ...d, imie: Poznanie.imie(pole) }
    : krok === "firma" ? { ...d, firma: Poznanie.pole(pole), zajecie: Poznanie.pole(pole2, 120) } : d;

  return html`<div class="j-poz" data-krok=${krok}>
    <header class="j-poz-gora">
      <${Robot} r=${52} mowi=${mowi}/>
      <div class="j-poz-kto"><b>Jarvo</b><${GlosFala}/></div>
      <${ZmienGlos} probka=${T("glos.probka")}/>
      ${krok !== "mozg" && html`<button type="button" class="j-link j-poz-pomin" onClick=${pomin}>${T("poz.pomin")}</button>`}
    </header>
    ${krok === "witaj" ? html`<${PoznanieIntro} n=${ileAgentow || 9} mowi=${mowi} dalej=${() => dalej("imie")}/>` : html`
    <div class="j-poz-in">
      <section class="j-poz-arkusz" aria-label=${T("poz.arkusz")}>
        <p class="j-poz-kicker">${T("poz.kicker")}</p>
        <h1 class="j-poz-boh">${T("poz.bohater")} <em class=${cx(!podglad.imie && "is-puste")}>${podglad.imie ? `${podglad.imie}.` : ""}</em></h1>
        <${ZdaniePoznania} d=${podglad}/>
      </section>
      <form class="j-poz-rozm" onSubmit=${wyslij} aria-live="polite">
        <div class="j-poz-mowa">${kwestie.map((z, i) => html`<p key=${`${krok}:${i}`} class=${cx(i === kwestie.length - 1 && "is-pytanie")}>${z}</p>`)}</div>
        ${krok === "imie" && html`<label class="j-poz-pole"><span class="j-sr">${T("poz.imie")}</span>
          <input ref=${wejscie} value=${pole} maxLength="40" autoComplete="given-name" placeholder=${T("poz.imie_przyklad")}
            onInput=${(e) => setPole(e.target.value)}/></label>`}
        ${krok === "firma" && html`<label class="j-poz-pole"><span class="j-poz-e">${T("poz.firma_nazwa")}</span>
            <input ref=${wejscie} value=${pole} maxLength="80" autoComplete="organization" placeholder=${T("poz.firma_przyklad")}
              onInput=${(e) => setPole(e.target.value)}/></label>
          <label class="j-poz-pole"><span class="j-poz-e">${T("poz.zajecie")}</span>
            <input value=${pole2} maxLength="120" placeholder=${T("poz.zajecie_przyklad")} onInput=${(e) => setPole2(e.target.value)}/></label>`}
        ${krok === "linki" && html`<label class="j-poz-pole"><span class="j-sr">${T("poz.linki")}</span>
            <textarea ref=${wejscie} value=${pole} rows="2" maxLength="600" placeholder=${T("poz.linki_przyklad")}
              onInput=${(e) => setPole(e.target.value)}
              onKeyDown=${(e) => { if (e.key === "Enter" && !e.shiftKey) { e.preventDefault(); e.currentTarget.form.requestSubmit(); } }}></textarea></label>
          ${linkiTeraz.length > 0 && html`<p class="j-poz-rozpoznane">${linkiTeraz.map((l) => html`<span key=${l.wartosc} class="j-poz-znacznik">
            <${Ikona} n="check" r=${13}/>${T(`poz.notka.${l.rodzaj}`)}</span>`)}</p>`}`}
        ${krok === "cele" && html`<div class="j-poz-cele" role="group" aria-label=${T("poz.cele")}>
            ${POZNANIE_CELE.map((c) => { const t = T(`poz.cel.${c}`); return html`<button type="button" key=${c} aria-pressed=${d.cele.includes(t)}
              class=${cx("j-poz-cel", d.cele.includes(t) && "is-wybrany")} ref=${c === POZNANIE_CELE[0] ? wejscie : undefined}
              onClick=${() => przelaczCel(t)}>${t}</button>`; })}
          </div>
          <label class="j-poz-pole"><span class="j-poz-e">${T("poz.cel_inny")}</span>
            <input value=${inny} maxLength="80" placeholder=${T("poz.cel_inny_przyklad")} onInput=${(e) => setInny(e.target.value)}/></label>`}
        ${krok === "mozg" && (sesja.start
          ? html`<p class="j-mozg-czeka" role="status"><${Spinner}/>${T("poz.otwieram")}</p>`
          : model || sesja.blad
            ? html`${sesja.blad && html`<p class="j-poz-blad" role="alert">${sesja.blad}</p>`}
                <div class="j-poz-akcje"><button type="button" class="j-btn j-btn-glowny" ref=${wejscie} onClick=${() => koniec()}>${T("poz.do_pracy")}<${Ikona} n="right" r=${16}/></button></div>`
            : html`<${KartaMozgu} gotowe=${podlaczony} pozniej=${() => koniec()} wejscie=${wejscie}/>`)}
        ${krok === "mozg" && model && rutyny && html`<p class="j-mozg-o" data-rutyny="">${T("poz.rutyny")}</p>`}
        ${zapis.blad && html`<p class="j-poz-blad" role="alert">${zapis.blad}</p>`}
        ${krok !== "mozg" && html`<div class="j-poz-akcje">
          <button type="submit" class="j-btn j-btn-glowny" disabled=${(krok === "imie" && !Poznanie.imie(pole)) || zapis.trwa}>
            ${krok === "cele" ? T("poz.zapisz") : T("poz.dalej")}<${Ikona} n="right" r=${16}/></button>
          ${["firma", "linki", "cele"].includes(krok) && html`<button type="button" class="j-link"
              onClick=${() => (krok === "cele" ? zapisz(d) : dalej(krok === "firma" ? "linki" : "cele"))}>${T("poz.pomin_pytanie")}</button>`}
        </div>`}
        <ol class="j-poz-kroki" aria-label=${T("poz.postep", { n: nr + 1, z: POZNANIE_KROKI.length })}>
          ${POZNANIE_KROKI.map((k, i) => html`<li key=${k} class=${cx(i < nr && "is-zrobiony", i === nr && "is-teraz")}>${String(i + 1).padStart(2, "0")}</li>`)}
        </ol>
      </form>
    </div>`}
  </div>`;
}

Zasoby.daj({ Poznajmy, KartaMozgu });
