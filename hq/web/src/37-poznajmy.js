// Pierwsze spotkanie (docs/HQ.md „Pierwsze spotkanie”): pierwszy dzień w budynku Jarva, zaraz po instalacji, na całym
// ekranie (bez paska rozmów i górnej belki, 90-app.js) i bez modelu. Kroki: powitanie w ciemnym holu („Zapal światło”),
// imię (staje na szyldzie nad drzwiami), zajęcie, firma, co najważniejsze, opowieść (swobodny tekst; linki, miejsca
// i narzędzia rozpoznane w tekście Jarvo przypina na ścianie), pokaz (cztery pokoje, w których praca dzieje się na
// oczach: strona, film, źródła, komputer; odpowiedzi są już wtedy zapisane) i mózg (konto ChatGPT, model na tym komputerze, klucz API, program
// z subskrypcją). Scenę rysuje pakiet „budynek” (37-budynek.js); bez niego kroki działają tak samo, tylko bez obrazu.
// Zapis: POST /app/poznanie → USER.md i opowieść w skarbcu. Szkic żyje w przeglądarce, dopóki się nie zapisze.
// Podłączenie mózgu zapala budynek, Jarvo mówi „Mam mózg. Zaczynam pierwszą sesję.” i otwiera się wątek „Pierwsza
// sesja” (POST /app/pierwsza-sesja, raz na instalację). Spotkanie pokazuje się samo, dopóki USER.md nie ma imienia
// i właściciel nie kliknął „Dokończę później” (to, co wpisane, zapisuje się przed wyjściem); szkic innej instalacji pod
// tym samym adresem się nie liczy (szkicPoznania, 03-trasa.js). Z linii gotowości na starcie
// otwiera się od razu na kroku „mózg” (sklep.poznanie = "mozg"). Głos: 36-glos.js.

// Teksty pierwszego spotkania i głosu idą z pakietem (30.11: rdzeń ponad budżetem gzip); w rdzeniu (04-i18n.js)
// zostają „poz.etykieta” i „poz.intro_zespol”. Oba języki tutaj: pakiet „en” ich nie ma.
Object.assign(SLOWNIK.pl, {
  "poz.sesja_o": "Zespół siada do pracy, a ja zaczynam pierwszą sesję.", "poz.otwieram": "Otwieram pierwszą sesję…",
  "poz.rutyny": "Od teraz codziennie rano piszę Ci brief i sam pilnuję pracy. Jeśli zechcesz to wyłączyć, zapytaj mnie, jak.",
  "poz.mozg_wybor": "Jak podłączyć mózg", "poz.ponow": "Spróbuj jeszcze raz", "poz.chatgpt_zaloguj": "Zaloguj się",
  "poz.chatgpt_jak": "Otworzy się strona OpenAI. Wpiszesz tam kod, który tu pokażę.", "poz.chatgpt_krok1": "1. Otwórz stronę logowania OpenAI",
  "poz.chatgpt_otworz": "Otwórz stronę", "poz.chatgpt_krok2": "2. Wpisz ten kod", "poz.chatgpt_kopiuj": "Kopiuj",
  "poz.chatgpt_skopiowane": "Skopiowano", "poz.chatgpt_przytrzymaj": "Przytrzymaj kod i skopiuj",
  "poz.chatgpt_odrzuca": "OpenAI odrzuca kod? W ChatGPT otwórz Ustawienia › Bezpieczeństwo i włącz logowanie kodem urządzenia.",
  "poz.konto_t": "Nie masz żadnego konta? Załóż darmowe konto ChatGPT", "poz.konto_1": "Załóż konto na", "poz.konto_2": "W ChatGPT otwórz Ustawienia › Bezpieczeństwo i włącz logowanie kodem urządzenia.",
  "poz.konto_3": "Wróć tutaj i zaloguj się tym kontem.", "poz.konto_o": "Darmowe konto ma mały limit, więc przy większej pracy szybko się skończy. Większy daje płatny plan ChatGPT.",
  "poz.w_tle": "Możesz wyjść, pobieranie trwa dalej.", "poz.chatgpt_czekam": "Czekam, aż się zalogujesz…", "poz.chatgpt_laczy": "Zalogowano. Podłączam zespół…",
  "poz.chatgpt_wygasl": "Kod wygasł. Spróbuj jeszcze raz.", "poz.chatgpt_blad": "Logowanie się nie udało. Spróbuj jeszcze raz.",
  "poz.klucz_etykieta": "Klucz API", "poz.klucz_przyklad": "sk-…", "poz.klucz_podlacz": "Podłącz",
  "poz.klucz_lista": "Wczytuję listę dostawców…", "poz.klucz_sprawdzam": "Sprawdzam klucz u {nazwa}…", "poz.klucz_nieznany": "Nie poznaję tego klucza po początku. Wybierz dostawcę z listy.",
  "poz.klucz_dostawca": "Dostawca", "poz.klucz_wybierz": "Wybierz dostawcę",
  "poz.cli_jak": "Ten program będzie odpowiadać za cały zespół. Musi być zalogowany na tym komputerze.",
  "poz.cli_uwaga": "Ten program pracuje po swojemu. Nie skorzysta z tego, co ma mój zespół: terminala, telefonów, komputera i listy zadań.",
  "poz.cli_potw": "Przełączyć cały zespół na {nazwa}?", "poz.cli_potw_tak": "Tak, przełącz", "poz.cli_potw_nie": "Anuluj",
  "poz.cli_podlacz": "Podłącz {nazwa}", "poz.cli_sprawdzam": "Sprawdzam {nazwa}…", "poz.cli_dziala": "Działa i jest zalogowany.",
  "poz.klucz_brak": "Nie masz klucza? Najprościej założyć go na", "poz.lokalny_pobierz": "Pobierz", "poz.lokalny_uruchom": "Uruchom model lokalny",
  "poz.lokalny_podlacz": "Podłącz działający model", "poz.lokalny_sprawdzam": "Sprawdzam sprzęt…",
  "poz.lokalny_slaby_krotko": "Ten komputer jest na to za słaby. Pokażę Ci inną drogę.", "poz.lokalny_krok_silnik": "Pobieram silnik",
  "poz.lokalny_krok_model": "Pobieram model", "poz.lokalny_krok_uruchamianie": "Uruchamiam", "poz.lokalny_krok_podpinanie": "Podpinam",
  "poz.lokalny_z": "{pob} z {raz}", "poz.lokalny_eta_s": "zostało ok. {s} s", "poz.lokalny_eta_m": "zostało ok. {m} min",
  "poz.lokalny_eta_ms": "zostało ok. {m} min {s} s", "poz.lokalny_eta_h": "zostało ok. {h} godz.",
  "poz.lokalny_eta_hm": "zostało ok. {h} godz. {m} min", "poz.hf_rozwin": "Mam własny model z Hugging Face", "poz.hf_etykieta": "Link do modelu (Hugging Face)",
  "poz.hf_przyklad": "np. Qwen/Qwen3-8B-GGUF albo link z huggingface.co",
  "poz.hf_podpowiedz": "Adres repo (GGUF albo MLX), link do pliku .gguf albo autor/repo:Q4_K_M.", "poz.hf_sprawdz": "Sprawdź",
  "poz.hf_lista": "Kwantyzacje modelu", "poz.hf_wizja": "z wizją", "poz.hf_pobierz": "Pobierz {kwant} ({rozmiar})",
  "poz.hf_za_duzy": "Ten wariant może nie zmieścić się w pamięci tego komputera.", "poz.hf_blad": "Nie udało się sprawdzić linku Hugging Face.",
  "poz.pozniej": "Zrobię to później", "poz.do_pracy": "Do pracy", "poz.dalej": "Dalej", "poz.pomin": "Dokończę później",
  "poz.zmienione_cele": "Cele zmieniły się w innym oknie. Nie zapisano zmian.",
  "poz.wczytaj_cele": "Wczytaj zapisane cele zamiast mojego celu",
  "poz.zmieniona_historia": "Opowieść zmieniła się w innym oknie. Nie zapisano zmian. Skopiuj swój tekst przed odświeżeniem.",
  "poz.wczytaj_historie": "Wczytaj zapisany tekst zamiast szkicu",
  "poz.odczyt_profilu": "Nie udało się wczytać profilu. Nie zapisano zmian. Odśwież stronę.",
  "poz.blad_zapisu": "Nie udało się zapisać. Spróbuj jeszcze raz.", "poz.blad_wyjscia": "Nie udało się zapisać. Odpowiedzi czekają w tej przeglądarce.", "poz.postep": "Krok {n} z {z}", "poz.notka.strona": "strona",
  "poz.notka.instagram": "Instagram", "poz.notka.facebook": "Facebook", "poz.notka.tiktok": "TikTok", "poz.notka.youtube": "YouTube",
  "poz.notka.linkedin": "LinkedIn", "poz.notka.mapy": "Mapy Google", "poz.notka.inne": "link",
  "glos.wycisz": "Wycisz głos", "glos.wlacz": "Włącz głos",
 
  "poz.h_witaj": "Cześć. Jestem *Jarvo.*", "poz.h_imie": "Jak masz na *imię?*", "poz.h_zajecie": "Czym się *zajmujesz?*", "poz.h_firma": "Masz swoją *firmę?*",
  "poz.h_firma_nazwa": "Jak nazywa się *Twoja firma?*", "poz.h_cel": "Co jest teraz *najważniejsze?*",
  "poz.zajecie_o": "Praca, nauka, dom, pasja. Napisz po swojemu albo wybierz.", "poz.zajecie": "Czym się zajmujesz", "poz.zajecie_przyklad": "np. piekę chleb na zakwasie",
  "poz.zaj.firma": "Prowadzę firmę", "poz.zaj.etat": "Pracuję na etacie", "poz.zaj.nauka": "Uczę się", "poz.zaj.tworze": "Tworzę", "poz.zaj.emerytura": "Jestem na emeryturze",
  "poz.firma_o": "Jeśli nie, to też dobrze. Zespół pracuje tak samo dla firmy, szkoły i pasji.", "poz.firma_nazwa_o": "Zapiszę ją na tablicy i będę pamiętać, dla kogo pracujemy.",
  "poz.firma_tak": "Tak, mam", "poz.firma_tak_o": "Mam firmę albo markę", "poz.firma_nie": "Nie mam", "poz.firma_nie_o": "Działam dla siebie", "poz.firma_nazwa": "Nazwa firmy", "poz.firma_przyklad": "np. Pizzeria Kometa",
  "poz.firma_linki": "Strona, Instagram albo link do Map Google, jeśli są", "poz.firma_linki_przyklad": "np. kometapizza.pl @kometa.pizza",
  "poz.cel_o": "Wybierz jedno, od tego zaczniemy. O reszcie opowiesz za chwilę.", "poz.cel_inny": "Coś innego", "poz.cel_inny_przyklad": "Coś innego? Napisz",
  "poz.cel.klienci": "Więcej klientów", "poz.cel.czas": "Mniej papierów i wiadomości", "poz.cel.rolki": "Rolki i filmy", "poz.cel.strona": "Nowa strona", "poz.cel.reklamy": "Reklamy w sieci",
  "poz.cel.nauka": "Nauczyć się czegoś", "poz.cel.projekt": "Skończyć projekt", "poz.cel.wolne": "Mieć więcej czasu", "poz.cel.pokazac": "Pokazać światu, co robię", "poz.cel.porzadek": "Porządek w sprawach",
  "poz.notka.zajecie": "zajęcie", "poz.notka.firma": "firma", "poz.notka.cel": "cel", "poz.pomin_historie": "Na razie pomiń", "poz.dymek_cel": "Od tego zaczniemy.", "poz.dymek_zajecie": "Dobrze wiedzieć.", "poz.dymek_firma": "Dobrze brzmi.", "poz.dymek_bez_firmy": "Jasne. Działamy dla Ciebie.", "poz.wiecej_kartek": "Pokaż wszystkie zapiski: {n}", "poz.mniej_kartek": "Zwiń zapiski",
  "poz.h_historia": "Opowiesz mi *więcej?*",
  "poz.h_pokaz_strona": "Twoja *strona*", "poz.h_pokaz_film": "Złożymy Ci *film*", "poz.h_pokaz_research": "Sprawdzimy *źródła*", "poz.h_pokaz_komputer": "Kliknę *za Ciebie*",
  "poz.pokaz": "Co umiemy", "poz.pokaz_strona": "Strona", "poz.pokaz_film": "Film", "poz.pokaz_research": "Źródła", "poz.pokaz_komputer": "Komputer",
  "poz.h_mozg": "Brakuje mi *mózgu.*", "poz.h_mam_mozg": "Mam *mózg!*", "poz.h_final": "Budynek *działa.*",
  "poz.witaj_o": "{zespol}, a to nasz budynek. Na razie jest w nim ciemno i pusto, bo jeszcze się nie znamy.",
  "poz.witaj_kroki": "Kilka krótkich pytań i zaczynamy.", "poz.pomin_pytanie": "Pomiń pytanie", "poz.swiatlo": "Zapal światło",
  "poz.imie_o": "Powieszę je na szyldzie nad drzwiami.", "poz.imie": "Imię", "poz.imie_przyklad": "np. Ola", "poz.milo": "Miło mi, {imie}.",
  "poz.historia_o": "To dodatek, nie obowiązek. Kim jesteś, co Cię cieszy, a co zabiera czas. Jedno zdanie albo dwie strony.",
  "poz.historia": "Twoja opowieść",
  "poz.historia_p1": "Np. Prowadzę z siostrą małą pizzerię w Krakowie. Najwięcej czasu zjada mi odpisywanie na wiadomości i grafik. Chcę, żeby w tygodniu też było pełno. Strona: kometapizza.pl",
  "poz.historia_p2": "Np. Jestem w drugiej klasie liceum. Gram na basie, nagrywam w Abletonie i za rok zdaję maturę z matematyki, której nie cierpię.",
  "poz.historia_p3": "Np. Od dwóch lat na emeryturze. Mam ogród, troje wnuków i pudło starych zdjęć, z których chcę zrobić album dla rodziny.",
  "poz.historia_p4": "Np. Piszę programy po godzinach. Mam trzy zaczęte projekty i żadnego skończonego. Pomóż mi wybrać jeden i dowieźć go do końca.",
  "poz.zacznij": "Nie wiesz, od czego zacząć? Dokończ jedno z tych zdań.", "poz.zacznij2": "Możesz też dokończyć któreś z tych zdań.", "poz.zdanie1": "Na co dzień", "poz.zdanie2": "Najwięcej czasu zabiera mi",
  "poz.zdanie3": "Chcę, żeby za rok", "poz.zdanie4": "Najbardziej lubię", "poz.zdanie5": "Znajdziesz mnie tu:",
  "poz.szkic": "Szkic zapisuje się sam. Opowieść zostanie na tym komputerze, a przeczyta ją mózg, który za chwilę wybierzesz.",
  "poz.limit": "Zostało {n} znaków.", "poz.uciete": "Mieści się {maks} znaków, a tekst był dłuższy. Koniec się nie zmieścił (brakuje znaków: {n}).",
  "poz.wpis_prefiks": "Strona i profile:", "poz.notka.wpis": "z Twojego wpisu", "poz.dymek_wpis": "Mam to słowo w słowo.", "poz.dokoncz": "Dokończ odpowiedzi", "poz.zapisuje": "Zapisuję…", "poz.wroc": "Wróć",
  "poz.popraw": "Popraw opowieść", "poz.sciana": "Plan na tablicy", "poz.zdejmij": "Zetrzyj z tablicy: {co}", "poz.obrys": "Od czego zaczniemy",
  "poz.notka.miejsce": "miejsce", "poz.notka.narzedzie": "narzędzie", "poz.notka.profil": "profil",
  "poz.dymek_start": "Rozpoznane linki, miasta i narzędzia też zapiszę na tablicy.", "poz.dymek_wroc": "Twój szkic czeka. Pisz dalej.",
  "poz.dymek_pisze": "Czytam tylko nazwy i linki. Całość przeczytam, gdy dostanę mózg.",
  "poz.dymek_duzo": "Dużo dobrego. Przeczytam każde słowo, gdy dostanę mózg.", "poz.dymek_link": "Link jest na tablicy.", "poz.dymek_miejsce": "Miasto też mam na tablicy.", "poz.dymek_narzedzie": "To narzędzie znam z nazwy. Zapisuję.",
  "poz.mozg_o": "Mózg to model AI. Dzięki niemu czytam, piszę i myślę, a bez niego cały zespół śpi. Co masz pod ręką?",
  "poz.kupon_chatgpt": "Mam konto ChatGPT", "poz.kupon_chatgpt_o": "Logujesz się na stronie OpenAI i gotowe. Korzystam z abonamentu, który już masz.",
  "poz.kupon_chatgpt_z": "Najprościej", "poz.kupon_lokalny": "Nie mam nic, chcę za darmo",
  "poz.kupon_lokalny_o": "Pobiorę model na ten komputer. Działa bez opłat i bez konta, a rozmowy z nim nie wychodzą do sieci.",
  "poz.kupon_lokalny_z": "Za darmo", "poz.kupon_klucz": "Mam klucz API",
  "poz.kupon_klucz_o": "To długi kod od dostawcy modeli, na przykład OpenAI albo OpenRouter. Płacisz za użycie. Nie wiesz, co to? Wybierz coś wyżej.",
  "poz.kupon_chatgpt_k": "Logujesz się na stronie OpenAI i gotowe.", "poz.kupon_lokalny_k": "Model na tym komputerze, bez opłat.", "poz.kupon_klucz_k": "Kod od dostawcy, płacisz za użycie.", "poz.kupon_slaby_k": "Ten komputer jest na to za słaby.", "poz.kupon_cli_k": "{co}, ze swoimi narzędziami.", "poz.hf_zamknij": "Wróć",
  "poz.kupon_klucz_u": "To długi kod od dostawcy modeli, na przykład OpenAI albo OpenRouter. Płacisz za użycie.",
  "poz.kupon_cli": "Mam program z subskrypcją",
  "poz.kupon_cli_o": "Na tym komputerze działa: {co}. Może odpowiadać za mnie, ale własnymi narzędziami.", "poz.zapisane": "Zapisane. Przeczytam wszystko, gdy dostanę mózg.",
  "mowa.imie": "Cześć, jestem Jarvo. A Ty, jak masz na imię?", "mowa.zajecie": "Miło mi! To powiedz, czym się zajmujesz?", "mowa.firma": "A masz swoją firmę? Jak nie, to też dobrze.",
  "mowa.firma_nazwa": "O, świetnie, a jak się nazywa?", "mowa.cel": "Dobra, i co jest teraz dla Ciebie najważniejsze?",
  "mowa.historia": "A jak masz chwilę, opowiedz mi o sobie coś więcej, co tylko chcesz. Możesz też pominąć, nie obrażę się.", "mowa.pokaz_strona": "Zbudujemy Ci stronę. Mówisz, jaka ma być, i już powstaje.", "mowa.pokaz_film": "Z Twoich nagrań albo z samego pomysłu złożymy film.",
  "mowa.pokaz_research": "Przeczytamy źródła i zbierzemy to, co ważne, w jednej notatce z linkami.", "mowa.pokaz_komputer": "A gdy trzeba coś wyklikać, siadam do komputera i robię to za Ciebie.",
  "mowa.mozg": "No dobrze, zostaje jeden drobiazg: mózg. Skąd go bierzemy?",
  "mowa.mozg_zapisane": "Zapisane, zostaje jeden drobiazg: mózg. Skąd go bierzemy?", "mowa.mam_mozg": "O, tak lepiej! Mam mózg, no to do roboty.", "mowa.gotowe": "Zespół już siada do pracy.",
  "poz.final_o": "Zespół siada do pracy.",
  "poz.przejdz": "Przejdź od razu",
});
Object.assign(SLOWNIK.en, {
  "poz.sesja_o": "The team is getting to work and I'm starting the first session.",
  "poz.rutyny": "From now on I write you a brief every morning and keep an eye on the work myself. If you ever want that off, ask me how.",
  "poz.otwieram": "Opening the first session…", "poz.mozg_wybor": "How to connect a brain", "poz.ponow": "Try again",
  "poz.chatgpt_zaloguj": "Sign in", "poz.chatgpt_jak": "An OpenAI page will open. You'll type in the code I show here.",
  "poz.chatgpt_krok1": "1. Open the OpenAI sign-in page", "poz.chatgpt_otworz": "Open the page", "poz.chatgpt_krok2": "2. Enter this code",
  "poz.chatgpt_przytrzymaj": "Press and hold the code to copy it",
  "poz.chatgpt_odrzuca": "OpenAI rejects the code? In ChatGPT open Settings › Security and turn on device code sign-in.",
  "poz.konto_t": "No account at all? Create a free ChatGPT account", "poz.konto_1": "Create an account at", "poz.konto_2": "In ChatGPT open Settings › Security and turn on device code sign-in.",
  "poz.konto_3": "Come back here and sign in with that account.", "poz.konto_o": "A free account has a small limit, so bigger jobs will use it up quickly. A paid ChatGPT plan gives you more.",
  "poz.w_tle": "You can leave, the download keeps going.",
  "poz.chatgpt_kopiuj": "Copy", "poz.chatgpt_skopiowane": "Copied", "poz.chatgpt_czekam": "Waiting for you to sign in…",
  "poz.chatgpt_laczy": "Signed in. Connecting the team…", "poz.chatgpt_wygasl": "The code expired. Try again.",
  "poz.chatgpt_blad": "Sign-in failed. Try again.", "poz.klucz_etykieta": "API key", "poz.klucz_przyklad": "sk-…", "poz.klucz_podlacz": "Connect",
  "poz.klucz_lista": "Loading the provider list…", "poz.klucz_sprawdzam": "Checking the key with {nazwa}…",
  "poz.klucz_nieznany": "I don't recognise this key by its prefix. Pick the provider from the list.", "poz.klucz_dostawca": "Provider",
  "poz.klucz_wybierz": "Pick a provider",
  "poz.cli_jak": "This program will answer for the whole team. It must be signed in on this computer.",
  "poz.cli_uwaga": "This program works its own way. It can't use what my team has: the terminal, phones, the computer and the task list.",
  "poz.cli_potw": "Switch the whole team to {nazwa}?", "poz.cli_potw_tak": "Yes, switch", "poz.cli_potw_nie": "Cancel",
  "poz.cli_podlacz": "Connect {nazwa}", "poz.cli_sprawdzam": "Checking {nazwa}…", "poz.cli_dziala": "Works and is signed in.",
  "poz.klucz_brak": "No key? The easiest place to get one is", "poz.lokalny_pobierz": "Download", "poz.lokalny_uruchom": "Start local model",
  "poz.lokalny_podlacz": "Connect running model", "poz.lokalny_sprawdzam": "Checking hardware…",
  "poz.lokalny_slaby_krotko": "This computer is too weak for that. I'll show you another way.", "poz.lokalny_krok_silnik": "Downloading engine",
  "poz.lokalny_krok_model": "Downloading model", "poz.lokalny_krok_uruchamianie": "Starting", "poz.lokalny_krok_podpinanie": "Connecting",
  "poz.lokalny_z": "{pob} of {raz}", "poz.lokalny_eta_s": "about {s} s left", "poz.lokalny_eta_m": "about {m} min left",
  "poz.lokalny_eta_ms": "about {m} min {s} s left", "poz.lokalny_eta_h": "about {h} h left", "poz.lokalny_eta_hm": "about {h} h {m} min left",
  "poz.hf_rozwin": "I have my own model from Hugging Face", "poz.hf_etykieta": "Model link (Hugging Face)", "poz.hf_przyklad": "e.g. Qwen/Qwen3-8B-GGUF or huggingface.co link",
  "poz.hf_podpowiedz": "Repo URL (GGUF or MLX), .gguf file link, or owner/repo:Q4_K_M.", "poz.hf_sprawdz": "Check",
  "poz.hf_lista": "Model quantizations", "poz.hf_wizja": "vision", "poz.hf_pobierz": "Download {kwant} ({rozmiar})",
  "poz.hf_za_duzy": "This quantization may not fit in this computer's memory.", "poz.hf_blad": "Could not check the Hugging Face link.",
  "poz.pozniej": "I'll do it later", "poz.do_pracy": "Get to work", "poz.dalej": "Next", "poz.pomin": "Finish later",
  "poz.zmienione_cele": "Goals changed in another window. Changes were not saved.",
  "poz.wczytaj_cele": "Replace my goal with saved goals",
  "poz.zmieniona_historia": "Your story changed in another window. Changes were not saved. Copy your text before reloading.",
  "poz.wczytaj_historie": "Replace draft with saved text",
  "poz.odczyt_profilu": "Could not load your profile. Changes were not saved. Reload the page.",
  "poz.blad_zapisu": "Could not save. Try again.", "poz.blad_wyjscia": "Could not save. Your answers are waiting in this browser.", "poz.postep": "Step {n} of {z}", "poz.notka.strona": "website", "poz.notka.instagram": "Instagram",
  "poz.notka.facebook": "Facebook", "poz.notka.tiktok": "TikTok", "poz.notka.youtube": "YouTube", "poz.notka.linkedin": "LinkedIn",
  "poz.notka.mapy": "Google Maps", "poz.notka.inne": "link",
  "glos.wycisz": "Mute voice",
  "glos.wlacz": "Turn on voice",
  "poz.h_witaj": "Hi. I'm *Jarvo.*",
  "poz.h_imie": "What's your *name?*", "poz.h_zajecie": "What do *you do?*", "poz.h_firma": "Do you have *a business?*",
  "poz.h_firma_nazwa": "What's your *business called?*", "poz.h_cel": "What matters *most now?*",
  "poz.zajecie_o": "Work, school, home, a passion. Say it your way or pick one.", "poz.zajecie": "What you do", "poz.zajecie_przyklad": "e.g. I bake sourdough bread",
  "poz.zaj.firma": "I run a business", "poz.zaj.etat": "I have a job", "poz.zaj.nauka": "I'm studying", "poz.zaj.tworze": "I make things", "poz.zaj.emerytura": "I'm retired",
  "poz.firma_o": "If not, that's fine too. The team works just as well for a business, school or a passion.", "poz.firma_nazwa_o": "I'll write it on the board and remember who we work for.",
  "poz.firma_tak": "Yes, I do", "poz.firma_tak_o": "A business or a brand", "poz.firma_nie": "No, I don't", "poz.firma_nie_o": "It's just me", "poz.firma_nazwa": "Business name", "poz.firma_przyklad": "e.g. Comet Pizza",
  "poz.firma_linki": "Website, Instagram or a Google Maps link, if you have them", "poz.firma_linki_przyklad": "e.g. cometpizza.com @comet.pizza",
  "poz.cel_o": "Pick one and we'll start there. You can tell me the rest in a moment.", "poz.cel_inny": "Something else", "poz.cel_inny_przyklad": "Something else? Type it",
  "poz.cel.klienci": "More customers", "poz.cel.czas": "Less paperwork and messages", "poz.cel.rolki": "Reels and videos", "poz.cel.strona": "A new website", "poz.cel.reklamy": "Online ads",
  "poz.cel.nauka": "Learning something", "poz.cel.projekt": "Finishing a project", "poz.cel.wolne": "Having more time", "poz.cel.pokazac": "Showing my work to the world", "poz.cel.porzadek": "Getting organised",
  "poz.notka.zajecie": "what I do", "poz.notka.firma": "business", "poz.notka.cel": "goal", "poz.pomin_historie": "Skip for now", "poz.dymek_cel": "That's where we'll start.", "poz.dymek_zajecie": "Good to know.", "poz.dymek_firma": "Sounds good.", "poz.dymek_bez_firmy": "Sure. We work for you.", "poz.wiecej_kartek": "Show all notes: {n}", "poz.mniej_kartek": "Collapse the notes",
  "poz.h_pokaz_strona": "Your own *website*", "poz.h_pokaz_film": "We'll make your *video*", "poz.h_pokaz_research": "We'll check the *sources*", "poz.h_pokaz_komputer": "I'll click *for you*",
  "poz.pokaz": "What we can do", "poz.pokaz_strona": "Website", "poz.pokaz_film": "Video", "poz.pokaz_research": "Sources", "poz.pokaz_komputer": "Computer",
  "poz.h_historia": "Want to tell me *more?*", "poz.h_mozg": "I need a *brain.*", "poz.h_mam_mozg": "I have a *brain!*", "poz.h_final": "We're *open.*",
  "poz.witaj_o": "{zespol}, and this is our building. It's dark and empty for now, because we haven't met yet.",
  "poz.witaj_kroki": "A few short questions and we're off.", "poz.pomin_pytanie": "Skip this question", "poz.swiatlo": "Turn on the light",
  "poz.imie_o": "I'll hang it on the sign above the door.", "poz.imie": "Name", "poz.imie_przyklad": "e.g. Ola",
  "poz.milo": "Nice to meet you, {imie}.",
  "poz.historia_o": "This one is optional. Who you are, what you enjoy and what eats your time. One sentence or two pages.",
  "poz.historia": "Your story",
  "poz.historia_p1": "E.g. I run a small pizzeria in Bristol with my sister. Replying to messages and planning shifts eats most of my time. I want a full house on weekdays too. Website: cometpizza.com",
  "poz.historia_p2": "E.g. I'm in my second year of high school. I play bass, record in Ableton, and next year I have a maths exam I dread.",
  "poz.historia_p3": "E.g. Retired for two years. I have a garden, three grandchildren and a box of old photos I want to turn into a family album.",
  "poz.historia_p4": "E.g. I write software after hours. I have three projects started and none finished. Help me pick one and see it through.",
  "poz.zacznij": "Not sure where to start? Finish one of these sentences.", "poz.zacznij2": "You can also finish one of these.", "poz.zdanie1": "Most days I",
  "poz.zdanie2": "What takes most of my time is", "poz.zdanie3": "A year from now I want", "poz.zdanie4": "I really enjoy",
  "poz.zdanie5": "You can find me at:",
  "poz.szkic": "Your draft saves itself. The story stays on this computer, and the brain you're about to choose will read it.",
  "poz.limit": "{n} characters left.", "poz.uciete": "There's room for {maks} characters and your text was longer. The end didn't fit (characters missing: {n}).",
  "poz.wpis_prefiks": "Website and profiles:", "poz.notka.wpis": "as you typed it", "poz.dymek_wpis": "Got it, word for word.", "poz.dokoncz": "Finish the questions", "poz.zapisuje": "Saving…", "poz.wroc": "Back",
  "poz.popraw": "Edit your story", "poz.sciana": "The plan on the board", "poz.zdejmij": "Wipe off the board: {co}", "poz.obrys": "Where we start", "poz.notka.miejsce": "place",
  "poz.notka.narzedzie": "tool", "poz.notka.profil": "profile", "poz.dymek_start": "Links, cities and tools I recognise go on the board too.",
  "poz.dymek_wroc": "Your draft is waiting. Carry on.",
  "poz.dymek_pisze": "I only pick out names and links for now. I'll read the rest once I have a brain.",
  "poz.dymek_duzo": "Lots of good stuff. I'll read every word once I have a brain.", "poz.dymek_link": "The link is on the board.", "poz.dymek_miejsce": "The city is on the board too.", "poz.dymek_narzedzie": "I know that tool by name. Noting it down.",
  "poz.mozg_o": "The brain is an AI model. It lets me read, write and think, and without it the whole team is asleep. What do you have?",
  "poz.kupon_chatgpt": "I have a ChatGPT account",
  "poz.kupon_chatgpt_o": "Sign in on OpenAI's page, that's it. I use the plan you already have.", "poz.kupon_chatgpt_z": "Easiest",
  "poz.kupon_lokalny": "I have nothing, I want it free",
  "poz.kupon_lokalny_o": "I'll download a model to this computer. No fees, no account, and what you say to it stays off the internet.",
  "poz.kupon_lokalny_z": "Free", "poz.kupon_klucz": "I have an API key",
  "poz.kupon_klucz_o": "It's a long code from a model provider such as OpenAI or OpenRouter. You pay per use. Not sure what that is? Pick something above.",
  "poz.kupon_chatgpt_k": "You sign in on OpenAI's page and that's it.", "poz.kupon_lokalny_k": "A model on this computer, no fees.", "poz.kupon_klucz_k": "A code from a provider, pay per use.", "poz.kupon_slaby_k": "This computer is too weak for that.", "poz.kupon_cli_k": "{co}, with its own tools.", "poz.hf_zamknij": "Back",
  "poz.kupon_klucz_u": "It's a long code from a model provider such as OpenAI or OpenRouter. You pay per use.",
  "poz.kupon_cli": "I have a program with a subscription",
  "poz.kupon_cli_o": "Running on this computer: {co}. It can answer for me, but with its own tools.", "poz.zapisane": "Saved. I'll read all of it once I have a brain.",
  "mowa.imie": "Hi, I'm Jarvo. And you, what's your name?", "mowa.zajecie": "Nice to meet you! So tell me, what do you do?", "mowa.firma": "Do you have your own business? If not, that's fine too.",
  "mowa.firma_nazwa": "Oh, great, and what's it called?", "mowa.cel": "All right, and what matters most to you right now?",
  "mowa.historia": "If you have a moment, tell me a bit more about you, anything you like. Or skip it, no hard feelings.", "mowa.pokaz_strona": "We can build you a website. You tell us what it should be, and we make it.", "mowa.pokaz_film": "From your footage, or just an idea, we put together a video.",
  "mowa.pokaz_research": "We read the sources and gather what matters in one note, with links.", "mowa.pokaz_komputer": "And when something needs clicking, I sit down at the computer and do it for you.",
  "mowa.mozg": "All right, just one small thing left: a brain. Where do we get one?",
  "mowa.mozg_zapisane": "Saved, just one small thing left: a brain. Where do we get one?", "mowa.mam_mozg": "Oh, much better! I've got a brain, let's get to work.", "mowa.gotowe": "The team is getting to work.",
  "poz.final_o": "The team is getting to work.",
  "poz.przejdz": "Go there now",
});

const POZNANIE_KROKI = ["witaj", "imie", "zajecie", "firma", "cel", "historia", "pokaz", "mozg"];
const POZNANIE_POKAZ = ["strona", "film", "research", "komputer"];
const POKAZ_WJAZD_MS = 700, POKAZ_BEZ_GLOSU_MS = 4700, POKAZ_MIN_MS = 3100;   // zanim ruszy pierwsza praca (jedzie winda); scena bez głosu; najkrótsza praca
const POZNANIE_ZAJECIA = ["firma", "etat", "nauka", "tworze", "emerytura"];
// co najważniejsze: inne odpowiedzi dla firmy, inne dla ucznia, twórcy, pracownika i hobby
const POZNANIE_CELE = { firma: ["klienci", "czas", "rolki", "strona", "reklamy"], inne: ["nauka", "projekt", "wolne", "pokazac", "porzadek"] };
const POZNANIE_PUSTE = { imie: "", zajecie: "", status: "", maFirme: null, firma: "", linki: "", cel: "", historia: "", zdjete: [], pokaz: 0, pokazane: 0 };
const HISTORIA_MAKS = 20000, KARTKI_MAKS = 12, LINKI_MAKS = 6;
const PO_ZMIANIE_MS = 400;                                // drugi klik dwukliku trafia już w następny ekran, więc go nie liczymy
// słowa, które przy rozpoznanym linku nic nie dodają („mój insta @kometa”); bez linku zostają, jak je ktoś wpisał
const POZNANIE_PUSTE_SLOWA = /^(?:instagram|insta|ig|facebook|fb|tik|tok|tiktok|youtube|yt|linkedin|strona|stronka|profil|konto|mój|moja|moje|nasz|nasza|nasze|na|i|oraz|to|jest|my|our|is|and|on|the|website|page|profile)?[^\p{L}\p{N}]*$/iu;

// Miejsca i narzędzia rozpoznawane w opowieści: tylko jednoznaczne nazwy, z polską odmianą, wielką literą tam, gdzie mała
// znaczy coś innego (excel at, notion). Czego tu nie ma albo co bywa zwykłym słowem (Word, Allegro bez „na”, Hel, Piła),
// tego nie przypinamy: lepiej mniej kartek niż kartka z błędem.
const POZNANIE_MIEJSCA = [["Warszawa", "Warsaw", "Warszaw(?:a|y|ie|ę|ą)|Warsaw"], ["Kraków", "Kraków", "Krak(?:ów|owa|owie|owem|owowi)|Krakow|Cracow"],
  ["Łódź", "Łódź", "Łódź|Łodzi|Łodzią"], ["Wrocław", "Wrocław", "Wrocław(?:ia|iu|iem|iowi)?"], ["Poznań", "Poznań", "Pozna(?:ń|nia|niu|niem|niowi)"],
  ["Gdańsk", "Gdańsk", "Gdańsk(?:a|u|iem|owi)?"], ["Gdynia", "Gdynia", "Gdyn(?:ia|i|ię|ią)"], ["Sopot", "Sopot", "Sopo(?:t|tu|cie|tem)"],
  ["Trójmiasto", "Tricity", "Trójmi(?:asto|asta|eście|astem)"], ["Szczecin", "Szczecin", "Szczecin(?:a|ie|em|owi)?"], ["Bydgoszcz", "Bydgoszcz", "Bydgoszcz(?:y|ą)?"],
  ["Lublin", "Lublin", "Lublin(?:a|ie|em|owi)?"], ["Białystok", "Białystok", "Białystok|Białegostoku|Białymstoku|Białymstokiem"], ["Katowice", "Katowice", "Katowic(?:e|ach|ami|om)?"],
  ["Gliwice", "Gliwice", "Gliwic(?:e|ach|ami|om)?"], ["Zabrze", "Zabrze", "Zabrz(?:e|a|u|em)"], ["Tychy", "Tychy", "Tychy|Tychach|Tychami"], ["Bytom", "Bytom", "Bytom(?:ia|iu|iem)?"],
  ["Sosnowiec", "Sosnowiec", "Sosnow(?:iec|ca|cu|cem)"], ["Rybnik", "Rybnik", "Rybnik(?:a|u|iem)?"], ["Bielsko-Biała", "Bielsko-Biała", "Bielsk[oau]-Biał(?:a|ej|ą)"],
  ["Częstochowa", "Częstochowa", "Częstochow(?:a|y|ie|ę|ą)"], ["Radom", "Radom", "Radom(?:ia|iu|iem)?"], ["Toruń", "Toruń", "Toru(?:ń|nia|niu|niem)"], ["Kielce", "Kielce", "Kielc(?:e|ach|ami)?"],
  ["Rzeszów", "Rzeszów", "Rzesz(?:ów|owa|owie|owem)"], ["Olsztyn", "Olsztyn", "Olsztyn(?:a|ie|em)?"], ["Opole", "Opole", "Opol(?:e|a|u|em)"], ["Zakopane", "Zakopane", "Zakopan(?:e|ego|em)"],
  ["Płock", "Płock", "Płock(?:a|u|iem)?"], ["Tarnów", "Tarnów", "Tarn(?:ów|owa|owie|owem)"], ["Koszalin", "Koszalin", "Koszalin(?:a|ie|em)?"], ["Kalisz", "Kalisz", "Kalisz(?:a|u|em)?"],
  ["Legnica", "Legnica", "Legnic(?:a|y|ę|ą)"], ["Zielona Góra", "Zielona Góra", "Zielon(?:a|ej|ą) Gór(?:a|y|ze|ę|ą)"], ["Nowy Sącz", "Nowy Sącz", "Now(?:y|ego|ym) Sącz(?:a|u|em)?"],
  ["Elbląg", "Elbląg", "Elbląg(?:a|u|iem)?"], ["Wałbrzych", "Wałbrzych", "Wałbrzych(?:a|u|em)?"], ["Londyn", "London", "Londyn(?:u|ie|em)?|London"], ["Berlin", "Berlin", "Berlin(?:a|ie|em)?"],
  ["Paryż", "Paris", "Paryż(?:a|u|em)?"], ["Wiedeń", "Vienna", "Wied(?:eń|nia|niu|niem)"], ["Nowy Jork", "New York", "Now(?:y|ego|ym) Jork(?:u|iem)?|New York"], ["Rzym", "Rome", "Rzym(?:u|ie|em)?"],
  ["Barcelona", "Barcelona", "Barcelon(?:a|y|ie|ę|ą)"], ["Amsterdam", "Amsterdam", "Amsterdam(?:u|ie|em)?"], ["Dublin", "Dublin", "Dublin(?:a|ie|em)?"], ["Oslo", "Oslo", "Oslo"]]
  .map(([pl, en, w]) => ({ rodzaj: "miejsce", pl, en, w }));
const POZNANIE_NARZEDZIA = [["Canva", "canv(?:a|y|ie|ę|ą)", "i"], ["Excel", "Excel(?:a|u|em|owi)?"], ["PowerPoint", "power ?point(?:a|cie|em)?", "i"], ["Photoshop", "photoshop(?:a|ie|em)?", "i"],
  ["Lightroom", "lightroom(?:a|ie|em)?", "i"], ["Figma", "figm(?:a|y|ie|ę|ą)", "i"], ["Notion", "Notion(?:a|ie|em)?"], ["Trello", "trello", "i"], ["Slack", "Slack(?:a|u|iem)?"],
  ["WhatsApp", "whats ?app(?:a|ie|em)?", "i"], ["Messenger", "Messenger(?:a|ze|em)?"], ["Gmail", "gmail(?:a|u|em)?", "i"], ["Outlook", "Outlook(?:a|u|iem)?"], ["Allegro", "(?<=\\b(?:na|przez|from|on) )Allegro"],
  ["OLX", "OLX(?:-?ie|-?u)?"], ["Vinted", "Vinted"], ["Etsy", "Etsy"], ["Airbnb", "airbnb", "i"], ["Shopify", "shopify", "i"], ["WooCommerce", "woo ?commerce", "i"], ["WordPress", "word ?press(?:a|ie|em)?", "i"],
  ["Shoper", "Shoper(?:a|ze|em)?"], ["PrestaShop", "presta ?shop(?:a|ie|em)?", "i"], ["BaseLinker", "base ?linker(?:a|ze|em)?", "i"], ["Fakturownia", "Fakturown(?:ia|i|ię|ią)"], ["inFakt", "inFak(?:t|cie|tu|tem)"],
  ["wFirma", "wFirm(?:a|y|ie|ę|ą)"], ["KSeF", "KSeF(?:u|ie|em)?"], ["GitHub", "github(?:a|ie|em)?", "i"], ["VS Code", "VS ?Code|Visual Studio Code"], ["Python", "Python(?:a|ie|em)?"], ["JavaScript", "java ?script(?:u|cie|em)?", "i"],
  ["Ableton", "ableton(?:a|ie|em)?", "i"], ["FL Studio", "FL Studio"], ["Logic Pro", "Logic Pro"], ["Premiere Pro", "Premiere Pro"], ["DaVinci Resolve", "da ?vinci resolve", "i"], ["CapCut", "cap ?cu(?:t|ta|cie|tem)", "i"],
  ["ChatGPT", "chat ?gpt", "i"], ["Discord", "Discor(?:d|da|dzie|dem)"], ["Arkusze Google", "Google Sheets|Arkusz(?:e|a|ach|u|y)? Google"], ["Dokumenty Google", "Google Docs|Dokument(?:y|ach|ów)? Google"],
  ["Kalendarz Google", "Google Calendar|Kalendarz(?:a|u)? Google"], ["Google Ads", "Google Ads"], ["Meta Ads", "Meta Ads|Facebook Ads"], ["AutoCAD", "auto ?ca(?:d|da|dzie|dem)", "i"], ["SketchUp", "sketch ?up(?:a|ie)?", "i"], ["Revit", "Revi(?:t|ta|cie)"],
  ["Librus", "Librus(?:a|ie|em)?"], ["Duolingo", "duolingo", "i"], ["Strava", "Strav(?:a|y|ie|ę|ą)"], ["Uber Eats", "Uber ?Eats"], ["Glovo", "Glovo"], ["Spotify", "spotify", "i"], ["Instagram", "instagram(?:a|ie|em)?", "i"],
  ["Facebook", "facebook(?:a|u|iem)?", "i"], ["TikTok", "tik ?tok(?:a|u|iem)?", "i"], ["YouTube", "you ?tub(?:e|a|ie|em)", "i"], ["LinkedIn", "linkedin(?:a|ie|em)?", "i"], ["Pinterest", "Pinterest(?:a|cie|em)?"]]
  .map(([pl, w, f]) => ({ rodzaj: "narzedzie", pl, en: { "Arkusze Google": "Google Sheets", "Dokumenty Google": "Google Docs", "Kalendarz Google": "Google Calendar" }[pl] || pl, w, f }));
// końcówki adresów wpisanych bez https:// (kometapizza.pl); reszta to najczęściej brak spacji po kropce („w domu.co dalej”)
// temat odpowiedzi → rysunek markerem na tablicy (BUD_IKONY); pierwszy pasujący, bez dopasowania zwykła kropka
const POZNANIE_TEMATY = [["jedzenie", "pizz|restaur|gastro|kawiar|kuchar|gotuj|piekar|ciast|cukier|jedzen|catering|food|cook|bak(?:e|ing)|coffee|kaw[aęy]"],
  ["aparat", "fot(?:o|k)|zdję|kamer|film|wideo|video|rolk|photo|reel|youtub|tiktok|instagr"], ["muzyka", "muzy|śpiew|gitar|pian(?:in|ist)|koncert|music|sing(?:er|ing)|band|podcast"],
  ["sport", "sport|trener|treningi|fitness|siłowni|bieg(?:am|ani)|joga|yoga|piłk|football|soccer|gym|coach|rower"], ["zdrowie", "zdrow|lekar|pielęgniar|dentyst|stomatolog|fizjoterap|psycholog|terapeut|medyc|health|doctor|nurse|therap|kosmety|fryzj|salon|beauty"],
  ["auto", "samoch|auto(?!r|m)|mechanik|kierowc|transport|taxi|taks|warsztat|car(?:s)?\\b|driver|garage"], ["dom", "nieruchom|budow|remont|mieszkan|archite|wnętrz|ogrod|hotel|noclegi|real estate|build|interior|garden|home"],
  ["nauka", "ucz(?:ę|eń|ennic|y)|stud(?:ent|iuj|ia)|szkoł|matur|egzamin|lekcj|korepet|kurs|learn|student|school|teach|exam|course"], ["ksiazka", "książ|pisz[ęe]|pisar|autor|redak|blog|tekst|book|writ(?:e|er|ing)|copy"],
  ["komputer", "program|komput|informaty|stron[ęay]|aplikacj|develop|kod(?:uj|er)|IT\\b|softw|websit|web|design|grafik|projekt|gr[ayę]\\b|game|app"], ["pieniadze", "księgow|finans|pieni|sprzeda|zarabi|inwest|bank|reklam|marketing|account|financ|sales|sell|money|ads\\b|advert"],
  ["sklep", "sklep|firm|butik|handel|e-?commerce|shop|store|business|compan"], ["ludzie", "klien|zesp|rodzin|dzieci|ludzi|emeryt|wolontar|client|customer|team|famil|kids|people|retir"], ["czas", "czas|porząd|organiz|plan|grafik|wolne|time|tidy|order|schedul"]]
  .map(([temat, wzor]) => [temat, new RegExp(`(?<![\\p{L}])(?:${wzor})`, "iu")]);
const POZNANIE_KONCOWKI = /\.(?:pl|com|eu|net|org|io|dev|app|shop|store|info|biz|de|uk|fr|es|it|cz|studio|online|site|blog|art|tv)$/;

// czyste pomocniki (testy: tests/js/hq_front.test.cjs)
const Poznanie = {
  temat: (tekst) => (POZNANIE_TEMATY.find(([, w]) => w.test(String(tekst || ""))) || ["kropka"])[0],
  // rodzaj linku z wpisu: @konto = Instagram, domeny serwisów, Mapy Google, inna domena = strona; null = nie link
  link(wpis) {
    const w = String(wpis || "").trim().replace(/^[<("„']+|[>),.;:!?"”']+$/g, "");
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
  // co da się pewnie rozpoznać w opowieści, w kolejności z tekstu, bez powtórek: linki i konta, miejsca, narzędzia.
  // Konto @nazwa dostaje serwis ze słowa tuż przed nim („na TikToku @kometa”), a bez niego jest po prostu profilem.
  znaki(tekst) {
    const t = String(tekst || ""), out = [], linki = [];
    const dodaj = (z) => { if (!out.some((x) => x.klucz === z.klucz)) out.push(z); };
    for (const m of t.matchAll(/[^\s,;]+/g)) {
      const l = Poznanie.link(m[0]);
      if (!l) continue;
      const adres = /^[<("„']*(https?:\/\/|www\.)/i.test(m[0]);
      if (m[0].includes("@") && l.wartosc.startsWith("@") && !adres && !/\.com\//i.test(m[0])) {
        const przed = t.slice(Math.max(0, m.index - 30), m.index).toLowerCase();
        const serwis = [["tiktok", /tik ?tok/g], ["facebook", /facebook|\bfb\b/g], ["youtube", /you ?tub/g], ["linkedin", /linkedin/g], ["instagram", /insta|\big\b/g]]
          .map(([r, w]) => [r, [...przed.matchAll(w)].reduce((_, x) => x.index, -1)]).filter(([, i]) => i >= 0).sort((a, b) => b[1] - a[1])[0];
        l.rodzaj = serwis ? serwis[0] : "inne";
        l.profil = !serwis;
      } else if (l.rodzaj === "strona" && !adres && !POZNANIE_KONCOWKI.test(l.wartosc.split("/")[0].toLowerCase())) continue;
      linki.push([m.index, m.index + m[0].length]);
      dodaj({ ...l, link: true, klucz: `l:${l.wartosc.toLowerCase()}`, i: m.index });
    }
    for (const s of [...POZNANIE_MIEJSCA, ...POZNANIE_NARZEDZIA]) {
      if (out.some((x) => x.link && x.rodzaj === s.pl.toLowerCase())) continue;       // „na TikToku @kometa” to jedna kartka
      s.re = s.re || new RegExp(`(?<![\\p{L}\\p{N}@./-])(?:${s.w})(?![\\p{L}\\p{N}]|[.-][\\p{L}\\p{N}])`, `gu${s.f || ""}`);
      for (const m of t.matchAll(s.re)) {
        if (linki.some(([a, b]) => m.index >= a && m.index < b)) continue;
        dodaj({ rodzaj: s.rodzaj, wartosc: isPL() ? s.pl : s.en, klucz: `${s.rodzaj[0]}:${s.pl}`, i: m.index });
        break;
      }
    }
    return out.sort((a, b) => a.i - b.i).slice(0, KARTKI_MAKS);
  },
  // pole „strona, Instagram albo mapa”: każde słowo, które jest adresem albo @kontem (tu @konto = Instagram)
  linkiPola(tekst) {
    return String(tekst || "").split(/[\s,;]+/).map(Poznanie.link).filter(Boolean).map((l, i) => ({ ...l, link: true, klucz: `l:${l.wartosc.toLowerCase()}`, i }));
  },
  // z tego samego pola to, czego nie da się rozpoznać jako linku: kawałki między przecinkami słowo w słowo, bo nic,
  // co ktoś wpisał, nie może zniknąć („Salon Loki na Facebooku, instagram: loki_radom”)
  wpisyPola(tekst) {
    return String(tekst || "").split(/[,;\n]+/).map((k) => k.trim()).filter((k) => {
      const slowa = k.split(/\s+/), reszta = slowa.filter((s) => !Poznanie.link(s));
      return reszta.length < slowa.length ? reszta.some((s) => !POZNANIE_PUSTE_SLOWA.test(s)) : /[\p{L}\p{N}]/u.test(k);
    }).map((k, i) => ({ rodzaj: "wpis", wartosc: k, klucz: `w:${k.toLowerCase()}`, i }));
  },
  // zajęcie do zapisu: własny opis, a wybrana odpowiedź obok niego; „Prowadzę firmę” przy opisie mówi już sama firma
  zajecie(opis, wybor, zFirmy) {
    const o = String(opis || "").trim();
    return !o ? wybor || "" : !wybor || zFirmy ? o : `${o} (${wybor})`;
  },
  // linki do zapisu z kolejnych źródeł (pole firmy, opowieść), bez powtórek, najwyżej 6
  linki(...listy) {
    const out = [];
    for (const l of listy.flat().filter((z) => z.link))
      if (!out.some((x) => x.wartosc.toLowerCase() === l.wartosc.toLowerCase())) out.push({ rodzaj: l.rodzaj, wartosc: l.wartosc });
    return out.slice(0, LINKI_MAKS);
  },
  // początek zdania dopisany do opowieści: w nowym akapicie, gdy coś już jest
  dopisz(tekst, poczatek) {
    const t = String(tekst || "").replace(/\s+$/, "");
    return `${t ? `${t}\n\n` : ""}${poczatek} `;
  },
  // dostawca klucza API zgadnięty po przedrostku (lista [[przedrostek, id]] z GET /app/klucz, ta sama co
  // mozg.PRZEDROSTKI na serwerze): id dostawcy albo null (zły kształt, nieznany przedrostek)
  dostawca(klucz, przedrostki = []) {
    const k = String(klucz || "").trim();
    if (!/^[A-Za-z0-9_.-]{16,300}$/.test(k)) return null;
    const p = przedrostki.find(([pr]) => k.startsWith(pr));
    return p ? p[1] : null;
  },
  // jedna linia: bez znaków sterujących, spacje złączone, bez kropki na końcu
  imie(s) { return String(s || "").replace(/[\u0000-\u001f\u007f]/g, " ").replace(/\s+/g, " ").trim().slice(0, 40).trim().replace(/[.,;:!?]+$/, ""); },
};

// Mówione kwestie: stałe, bez imienia w środku (imię jest tylko na ekranie), bo mogą mieć gotowe nagranie
// hq/web/glos/<język>/<klucz>.mp3. Tekst kwestii to „mowa.<klucz>”; zmiana tekstu wymaga nowego nagrania.
const POZNANIE_MOWA = ["imie", "zajecie", "firma", "firma_nazwa", "cel", "historia", "pokaz_strona", "pokaz_film", "pokaz_research", "pokaz_komputer", "mozg", "mozg_zapisane", "mam_mozg", "gotowe"];
// tekst w obu językach: po zmianie języka gotowa odpowiedź dalej jest gotową odpowiedzią, a nie czyimś opisem
const wObuJezykach = (klucz) => [SLOWNIK.pl[klucz], SLOWNIK.en[klucz]];
const gotowaOdpowiedz = (grupa, klucze, t) => klucze.find((k) => wObuJezykach(`poz.${grupa}.${k}`).includes(t));
// zapisane wcześniej zajęcie: gotowa odpowiedź wraca jako wybór, reszta jako własny opis
const zajecieZTekstu = (t) => { const status = gotowaOdpowiedz("zaj", POZNANIE_ZAJECIA, t); return status ? { status } : { zajecie: t }; };
// wybrany cel w bieżącym języku; własne słowa zostają, jakie są
const celPoznania = (t) => { const k = gotowaOdpowiedz("cel", [...POZNANIE_CELE.firma, ...POZNANIE_CELE.inne], t); return k ? T(`poz.cel.${k}`) : t; };
const mowaPoznania = (klucz) => ({ nagranie: klucz, tekst: T(`mowa.${klucz}`) });
// błąd trzymany jako klucz tekstu albo błąd API, więc po zmianie języka mówi już w nowym
const bladTekst = (b) => (!b ? "" : typeof b === "string" ? T(b) : b.status ? b.tekst() : T("blad.siec"));
// klucz kwestii na dany krok. W ciemnym holu Jarvo milczy: przeglądarka nie gra dźwięku przed pierwszym kliknięciem,
// więc „Cześć” pada dopiero po zapaleniu światła.
function kwestiaPoznania(krok, d) {
  if (krok === "witaj" || krok === "pokaz") return null;      // w pokazie każdy pokój ma własną kwestię (`pokaz_<pokój>`)
  if (krok === "firma" && d.maFirme) return "firma_nazwa";
  if (krok !== "mozg") return krok;
  return d.start ? "mam_mozg" : d.model ? "gotowe" : d.zapisane ? "mozg_zapisane" : "mozg";
}

// ---- karta „Mózg”: konto ChatGPT (kod urządzenia: otwórz stronę, wpisz kod, czekamy na zalogowanie), klucz API
// dowolnego dostawcy z rejestru Hermesa albo własne narzędzie z subskrypcją (agy, omp: dostawca Hermesa przez ACP).
// Klucz idzie tylko do POST /app/klucz (pole hasła, bez podpowiedzi przeglądarki) i nie zostaje w stanie po wysłaniu.
function MozgChatgpt({ gotowe, wejscie }) {
  const [st, setSt] = useState({ etap: "start", kod: "", url: "", sid: "", co: 5, blad: null });
  const [skopiowane, setSkopiowane] = useState("");       // "" | „tak” | „recznie” (przeglądarka nie dała skopiować)
  const sid = useRef(""), otworz = useRef(null), kod = useRef(null);
  // po „Zaloguj się” przycisk znika, więc fokus idzie na „Otwórz stronę”, a nie na początek strony
  useEffect(() => { if (st.etap === "czeka" && otworz.current) otworz.current.focus({ preventScroll: true }); }, [st.etap]);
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
        if (r.status !== "pending") { sid.current = ""; setSt((x) => ({ ...x, etap: "blad", blad: r.status === "expired" ? "poz.chatgpt_wygasl" : "poz.chatgpt_blad" })); return; }
      } catch (e) {
        if (stop) return;
        if (e.status === 404) { sid.current = ""; setSt((x) => ({ ...x, etap: "blad", blad: "poz.chatgpt_wygasl" })); return; }
        if (e.status && e.status !== 0) { setSt((x) => ({ ...x, etap: "blad", blad: e })); return; }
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
      setSt({ etap: "blad", kod: "", url: "", sid: "", co: 5, blad: e });
    }
  };
  // panel po http pod adresem IP nie ma schowka: copyText próbuje starszą drogą, a gdy i ta odmówi, zaznaczamy kod
  const kopiuj = () => copyText(st.kod).then(() => { setSkopiowane("tak"); setTimeout(() => setSkopiowane(""), 2000); }, () => {
    window.getSelection().selectAllChildren(kod.current);
    setSkopiowane("recznie");
  });
  if (st.etap === "start" || st.etap === "startuje") {
    return html`<div class="j-mozg-tresc"><button type="button" class="j-btn j-btn-glowny" ref=${wejscie} onClick=${zacznij}
        disabled=${st.etap === "startuje"}>${st.etap === "startuje" ? html`<${Spinner}/>` : null}${T("poz.chatgpt_zaloguj")}<${Ikona} n="right" r=${16}/></button>
      <p class="j-mozg-o">${T("poz.chatgpt_jak")}</p></div>`;
  }
  if (st.etap === "blad") {
    return html`<div class="j-mozg-tresc"><p class="j-poz-blad" role="alert">${bladTekst(st.blad)}</p>
      <button type="button" class="j-btn" ref=${wejscie} onClick=${zacznij}>${T("poz.ponow")}</button></div>`;
  }
  return html`<div class="j-mozg-tresc">
    <ol class="j-mozg-kroki">
      <li><span>${T("poz.chatgpt_krok1")}</span>
        <a class="j-btn" ref=${otworz} href=${st.url} target="_blank" rel="noopener noreferrer">${T("poz.chatgpt_otworz")}<${Ikona} n="ext" r=${14}/></a></li>
      <li><span>${T("poz.chatgpt_krok2")}</span>
        <span class="j-mozg-kod" ref=${kod} data-kod="">${st.kod}</span>
        ${skopiowane === "recznie" ? html`<b class="j-mozg-recznie" role="status">${T("poz.chatgpt_przytrzymaj")}</b>`
          : html`<button type="button" class="j-btn" onClick=${kopiuj}>${T(skopiowane ? "poz.chatgpt_skopiowane" : "poz.chatgpt_kopiuj")}</button>`}</li>
    </ol>
    <p class="j-mozg-o">${T("poz.chatgpt_odrzuca")}</p>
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
      setSt({ trwa: false, blad: err });
    }
  };
  const rejestracja = (dostawcy.find((d) => d.id === id) || {}).rejestracja;
  return html`<div class="j-mozg-tresc">
    <label class="j-poz-pole"><span class="j-poz-e">${T("poz.klucz_etykieta")}</span>
      <input ref=${wejscie} type="password" enterKeyHint="go" value=${klucz} maxLength="400" autoComplete="off" spellCheck="false"
        autoCapitalize="off" placeholder=${T("poz.klucz_przyklad")} data-klucz="" readOnly=${st.trwa}
        onInput=${(e) => { setKlucz(e.target.value); setSt({ trwa: false, blad: null }); }}
        onKeyDown=${(e) => { if (e.key === "Enter") wyslij(e); }}/></label>
    <label class="j-poz-pole"><span class="j-poz-e">${T("poz.klucz_dostawca")}</span>
      <select value=${id} disabled=${st.trwa || !dostawcy.length} data-dostawca=""
        onChange=${(e) => { setWybrany(e.currentTarget.value); setSt({ trwa: false, blad: null }); }}>
        <option value="">${T("poz.klucz_wybierz")}</option>
        ${dostawcy.map((d) => html`<option key=${d.id} value=${d.id}>${d.nazwa}</option>`)}</select></label>
    <p class="j-mozg-o" aria-live="polite">${klucz.trim()
      ? (nazwa ? html`<span class="j-poz-znacznik"><${Ikona} n="check" r=${13}/>${nazwa}</span>` : T(lista ? "poz.klucz_nieznany" : "poz.klucz_lista"))
      : (rejestracja
        ? html`${T("poz.klucz_brak")} <a href=${rejestracja} target="_blank" rel="noopener noreferrer">${rejestracja.replace(/^https?:\/\//, "").replace(/\/$/, "")}</a>`
        : html`${T("poz.klucz_brak")} <a href="https://openrouter.ai/keys" target="_blank" rel="noopener noreferrer">openrouter.ai/keys</a>`)}</p>
    ${st.blad && html`<p class="j-poz-blad" role="alert">${bladTekst(st.blad)}</p>`}
    <div class="j-poz-akcje"><button type="button" class="j-btn j-btn-glowny" disabled=${!id || !ksztalt || st.trwa} onClick=${wyslij}>
      ${st.trwa ? html`<${Spinner}/>${T("poz.klucz_sprawdzam", { nazwa })}` : T("poz.klucz_podlacz")}${st.trwa ? null : html`<${Ikona} n="right" r=${16}/>`}</button></div>
  </div>`;
}

// własne narzędzie z subskrypcją: tylko programy, z którymi Hermes już zrobił sesję próbną (GET /app/klucz `narzedzia`)
function MozgNarzedzie({ gotowe, narzedzia, zwarta = false }) {
  const [st, setSt] = useState({ trwa: "", blad: null });
  const [potw, setPotw] = useState(null);
  const podlacz = async (n) => {
    if (st.trwa) return;
    setPotw(null);
    setSt({ trwa: n.id, blad: null });
    try {
      gotowe(await api.mozgCli(n.id));
    } catch (err) {
      setSt({ trwa: "", blad: err });
    }
  };
  return html`<div class="j-mozg-tresc">
    <p class="j-mozg-cli-uwaga" role="note">${T("poz.cli_uwaga")}</p>
    <p class="j-mozg-o">${T("poz.cli_jak")}</p>
    ${narzedzia.filter((n) => !zwarta || !potw || potw.id === n.id).map((n) => html`<div key=${n.id} class="j-poz-akcje" data-narzedzie=${n.id}>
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
          ${!zwarta && html`<small class="j-mozg-o">${T("poz.cli_dziala")}</small>`}`}
    </div>`)}
    ${st.blad && html`<p class="j-poz-blad" role="alert">${bladTekst(st.blad)}</p>`}
  </div>`;
}

// gotowe dopiero po końcu pracy w tle: między zgłoszeniem „gotowe” a wynikiem panel włącza rutyny (poranny brief)
function mozgLokalnyGotowy(inst, startowany = false) {
  return !!(inst && inst.etap === "gotowe" && !inst.trwa && (startowany || !inst.wynik || inst.wynik.domyslny !== false));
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

function MozgLokalny({ gotowe, wejscie, plan, odswiez, ustawInstalacje, domyslny = true, naChmure, zwarta = false }) {
  const [hfOtwarte, setHfOtwarte] = useState(false);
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
      setBlad(er);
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
      setHfBlad(er && er.tekst ? er : "poz.hf_blad");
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
      setBlad(er);
      setLaczy(false);
    }
  };

  if (plan === null) return html`<div class="j-mozg-tresc"><p class="j-mozg-czeka" role="status"><${Spinner}/>${T("poz.lokalny_sprawdzam")}</p></div>`;
  if (gotowy) return html`<div class="j-mozg-tresc j-mozg-lok" data-lokalny-gotowe=""><p class="j-mozg-czeka" role="status"><${Spinner}/>${T("poz.otwieram")}</p></div>`;

  const proc = Math.max(0, Math.min(100, Number(inst.procent || 0)));
  const fmt = (b) => (b >= 1e9 ? `${(b / 1e9).toFixed(1).replace(".", isPL() ? "," : ".")} GB` : b >= 1e6 ? `${Math.round(b / 1e6)} MB` : b >= 1e3 ? `${Math.round(b / 1e3)} KB` : "");
  const tekstBledu = mozgLokalnyJednoZdanie(bladTekst(blad) || (inst.etap === "blad" ? (isPL() ? inst.blad : (inst.blad_en || inst.blad)) : ""));
  const serwery = plan.serwery || [];
  const plikiTxt = (n) => (isPL() ? `${n} ${n === 1 ? "plik" : n % 10 >= 2 && n % 10 <= 4 && (n % 100 < 10 || n % 100 >= 20) ? "pliki" : "plików"}`
    : `${n} file${n === 1 ? "" : "s"}`);

  if (trwa) {
    const aktywny = krokModelu(inst);
    const krokId = KROKI_MODELU[Math.min(aktywny, KROKI_MODELU.length - 1)];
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
        ${KROKI_MODELU.map((k, i) => {
          const st = i < aktywny ? "gotowy" : i === aktywny ? "trwa" : "czeka";
          return html`<li key=${k} class=${cx("j-mozg-krok-i", `is-${st}`)} data-krok=${k} data-stan=${st}>
            <span class="j-mozg-krok-zn" aria-hidden="true">${st === "gotowy" ? html`<${Ikona} n="check" r=${13}/>`
              : st === "trwa" ? html`<${Spinner} r=${11}/>` : html`<span class="j-mozg-krok-kropka"></span>`}</span>
            <span>${T(`poz.lokalny_krok_${k}`)}</span>
          </li>`;
        })}
      </ol>
      ${zwarta && html`<p class="j-mozg-o" data-w-tle="">${T("poz.w_tle")}</p>`}
    </div>`;
  }

  const blokBledu = tekstBledu ? html`<div class="j-mozg-blad-blok" role="alert" data-lokalny-blad="">
    <p class="j-poz-blad">${tekstBledu}</p>
    <button type="button" class="j-btn" data-lokalny-ponow="" onClick=${() => pobierz(ostatnieCialo.current)}>${T("poz.ponow")}</button>
  </div>` : null;

  const poleHf = html`<div class="j-mozg-hf-t">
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
    ${hfBlad && html`<p class="j-poz-blad" role="alert" data-hf-blad="">${mozgLokalnyJednoZdanie(bladTekst(hfBlad))}</p>`}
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
  // w spotkaniu własny model zajmuje miejsce propozycji, więc strona się nie wydłuża; w Ustawieniach rozwija się pod nią
  if (zwarta && hfOtwarte) return html`<div class="j-mozg-tresc j-mozg-lok is-hf" data-hf-sekcja=""><button type="button" class="j-link j-mozg-hf-x" onClick=${() => setHfOtwarte(false)}>${T("poz.hf_zamknij")}</button>${poleHf}${blokBledu}</div>`;
  const blokHf = zwarta ? html`<button type="button" class="j-link" data-hf-otworz="" onClick=${() => setHfOtwarte(true)}>${T("poz.hf_rozwin")}</button>`
    : html`<details class="j-mozg-hf" data-hf-sekcja=""><summary>${T("poz.hf_rozwin")}</summary>${poleHf}</details>`;

  if (!plan.mozliwy && !serwery.length) {
    return html`<div class="j-mozg-tresc j-mozg-lok" data-lokalny-slaby="">
      <p class="j-mozg-o">${isPL() ? (plan.powod || plan.zdanie) : (plan.powod_en || plan.zdanie_en || plan.powod)}</p>
      <div class="j-poz-akcje">
        <button type="button" class="j-btn j-btn-glowny" onClick=${() => naChmure("chatgpt")}>${T("poz.kupon_chatgpt")}</button>
        <button type="button" class="j-btn" onClick=${() => naChmure("klucz")}>${T("poz.kupon_klucz")}</button>
      </div>
      ${zwarta ? html`<p class="j-mozg-o" data-konto="">${T("poz.konto_t")}: <a href="https://chatgpt.com/" target="_blank" rel="noopener noreferrer">chatgpt.com</a></p>` : html`<div class="j-mozg-konto" data-konto=""><b>${T("poz.konto_t")}</b>
        <ol><li>${T("poz.konto_1")} <a href="https://chatgpt.com/" target="_blank" rel="noopener noreferrer">chatgpt.com</a></li>
          <li>${T("poz.konto_2")}</li>
          <li>${T("poz.konto_3")} <button type="button" class="j-link" onClick=${() => naChmure("chatgpt")}>${T("poz.chatgpt_zaloguj")}</button></li></ol>
        <p class="j-mozg-o">${T("poz.konto_o")}</p></div>`}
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

// Karta mózgu: jedno pytanie („Co masz pod ręką?”) i odpowiedzi zwykłymi słowami; szczegóły rozwijają się pod wybraną.
// W pierwszym spotkaniu od razu otwarta najprostsza droga (`otwarta`); w Ustawieniach › Model karta stoi zwinięta i bez
// modelu lokalnego (pod spodem jest tam pełna karta ModelLokalny z instalatorem i wykrytymi serwerami). `naPostep`
// dostaje postęp pobierania modelu 0..1 (kostka na dłoni Jarva napełnia się razem z nim).
function KartaMozgu({ gotowe, wejscie, otwarta = null, bezLokalnego = false, zwarta = false, naPostep }) {
  const [tryb, setTryb] = useState(otwarta);
  const [lista, setLista] = useState(null);
  const [narzedzia, setNarzedzia] = useState([]);
  const [plan, setPlan] = useState(null);
  const id = useIdJarvo();
  const odswiezPlan = () => zadanie("GET", "/app/lokalne/plan").then((r) => { setPlan(r); return r; },
    () => { setPlan((p) => p || { mozliwy: false, serwery: [], instalacja: {}, powod: SLOWNIK.pl["blad.siec"], powod_en: SLOWNIK.en["blad.siec"] }); });
  useEffect(() => {
    let stop = false;
    api.kluczDostawcy().then((r) => { if (!stop) setLista(r); }, () => { if (!stop) setLista({ dostawcy: [], przedrostki: [] }); });
    if (!bezLokalnego) odswiezPlan().catch(() => {});
    // programy z subskrypcją: panel sprawdza je w tle; dopóki pierwszej próby nie ma (`sprawdzam`), pytamy co 3 s,
    // a odpowiedź pokazuje się, gdy wynik dojdzie
    let t = 0;
    const narz = () => api.mozgNarzedzia().then((r) => {
      if (stop) return;
      setNarzedzia(r.narzedzia || []);
      if (r.sprawdzam) t = setTimeout(narz, 3000);
    }, () => {});
    narz();
    return () => { stop = true; clearTimeout(t); };
  }, []);
  // model już się pobiera (odświeżona strona, druga karta): od razu widać postęp
  const inst = (plan && plan.instalacja) || {};
  useEffect(() => { if (inst.trwa) setTryb("lokalny"); }, [!!inst.trwa]);
  useEffect(() => { if (naPostep && plan) naPostep(inst.trwa ? Math.max(0.04, Math.min(1, Number(inst.procent || 0) / 100)) : 0); }, [plan === null, inst.trwa, inst.procent]);
  const slaby = plan !== null && !plan.mozliwy && !(plan.serwery || []).length;
  const co = narzedzia.map((n) => n.nazwa).join(", ");
  const opcje = [{ t: "chatgpt", opis: "poz.kupon_chatgpt_o", znacznik: T("poz.kupon_chatgpt_z"), tresc: () => html`<${MozgChatgpt} gotowe=${gotowe} wejscie=${wejscie}/>` },
    !bezLokalnego && { t: "lokalny", opis: slaby ? "poz.lokalny_slaby_krotko" : "poz.kupon_lokalny_o", znacznik: !slaby && T("poz.kupon_lokalny_z"),
      tresc: () => html`<${MozgLokalny} gotowe=${gotowe} wejscie=${wejscie} plan=${plan} odswiez=${odswiezPlan} zwarta=${zwarta}
        ustawInstalacje=${(i) => setPlan((p) => (p ? { ...p, instalacja: i } : { mozliwy: true, serwery: [], instalacja: i }))}
        domyslny=${true} naChmure=${setTryb}/>` },
    narzedzia.length > 0 && { t: "cli", opis: "poz.kupon_cli_o", tresc: () => html`<${MozgNarzedzie} gotowe=${gotowe} narzedzia=${narzedzia} zwarta=${zwarta}/>` },
    { t: "klucz", opis: bezLokalnego ? "poz.kupon_klucz_u" : "poz.kupon_klucz_o", tresc: () => html`<${MozgKlucz} gotowe=${gotowe} wejscie=${wejscie} lista=${lista}/>` }].filter(Boolean);
  // spotkanie: zwarte wiersze, a szczegóły wybranego zawsze w tym samym miejscu pod nimi, więc strona nie zmienia wysokości
  if (zwarta) {
    const teraz = opcje.find((o) => o.t === tryb) || opcje[0];
    return html`<div class="j-mozg-karta is-zwarta" data-tryb=${teraz.t}>
      <div class="j-poz-kupony" role="group" aria-label=${T("poz.mozg_wybor")}>${opcje.map((o) => html`<button type="button" key=${o.t} class=${cx("j-poz-kupon", o === teraz && "is-wybrany")} aria-pressed=${o === teraz}
        aria-controls=${`${id}-panel`} data-kupon=${o.t} onClick=${() => setTryb(o.t)}><b>${T(`poz.kupon_${o.t}`)}${o.znacznik && html`<em>${o.znacznik}</em>`}</b>
        <small>${T(`poz.kupon_${o.t === "lokalny" && slaby ? "slaby" : o.t}_k`, { co })}</small></button>`)}</div>
      <div id=${`${id}-panel`} key=${teraz.t} class="j-mozg-panel" role="region" aria-label=${T(`poz.kupon_${teraz.t}`)}>${teraz.tresc()}</div>
    </div>`;
  }
  return html`<div class="j-mozg-karta" data-tryb=${tryb || ""}>
    <div class="j-poz-kupony" role="group" aria-label=${T("poz.mozg_wybor")}>${opcje.map(({ t, opis, znacznik, tresc }) => html`<div key=${t} class=${cx("j-poz-opcja", tryb === t && "is-wybrany")}>
      <button type="button" class="j-poz-kupon" aria-expanded=${tryb === t} aria-controls=${`${id}-${t}`} data-kupon=${t} onClick=${() => setTryb(tryb === t ? null : t)}>
        <span class="j-poz-kupon-t"><b>${T(`poz.kupon_${t}`)}${znacznik && html`<em>${znacznik}</em>`}</b><small>${T(opis, { co })}</small></span><${Ikona} n="down" r=${20}/></button>
      <div id=${`${id}-${t}`} hidden=${tryb !== t}>${tryb === t && tresc()}</div></div>`)}</div>
  </div>`;
}

// pole na jedną odpowiedź, które rośnie na kolejną linię zamiast uciekać w bok; Enter wysyła formularz
function PoleRosnace({ pole, ustaw, ...p }) {
  const wlasne = useRef(null), ref = pole || wlasne;
  React.useLayoutEffect(() => {
    const el = ref.current;
    el.style.height = "auto";
    el.style.height = `${el.scrollHeight}px`;
  }, [p.value]);
  // Klawiatura ekranowa może zgłosić nową linię bez keydown Enter. Wklejenie wielu linii to nadal tekst.
  const wpis = (e) => {
    const { inputType, isComposing } = e.nativeEvent;
    if (!isComposing && (inputType === "insertLineBreak" || inputType === "insertParagraph")) {
      e.currentTarget.value = p.value;
      e.currentTarget.form.requestSubmit();
    } else ustaw(e.target.value.replace(/\s*\n\s*/g, " "));
  };
  return html`<textarea ref=${ref} rows="1" enterKeyHint="go" ...${p} onInput=${wpis}
    onKeyDown=${(e) => { if (e.key === "Enter" && !e.nativeEvent.isComposing) { e.preventDefault(); e.currentTarget.form.requestSubmit(); } }}></textarea>`;
}

// ---- opowieść: duża kartka na swobodny tekst, początki zdań dla kogoś, kto nie wie, od czego zacząć
const HISTORIA_ZDANIA = [1, 2, 3, 4, 5];
function Opowiesc({ tekst, ustaw, pole, pisze, maks, zapisuje }) {
  const [przyklad, setPrzyklad] = useState(1);
  // przykłady zmieniają się tylko nad pustą kartką: raz pizzeria, raz uczeń, raz emeryt, raz programista
  useEffect(() => {
    if (tekst || window.matchMedia("(prefers-reduced-motion: reduce)").matches) return undefined;
    const t = setInterval(() => setPrzyklad((n) => n % 4 + 1), 7000);
    return () => clearInterval(t);
  }, [!tekst]);
  const zacznij = (n) => {
    const nowy = Poznanie.dopisz(tekst, T(`poz.zdanie${n}`)).slice(0, maks);
    ustaw(nowy);
    requestAnimationFrame(() => { const p = pole.current; if (p) { p.focus({ preventScroll: true }); p.setSelectionRange(nowy.length, nowy.length); p.scrollTop = p.scrollHeight; } });
  };
  const wolne = HISTORIA_ZDANIA.filter((n) => !wObuJezykach(`poz.zdanie${n}`).some((z) => tekst.includes(z)));
  return html`<label class="j-poz-kartka"><span class="j-sr">${T("poz.historia")}</span>
      <textarea ref=${pole} value=${tekst} readOnly=${zapisuje} placeholder=${T(`poz.historia_p${przyklad}`)} data-historia=""
        onInput=${(e) => { ustaw(e.target.value); pisze(); }}></textarea></label>
    ${wolne.length > 0 && html`<div class="j-poz-zdania" role="group" aria-label=${T("poz.zacznij")}><p>${T(tekst.trim() ? "poz.zacznij2" : "poz.zacznij")}</p>
      ${wolne.map((n) => html`<button type="button" key=${n} disabled=${zapisuje} onClick=${() => zacznij(n)}>${T(`poz.zdanie${n}`)}…</button>`)}</div>`}`;
}

// PL / EN w górnym pasku: jeden przycisk, który przełącza na drugi język; jego nazwa jest już w tym drugim języku,
// żeby zrozumiał ją ten, kto go szuka
function PrzelacznikJezyka({ teraz, zmien, zajety }) {
  const drugi = teraz === "pl" ? "en" : "pl";
  return html`<button type="button" class="j-link j-jezyk-b" disabled=${zajety} data-jezyk=${teraz} lang=${drugi} onClick=${() => zmien(drugi)}
    aria-label=${drugi === "en" ? "EN, switch to English" : "PL, przełącz na polski"}>${["pl", "en"].map((j) => html`<span key=${j} class=${cx(j === teraz && "is-teraz")}>${j.toUpperCase()}</span>`)}</button>`;
}

function Poznajmy({ koniec, poczatek = "witaj" }) {
  const got = useSklep((s) => s.gotowosc);
  const wlasciciel = useSklep((s) => s.wlasciciel);
  const ileAgentow = useSklep((s) => s.kolejnosc.filter((n) => n !== "jarvo").length) || 9;
  const { mowi, zablokowany } = useGlos(), milczy = zablokowany || Glos.ustawienia().cisza, waski = useWaskiEkran();
  const obraz = usePakiet("budynek");
  const [Budynek, Napis, Rysunek] = ["Budynek", "Napis", "Rysunek"].map((n) => (obraz === "ok" ? Zasoby.wez(n) : null));
  const odMozgu = poczatek === "mozg";
  const [szkic] = useState(() => (odMozgu && got && got.profil_wlasciciela ? null : szkicPoznania()));
  const wznow = !!(!odMozgu && szkic && (szkic.imie || (szkic.krok === "pokaz" && got?.profil_wlasciciela)) && POZNANIE_KROKI.indexOf(szkic.krok) > 1);
  const [krok, setKrok] = useState(wznow ? szkic.krok : poczatek), [obrys, setObrys] = useState(false);
  const [d, setD] = useState(() => ({ ...POZNANIE_PUSTE, imie: (poczatek === "mozg" && wlasciciel && wlasciciel.imie) || "", ...(szkic || {}) }));
  const zmien = (n) => setD((x) => ({ ...x, ...n }));
  const { historia, zdjete } = d, jezyk = isPL() ? "pl" : "en", cel = celPoznania(d.cel);
  const [serwer, setSerwer] = useState(null);             // GET /app/poznanie: to, co już zapisane
  const [zapisane, setZapisane] = useState(krok === "pokaz");          // pokaz przychodzi po zapisie, także po odświeżeniu
  const [prosto, setProsto] = useState(false);           // z opowieści prosto do mózgu („Popraw opowieść”), bez pokazu
  const [scena, setScena] = useState({ od: 0, ms: 1 });  // pokaz: kiedy ruszyła praca w pokoju i ile trwa
  const [klikPokaz, setKlikPokaz] = useState(0);         // pokój wybrany ręcznie gra jeszcze raz
  const [zapis, setZapis] = useState({ trwa: false, blad: null });
  const [sesja, setSesja] = useState({ start: false, blad: null });   // „Mam mózg. Zaczynam pierwszą sesję.”
  const [postep, setPostep] = useState(null);             // 0..1 pobierania modelu na ten komputer; null = jeszcze nie wiadomo
  const [pisze, setPisze] = useState(false);
  const [niski, setNiski] = useState("");                 // mało miejsca: „niski” = niskie okno, „maly” = mały albo powiększony ekran; klawiatura telefonu to `data-pisze`
  const [przewiniete, setPrzewiniete] = useState(false);  // górna belka dostaje tło, gdy treść wjeżdża pod nią
  const [uciete, setUciete] = useState(0);                // ile znaków opowieści się nie zmieściło
  const [zapalony, setZapalony] = useState(false);        // finał: nagłówek zmienia się, gdy zapali się szyld na dachu
  const [dymek, setDymek] = useState("");                 // „poz.dymek_<…>”
  const korzen = useRef(null), wejscie = useRef(null), ruszone = useRef(!!(szkic && (szkic.historia || szkic.historiaWersja))), pisane = useRef(false), czas = useRef(0), czasPisania = useRef(0), znane = useRef(null), zmiana = useRef(null), mowiony = useRef(jezyk), poprawka = useRef(false);
  const podlaczony0 = !!(got && got.model && got.model.polaczony);
  // model z tego komputera jest podłączony chwilę przed końcem instalacji: spotkanie czeka na koniec, bo dopiero on
  // włącza poranny brief, o którym Jarvo mówi w finale
  const instaluje = podlaczony0 && got.model.dostawca === "local-ai" && postep !== 0;
  const model = podlaczony0 && !instaluje;
  const bylaSesja = !!(got && got.pierwsza_sesja);
  const profil = !!(got && got.profil_wlasciciela);
  const rutyny = !!(got && got.rutyny);
  const final = krok === "mozg" && (model || sesja.start);
  const bezRuchu = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  const czyste = Poznanie.imie(d.imie);
  // tablica w biurze: zatwierdzone odpowiedzi i to, co rozpoznane w polu firmy i w opowieści
  const linkiFirmy = useMemo(() => (d.maFirme ? Poznanie.linkiPola(d.linki) : []).filter((z) => !zdjete.includes(z.klucz)), [d.linki, d.maFirme, zdjete]);
  const zOpowiesci = useMemo(() => Poznanie.znaki(historia).filter((z) => !zdjete.includes(z.klucz) && !linkiFirmy.some((l) => l.klucz === z.klucz)), [historia, zdjete, linkiFirmy, jezyk]);
  // czego nie rozpoznaję w polu firmy, idzie słowo w słowo do opowieści; zapis dopiero po wyjściu z pola, bez migania
  const wpisy = useMemo(() => (d.maFirme ? Poznanie.wpisyPola(d.linki) : []).filter((z) => !zdjete.includes(z.klucz)), [d.linki, d.maFirme, zdjete]);
  const wpisyTekst = wpisy.length ? `${T("poz.wpis_prefiks")} ${wpisy.map((z) => z.wartosc).join(", ")}` : "";
  const historiaMaks = HISTORIA_MAKS - (wpisyTekst ? wpisyTekst.length + 2 : 0);
  const zajecie = Poznanie.zajecie(d.zajecie, d.status && T(`poz.zaj.${d.status}`), d.status === "firma");
  const odpowiedzi = [["zajecie", zajecie], ["firma", d.maFirme ? d.firma : ""], ["cel", cel]].filter(([k, v]) => v.trim() && POZNANIE_KROKI.indexOf(krok) > POZNANIE_KROKI.indexOf(k))
    .map(([rodzaj, v]) => ({ rodzaj, wartosc: v.trim(), klucz: `o:${rodzaj}`, stala: true }));
  const znaki = [...odpowiedzi, ...linkiFirmy, ...(krok === "firma" ? [] : wpisy), ...zOpowiesci];
  const naTablicy = POZNANIE_KROKI.indexOf(krok) > 1 && krok !== "mozg" && krok !== "pokaz" ? { imie: czyste, obrys: obrys ? T("poz.obrys") : "",
    lista: znaki.map((z) => ({ klucz: z.klucz, rodzaj: z.rodzaj, stala: !!z.stala, pelny: z.wartosc, tekst: z.link && z.rodzaj === "strona" ? z.wartosc.split("/")[0] : z.wartosc, opis: T(`poz.notka.${z.profil ? "profil" : z.rodzaj}`), zdejmij: T("poz.zdejmij", { co: z.wartosc }),
      temat: z.rodzaj === "firma" ? "sklep" : z.stala ? Poznanie.temat(z.wartosc) : z.rodzaj === "miejsce" || z.rodzaj === "narzedzie" ? z.rodzaj : z.link ? "link" : "kropka" })),
    napisy: { sciana: T("poz.sciana"), wiecej: T("poz.wiecej_kartek", { n: znaki.length }), mniej: T("poz.mniej_kartek") }, zdejmij: (k) => zmien({ zdjete: [...zdjete, k] }) } : null;
  // powitanie: "" = ciemno, „zapala” = Jarvo sięga do włącznika, „jasno” = lampa świeci i pada pierwsza kwestia
  const [swiatlo, setSwiatlo] = useState(""), przywitany = useRef(false), jasno = swiatlo === "jasno";
  const kwestia = kwestiaPoznania(krok === "witaj" && jasno ? "imie" : krok, { maFirme: d.maFirme, model, zapisane: prosto, start: sesja.start });

  // stałe kwestie do lektora od razu (wsad w tle), żeby grały bez czekania; zapisana opowieść do poprawienia
  useEffect(() => {
    Glos.przygotuj(POZNANIE_MOWA.map(mowaPoznania));
    zadanie("GET", "/app/poznanie").then((r) => {
      if (!r) return;
      setSerwer(r);
      // wpisane tutaj wygrywa z zapisanym wcześniej
      setD((x) => ({ ...x, imie: x.imie || r.imie || "", ...(x.zajecie || x.status ? {} : zajecieZTekstu(r.zajecie || "")), firma: x.firma || r.firma || "", maFirme: x.maFirme === null && r.firma ? true : x.maFirme,
        linki: x.linki || (r.linki || []).map((l) => l.wartosc).join(" "), cel: x.cel || (r.cele || [])[0] || "", historia: ruszone.current ? x.historia : r.historia || "" }));
    }, () => Komunikaty.pokaz(T("poz.odczyt_profilu"), { rodzaj: "blad" }));
    return () => { Glos.ucisz(); clearTimeout(czas.current); clearTimeout(czasPisania.current); };
  }, []);
  useEffect(() => {
    const ekran = korzen.current && korzen.current.parentElement;
    if (!ekran) return undefined;
    const obs = new ResizeObserver(() => { uklad(); requestAnimationFrame(odslon); });
    // pole, w którym ktoś pisze, stoi zawsze nad dolnym paskiem, także gdy klawiatura telefonu zabierze pół ekranu
    const wPole = () => { uklad(); requestAnimationFrame(odslon); setTimeout(odslon, 350); };
    const zPola = () => setTimeout(uklad, 0);           // po fokusie następnego pola
    const przewija = () => setPrzewiniete(ekran.scrollTop > 6);
    obs.observe(ekran);
    ekran.addEventListener("focusin", wPole);
    ekran.addEventListener("focusout", zPola);
    ekran.addEventListener("scroll", przewija, { passive: true });
    return () => { obs.disconnect(); clearTimeout(pelny.current.t); ekran.removeEventListener("focusin", wPole); ekran.removeEventListener("focusout", zPola); ekran.removeEventListener("scroll", przewija); };
  }, [obraz]);
  // klawiatura telefonu: `data-pisze` zwija scenę i dopiski (style.css), żeby pole i „Dalej” stały nad nią razem. Gdy fokus
  // schodzi z pola, od razu wraca pełny układ, liczony z wysokości bez klawiatury (--j-vh), więc jej zjazd niczego nie rusza.
  // Scena pod spodem trzyma rozmiar (--scena-h) i gra dalej. Atrybut stoi poza Reactem, bo musi zmienić się w tej samej klatce
  const pelny = useRef({ w: 0, h: 0, t: 0, scena: 0 });
  const uklad = () => {
    const k = korzen.current, ekran = k && k.parentElement;
    if (!ekran) return;
    const w = ekran.offsetWidth, h = ekran.clientHeight, p = pelny.current, a = document.activeElement;
    clearTimeout(p.t);
    if (p.w !== w || h > p.h || w >= 1024 || !window.matchMedia("(pointer: coarse)").matches) { p.w = w; p.h = h; }
    const zakryte = h < p.h, wPolu = h < p.h - 120 && k.contains(a) && a.matches("textarea, input");
    if (wPolu) k.style.setProperty("--scena-h", `${p.scena}px`);
    if (wPolu) k.dataset.pisze = h < 300 ? "ciasno" : ""; else delete k.dataset.pisze;      // „ciasno” = telefon w poziomie
    if (zakryte) k.style.setProperty("--j-vh", `${p.h}px`); else k.style.removeProperty("--j-vh");
    const scena = k.querySelector(".j-bud");
    if (!wPolu && scena) p.scena = scena.offsetHeight;
    // klawiatura wjeżdża i zjeżdża stopniami, więc niższą wysokość bez pola uznajemy dopiero, gdy się ustoi (podzielony ekran)
    if (zakryte && !wPolu) p.t = setTimeout(() => { p.h = 0; uklad(); }, 900);
    setNiski(w >= 1024 ? "" : w < 330 || p.h < 400 ? "maly" : p.h < 560 ? "niski" : "");
  };
  // stuknięty przycisk nie zabiera polu fokusu: klawiatura i układ stoją, dopóki kliknięcie nie zadziała
  const trzymajPole = (e) => { if ("pisze" in korzen.current.dataset && e.target.closest("button")) e.preventDefault(); };
  const odslon = () => {
    const pole = document.activeElement, k = korzen.current, ekran = k && k.parentElement;
    if (!ekran || !k.contains(pole) || !/^(INPUT|TEXTAREA|SELECT)$/.test(pole.tagName)) return;
    if (ekran.clientHeight < pelny.current.h && !("pisze" in k.dataset)) return;      // klawiatura właśnie zjeżdża
    const pasek = k.querySelector(".j-poz-tresc > .j-poz-akcje"), r = pole.getBoundingClientRect(), e = ekran.getBoundingClientRect();
    const dol = e.bottom - (pasek && getComputedStyle(pasek).position === "sticky" ? pasek.offsetHeight : 0) - 14;
    const gora = e.top + k.querySelector(".j-poz-gora").offsetHeight + 10;
    if (r.bottom > dol) ekran.scrollTop += Math.min(r.bottom - dol, r.top - gora);
    else if (r.top < gora) ekran.scrollTop -= gora - r.top;
  };
  useEffect(odslon, [d, zapis.blad, uciete, niski]);
  const etap = final ? "final" : krok === "firma" && d.maFirme ? "firma-tak" : krok;
  React.useLayoutEffect(() => { zmiana.current = zmiana.current === null ? -PO_ZMIANIE_MS : performance.now(); uklad(); }, [etap]);      // pierwszy ekran klika się od razu
  // tylko mysz i dotyk: kliknięcie z klawiatury ma detail 0
  const zaSzybko = (e) => e.detail > 0 && performance.now() - zmiana.current < PO_ZMIANIE_MS;
  // szkic w przeglądarce do zapisu na serwerze
  useEffect(() => {
    if (krok === "witaj" || !d.imie) return;
    if (krok === "mozg") {
      if (zapisane) Pamiec.daj(POZNANIE_SZKIC, null);
      return;
    }
    // Po zatwierdzeniu odpowiedzi wracają z serwera, nie z surowego tekstu sprzed redakcji.
    const szkic = krok === "pokaz" ? { pokaz: d.pokaz, pokazane: d.pokazane } : d;
    Pamiec.daj(POZNANIE_SZKIC, { ...szkic, krok, instalacja: Instalacja.id });
  }, [d, krok, zapisane]);
  // każdy krok: Jarvo mówi, fokus na polu odpowiedzi (na telefonie nie: klawiatura zasłoniłaby scenę)
  useEffect(() => {
    if (kwestia && !final && !instaluje && !przywitany.current) Glos.powiedz(mowaPoznania(kwestia));
    przywitany.current = false;
    if (korzen.current) korzen.current.parentElement.scrollTop = 0;
    const t = setTimeout(() => {
      const a = document.activeElement;
      if (krok !== "witaj" && wejscie.current && !window.matchMedia("(pointer: coarse)").matches && !(a && /^(INPUT|TEXTAREA)$/.test(a.tagName))) wejscie.current.focus({ preventScroll: true });
    }, 60);
    return () => clearTimeout(t);
  }, [krok, obraz, krok === "firma" && !!d.maFirme]);
  // zmiana języka: ta sama kwestia jeszcze raz, już po nowemu; krok, odpowiedzi i fokus zostają
  useEffect(() => {
    if (mowiony.current === jezyk) return;
    mowiony.current = jezyk;
    Glos.przygotuj(POZNANIE_MOWA.map(mowaPoznania));
    if (kwestia) Glos.powiedz(mowaPoznania(kwestia));
  }, [jezyk]);
  // pokaz: Jarvo mówi, a praca w pokoju trwa tyle co jego zdanie; potem następny pokój, którego jeszcze nie było. Po
  // ostatnim nic się samo nie dzieje. Bez ruchu wszystkie prace stoją gotowe, a dalej prowadzi tylko głos albo wybór
  useEffect(() => {
    if (krok !== "pokaz") return undefined;
    if (d.pokazane >= POZNANIE_POKAZ.length && !klikPokaz) { setScena({ od: -1e9, ms: 1 }); return undefined; }
    const nr = d.pokaz, k = mowaPoznania(`pokaz_${POZNANIE_POKAZ[nr]}`);
    Glos.powiedz(k);
    // nagranie ma na końcu krótką ciszę, więc następne zdanie rusza zaraz po nim, bez dodatkowej pauzy
    const slychac = Glos.dlugosc(k) * 1000, wjazd = nr || klikPokaz ? 120 : POKAZ_WJAZD_MS, ms = slychac ? Math.max(POKAZ_MIN_MS, slychac - wjazd) : POKAZ_BEZ_GLOSU_MS;
    setScena({ od: performance.now() + wjazd, ms });
    if (bezRuchu && !slychac) return undefined;
    const t = setTimeout(() => setD((x) => {
      const nast = nr + 1;
      return { ...x, pokazane: Math.max(x.pokazane, nast), pokaz: nast < POZNANIE_POKAZ.length && nast >= x.pokazane ? nast : nr };
    }), wjazd + ms + 80);
    return () => clearTimeout(t);
  }, [krok, d.pokaz, klikPokaz, jezyk]);
  // wybrany pokój gra od razu, a opuszczany i pominięte stoją gotowe
  const wejdzDoPokoju = (nr) => { Glos.odblokuj(); setKlikPokaz((n) => n + 1); setD((x) => ({ ...x, pokaz: nr, pokazane: Math.max(x.pokazane, x.pokaz + 1, nr) })); };
  // światło zapala Jarvo w scenie; bez obrazu albo bez ruchu od razu jest jasno i stoi pytanie o imię
  const zapal = () => { Glos.odblokuj(); if (!Budynek || bezRuchu) idz("imie"); else setSwiatlo((s) => s || "zapala"); };
  const naSwiatlo = (co) => {
    if (co === "koniec") { idz("imie"); return; }
    setSwiatlo("jasno"); przywitany.current = true; Glos.powiedz(mowaPoznania("imie"));
  };
  // powitanie: Enter zapala światło, także gdy nic nie ma fokusu
  useEffect(() => {
    if (krok !== "witaj") return undefined;
    const klawisz = (e) => { if (e.key === "Enter" && document.activeElement === document.body) { e.preventDefault(); zapal(); } };
    window.addEventListener("keydown", klawisz);
    return () => window.removeEventListener("keydown", klawisz);
  }, [krok, obraz]);
  // dymek przy opowieści: co właśnie przypięte, a po dłuższym tekście jedno spokojne zdanie
  useEffect(() => {
    const klucze = znaki.map((z) => z.klucz), przed = znane.current;
    znane.current = klucze;
    const nowy = krok !== "mozg" && przed && znaki.find((z) => !przed.includes(z.klucz) && !z.stala);
    if (nowy) setDymek(nowy.link ? "link" : nowy.rodzaj);      // link, miejsce, narzedzie, wpis
  }, [znaki.map((z) => z.klucz).join()]);
  const mile = T("poz.milo", { imie: czyste }), przypiete = dymek && T(`poz.dymek_${dymek}`);
  // dymek nie kłóci się z głosem: gdy Jarvo mówi, stoi w nim ta sama kwestia, potem reakcja na to, co ktoś właśnie wpisał,
  // a bez reakcji dalej kwestia. Przywitanie kroku samym napisem widać tylko przy wyciszonym głosie
  const reakcja = krok === "imie" ? (czyste.length > 1 ? mile : "")
    : krok === "historia" ? przypiete || (pisane.current && historia.length > 600 ? T("poz.dymek_duzo") : pisane.current && historia.length > 80 ? T("poz.dymek_pisze") : "") : przypiete;
  const poCichu = krok === "zajecie" ? (zajecie ? "" : mile)
    : krok === "firma" ? (zajecie ? T("poz.dymek_zajecie") : "")
      : krok === "cel" ? T(d.maFirme ? "poz.dymek_firma" : "poz.dymek_bez_firmy")
        : krok === "historia" ? T(wznow && historia ? "poz.dymek_wroc" : "poz.dymek_start")
          : krok === "mozg" && prosto ? T("poz.zapisane") : kwestia ? T(`mowa.${kwestia}`) : "";
  const dymekTeraz = (!mowi && reakcja) || (kwestia && !milczy ? T(`mowa.${kwestia}`) : poCichu);

  // „Brakuje mi tylko mózgu”: gotowość odświeżana co 5 s (model mógł zostać podłączony w innej karcie albo w panelu)
  useEffect(() => {
    if (krok !== "mozg" || model) return undefined;
    const t = setInterval(() => { if (document.visibilityState !== "hidden") akcje.wczytajAplikacje(); }, 5000);
    return () => clearInterval(t);
  }, [krok, model]);
  // mózg jest, a pierwszej sesji jeszcze nie było: budynek się zapala, Jarvo mówi „Mam mózg. Zaczynam pierwszą sesję.”
  // i po chwili przechodzi do wątku; błąd zostawia „Do pracy”. Bez profilu (spotkanie pominięte, mózg z linii
  // gotowości) sesji nie ma: serwer chce imienia z USER.md, więc zostaje „Do pracy”.
  const otworzSesje = () => {
    clearTimeout(czas.current);
    akcje.zacznijPierwszaSesje().catch((e) => setSesja({ start: false, blad: e }));
  };
  const zacznijSesje = (zRutynami = rutyny) => {
    if (sesja.start || !profil) return;
    setSesja({ start: true, blad: null });
    clearTimeout(czas.current);
    czas.current = setTimeout(otworzSesje, zRutynami ? 9000 : bezRuchu ? 2500 : 7000);
  };
  useEffect(() => {
    if (krok === "mozg" && model && !bylaSesja && !sesja.blad) zacznijSesje();
  }, [krok, model, profil]);
  useEffect(() => {
    if (!final) return undefined;
    const t = setTimeout(() => setZapalony(true), bezRuchu ? 0 : 3700);
    return () => clearTimeout(t);
  }, [final]);
  useEffect(() => {
    if (!final) return;
    Glos.powiedz(mowaPoznania(kwestia));
    if (wejscie.current) wejscie.current.focus({ preventScroll: true });
  }, [final, sesja.start]);
  const podlaczony = (r) => {
    if (r && r.gotowosc && r.gotowosc.model) {
      sklep.ustaw((s) => ({ ...s, gotowosc: r.gotowosc }));
    } else if (r && r.dostawca) {
      sklep.ustaw((s) => (s.gotowosc ? { ...s, gotowosc: { ...s.gotowosc, model: { dostawca: r.dostawca, polaczony: true, sposob: r.dostawca === "local-ai" ? "lokalny" : "klucz" } } } : s));
    }
    akcje.wczytajAplikacje();
    zacznijSesje(!!(r && r.gotowosc && r.gotowosc.rutyny));
  };

  // drugi język: nagranie tej kwestii pobiera się od razu, a ekran na nie nie czeka; tylko pokaz (najwyżej pół sekundy),
  // bo praca w pokoju trwa tyle co nagrane zdanie
  const zmienJezyk = async (j) => {
    Glos.odblokuj();
    const poZapisie = krok === "pokaz" || (krok === "mozg" && profil);
    if (poZapisie) setZapis({ trwa: true, blad: null });
    try {
      const k = krok === "pokaz" ? `pokaz_${POZNANIE_POKAZ[d.pokaz]}` : kwestia;
      const nagranie = k && Glos.gotowy({ nagranie: k, tekst: SLOWNIK[j][`mowa.${k}`] }, j);
      if (krok === "pokaz") await Promise.race([nagranie, new Promise((ok) => setTimeout(ok, 500))]);
      if (poZapisie) await zadanie("POST", "/app/poznanie/jezyk", { jezyk: j });
      await ustawJezyk(j);
    } catch (_) {
      Komunikaty.pokaz(T("blad.siec"), { rodzaj: "blad" });
    } finally {
      if (poZapisie) setZapis({ trwa: false, blad: null });
    }
  };
  // wyjście dźwięku wstaje już przy naciśnięciu, a nie dopiero przy kliknięciu, więc pierwsza kwestia nie czeka
  const wczesnyDzwiek = () => { if (navigator.userActivation && navigator.userActivation.isActive) Glos.odblokuj(); };
  const idz = (nastepny) => { Glos.odblokuj(); setZapis({ trwa: false, blad: null }); setDymek(""); setProsto(false); setKlikPokaz(0); setKrok(nastepny); };
  const pisanie = () => { ruszone.current = pisane.current = true; setPisze(true); clearTimeout(czasPisania.current); czasPisania.current = setTimeout(() => setPisze(false), 1500); };
  const bladProfilu = (e) => ["zmienione_cele", "zmieniona_historia", "odczyt_profilu"].includes(e.kod) ? `poz.${e.kod}` : null;
  const zapiszDane = async () => {
    if (!serwer) throw Object.assign(new Error(), { kod: "odczyt_profilu" });
    const s = serwer, jedna = (t, n) => t.replace(/\s+/g, " ").trim().slice(0, n);
    // linki zapisane wcześniej przez kogoś bez firmy nie mają tu pola, więc zostają
    const zostaja = d.maFirme || s.firma ? [] : (s.linki || []).filter((l) => !zdjete.includes(`l:${l.wartosc.toLowerCase()}`)).map((l) => ({ ...l, link: true }));
    const linki = Poznanie.linki(linkiFirmy, zOpowiesci, zostaja).map((l) => (s.linki || []).find((x) => x.wartosc.toLowerCase() === l.wartosc.toLowerCase()) || l);
    // Formularz pokazuje tylko pierwszy cel. Puste miejsce po nim zostaje w stanie karty do jej zamknięcia.
    const poprzednie = s.cele || [];
    const cele = cel || poprzednie.length ? [jedna(cel, 120), ...poprzednie.slice(1)] : [];
    const wpisane = { firma: d.maFirme ? jedna(d.firma, 80) : "", zajecie: jedna(zajecie, 120), linki, cele,
      historia: [historia.trim(), historia.includes(wpisyTekst) ? "" : wpisyTekst].filter(Boolean).join("\n\n") };
    // puste pole czyści to, co zapisane, więc puste idą tylko wtedy, gdy zapisane dane były tu wczytane i widoczne
    const cialo = { imie: czyste, jezyk, poprawka: true, ...wpisane };
    cialo.cele_przed = poprzednie.filter(Boolean);
    cialo.historia_wersja = d.historiaWersja || s.historia_wersja;
    const w = await api.poznanie(cialo);
    sklep.ustaw({ wlasciciel: w.wlasciciel || null, gotowosc: w.gotowosc || got });
    Pamiec.daj(POZNANIE_SZKIC, null);
    const po = w.profil;
    setSerwer({ ...po, cele: cel ? po.cele : ["", ...po.cele] });
    zmien({ historia: po.historia, historiaWersja: po.historia_wersja, linki: po.linki.map((l) => l.wartosc).join(" ") });
    setZapisane(true);
  };
  // Odzyskany szkic można wysłać dopiero po odczytaniu profilu, nigdy w ciemno.
  const wznawiam = useRef(!!(odMozgu && szkic && szkic.imie));
  useEffect(() => {
    if (!serwer || !wznawiam.current) return;
    wznawiam.current = false;
    zapiszDane().catch((e) => Komunikaty.pokaz(T(bladProfilu(e) || "poz.blad_wyjscia"), { rodzaj: "blad" }));
  }, [serwer]);
  const zapisz = async () => {
    if (zapis.trwa) return;
    Glos.odblokuj();
    if (wejscie.current && "pisze" in korzen.current.dataset) wejscie.current.blur();      // klawiatura schodzi, bo zaraz widać plan na tablicy
    setZapis({ trwa: true, blad: null });
    try {
      await zapiszDane();
      setDymek("");
      setKlikPokaz(0);
      setProsto(poprawka.current);
      const cel = poprawka.current ? "mozg" : "pokaz";
      poprawka.current = false;
      // Jarvo obrysowuje plan i dopisuje „Od czego zaczniemy”, dopiero potem jedziemy dalej
      if (!bezRuchu && znaki.length) { setObrys(true); await new Promise((r) => { czas.current = setTimeout(r, 1500); }); setObrys(false); }
      setZapis({ trwa: false, blad: null });
      setKrok(cel);
    } catch (e) {
      setZapis({ trwa: false, blad: bladProfilu(e) || (e.status ? "poz.blad_zapisu" : "blad.siec") });
    }
  };
  // wyjście w połowie: samo imię wystarczy, żeby zapisać to, co już jest; bez zapisu szkic czeka w przeglądarce
  const pomin = async () => {
    if (zapis.trwa) return;
    Glos.ucisz();
    if (czyste && krok !== "witaj") {
      setZapis({ trwa: true, blad: null });
      try { await zapiszDane(); } catch (e) {
        if (bladProfilu(e) && e.kod !== "odczyt_profilu") {
          setZapis({ trwa: false, blad: bladProfilu(e) });
          Komunikaty.pokaz(T(bladProfilu(e)), { rodzaj: "blad" });
          return;
        }
        Komunikaty.pokaz(T("poz.blad_wyjscia"));
      }
    }
    Pamiec.daj(POZNANIE_POMINIETE, Instalacja.id || true);
    koniec();
  };
  const wyslij = (e) => {
    e.preventDefault();
    if (krok === "witaj") zapal();
    else if (krok === "imie") { if (czyste) { zmien({ imie: czyste }); idz("zajecie"); } }
    else if (krok === "historia") zapisz();
    else if (krok === "firma" && !d.maFirme) return;
    else if (krok === "zajecie") { zmien({ zajecie: d.zajecie.trim(), ...(prowadzi(d.status, d.zajecie) ? { maFirme: true } : {}) }); dalej(); }
    else dalej();
  };
  const dalej = () => idz(POZNANIE_KROKI[POZNANIE_KROKI.indexOf(krok) + 1]);
  // „Prowadzę firmę” to już odpowiedź na „Masz swoją firmę?”: od razu pytamy o nazwę. Inne zajęcie cofa tylko tę
  // odpowiedź, nigdy „tak” wybrane samemu albo wpisaną nazwę. Gotowa odpowiedź staje obok własnego opisu, nie zamiast.
  const prowadzi = (status, opis) => status === "firma" || wObuJezykach("poz.zaj.firma").some((t) => t.toLowerCase() === opis.trim().toLowerCase());
  const wybierzZajecie = (status) => zmien({ status, ...(status === "firma" ? { maFirme: true } : prowadzi(d.status, d.zajecie) && !d.firma ? { maFirme: null } : {}) });
  const wczytajZmiane = async () => {
    if (zapis.trwa) return;
    setZapis({ trwa: true, blad: zapis.blad });
    try {
      const r = await zadanie("GET", "/app/poznanie");
      if (wejscie.current && wejscie.current.value !== historia) {
        setZapis({ trwa: false, blad: zapis.blad });
        return;
      }
      // Zgoda na odrzucenie jednego pola nie upoważnia do nadpisania reszty profilu.
      if (zapis.blad === "poz.zmienione_cele") {
        setSerwer((s) => ({ ...s, cele: r.cele }));
        zmien({ cel: r.cele[0] || "" });
      } else {
        setSerwer((s) => ({ ...s, historia: r.historia, historia_wersja: r.historia_wersja }));
        zmien({ historia: r.historia, historiaWersja: r.historia_wersja });
        setUciete(0);
      }
      setZapis({ trwa: false, blad: null });
    } catch (_) {
      setZapis({ trwa: false, blad: zapis.blad });
      Komunikaty.pokaz(T("poz.odczyt_profilu"), { rodzaj: "blad" });
    }
  };
  const ustawHistorie = (t) => {
    const ponad = t.length - historiaMaks;
    ruszone.current = true;
    setUciete((n) => (ponad > 0 ? Math.max(n, ponad) : ponad < 0 ? 0 : n));
    zmien({ historia: t.slice(0, historiaMaks), historiaWersja: d.historiaWersja || serwer?.historia_wersja });
  };
  // odpowiedź jednym ruchem: wybrane na chwilę się podświetla, kartka ląduje na ścianie i idziemy dalej
  const wybierz = (zrob) => { zrob(); clearTimeout(czas.current); czas.current = setTimeout(dalej, bezRuchu ? 0 : 160); };
  const nr = POZNANIE_KROKI.indexOf(krok), zostalo = historiaMaks - historia.length;
  // spotkanie przerwane i otwarte od „Podłącz”: najpierw pierwsze pytanie bez odpowiedzi
  const brakuje = !odMozgu ? "" : !zajecie ? "zajecie" : !d.cel.trim() ? "cel" : "";
  const naglowek = (t) => (Napis ? html`<${Napis} tekst=${t}/>` : html`<h1 class="j-napis is-tekst">${t.replace(/\*/g, "")}</h1>`);
  const glowny = (tekst, reszta) => html`<button type="submit" class="j-btn j-btn-glowny" ...${reszta}>${zapis.trwa ? html`<${Spinner}/>${T("poz.zapisuje")}` : html`${tekst}<i class="j-poz-strz" aria-hidden="true"></i>`}</button>`;
  const wybory = (klucze, teraz, klik) => html`<div class="j-poz-wybory" role="group">${klucze.map(([k, t], i) => html`<button type="button" key=${k} data-wybor=${k}
      class=${cx(teraz === t && "is-wybrany")} aria-pressed=${teraz === t} ref=${i === 0 && krok !== "zajecie" ? wejscie : undefined} onClick=${() => klik(k, t)}>${t}</button>`)}</div>`;
  const bezOdpowiedzi = html`<button type="button" class="j-link" data-pomin-pytanie="" onClick=${dalej}>${T("poz.pomin_pytanie")}</button>`;
  // „Masz swoją firmę?”: dwa szyldy na łańcuchach; dla klawiatury i czytnika to dwa zwykłe przyciski
  const szyld = (k, rys, klik, ref) => html`<button type="button" data-firma=${k} ref=${ref} class=${cx(k === "nie" && d.maFirme === false && "is-wybrany")} onClick=${klik}>
    ${Rysunek && html`<${Rysunek} co=${rys}/>`}<b>${T(`poz.firma_${k}`)}</b><small>${T(`poz.firma_${k}_o`)}</small></button>`;
  const wroc = html`<button type="button" class="j-link" data-wroc="" disabled=${zapis.trwa} onClick=${() => (krok === "firma" && d.maFirme && !prowadzi(d.status, d.zajecie) ? zmien({ maFirme: null }) : idz(POZNANIE_KROKI[nr - 1]))}><${Ikona} n="back" r=${16}/>${T("poz.wroc")}</button>`;
  // kropki pokazu z nazwami pokojów; strzałki przechodzą między nimi
  const kropki = html`<div class="j-pokaz-kropki" role="group" aria-label=${T("poz.pokaz")} onKeyDown=${(e) => {
      const n = d.pokaz + ({ ArrowRight: 1, ArrowLeft: -1 }[e.key] || 0);
      if (n === d.pokaz || !POZNANIE_POKAZ[n]) return;
      e.preventDefault(); wejdzDoPokoju(n); e.currentTarget.children[n].focus();
    }}>${POZNANIE_POKAZ.map((k, i) => html`<button type="button" key=${k} data-pokaz=${k} aria-current=${i === d.pokaz ? "step" : undefined}
      class=${cx(i === d.pokaz && "is-teraz", (i < d.pokazane || bezRuchu) && "is-zrobiony")} onClick=${() => wejdzDoPokoju(i)}>${T(`poz.pokaz_${k}`)}</button>`)}</div>`;
  const cele = POZNANIE_CELE[d.maFirme ? "firma" : "inne"].map((k) => [k, T(`poz.cel.${k}`)]), wlasnyCel = cel && !cele.some(([, t]) => t === cel);
  if (obraz === "laduje") return html`<div class="j-poz" data-krok="witaj" aria-busy="true"></div>`;

  return html`<div class=${cx("j-poz", final && "is-final", niski && `is-${niski}`, przewiniete && "is-przewiniete")} data-krok=${krok} data-zapala=${krok === "witaj" && swiatlo ? swiatlo : undefined} ref=${korzen} onMouseDown=${trzymajPole} onPointerDown=${wczesnyDzwiek} onPointerUp=${wczesnyDzwiek}>
    <header class="j-poz-gora">
      <div class="j-poz-kto"><${Robot} r=${40} mowi=${mowi}/><b>Jarvo</b><${GlosFala} n=${7}/></div>
      <ol class="j-poz-kroki" aria-label=${T("poz.postep", { n: nr + 1, z: POZNANIE_KROKI.length })}>
        ${POZNANIE_KROKI.map((k, i) => html`<li key=${k} class=${cx((i < nr || final) && "is-zrobiony", i === nr && "is-teraz")}></li>`)}</ol>
      <${PrzelacznikJezyka} teraz=${jezyk} zmien=${zmienJezyk} zajety=${zapis.trwa}/>
      <${WylacznikGlosu}/>
      ${krok !== "mozg" && html`<button type="button" class="j-link j-poz-pomin" disabled=${zapis.trwa} onClick=${pomin}>${T("poz.pomin")}</button>`}
    </header>
    ${Budynek && html`<${Budynek} krok=${krok} imie=${czyste} lampki=${Math.min(1, odpowiedzi.length * 0.12 + linkiFirmy.length * 0.05 + historia.trim().length / 900)} prad=${postep || 0} final=${final}
        tablica=${naTablicy} mowi=${mowi} widmo=${Glos.widmo} agenci=${ileAgentow} patrz=${pisze || (krok !== "historia" && krok !== "mozg" && krok !== "witaj" && krok !== "pokaz") ? (waski ? [0.1, 0.9] : [-1, 0.2]) : krok === "pokaz" ? [1, 0] : null}
        pokaz=${krok === "pokaz" ? { nr: d.pokaz, gotowe: d.pokazane, od: scena.od, ms: scena.ms } : null} nazwa=${(d.maFirme && d.firma.trim()) || czyste}
        zapala=${swiatlo !== ""} naSwiatlo=${naSwiatlo}>
      ${!final && (krok !== "witaj" || jasno) && krok !== "pokaz" && dymekTeraz && html`<p class="j-poz-mowa" aria-live="polite">${dymekTeraz}</p>`}
      ${krok === "pokaz" && !waski && html`<div class="j-pokaz-sale" aria-hidden="true">${POZNANIE_POKAZ.map((k, i) => html`<button type="button" key=${k} tabIndex="-1" data-sala=${k}
        style=${{ "--k": i % 2, "--r": i < 2 ? 1 : 0 }} onClick=${() => wejdzDoPokoju(i)}></button>`)}</div>`}
    </${Budynek}>`}
    <form class="j-poz-tresc" key=${etap} onSubmit=${wyslij} onClickCapture=${(e) => { if (zaSzybko(e)) { e.preventDefault(); e.stopPropagation(); } }}
      onKeyDownCapture=${(e) => { if (e.repeat && e.key === "Enter" && e.target.tagName !== "TEXTAREA") e.preventDefault(); }}>
      ${krok === "witaj" && html`${naglowek(T("poz.h_witaj"))}
        <p class="j-poz-o">${T("poz.witaj_o", { zespol: T("poz.intro_zespol", { n: ileAgentow }) })}</p>
        <div class="j-poz-akcje">${glowny(T("poz.swiatlo"), { ref: wejscie, "data-swiatlo": "" })}</div>
        <p class="j-poz-drobne">${T("poz.witaj_kroki")}</p>`}
      ${krok === "imie" && html`${naglowek(T("poz.h_imie"))}
        <p class="j-poz-o">${T("poz.imie_o")}</p>
        <label class="j-poz-pole j-poz-imie"><span class="j-sr">${T("poz.imie")}</span>
          <input ref=${wejscie} value=${d.imie} maxLength="40" autoComplete="given-name" enterKeyHint="go" placeholder=${T("poz.imie_przyklad")} data-imie=""
            onInput=${(e) => zmien({ imie: e.target.value })}/></label>
        <div class="j-poz-akcje">${glowny(T("poz.dalej"), { disabled: !czyste })}</div>`}
      ${krok === "zajecie" && html`${naglowek(T("poz.h_zajecie"))}
        <p class="j-poz-o">${T("poz.zajecie_o")}</p>
        <label class="j-poz-pole j-poz-imie"><span class="j-sr">${T("poz.zajecie")}</span>
          <${PoleRosnace} pole=${wejscie} value=${d.zajecie} maxLength="95" placeholder=${T("poz.zajecie_przyklad")} data-zajecie="" ustaw=${(t) => zmien({ zajecie: t })}/></label>
        ${wybory(POZNANIE_ZAJECIA.map((k) => [k, T(`poz.zaj.${k}`)]), d.status && T(`poz.zaj.${d.status}`), (k) => wybierz(() => wybierzZajecie(k)))}
        <div class="j-poz-akcje">${glowny(T("poz.dalej"), { disabled: !zajecie })}${!zajecie && bezOdpowiedzi}${wroc}</div>`}
      ${krok === "firma" && !d.maFirme && html`${naglowek(T("poz.h_firma"))}
        <p class="j-poz-o">${T("poz.firma_o")}</p>
        <div class="j-poz-tak-nie" role="group" aria-label=${T("poz.h_firma").replace(/\*/g, "")}>
          ${szyld("tak", "sklep", () => zmien({ maFirme: true }), wejscie)}${szyld("nie", "biurko", () => { zmien({ maFirme: false }); dalej(); })}</div>
        <div class="j-poz-akcje">${wroc}</div>`}
      ${krok === "firma" && d.maFirme && html`${naglowek(T("poz.h_firma_nazwa"))}
        <p class="j-poz-o">${T("poz.firma_nazwa_o")}</p>
        <label class="j-poz-pole j-poz-imie"><span class="j-sr">${T("poz.firma_nazwa")}</span>
          <input ref=${wejscie} autoFocus=${!window.matchMedia("(pointer: coarse)").matches} value=${d.firma} maxLength="80" autoComplete="organization" enterKeyHint="go" placeholder=${T("poz.firma_przyklad")} data-firma-nazwa=""
            onInput=${(e) => zmien({ firma: e.target.value })}/></label>
        <label class="j-poz-pole j-poz-imie j-poz-mniejsze"><span class="j-poz-e">${T("poz.firma_linki")}</span>
          <input value=${d.linki} maxLength="600" enterKeyHint="go" autoCapitalize="off" spellCheck="false" placeholder=${T("poz.firma_linki_przyklad")} data-firma-linki="" onInput=${(e) => zmien({ linki: e.target.value })}/></label>
        <div class="j-poz-akcje">${glowny(T("poz.dalej"), { disabled: !d.firma.trim() && !linkiFirmy.length && !wpisy.length })}
          <button type="button" class="j-link" data-firma="nie" onClick=${() => { zmien({ maFirme: false }); dalej(); }}>${T("poz.firma_nie")}</button>${wroc}</div>`}
      ${krok === "cel" && html`${naglowek(T("poz.h_cel"))}
        <p class="j-poz-o">${T("poz.cel_o")}</p>
        ${wybory(cele, cel, (k, t) => { setDymek("cel"); wybierz(() => zmien({ cel: t })); })}
        <label class="j-poz-pole j-poz-imie j-poz-mniejsze"><span class="j-sr">${T("poz.cel_inny")}</span>
          <${PoleRosnace} value=${wlasnyCel ? cel : ""} maxLength="120" placeholder=${T("poz.cel_inny_przyklad")} data-cel-inny="" ustaw=${(t) => zmien({ cel: t })}/></label>
        <div class="j-poz-akcje">${glowny(T("poz.dalej"), { disabled: !d.cel.trim() })}${!d.cel.trim() && bezOdpowiedzi}${wroc}</div>`}
      ${krok === "historia" && html`${naglowek(T("poz.h_historia"))}
        <p class="j-poz-o">${T("poz.historia_o")}</p>
        <${Opowiesc} tekst=${historia} ustaw=${ustawHistorie} pole=${wejscie} pisze=${pisanie} maks=${historiaMaks} zapisuje=${zapis.trwa}/>
        <div class="j-poz-akcje">
          ${(zapis.blad || uciete > 0) && html`<p class="j-poz-blad" role="alert">${zapis.blad ? T(zapis.blad) : T("poz.uciete", { maks: historiaMaks.toLocaleString(isPL() ? "pl-PL" : "en-US"), n: uciete.toLocaleString(isPL() ? "pl-PL" : "en-US") })}</p>`}
          ${(zapis.blad === "poz.zmieniona_historia" || zapis.blad === "poz.zmienione_cele") && html`<button type="button" class="j-link" disabled=${zapis.trwa} onClick=${wczytajZmiane}>${T(zapis.blad === "poz.zmienione_cele" ? "poz.wczytaj_cele" : "poz.wczytaj_historie")}</button>`}
          ${glowny(T(historia.trim() ? "poz.dalej" : "poz.pomin_historie"), { disabled: zapis.trwa })}${wroc}
        </div>
        <p class="j-poz-drobne">${zostalo < 2000 ? T("poz.limit", { n: zostalo }) : T("poz.szkic")}</p>`}
      ${krok === "pokaz" && html`<div class="j-pokaz-teksty">${POZNANIE_POKAZ.map((k, i) => html`<div key=${k} class=${cx(i === d.pokaz && "is-teraz")}>
          ${naglowek(T(`poz.h_pokaz_${k}`))}<p class="j-poz-o">${T(`mowa.pokaz_${k}`)}</p></div>`)}</div>
        ${kropki}
        <div class="j-poz-akcje">${glowny(T("poz.dalej"), { ref: wejscie, disabled: zapis.trwa })}${wroc}</div>
        <p class="j-sr" role="status">${T(`mowa.pokaz_${POZNANIE_POKAZ[d.pokaz]}`)}</p>`}
      ${krok === "mozg" && !final && html`${naglowek(T("poz.h_mozg"))}
        <p class="j-poz-o">${T("poz.mozg_o")}</p>
        <${KartaMozgu} gotowe=${podlaczony} otwarta="chatgpt" zwarta=${true} wejscie=${wejscie} naPostep=${setPostep}/>
        <div class="j-poz-akcje">
          ${!odMozgu && wroc}
          ${profil && html`<button type="button" class="j-link" data-popraw="" onClick=${() => { poprawka.current = !brakuje; idz(brakuje || "historia"); }}>${odMozgu && html`<${Ikona} n="back" r=${16}/>`}${T(brakuje ? "poz.dokoncz" : "poz.popraw")}</button>`}
          <button type="button" class="j-link" data-pozniej="" disabled=${zapis.trwa} onClick=${() => koniec()}>${T("poz.pozniej")}</button>
        </div>`}
      ${final && html`<div key=${zapalony} class="j-poz-haslo">${naglowek(T(zapalony ? "poz.h_final" : "poz.h_mam_mozg"))}</div>
        <p class="j-poz-o" role="status">${T(sesja.start ? "poz.sesja_o" : "poz.final_o")}</p>
        ${rutyny && html`<p class="j-poz-drobne" data-rutyny="">${T("poz.rutyny")}</p>`}
        ${sesja.blad && html`<p class="j-poz-blad" role="alert">${bladTekst(sesja.blad)}</p>`}
        <div class="j-poz-akcje">${sesja.start
          ? html`<button type="button" class="j-btn j-btn-glowny" ref=${wejscie} data-przejdz="" onClick=${otworzSesje}>${T("poz.przejdz")}<i class="j-poz-strz" aria-hidden="true"></i></button>`
          : html`<button type="button" class="j-btn j-btn-glowny" ref=${wejscie} onClick=${() => koniec()}>${T("poz.do_pracy")}<i class="j-poz-strz" aria-hidden="true"></i></button>`}</div>`}
    </form>
  </div>`;
}

Zasoby.daj({ Poznajmy, KartaMozgu });
