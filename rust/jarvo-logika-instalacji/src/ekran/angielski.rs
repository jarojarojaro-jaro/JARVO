//! Powody błędów i uwagi instalatora po angielsku. Instalator pisze je po polsku (te same wiersze idą do logu, CI
//! i `jarvo update`), a ekran osoby z angielskim komputerem pokazuje tłumaczenie z tej tabeli. Czego tu nie ma, tego
//! ekran nie pokazuje: mówi, że powód stoi w logu.

/// Wzór polski (`{}` = dowolny tekst) i angielski (`{0}`, `{1}`… = kolejne dopasowania).
const TEKSTY: &[(&str, &str)] = &[
    // powody cząstkowe, które wchodzą w większe zdania
    ("połączenie przerwane", "connection lost"),
    ("przerwano", "interrupted"),
    ("nie działa", "not running"),
    (
        crate::wykonawcy::NOWA_PRACA,
        "I didn't interrupt the new work. The previous version is still running. Retry the update when the work is finished.",
    ),
    (
        crate::wykonawcy::BRAK_BLOKADY,
        "I couldn't pause task assignment. The previous version is still running. Retry the update in a moment.",
    ),
    (
        crate::wykonawcy::BRAK_ODCZYTU,
        "I can't check the agents' work. Check access to the boards and retry the update.",
    ),
    (
        "system plików {} nie przechowuje uprawnień (ACL)",
        "the {0} file system doesn't keep permissions (ACL)",
    ),
    (
        "system plików {} nie przechowuje uprawnień właściciela plików",
        "the {0} file system doesn't keep file ownership",
    ),
    (
        "wolumin ignoruje właścicieli plików (opcja noowners, {}",
        "this volume ignores file ownership (the noowners option)",
    ),
    (
        "suma pliku z PyPI nie zgadza się z lockiem",
        "a file from PyPI doesn't match its locked checksum",
    ),
    (
        "w locku nie ma gotowej paczki (koła) dla tego systemu",
        "the lock has no ready package (wheel) for this system",
    ),
    ("uv zakończył się błędem", "uv failed"),
    // uwagi po udanej instalacji
    (
        "Brak Google Chrome: zainstaluj go ze strony {} i uruchom polecenie jeszcze raz.",
        "Google Chrome is missing: install it from {0} and run the command again.",
    ),
    (
        "Brak Google Chrome: zainstaluj go poleceniem {} i uruchom polecenie jeszcze raz.",
        "Google Chrome is missing: install it with {0} and run the command again.",
    ),
    (
        "JARVO_LEKKA=1, a manifest tej wersji nie ma profilu lekkiego: instalacja w całości",
        "JARVO_LEKKA=1, but this version has no light profile: everything was installed",
    ),
    (
        "JARVO_DODATKI: tej wersji nieznane {} (są: {}); pomijam je",
        "JARVO_DODATKI: this version doesn't know {0} (available: {1}), so I skip them",
    ),
    (
        "korzeń {} leży na dysku {} ({}), a tam {}: ochrona dostępu do plików Jarva nie działa. {}",
        "{0} is on disk {1} ({2}), and there {3}: Jarvo's files can't be protected from other accounts. Install Jarvo \
         again on another disk (JARVO_ROOT)",
    ),
    (
        "po instalacji zostanie ok. {} GB wolnego na dysku {}: aktualizacja {}",
        "about {0} GB stays free on disk {1}: updates and tools added on first use need more (`jarvo doctor` shows used \
         and free space)",
    ),
    (
        "Tesseract (OCR) zablokowany przez Inteligentną kontrolę aplikacji Windows: {}",
        "Windows Smart App Control blocked Tesseract (OCR): Jarvo works, but can't read text from photos and scans",
    ),
    (
        "stała ścieżka {}: prompty floty dostaną ścieżki z wersją (do następnej instalacji)",
        "a fixed path was not updated ({0}): the team uses versioned paths until the next installation",
    ),
    (
        "procesy zadań nie dały się zatrzymać: {}. Sprawdź `jarvo doctor`.",
        "some task processes could not be stopped: {0}. Check `jarvo doctor`.",
    ),
    (
        "w PATH wcześniej jest inne polecenie jarvo ({}); to uruchomisz pełną ścieżką {}",
        "another jarvo command comes first in PATH ({0}); start this one with its full path {1}",
    ),
    (
        "{} należy do innej instalacji Jarvo i zostaje; polecenie tej: {}",
        "{0} belongs to another Jarvo installation and stays; the command of this one: {1}",
    ),
    (
        "{} uruchamia inną instalację Jarva ({}); polecenie tej: {}",
        "{0} starts another Jarvo installation ({1}); the command of this one: {2}",
    ),
    (
        "autostart nie działa ({}). {}Harmonogram zadań odmówił. {}",
        "Jarvo won't start by itself: Task Scheduler refused. After you sign in, start it with `jarvo up`.",
    ),
    (
        "autostart nie działa ({}). {}Bez sesji graficznej {}",
        "Jarvo will start by itself only after your next desktop sign-in. Until then start it with `jarvo up`.",
    ),
    (
        "autostart nie działa ({}). {}Bez usług systemd użytkownika {}",
        "Jarvo won't start by itself, because there are no systemd user services here. After a restart start it with \
         `jarvo up`; after a regular sign-in turn it on with `jarvo autostart on`.",
    ),
    (
        "po restarcie {} nie zgłosiły gotowości w {} s: sprawdź `jarvo status` i `jarvo logs`",
        "after the restart {0} did not report ready in {1} s: check `jarvo status` and `jarvo logs`",
    ),
    (
        "Brama ma {} odpowiedź agenta w toku: czekam na jej koniec przed restartem (najdłużej {} min).",
        "The gateway has {0} answer(s) in progress: waiting for them before the restart (up to {1} min).",
    ),
    (
        "Restart bramy przerwie {} odpowiedź w toku po {} min czekania (brama wznowi ją).",
        "The gateway restart interrupts {0} answer(s) in progress after {1} min of waiting (they resume by themselves).",
    ),
    (
        "restart bramy przerwał {} odpowiedź w toku po {} min czekania (brama wznowi ją po starcie)",
        "the restart interrupted {0} answer(s) in progress after {1} min of waiting (they resume by themselves)",
    ),
    (
        "flota: prompt nieodświeżony: {} (kod 1: {}); ponowi go następne wdrożenie",
        "the instructions of {0} were not refreshed; the next installation tries again",
    ),
    (
        "flota: prompt nieodświeżony: {} ({})",
        "the instructions of {0} were not refreshed",
    ),
    (
        "flota: kompilacja skarbca trwa dłużej niż limit: {}",
        "Jarvo's knowledge base was busy: the next installation refreshes it",
    ),
    (
        "flota: lint skarbca nie odpowiedział (kod {})",
        "the knowledge base check did not answer",
    ),
    ("flota: nie udało się wznowić {}", "could not resume {0}"),
    (
        "flota: trwa praca agentów ({}); restart bramy ją przerwie (w aplikacji: Ponów)",
        "agents were working ({0}) and the restart interrupted them (in the app: Retry)",
    ),
    // sprawdzenie komputera
    (
        "{}. Obok starej instalacji: ustaw JARVO_ROOT na osobny katalog (np. {}).",
        "{0}. To install next to it, set JARVO_ROOT to a separate folder (e.g. {1}).",
    ),
    (
        "{}. Obok starej instalacji: uruchom polecenie z JARVO_BEZ_PATH=1 {}",
        "{0}. To install next to it, run the command with JARVO_BEZ_PATH=1.",
    ),
    (
        "w {} jest stara instalacja Jarvo z WSL (katalog wsl)",
        "{0} has an old Jarvo installation from WSL",
    ),
    (
        "{} należy do starej instalacji Jarvo (WSL)",
        "{0} belongs to an old Jarvo installation (WSL)",
    ),
    (
        "{} (dowiązanie do {}) należy do innej instalacji Jarvo (np. starej z Dockerem)",
        "{0} (a link to {1}) belongs to another Jarvo installation (e.g. an old Docker one)",
    ),
    (
        "{} należy do innej instalacji Jarvo (np. starej z Dockerem)",
        "{0} belongs to another Jarvo installation (e.g. an old Docker one)",
    ),
    (
        "{}. Jarvo potrzebuje osobnego katalogu, {}(np. {}) i uruchom polecenie instalacji ponownie.",
        "{0}. Jarvo needs a folder of its own, because only you get access to it: set JARVO_ROOT to a new folder (e.g. {2}) \
         and run the installation again.",
    ),
    ("{} to katalog główny dysku", "{0} is the root folder of a disk"),
    (
        "{} to katalog domowy albo katalog nad nim",
        "{0} is your home folder or a folder above it",
    ),
    (
        "w {} są pliki spoza Jarva: {}",
        "{0} has files that are not Jarvo's: {1}",
    ),
    (
        "{}={}: potrzebny numer portu od 1 do 65535.",
        "{0}={1}: a port number from 1 to 65535 is needed.",
    ),
    (
        "panel i API bramy nie mogą mieć tego samego portu ({}): zmień JARVO_PANEL_PORT albo JARVO_API_PORT.",
        "the panel and the gateway API can't share one port ({0}): change JARVO_PANEL_PORT or JARVO_API_PORT.",
    ),
    (
        "korzeń {} leży na dysku {} ({}), a tam {}. Jarvo nie ograniczyłby dostępu {}",
        "{0} is on disk {1} ({2}), and there {3}. Jarvo could not keep its files (API keys, secrets) private to your \
         account, so nothing was installed. Choose a folder on another disk with JARVO_ROOT.",
    ),
    (
        "ścieżka {} ma znaki spoza ASCII albo %, a cmd.exe ich nie odczyta. {}",
        "the path {0} has characters cmd.exe can't read. Set JARVO_ROOT to a folder with plain letters only (e.g. C:\\Jarvo) \
         and install again.",
    ),
    ("{} nie wygląda na kod Jarva ({}", "{0} doesn't look like Jarvo's code"),
    (
        "manifest narzędzi {} jest nieczytelny ({}). Pobierz Jarvo jeszcze raz poleceniem instalacji.",
        "the tool list {0} can't be read. Download Jarvo again with the installation command.",
    ),
    // pobieranie
    (
        "{}: suma sha256 się nie zgadza (jest {}…, ma być {}…). {}",
        "{0}: the sha256 doesn't match (got {1}…, expected {2}…). The file was removed and nothing was run.",
    ),
    ("{}: nie udało się pobrać ({})", "{0}: the download failed ({1})"),
    ("{}: {} dla {}", "{0}: {1} for {2}"),
    ("{}: brak pliku dla {}", "{0}: no file for {1}"),
    ("archiwum{}", "the downloaded archive is damaged"),
    ("{}: brak odpowiedzi po {} s.", "{0}: no answer after {1} s."),
    ("{}: brak odpowiedzi po {} s", "{0}: no answer after {1} s"),
    ("nie ma programu {}", "the program {0} is missing"),
    // narzędzia, venvy, npm
    (
        "Tesseract {} nie działa ({}). {}",
        "Tesseract {0} doesn't work. Run the installation again.",
    ),
    (
        "narzędzia npm floty potrzebują npm z Node.js z manifestu, a w {} go nie ma: {}",
        "npm is missing in {0}: delete that folder and run the installation again",
    ),
    (
        "w {} nie ma git.exe (katalog cmd): {}",
        "{0} has no git.exe: Git for Windows is incomplete. Delete that folder and run the installation again.",
    ),
    (
        "brak działającego programu git (potrzebny do pobrania Hermesa). Zainstaluj narzędzia wiersza poleceń Xcode: {}. Potem \
         uruchom polecenie instalacji ponownie.",
        "git is missing. Install the Xcode command line tools: {0}. Then run the installation again.",
    ),
    (
        "brak działającego programu git (potrzebny do pobrania Hermesa). Zainstaluj git menedżerem pakietów systemu {}. Potem \
         uruchom polecenie instalacji ponownie.",
        "git is missing. Install it with your package manager (e.g. sudo apt install git), then run the installation again.",
    ),
    (
        "brak działającego programu git (potrzebny do pobrania Hermesa). {}",
        "git is missing. Install Git for Windows (https://git-scm.com/download/win), then run the installation again.",
    ),
    (
        "`{} …` nie przeszedł (kod {}): {}. Nie instaluję niczego bez sum z locka. Ostatnie linie:\n{}",
        "`{0} …` failed (code {1}): {2}. Last lines:\n{3}",
    ),
    (
        "venv {}: brak {} (krok narzędzi się nie wykonał)",
        "venv {0}: {1} is missing",
    ),
    (
        "venv {} potrzebuje {} i uv z manifestu, {}",
        "venv {0} needs {1} and uv, and they don't exist for this system",
    ),
    (
        "venv {}: uv skończył bez błędu, ale nie ma {}",
        "venv {0}: uv reported no error, but {1} is missing",
    ),
    (
        "nie usunę {} ({}): zamknij programy, które z niego korzystają (np. jarvo down), i uruchom instalację jeszcze raz",
        "can't remove {0}: close the programs that use it (e.g. jarvo down) and run the installation again",
    ),
    (
        "pixi install --locked nie przeszedł (kod {}); {}Ostatnie linie:\n{}",
        "pixi install --locked failed (code {0}). Last lines:\n{2}",
    ),
    // silnik rozmów i panel
    ("Nie znalazłem programu {}", "Program not found: {0}"),
    (
        "Nie mogę zmienić nazwy {} na {}: {}. Zamknij programy, {}",
        "Can't rename {0} to {1}. Close the programs that may use files in that folder and run the installation again.",
    ),
    (
        "Nie mogę usunąć {} (resztki przerwanej instalacji): {}",
        "Can't remove {0} (left over from an interrupted installation). Close the programs that may use files in that folder \
         and run the installation again.",
    ),
    (
        "{} istnieje, ale nie jest checkoutem gita. {}",
        "{0} exists, but it isn't a git checkout. Delete that folder and run the installation again.",
    ),
    (
        "{} ma commit {}, a przypięty jest {}. {}",
        "{0} is at commit {1}, and this version needs {2}. Delete that folder and run the installation again.",
    ),
    (
        "Commitu {} nie ma w {} (git fetch: kod {}):\n{}",
        "Commit {0} is not in {1} (git fetch: code {2}):\n{3}",
    ),
    (
        "Po checkoucie HEAD to {}, a przypięty jest {}: {}",
        "After checkout HEAD is {0}, and this version needs {1}: nothing was installed.",
    ),
    (
        "Hermes: `{}` nie przeszedł (kod {}). {}Ostatnie linie:\n{}",
        "Hermes: `{0}` failed (code {1}). Last lines:\n{3}",
    ),
    (
        "pm skończył bez błędu, ale nie ma {}.",
        "pm reported no error, but {0} is missing.",
    ),
    ("{} nie przeszedł (kod {}):\n{}", "{0} failed (code {1}):\n{2}"),
    (
        "{} skończył się bez błędu, ale nie ma {}.",
        "{0} reported no error, but {1} is missing.",
    ),
    (
        "{} nie przeszła (kod {}):\n{}",
        "The team's installation failed (code {1}):\n{2}",
    ),
    ("hermes {}: kod {}:\n{}", "hermes {0}: code {1}:\n{2}"),
    (
        "Brak Pythona Hermesa ({}): instalacja jest niepełna. {}",
        "Hermes has no Python ({0}): the installation is incomplete. Run it again.",
    ),
    ("Nie uruchomię {}: {}", "Can't start {0}: {1}"),
    (
        "budowa floty: brak końca po {} min",
        "building the agents didn't finish within {0} min",
    ),
    (
        "instalacja floty: brak końca po {} min",
        "installing the agents didn't finish within {0} min",
    ),
    ("{}: brak końca po {} min", "{0} didn't finish within {1} min"),
    // start
    (
        "serwis Jarva nie działa ({}), więc panel {} nie wstanie. {}",
        "Jarvo's service isn't running ({0}), so the panel {1} can't start. See `jarvo logs serwis-start` and \
         `jarvo logs nadzorca`, then run `jarvo up`.",
    ),
    (
        "nadzorca zatrzymał panel (kod {}: {}). {}",
        "the panel stopped (code {0}). See `jarvo logs panel`, fix the cause, then run `jarvo down` and `jarvo up`.",
    ),
    (
        "panel nie wstaje ({} razy z rzędu: {}). {}",
        "the panel fails to start ({0} times in a row). See `jarvo logs panel`, fix the cause, then run `jarvo down` \
         and `jarvo up`.",
    ),
    (
        "panel {} nie odpowiada po {} s ({}). {}",
        "the panel {0} doesn't answer after {1} s. Check `jarvo status` and `jarvo logs panel`, then run `jarvo panel` again.",
    ),
    (
        "serwis nie zatrzymał się w {} s; zobacz `jarvo logs nadzorca` i spróbuj jeszcze raz.",
        "the service did not stop in {0} s; see `jarvo logs nadzorca` and try again.",
    ),
    ("nie czytam {} ({})", "can't read {0}"),
    (
        "nie ograniczę dostępu do {} do właściciela ({})",
        "can't limit access to {0} to your account",
    ),
    (
        "nie zdjąłem znacznika zatrzymania {} ({}), {}",
        "can't remove the stop marker {0}. Delete that file and run `jarvo up`.",
    ),
    (
        "nie zapisałem znacznika zatrzymania {} ({}): {}",
        "can't write the stop marker {0}: Jarvo may start again by itself",
    ),
    // aktualizacja
    (
        "{}: GitHub odmówił, bo skończył się limit zapytań {}",
        "GitHub's hourly request limit is used up. Try again in an hour.",
    ),
    (
        "{}: GitHub odrzucił klucz {}",
        "GitHub rejected the key (JARVO_TOKEN or the system key store): it expired or can't read the repo.",
    ),
    (
        "{}: GitHub nie zna tej wersji (HTTP 404). {}",
        "GitHub doesn't know this version (HTTP 404). Wrong ref, or a private copy of the repo without a key: set JARVO_TOKEN.",
    ),
    (
        "{}: połączenie z GitHubem urwało się w trakcie ({}). Spróbuj jeszcze raz.",
        "The connection to GitHub broke off. Try again.",
    ),
    (
        "{}: brak połączenia z GitHubem ({}). Sprawdź sieć i spróbuj jeszcze raz.",
        "Can't reach GitHub. Check your connection and try again.",
    ),
    (
        "API GitHuba nie podało SHA dla {}.",
        "The GitHub API returned no SHA for {0}.",
    ),
    (
        "archiwum kodu wersji {} jest uszkodzone {}",
        "the downloaded code of version {0} is damaged. Try again later (jarvo update).",
    ),
    (
        "instalator nowej wersji zakończył się kodem {} (opis wyżej, pełny w {})",
        "the installer of the new version failed (code {0}, full log: {1})",
    ),
    (
        "po aktualizacji nie przechodzi: {} (wcześniej przechodziło)",
        "after the update these checks fail: {0} (they passed before)",
    ),
    (
        "jarvo doctor nowej wersji nie działa",
        "jarvo doctor of the new version doesn't work",
    ),
    (
        "Po sprawdzeniu ruszyła nowa praca. Ponów aktualizację po jej zakończeniu.",
        "New work started after the check. Run the update again once it's done.",
    ),
    (
        "nieprzewidziany błąd ({}; pełny opis w {})",
        "unexpected error (full description: {1})",
    ),
];

/// Dopasowania `{}` wzoru w tekście albo `None`, gdy tekst nie pasuje w całości.
fn dopasuj<'a>(wzor: &str, tekst: &'a str) -> Option<Vec<&'a str>> {
    let mut czesci = wzor.split("{}");
    let mut reszta = tekst.strip_prefix(czesci.next()?)?;
    let mut wynik = Vec::new();
    let mut czesci = czesci.peekable();
    while let Some(c) = czesci.next() {
        let i = if czesci.peek().is_none() {
            reszta.len().checked_sub(c.len()).filter(|_| reszta.ends_with(c))?
        } else {
            reszta.find(c)?
        };
        wynik.push(&reszta[..i]);
        reszta = &reszta[i + c.len()..];
    }
    reszta.is_empty().then_some(wynik)
}

/// Czy tekst jest zdaniem instalatora (po polsku), a nie wypisem programu, nazwą albo ścieżką.
fn po_polsku(tekst: &str) -> bool {
    const SLOWA: [&str; 8] = ["nie", "brak", "jest", "albo", "kod", "dla", "uruchom", "potrzebny"];
    tekst.split_whitespace().any(|s| {
        let slowo = s.trim_matches(|c: char| !c.is_alphanumeric());
        SLOWA.contains(&slowo.to_lowercase().as_str())
            || (!s.contains(['/', '\\']) && slowo.contains(|c| "ąćęłńóśźżĄĆĘŁŃÓŚŹŻ".contains(c)))
    })
}

/// Powód albo uwaga po angielsku: tłumaczenie z tabeli, wypis programu bez zmian, a `None` = znamy to tylko po polsku.
pub(super) fn przetlumacz(tekst: &str) -> Option<String> {
    let tekst = tekst.trim();
    for (pl, en) in TEKSTY {
        let Some(czesci) = dopasuj(pl, tekst) else { continue };
        let mut wynik = (*en).to_owned();
        for (i, c) in czesci.iter().enumerate() {
            let znacznik = format!("{{{i}}}");
            if wynik.contains(&znacznik) {
                let c = przetlumacz(c).unwrap_or_else(|| "see the log".to_owned());
                wynik = wynik.replace(&znacznik, &c);
            }
        }
        return Some(wynik);
    }
    (!po_polsku(tekst)).then(|| tekst.to_owned())
}
