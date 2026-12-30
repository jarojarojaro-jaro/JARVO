"""Instalacja, aktualizacja i odinstalowanie po angielsku na komputerze z innym językiem niż polski.

Moduły piszą po polsku; te same wiersze idą do dziennika (`<logi>/instalacja.log`, `aktualizacja.log`), CI i potoku
`jarvo update`, więc są protokołem i się nie zmieniają. Tłumaczymy dopiero to, co widzi człowiek w terminalu
(`na_ekran`). Wzór z TEKSTY obejmuje cały tekst; wyjście programów (git, uv, pnpm) idzie bez zmian. Polskiego
szczegółu, którego tabela nie zna, ekran nie pokazuje, a zamiast nieznanego błędu wskazuje dziennik.

Język (`jezyk`): JARVO_JEZYK=pl|en, inaczej ustawienia systemu (Linux: LC_ALL, LC_MESSAGES, LANG; macOS: pierwszy
z AppleLanguages; Windows: język interfejsu). To samo wykrywają bootstrap/install.sh i install.ps1.
"""
from __future__ import annotations

import functools
import os
import re
import subprocess
import sys

ZMIENNA = "JARVO_JEZYK"
W_DZIENNIKU = "see the log"

# (wzór polski, tekst angielski): `{}` = dowolny tekst, `{0}`, `{1}`… = kolejne dopasowania, przetłumaczone tą samą
# tabelą, a `{=0}` bez tłumaczenia (nazwy plików, wyjście programów). `:\n{}` na końcu wzoru pasuje też bez drugiej części (aktualizacja dostaje wiersze instalatora osobno).
# Pierwszy pasujący wzór wygrywa, więc szczegółowe stoją przed ogólnymi.
TEKSTY: tuple[tuple[str, str], ...] = (
    # --- słowa wchodzące w zdania
    ("już jest", "already there"), ("już są", "already there"), ("zainstalowany", "installed"),
    ("zainstalowane", "installed"), ("pobrany", "downloaded"), ("zapisane", "saved"), ("bez zmian", "no changes"),
    ("brak", "none"), ("bez dodatków", "no extras"), ("nie wiem, ile", "unknown"), ("brama", "gateway"),
    ("brama i panel", "gateway and panel"), ("inny program", "another program"), ("bez powodu", "no reason given"),
    ("w tle (PID {})", "in the background (PID {0})"), ("przez autostart", "through autostart"),
    ("w nowym oknie Terminala", "in a new Terminal window"), ("nie działa", "not running"),
    ("brak odpowiedzi", "no answer"), ("narzędzia npm floty", "the team's npm tools"), ("polecenie jarvo", "jarvo command"),
    ("katalogi", "folders"), ("klucz API bramy", "gateway API key"), ("port API {}", "API port {0}"),
    ("programy floty", "team programs"), ("flota", "team"), ("PATH użytkownika", "user PATH"),
    # --- kroki
    ("Sprawdzenie komputera", "Checking this computer"), ("Katalogi", "Folders"), ("git i Git Bash", "git and Git Bash"),
    ("Node.js i npm", "Node.js and npm"), ("Venv {}", "Python environment {0}"), ("Model {}", "Model {0}"),
    ("Narzędzia npm floty", "The team's npm tools"), ("Spis narzędzi", "Tool list"), ("Wersja Jarva", "Jarvo version"),
    ("Front panelu", "Panel front end"), ("Bezpieczne ustawienia Hermesa", "Safe Hermes settings"),
    ("Klucz API bramy", "Gateway API key"), ("Przełączenie wersji", "Switching versions"),
    ("Programy floty", "Team programs"), ("Flota", "The team"), ("Środowisko procesów", "Process environment"),
    ("Głos spotkania", "First meeting voice"), ("Polecenie jarvo", "The jarvo command"), ("Serwis", "Service"),
    # --- przebieg instalacji
    ("Jarvo natywnie: instalacja w {}", "Installing Jarvo in {=0}"),
    ("BŁĄD w kroku „{}”: {}", "ERROR in step “{0}”: {1}"),
    ("Instalację można uruchomić ponownie: gotowe kroki zostaną pominięte.",
     "You can run the installation again: finished steps are skipped."),
    ("Instalację przerwano: programy, które uruchomiła, już nie działają. Uruchom ją jeszcze raz, a gotowe kroki "
     "zostaną pominięte.",
     "The installation was interrupted and every program it started has stopped. Run it again: finished steps are "
     "skipped."),
    ("Gotowe. Zmiany w tym przebiegu: {}.", "Done. Changed in this run: {,0}."),
    ("Polecenia: {} (pełną ścieżką {}).", "Commands: {0} (with the full path {=1})."),
    ("Polecenia: {} (pełną ścieżką).", "Commands: {0} (with the full path)."),
    ("Polecenia: {} (działają już w tym terminalu).", "Commands: {0} (they work in this terminal)."),
    ("Polecenia: {} (po ponownym zalogowaniu (terminal w GNOME i KDE nie czyta ~/.profile); od razu: {}).",
     "Commands: {0} (after you log in again; right now: {1})."),
    ("Polecenia: {} (w nowym oknie Terminala; od razu: {}).", "Commands: {0} (in a new Terminal window; right now: {1})."),
    ("Polecenia: {} (w nowym oknie terminala ({}); w otwartym oknie: {}).",
     "Commands: {0} (in a new terminal window, after closing all Windows Terminal windows; in an open window: {=2})."),
    ("Lekka instalacja (JARVO_LEKKA=1): rdzeń, dodatki: {}. Pozostałe doinstaluje {}",
     "Light installation (JARVO_LEKKA=1): core, extras: {0}. Add more with `jarvo dodatki <name>`."),
    ("JARVO_LEKKA=1, a manifest tej wersji nie ma profilu lekkiego: instalacja w całości",
     "JARVO_LEKKA=1, but this version has no light profile: everything was installed"),
    ("JARVO_DODATKI: tej wersji nieznane {} (są: {}); pomijam je",
     "JARVO_DODATKI: this version doesn't know {0} (available: {1}), so I skip them"),
    ("Sprzątanie: zwolnione {} GB ({})", "Clean-up: {0} GB freed"),
    ("Miejsce: Jarvo zajmuje {}; wolne {} GB na dysku {}", "Disk: {1} GB free on {2}"),
    ("sprzątanie ({}) nie przeszło: {}", "clean-up failed ({1})"),
    ("Serwis Jarva stoi (zatrzymany na czas aktualizacji): {}",
     "Jarvo's service is stopped (it was paused for the update): start it with `jarvo up` or run the installation again."),
    ("platforma {}, Python {}", "platform {0}, Python {1}"),
    ("miejsce na dysku {}: wszystkie części instalacji już są (zapas {} GB), wolne {}",
     "disk {0}: every part is already installed, free: {2}"),
    ("miejsce na dysku {}: potrzeba ok. {} GB w trakcie instalacji (po sprzątaniu zostaje ok. {} GB), wolne {}",
     "disk {0}: about {1} GB needed during the installation ({2} GB stay in use), free: {3}"),
    ("venv {}: gotowy ({})", "Python environment {0}: ready ({1})"),
    ("venv {}: Python {}, lock {} ({} paczek, sumy sha256)", "Python environment {0}: {3} packages with checksums"),
    ("venv {}: resztka przerwanej instalacji, buduję od nowa",
     "Python environment {0}: left over from an interrupted run, building it again"),
    ("venv {}: brak {} (krok narzędzi się nie wykonał)",
     "Python environment {0}: {1} is missing (the tools step didn't run)"),
    ("venv {}: {} ({})", "Python environment {0}: {1} ({2})"),
    ("model {}: {} plików, {} MB (rewizja {})", "model {0}: {1} files, {2} MB"),
    ("model {}: {} ({})", "model {0}: {1} ({2})"),
    ("Tesseract {}: pixi install --locked {}", "Tesseract {0}: installing packages with checksums…"),
    ("Tesseract {}: zablokowany przez kontrolę aplikacji Windows, pomijam OCR",
     "Tesseract {0}: blocked by Windows Smart App Control, skipping OCR"),
    ("Tesseract {}: gotowy ({})", "Tesseract {0}: ready ({1})"),
    ("Tesseract {}: {}, języki: {}", "Tesseract {0}: {1}, languages: {2}"),
    ("narzędzia npm floty: {} ({})", "the team's npm tools: {0} ({1})"),
    ("wersja {}: {} (obok działającej {}; przełączenie po udanych krokach)",
     "version {0}: {1} (next to the running {2}; the switch comes after the other steps succeed)"),
    ("wersja {} (ref {}), klucz do prywatnej kopii: jest", "version {0} (ref {1}), key for the private copy: found"),
    ("wersja {}: {}", "version {0}: {1}"),
    ("bez zmian (wersja {})", "no changes (version {0})"),
    ("zatrzymuję serwis poprzedniej wersji (brama kończy trwające tury)…",
     "stopping the previous version (the gateway finishes its answers first)…"),
    ("current.json: wersja {}, Hermes {}", "switched to version {0}, Hermes {1}"),
    ("stała ścieżka {}: prompty floty dostaną ścieżki z wersją (do następnej instalacji)",
     "a fixed path was not updated ({0}): the team uses versioned paths until the next installation"),
    ("stała ścieżka {}", "fixed path {0}"),
    ("API bramy: {} (klucz w {}, nowy)", "gateway API: {0} (new key in {1})"),
    ("API bramy: {} (klucz w {})", "gateway API: {0} (key in {1})"),
    ("ta wersja nie ma venvu narzędzi: programy floty pominięte", "no tools environment: team programs skipped"),
    ("programy floty w {}: {}", "team programs in {0}: {1}"),
    ("flota: {} agentów ({}); zmiany: {}", "team: {0} agents ({1}), updated"),
    ("flota: {} agentów ({}); bez zmian", "team: {0} agents ({1}), no changes"),
    ("polecenie: {}", "command: {0}"),
    ("polecenie także w {} (działa od razu w otwartych oknach terminala)",
     "command also in {0} (works right away in open terminal windows)"),
    ("PATH użytkownika bez zmian (--bez-path): {}", "user PATH unchanged (--bez-path): run the command with its full path"),
    ("PATH użytkownika: dopisany {} (nowe okna terminala go widzą)", "user PATH: added {0} (new terminal windows see it)"),
    ("PATH: {} dokłada {} sam; polecenie zadziała {}", "PATH: {0} already adds {1}; the command works after you sign in again"),
    ("PATH: blok jarvo w {} (zadziała {})", "PATH: added to {0} (works in a new terminal after you sign in again)"),
    ("nowa definicja LaunchAgenta: {}", "new LaunchAgent definition: restarting the service"),
    ("serwis działa ze starą wersją, ustawieniami albo poleceniem autostartu: uruchamiam go od nowa",
     "the running service has old settings: restarting it"),
    ("serwis działa", "the service is running"), ("serwis uruchomiony {}", "service started {0}"),
    ("flota się zmieniła: restart {} przez nadzorcę", "the team changed: restarting {0}"),
    ("po restarcie gotowe: {}", "ready after the restart: {0}"),
    ("panel Jarva odpowiada: {}", "Jarvo's panel answers: {0}"), ("czekam na panel… {} s", "waiting for the panel… {0} s"),
    ("Brama ma {} odpowiedź agenta w toku: czekam na jej koniec przed restartem (najdłużej {} min).",
     "The gateway has {0} answer(s) in progress: waiting for them before the restart (up to {1} min)."),
    ("Odkładam restart bramy: {} odpowiedź w toku.", "Gateway restart postponed: {0} answer(s) in progress."),
    ("Odpowiedź nadal trwa. Ponów po jej zakończeniu.", "An answer is still in progress. Try again when it finishes."),
    ("odpowiedzi skończone: restartuję", "answers finished: restarting"),
    ("autostart nie uruchomił serwisu ({}): uruchamiam go w tle",
     "autostart did not start the service: starting it in the background"),
    ("autostart nie włączony: {}", "autostart is not on ({0})"),
    # powód bywa kilkoma zdaniami z nawiasem, więc wzór kończy się początkiem rady (instalator.rada_autostartu)
    ("autostart nie działa ({}). Serwis uruchamiam bezpośrednio. {}",
     "Jarvo won't start by itself after sign-in ({0}). Start it with `jarvo up`."),
    ("autostart nie działa ({}). Harmonogram zadań odmówił. Po{}",
     "Jarvo won't start by itself after sign-in ({0}). Start it with `jarvo up`."),
    ("autostart nie działa ({}). Bez sesji graficznej{}",
     "Jarvo won't start by itself after sign-in ({0}). Start it with `jarvo up`."),
    ("autostart nie działa ({}). Bez usług systemd{}",
     "Jarvo won't start by itself after sign-in ({0}). Start it with `jarvo up`."),
    ("po restarcie {} nie zgłosiły gotowości w {} s: sprawdź `jarvo status` i `jarvo logs`",
     "after the restart {0} did not report ready in {1} s: check `jarvo status` and `jarvo logs`"),
    ("w PATH wcześniej jest inne polecenie jarvo ({}); to uruchomisz pełną ścieżką {}",
     "another jarvo command comes first in PATH ({0}); start this one with its full path {1}"),
    ("{} należy do innej instalacji Jarvo i zostaje; polecenie tej: {}",
     "{0} belongs to another Jarvo installation and stays; the command of this one: {1}"),
    ("{} uruchamia inną instalację Jarva ({}); polecenie tej: {}",
     "{0} starts another Jarvo installation ({1}); the command of this one: {2}"),
    ("korzeń {} leży na dysku {} ({}), a tam {}: ochrona dostępu do plików Jarva nie działa. {}",
     "{0} is on disk {1} ({2}), where Jarvo's files can't be protected from other accounts. Install Jarvo again on "
     "another disk (JARVO_ROOT)"),
    ("po instalacji zostanie ok. {} GB wolnego na dysku {}: {}",
     "about {0} GB stays free on disk {1}: updates and tools added on first use need more (`jarvo doctor` shows it)"),
    ("Tesseract (OCR) zablokowany przez Inteligentną kontrolę aplikacji Windows: {}",
     "Windows Smart App Control blocked Tesseract (OCR): Jarvo works, but can't read text from photos and scans"),
    ("Brak Google Chrome: zainstaluj go ze strony {} i uruchom polecenie jeszcze raz.",
     "Google Chrome is missing: install it from {0} and run the command again."),
    ("Brak Google Chrome: zainstaluj go poleceniem {} i uruchom polecenie jeszcze raz.",
     "Google Chrome is missing: install it with {0} and run the command again."),
    ("głos spotkania: gotowy ({} nagrań)", "first meeting voice: ready ({0} recordings)"),
    ("głos spotkania: pobrany ({} nagrań)", "first meeting voice: downloaded ({0} recordings)"),
    ("głos spotkania: nie pobrano nagrań, Jarvo mówi lektorem; pobiorą się przy następnej aktualizacji",
     "first meeting voice: the recordings were not downloaded, so Jarvo uses its built-in voice; the next update tries "
     "again"),
    # --- Hermes
    ("Hermes: pobieram kod z {} (git clone bez blobów historii)…", "Hermes: downloading the code from {0}…"),
    ("Hermes: commitu {} nie ma w gałęziach repo, pobieram go wprost…", "Hermes: fetching commit {0} directly…"),
    ("Hermes: checkout {} (git dociąga pliki tego commitu, bez paska postępu)…",
     "Hermes: checking out {0} (git downloads its files, no progress bar)…"),
    ("Hermes: {} przerwany przez sieć, próba {} z {} za {} s…", "Hermes: {0} lost its connection, try {1} of {2} in {3} s…"),
    ("Hermes: narzędzia i zależności menedżerem Hermesa {}", "Hermes: tools and dependencies, with checksums…"),
    ("Hermes: dodatki bez paczek na ten system pominięte ({})", "Hermes: extras without packages for this system: {0}"),
    ("Hermes: dodatki ({})…", "Hermes: extras ({0})…"),
    ("Hermes: usunięte {} ({} MB){}", "Hermes: removed {0} ({1} MB)"),
    ("Hermes: front dashboardu już zbudowany ({})", "Hermes: the panel front end is already built"),
    ("Hermes: zależności frontu {}", "Hermes: front end dependencies…"),
    ("Hermes: budowa frontu {}", "Hermes: building the front end…"),
    ("Hermes: front dashboardu gotowy ({})", "Hermes: front end ready"),
    ("Hermes: łatki Jarva we froncie panelu {}", "Hermes: applying Jarvo's panel changes…"),
    ("Hermes: front z łatkami Jarva {}", "Hermes: panel front end with Jarvo's changes ready"),
    ("Hermes: UWAGA: {}", "Hermes: WARNING: the panel runs without Jarvo's branding (see the log)"),
    ("Hermes {} ({}): już zainstalowany w {}", "Hermes {0} ({1}): already installed in {2}"),
    ("Hermes {} ({}): gotowy w {}", "Hermes {0} ({1}): ready in {2}"),
    # --- flota
    ("Nakładka prywatna: {}", "Private overlay: {0}"),
    ("Do sprawdzenia prywatnej nakładki potrzebny jest Git.", "Git is required to verify the private overlay."),
    ("Nie można sprawdzić prywatnej nakładki: git {}.", "Cannot verify the private overlay: git {0}."),
    ("Prywatna nakładka ma lokalne zmiany. Zapisz je przed aktualizacją.",
     "The private overlay has local changes. Save them before updating."),
    ("Nie ustalono zdalnej gałęzi prywatnej nakładki.", "The private overlay has no verified upstream branch."),
    ("Historie prywatnej nakładki rozeszły się. Nie zmieniono plików.",
     "Private overlay histories have diverged. No files have been changed."),
    ("Nie znaleziono źródła prywatnej nakładki.", "The private overlay source is missing."),
    ("Nieznana poprzednia wersja prywatnej nakładki.", "Unknown previous private overlay version."),
    ("Nieznana wersja prywatnej nakładki.", "Unknown private overlay version."),
    ("Nie potwierdzono wersji prywatnej nakładki.", "Could not verify the installed private overlay version."),
    ("Build floty: {}", "Building the team: {0}"), ("Instalacja floty (pierwsza)", "Installing the team (first time)"),
    ("Instalacja floty", "Installing the team"),
    ("… nadal pracuję ({} s{})", "… still working ({0} s)"),
    ("mózg zmienił się w trakcie wdrożenia: flota przebuduje się jeszcze raz",
     "the AI model changed during the installation: the team is rebuilt once more"),
    ("▶ Katalogi floty", "▶ Team folders"), ("▶ Skarbiec wiedzy", "▶ Knowledge base"), ("▶ Profil hosta", "▶ Host profile"),
    ("▶ Aktualizacja profilu {}", "▶ Updating profile {0}"), ("▶ Instalacja profilu {}", "▶ Installing profile {0}"),
    ("▶ Klucze API", "▶ API keys"), ("▶ Wtyczka {}", "▶ Plugin {0}"), ("▶ Tablica kanban", "▶ Kanban board"),
    ("▶ Wznawiam rutyny Jarva", "▶ Resuming Jarvo's routines"),
    ("flota: trwa praca agentów ({}); restart bramy ją przerwie (w aplikacji: Ponów)",
     "agents were working and the restart interrupted them (in the app: Retry)"),
    ("flota: kompilacja skarbca trwa dłużej niż limit: {}",
     "Jarvo's knowledge base was busy: the next installation refreshes it"),
    ("flota: nie udało się wznowić {}", "could not resume {0}"),
    ("flota: prompt nieodświeżony: {} ({}", "the instructions of {0} were not refreshed; the next installation tries again"),
    # --- błędy: sprawdzenie komputera
    ("{}. Obok starej instalacji: ustaw JARVO_ROOT na osobny katalog (np. {}).",
     "{0}. To install next to it, set JARVO_ROOT to a separate folder (e.g. {1})."),
    ("{}. Obok starej instalacji: uruchom polecenie z JARVO_BEZ_PATH=1 {}",
     "{0}. To install next to it, run the command with JARVO_BEZ_PATH=1."),
    ("w {} jest stara instalacja Jarvo z WSL (katalog wsl)", "{0} has an old Jarvo installation from WSL"),
    ("{} należy do starej instalacji Jarvo (WSL)", "{0} belongs to an old Jarvo installation (WSL)"),
    ("{} należy do innej instalacji Jarvo (np. starej z Dockerem)",
     "{0} belongs to another Jarvo installation (e.g. an old Docker one)"),
    ("{} (dowiązanie do {})", "{=0} (a link to {=1})"),
    ("{}. Jarvo potrzebuje osobnego katalogu, {}(np. {}) i uruchom polecenie instalacji ponownie.",
     "{0}. Jarvo needs a folder of its own, because only you get access to it: set JARVO_ROOT to a new folder "
     "(e.g. {2}) and run the installation again."),
    ("{} to katalog główny dysku", "{0} is the root folder of a disk"),
    ("{} to katalog domowy albo katalog nad nim", "{0} is your home folder or a folder above it"),
    ("w {} są pliki spoza Jarva: {}", "{0} has files that are not Jarvo's: {=1}"),
    ("{}={}: potrzebny numer portu od 1 do 65535.", "{0}={1}: a port number from 1 to 65535 is needed."),
    ("panel i API bramy nie mogą mieć tego samego portu ({}): {}",
     "the panel and the gateway API can't share one port ({0}): change JARVO_PANEL_PORT or JARVO_API_PORT."),
    ("ścieżka {} ma znaki spoza ASCII albo %, a cmd.exe ich nie odczyta. {}",
     "the path {=0} has characters cmd.exe can't read. Set JARVO_ROOT to a folder with plain letters only (e.g. "
     "C:\\Jarvo) and install again."),
    ("korzeń {} leży na dysku {} ({}), a tam {}. {}",
     "{0} is on disk {1} ({2}), which can't keep Jarvo's files (API keys, secrets) private to your account, so nothing "
     "was installed. Choose a folder on another disk with JARVO_ROOT."),
    ("na dysku {} jest {} GB wolnego miejsca, a ta aktualizacja Jarva potrzebuje na nim ok. {} GB ({}",
     "disk {0} has {1} GB free, and this update needs about {2} GB. The running version stays as it is. Free some "
     "space and run the installation again."),
    ("na dysku {} jest {} GB wolnego miejsca, a instalacja Jarva potrzebuje na nim ok. {} GB ({}",
     "disk {0} has {1} GB free, and the installation needs about {2} GB, so nothing was installed. Free some space or "
     "choose a folder on another disk with JARVO_ROOT, then run the installation again."),
    ("{} nie wygląda na kod Jarva ({}", "{0} doesn't look like Jarvo's code"),
    ("manifest narzędzi {} jest nieczytelny ({}{}",
     "the tool list {0} can't be read. Download Jarvo again with the installation command."),
    # --- błędy: pobieranie i programy
    ("{}: suma sha256 się nie zgadza (jest {}…, ma być {}…). {}",
     "{0}: the sha256 doesn't match (got {1}…, expected {2}…). The file was removed and nothing was run."),
    ("{}: nie udało się pobrać ({})", "{0}: the download failed ({1})"),
    ("{}: HTTP {} dla {}", "{0}: HTTP {1} for {2}"),
    ("archiwum kodu wersji {} jest uszkodzone {}",
     "the downloaded code of version {0} is damaged. Try again later (jarvo update)."),
    ("archiwum{}", "the downloaded archive is damaged"),
    ("{}: brak odpowiedzi po {} s.", "{0}: no answer after {1} s."),
    ("budowa floty: brak końca po {}. Ostatnie linie:\n{}", "building the team didn't finish within {0}. Last lines:\n{1}"),
    ("instalacja floty: brak końca po {}. Ostatnie linie:\n{}",
     "installing the team didn't finish within {0}. Last lines:\n{1}"),
    ("{}: brak końca po {}. Ostatnie linie:\n{}", "{0} didn't finish within {1}. Last lines:\n{=2}"),
    ("{}: brak końca po {}", "{0} didn't finish within {1}"),
    ("{}: nie uruchomię {}: {}", "{0}: can't start {1}: {2}"), ("Nie uruchomię {}: {}", "Can't start {0}: {1}"),
    ("Nie znalazłem programu {}", "Program not found: {0}"),
    ("Tesseract {} nie działa ({}). {}", "Tesseract {0} doesn't work ({1}). Run the installation again."),
    ("narzędzia npm floty potrzebują npm z Node.js z manifestu, a w {} go nie ma: {}",
     "npm is missing in {0}: delete that folder and run the installation again"),
    ("w {} nie ma git.exe (katalog cmd): {}",
     "{0} has no git.exe: Git for Windows is incomplete. Delete that folder and run the installation again."),
    ("brak działającego programu git (potrzebny do pobrania Hermesa). Zainstaluj narzędzia wiersza poleceń Xcode: {}. "
     "Potem uruchom polecenie instalacji ponownie.",
     "git is missing. Install the Xcode command line tools: {0}. Then run the installation again."),
    ("brak działającego programu git (potrzebny do pobrania Hermesa). Zainstaluj git menedżerem pakietów systemu {}",
     "git is missing. Install it with your package manager (e.g. sudo apt install git), then run the installation again."),
    ("brak działającego programu git (potrzebny do pobrania Hermesa). {}",
     "git is missing. Install Git for Windows (https://git-scm.com/download/win), then run the installation again."),
    ("suma pliku z PyPI nie zgadza się z lockiem", "a file from PyPI doesn't match its locked checksum"),
    ("w locku nie ma gotowej paczki (koła) dla tego systemu", "the lock has no ready package (wheel) for this system"),
    ("uv zakończył się błędem", "uv failed"),
    ("`{} …` nie przeszedł (kod {}): {}. Nie instaluję niczego bez sum z locka. Ostatnie linie:\n{}",
     "`{0} …` failed (code {1}): {2}. Last lines:\n{=3}"),
    ("nie usunę {} ({}): zamknij programy, {}",
     "can't remove {0}: close the programs that use it (e.g. jarvo down) and run the installation again"),
    ("pixi install --locked nie przeszedł (kod {}); {}. Ostatnie linie:\n{}",
     "pixi install --locked failed (code {0}). Last lines:\n{=2}"),
    ("Nie mogę zmienić nazwy {} na {}: {}. Zamknij programy, {}",
     "Can't rename {0} to {1}. Close the programs that may use files in that folder and run the installation again."),
    ("Nie mogę usunąć {} (resztki przerwanej instalacji): {}",
     "Can't remove {0} (left over from an interrupted installation). Close the programs that may use files in that "
     "folder and run the installation again."),
    ("{} istnieje, ale nie jest checkoutem gita. {}",
     "{0} exists, but it isn't a git checkout. Delete that folder and run the installation again."),
    ("{} ma commit {}, a przypięty jest {}. {}",
     "{0} is at commit {1}, and this version needs {2}. Delete that folder and run the installation again."),
    ("Commitu {} nie ma w {} (git fetch: kod {}):\n{}", "Commit {0} is not in {1} (git fetch: code {2}):\n{3}"),
    ("Po checkoucie HEAD to {}, a przypięty jest {}: {}",
     "After checkout HEAD is {0}, and this version needs {1}: nothing was installed."),
    ("Hermes: `{}` nie przeszedł (kod {}). {}Ostatnie linie:\n{}", "Hermes: `{0}` failed (code {1}). Last lines:\n{=3}"),
    ("build floty nie przeszedł (kod {}):\n{}", "building the team failed (code {0}):\n{1}"),
    ("instalacja floty nie przeszła (kod {}):\n{}", "installing the team failed (code {0}):\n{1}"),
    ("{} nie przeszedł (kod {}):\n{}", "{0} failed (code {1}):\n{2}"),
    ("{} skończył się bez błędu, ale nie ma {}.", "{0} reported no error, but {1} is missing."),
    ("{} skończył bez błędu, ale nie ma {}", "{0} reported no error, but {1} is missing"),
    ("hermes {}: kod {}:\n{}", "hermes {0}: code {1}:\n{2}"),
    ("Brak Pythona Hermesa ({}): {}", "Hermes has no Python ({0}): the installation is incomplete. Run it again."),
    ("nie czytam {} ({})", "can't read {0} ({1})"),
    ("nie ograniczę dostępu do {} do właściciela ({})", "can't limit access to {0} to your account ({1})"),
    # --- błędy: rzadkie (zły pin, zły manifest, niepełny kod wersji)
    ("venv {} potrzebuje {} i uv z manifestu, a ich nie ma dla platformy {}",
     "Python environment {0} needs {1} and uv from the manifest, but there are none for the platform {2}"),
    ("brak checkoutu Hermesa (krok „Hermes” się nie wykonał)", "Hermes is missing (the “Hermes” step didn't run)"),
    ("{}\nPrzy błędzie sieci uruchom instalację jeszcze raz: pobrane już paczki zostają w {}.",
     "{0}\nIf it was a network error, run the installation again: packages already downloaded stay in {1}."),
    ("Pin Hermesa: wersja ma postać X.Y.Z (jest {}); trafia do install-stamp.json.",
     "Hermes pin: the version must look like X.Y.Z (it is {0}); it goes to install-stamp.json."),
    ("Pin Hermesa: commit musi być pełnym SHA (40 znaków), jest {}.",
     "Hermes pin: the commit must be a full SHA (40 characters), it is {0}."),
    ("Pin Hermesa: repo tylko przez https (jest {}).", "Hermes pin: the repo must use https (it is {0})."),
    ("Pin Hermesa: adres repo bez loginu i tokenu (jest {}); dostęp do prywatnej kopii idzie przez magazyn kluczy.",
     "Hermes pin: the repo address must have no login or token (it is {0}); a private copy is read through the "
     "credential store."),
    ("Pin Hermesa: dodatki to lista nazw extras z pyproject.toml (jest {}).",
     "Hermes pin: extras must be a list of names from pyproject.toml (it is {0})."),
    ("{}: brak znacznika instalacji Hermesa ({}); najpierw zainstaluj().",
     "{0}: no Hermes installation marker ({1}); install Hermes first."),
    ("{}: brak web/package.json, nie ma z czego zbudować frontu.",
     "{0}: web/package.json is missing, there is nothing to build the front end from."),
    ("Zła nazwa profilu Hermesa: {}.", "Wrong Hermes profile name: {0}."),
    ("Nie ma profilu {} ({}): najpierw go zainstaluj, potem konfiguracja.",
     "There is no profile {0} ({1}): install it first, then configure it."),
    ("wersja(): HERMES_HOME spoza Jarva (ma być <JARVO_ROOT>/dane); użyj srodowisko.srodowisko(u) albo podaj u=.",
     "HERMES_HOME is outside Jarvo (it must be <JARVO_ROOT>/dane)."),
    ("Program {}: potrzebna pełna ścieżka, a jest względna ({}).",
     "Program {0}: a full path is needed, but it is relative ({1})."),
    ("Ta wersja Hermesa nie zna klucza {}. Zanim ją przypniesz, sprawdź w jej kodzie, czym go zastąpiono "
     "(docs/NATYWNIE.md, I13).",
     "This version of Hermes doesn't know the setting {0}. Before pinning it, check in its code what replaced it "
     "(docs/NATYWNIE.md, I13)."),
    ("{}: po zapisie Hermes podaje {}, a ma być {}.", "{0}: after saving, Hermes reports {1}, but it should be {2}."),
    ("build.py --help: kod {}: {}", "build.py --help: code {0}: {1}"),
    ("Nie ma zainstalowanego Hermesa: {} nie wskazuje checkoutu. Uruchom najpierw instalację Jarva (`jarvo instaluj`).",
     "Hermes isn't installed: {0} doesn't point to it. Run Jarvo's installation first (`jarvo instaluj`)."),
    ("{} nie ma scripts/build.py i scripts/install_fleet.py: to nie jest kod Jarva.",
     "{0} has no scripts/build.py and scripts/install_fleet.py: this isn't Jarvo's code."),
    ("tylko adresy https (dostałem {}…)", "only https addresses (got {0}…)"),
    ("API GitHuba nie podało SHA dla {}.", "The GitHub API gave no SHA for {0}."),
    ("{}: to nie katalog kodu Jarva z wersją (.jarvo-wersja albo git).",
     "{0}: this isn't a folder with Jarvo's code and version (.jarvo-wersja or git)."),
    ("w kodzie wersji {} nie ma jarvo/start.py (zły ref?).", "the code of version {0} has no jarvo/start.py (wrong ref?)."),
    ("{}: to nie nazwa gałęzi, tagu ani SHA.", "{0}: this isn't the name of a branch or tag, or a SHA."),
    ("Nie można sprawdzić delegacji {}.", "Can't check the delegation {0}."),
    ("{}: w manifeście brak pełnej sumy sha256", "{0}: the manifest has no full sha256 checksum"),
    ("{}: tylko adresy https (dostałem {}…)", "{0}: only https addresses (got {1}…)"),
    ("{}: {} ma być ścieżką względną w katalogu narzędzia", "{0}: {1} must be a relative path in the tool's folder"),
    ("{}: {} wychodzi poza katalog narzędzia", "{0}: {1} leads outside the tool's folder"),
    ("zmien_nazwe: nie ma {} w archiwum", "rename: {0} isn't in the archive"),
    ("zmien_nazwe: {} już jest w archiwum", "rename: {0} is already in the archive"),
    ("usun: nie ma {} w archiwum", "remove: {0} isn't in the archive"),
    # --- błędy: komputer, venv, autostart, nadzorca
    ("Nieznany system {}: Jarvo działa na Windows 10/11, macOS (Apple Silicon) i Linuksie.",
     "Unknown system {0}: Jarvo runs on Windows 10/11, macOS (Apple Silicon) and Linux."),
    ("Jarvo nie działa na Macach z procesorem Intel: Hermes ich nie wspiera (docs/NATYWNIE.md, decyzja I06). Potrzebny "
     "Mac z Apple Silicon (M1 i nowsze).",
     "Jarvo doesn't run on Macs with an Intel processor: Hermes doesn't support them. You need a Mac with Apple "
     "Silicon (M1 or newer)."),
    ("Ścieżka {} ma znaki spoza ASCII, a system nie podał krótkiej nazwy. {}",
     "The path {=0} has non-ASCII characters and the system gave no short name. Set JARVO_ROOT to a folder with plain "
     "letters only (e.g. C:\\Jarvo) and run the installation again."),
    ("venv {}: brak locka {} w kodzie Jarva", "Python environment {0}: the lock {1} is missing from Jarvo's code"),
    ("venv {}: lock {} ma sumę {}…, a manifest {}…. {}",
     "Python environment {0}: the lock {1} has the checksum {2}…, but the manifest says {3}…, so it isn't installed."),
    ("brak projektu {} w kodzie Jarva", "the project {0} is missing from Jarvo's code"),
    ("brak programu pixi ({}): krok narzędzi się nie wykonał", "pixi is missing ({0}): the tools step didn't run"),
    ("{}: nie ma w manifeście", "{0}: not in the manifest"),
    ("{}: brak pliku dla {}", "{0}: no file for {1}"),
    ("Autostart Jarva działa na Windows, macOS i Linuksie.", "Jarvo's autostart works on Windows, macOS and Linux."),
    ("Brak usług systemd użytkownika: `systemctl --user` nie odpowiada ({}). {}",
     "There are no systemd user services: `systemctl --user` doesn't answer ({0}). This happens in WSL without systemd, "
     "in a container and in a su or sudo session. Log in normally and turn autostart on again; until then start Jarvo "
     "with jarvo up."),
    ("Nie wiem, kim jest bieżący użytkownik Windows (brak SID i USERNAME).",
     "Can't tell who the current Windows user is (no SID and no USERNAME)."),
    ("W Harmonogramie zadań jest zadanie {}, ale jego definicji nie da się odczytać ({}), {}",
     "Task Scheduler has the task {0}, but its definition can't be read ({1}), so it isn't overwritten. Check it in "
     "taskschd.msc and turn autostart on again."),
    ("W Harmonogramie zadań jest już zadanie {}, którego nie założył Jarvo. {}",
     "Task Scheduler already has the task {0}, which Jarvo didn't create. Rename or delete it (taskschd.msc) and turn "
     "autostart on again."),
    ("Harmonogram zadań odmówił ({}), a wpis HKCU Run {} należy do innego programu: {}",
     "Task Scheduler refused ({0}) and the HKCU Run entry {1} belongs to another program: it stays, and autostart is "
     "not turned on."),
    ("Harmonogram zadań odmówił: {}", "Task Scheduler refused: {0}"),
    ("launchctl bootstrap {}. Plik zostaje i wczyta się przy następnym logowaniu.",
     "launchctl bootstrap {0}. The file stays and loads at the next login."),
    ("LaunchAgent {} jest wyłączony w launchd (launchctl disable), a launchctl enable {} odmówił: {}",
     "The LaunchAgent {0} is disabled in launchd, and launchctl enable {1} refused: {2}"),
    ("systemctl --user {}: {}. Szczegóły: systemctl --user status {}",
     "systemctl --user {0}: {1}. Details: systemctl --user status {2}"),
    ("Nie mogę sprawdzić zadania {} w Harmonogramie: {}", "Can't check the task {0} in Task Scheduler: {1}"),
    ("Autostartu nie włączam: {}", "Autostart is not turned on: {0}"),
    ("Jarvo nie jest zainstalowane w tym katalogu", "Jarvo isn't installed in this folder"),
    ("brak modułu nadzorcy ({})", "the supervisor module is missing ({0})"),
    ("Katalog gniazda nadzorcy {} nie należy do bieżącego użytkownika.",
     "The supervisor's socket folder {0} doesn't belong to the current user."),
    ("Nie ma zainstalowanego Hermesa: {} nie wskazuje checkoutu. Uruchom instalację Jarva (`jarvo instaluj`).",
     "Hermes isn't installed: {0} doesn't point to it. Run Jarvo's installation (`jarvo instaluj`)."),
    ("Nie ma usługi {}; są: {}.", "There is no service {0}; there are: {1}."),
    ("Kanał nadzorcy odrzucił klucz (nadzorca właśnie startuje od nowa?). Spróbuj jeszcze raz.",
     "The supervisor's channel rejected the key (is it restarting?). Try again."),
    ("Nadzorca nie zatrzymał się w {} s (pid {}).", "The supervisor didn't stop within {0} s (pid {1})."),
    ("Nadzorca nie odpowiedział w {} s.", "The supervisor didn't answer within {0} s."),
    ("Nadzorca odrzucił polecenie.", "The supervisor refused the command."),
    ("Jarvo jest zainstalowane, przerwano tylko sprzątanie: dokończy je następna instalacja.",
     "Jarvo is installed, only the clean-up was interrupted: the next installation finishes it."),
    # --- błędy: start
    ("port {} na 127.0.0.1 trzyma {} (PID {}): {}. Zamknij ten program albo daj Jarvu inny port: {}",
     "port {0} on 127.0.0.1 is used by {1} (PID {2}). Close that program or give Jarvo another port: set "
     "JARVO_PANEL_PORT (e.g. 9129) and run the installation again."),
    ("port {} na 127.0.0.1 trzyma {}: {}",
     "port {0} on 127.0.0.1 is used by {1}. Close it or give Jarvo another port: set JARVO_PANEL_PORT (e.g. 9129) and "
     "run the installation again."),
    ("serwis Jarva nie działa ({}), więc panel {} nie wstanie. {}",
     "Jarvo's service isn't running ({0}), so the panel {1} can't start. See `jarvo logs serwis-start` and "
     "`jarvo logs nadzorca`, then run `jarvo up`."),
    ("nadzorca zatrzymał panel (kod {}: {}). {}",
     "the panel stopped (code {0}). See `jarvo logs panel`, fix the cause, then run `jarvo down` and `jarvo up`."),
    ("panel nie wstaje ({} razy z rzędu: {}). {}",
     "the panel fails to start ({0} times in a row). See `jarvo logs panel`, fix the cause, then run `jarvo down` and "
     "`jarvo up`."),
    ("panel {} nie odpowiada po {} s ({}). {}",
     "the panel {0} doesn't answer after {1} s. Check `jarvo status` and `jarvo logs panel`, then run `jarvo panel` "
     "again."),
    ("serwis nie zatrzymał się w {} s; {}",
     "the service did not stop in {0} s; see `jarvo logs nadzorca` and try again."),
    ("nie zdjąłem znacznika zatrzymania {} ({}), {}",
     "can't remove the stop marker {0}. Delete that file and run `jarvo up`."),
    ("nie zapisałem znacznika zatrzymania {} ({}): {}",
     "can't write the stop marker {0}: Jarvo may start again by itself"),
    # --- aktualizacja
    ("wersja {} (ref {})", "version {0} (ref {1})"),
    ("co najmniej {} nowych zmian{}", "at least {0} new changes"),
    ("1 nowa zmiana w prywatnej nakładce", "1 new change in the private overlay"),
    ("{} nowe zmiany w prywatnej nakładce", "{0} new changes in the private overlay"),
    ("{} nowych zmian w prywatnej nakładce", "{0} new changes in the private overlay"),
    ("1 nowa zmiana", "1 new change"), ("{} nowe zmiany", "{0} new changes"), ("{} nowych zmian", "{0} new changes"),
    ("inna wersja", "a different version"),
    ("{}: {} = {}, to ta sama wersja", "{0}: {1} = {2}, the same version"),
    ("{}: {} = {}, zainstalowana wersja jest nowsza", "{0}: {1} = {2}, the installed version is newer"),
    ("{}: {} = {}, kod bez zmian; {}", "{0}: {1} = {2}, same code; {3}"),
    ("Jarvo jest aktualne ({}, ref {}): nic do zrobienia.", "Jarvo is up to date ({0}, ref {1}): nothing to do."),
    ("Jarvo ma wersję {}, nowszą niż stabilna ({}): nic do zrobienia.",
     "Jarvo {0} is newer than the stable version ({1}): nothing to do."),
    ("Jest nowa wersja {} ({}). Aktualizacja: jarvo update", "New version {0} ({1}). To install it: jarvo update"),
    ("Jest zmiana do instalacji: {}. Aktualizacja: jarvo update", "There is something to install: {0}. Run: jarvo update"),
    ("Na tablicy pracuje agent ({} kart): {}",
     "Agents are working ({0} tasks) and the restart would interrupt them. Update when they finish: jarvo update "
     "--po-kartach; jarvo update --mimo-kart can interrupt the listed tasks but still waits for gateway replies."),
    ("Czekam na koniec {} kart {}", "Waiting for {0} tasks to finish"),
    ("W trakcie pobierania ruszyło {} kart: czekam na ich koniec", "{0} tasks started during the download: waiting for them"),
    ("w toku: {}", "in progress: {0}"), ("opcje instalacji: {}", "installation options: {0}"), ("domyślne", "default"),
    ("[Kod wersji {}]", "[Code of version {0}]"), ("[Instalator wersji {}]", "[Installer of version {0}]"),
    ("[Diagnoza nowej wersji]", "[Checking the new version]"),
    ("[Sprzątanie starych wersji]", "[Removing old versions]"), ("[Powrót do wersji {}]", "[Going back to version {0}]"),
    ("pobieram kod {} ({})", "downloading the code {0}"), ("kod {}: już jest ({})", "code {0}: already there"),
    ("doctor {}: {} błędów{}", "doctor: {1} errors"), ("doctor: {} błędów, {} uwag", "doctor: {0} errors, {1} warnings"),
    ("czekam, aż usługi nowej wersji wstaną ({})…", "waiting for the new version's services ({0})…"),
    ("uwaga: nowe sprawdzenia z błędem: {} (zobacz jarvo doctor)", "warning: new checks fail: {0} (see jarvo doctor)"),
    ("Gotowe: Jarvo {} (było {}).", "Done: Jarvo {0} (was {1})."),
    ("Gotowe: Jarvo {} z nową prywatną nakładką.", "Done: Jarvo {0} with the new private overlay."),
    ("sprzątanie: usunięte {}, zwolnione {} MB", "clean-up: {0} removed, {1} MB freed"),
    ("usunięty {} ({} MB)", "removed {0} ({1} MB)"), ("usunięty {}", "removed {0}"),
    ("Aktualizację przerwano. Działa wersja {}. Ponów: jarvo update",
     "The update was interrupted. Version {0} is running. Try again: jarvo update"),
    ("aktualizację przerwano (Ctrl+C). Przerwano po instalacji wersji {}. Sprawdź ją poleceniem jarvo doctor.",
     "Update interrupted (Ctrl+C) after installing version {0}. Run jarvo doctor to check it."),
    ("Przerwano po instalacji wersji {}. Sprawdź ją poleceniem jarvo doctor.",
     "Interrupted after installing version {0}. Run jarvo doctor to check it."),
    ("Przerwano po instalacji. Działa nowa wersja {}, {}",
     "Interrupted after the installation. The new version {0} is running, not checked yet: run jarvo doctor."),
    ("Aktualizacja już trwa {}", "An update is already running: wait for it to finish (jarvo logs aktualizacja)."),
    ("Aktualizacja się nie udała: {}. Działa dalej wersja {} (nic się nie przełączyło).",
     "The update failed: {0}. Version {1} keeps running (nothing was switched)."),
    ("Aktualizacja się nie udała ({}), więc wróciła poprzednia wersja {} ({}).",
     "The update failed ({0}), so the previous version {1} is back."),
    ("Aktualizacja się nie udała ({}), a instalator poprzedniej wersji też (kod {}). {}",
     "The update failed ({0}), and so did the installer of the previous version (code {1}). The files of the previous "
     "version are back: check `jarvo doctor` and run the installation command again."),
    ("Aktualizacja się nie udała: {}.", "The update failed: {0}."),
    ("kod nowej wersji: {}", "the code of the new version: {0}"),
    ("instalator nowej wersji zakończył się kodem {} (opis wyżej, pełny w {})",
     "the installer of the new version failed (code {0}, full log: {1})"),
    ("BŁĄD: instalator nie skończył w {}", "ERROR: the installer didn't finish within {0}"),
    ("po aktualizacji nie przechodzi: {}", "after the update these checks fail: {0}"),
    ("API bramy", "gateway API"),
    ("Aktualizacja zakończona. Sprzątanie dokończy następna aktualizacja.",
     "Update complete. The next update will finish the cleanup."),
    ("jarvo doctor nowej wersji nie działa", "jarvo doctor of the new version doesn't work"),
    ("Po sprawdzeniu ruszyła nowa praca. Ponów aktualizację po jej zakończeniu.",
     "New work started after the check. Run the update again once it's done."),
    ("Nadzorca działa, ale nie odpowiada. Ponów wdrożenie agentów.",
     "The supervisor is running but not responding. Retry the agent deployment."),
    ("Nie można porównać wersji. {}", "Cannot compare versions. {0}"),
    ("Porównanie niedostępne (HTTP {}).", "Comparison unavailable (HTTP {0})."),
    ("{}: GitHub odmówił, bo skończył się limit zapytań {}",
     "GitHub's hourly request limit is used up. Try again in an hour."),
    ("{}: GitHub odrzucił klucz {}",
     "GitHub rejected the key (JARVO_TOKEN or the system key store): it expired or can't read the repo."),
    ("{}: GitHub nie zna tej wersji (HTTP 404). {}",
     "GitHub doesn't know this version (HTTP 404). Wrong ref, or a private copy of the repo without a key: set "
     "JARVO_TOKEN."),
    ("{}: połączenie z GitHubem urwało się w trakcie ({}). {}", "The connection to GitHub broke off. Try again."),
    ("{}: brak połączenia z GitHubem ({}). {}", "Can't reach GitHub. Check your connection and try again."),
    ("nieprzewidziany błąd ({}; pełny opis w {})", "unexpected error (full description: {1})"),
    # --- agenci właściciela
    ("wdrożenie zostało przerwane", "the deployment was interrupted"),
    ("czeka na kolejny przebieg wdrożenia", "waiting for the next deployment run"),
    ("czeka na koniec pracy agentów", "waiting for the agents to finish their work"),
    ("trwa aktualizacja", "an update is in progress"),
    ("Agenci nadal pracują. Ponów wdrożenie po zakończeniu pracy.",
     "Agents are still working. Deploy again when they finish."),
    ("Nie można sprawdzić pracy agentów: brak gateway_state.json.", "Cannot check agent activity: gateway_state.json is missing."),
    ("Nie można potwierdzić wersji stabilnej (HTTP {}). Nie zmieniono kanału.",
     "Cannot verify the stable release (HTTP {0}). The update channel has not changed."),
    ("Nieznana wersja instalacji.", "The installed version is unknown."),
    ("Nie potwierdzono kolejności wersji.", "Could not verify release order."),
    ("{}: brak programu po rozpakowaniu", "{0}: the program is missing after extraction"),
    ("Nie można sprawdzić pracy agentów: {}", "Can't check what the agents are doing: {0}"),
    ("Nie czytam listy agentów {} ({}). {}", "Cannot read the agent list {0} ({1}). Fix the file."),
    ("Instalacja pominęła: {}", "The installation skipped: {0}"),
    ("jarvo agent wdroz nie wystartował ({})", "the deployment did not start ({0})"),
    # --- odinstalowanie
    ("Odinstalować Jarvo z {}? Usunę {}. [t/N] ",
     "Uninstall Jarvo from {0}? This removes the program, tools, logs, cache, autostart and the jarvo command. [y/N] "),
    ("Usunąć też dane z {} ({})? Tego nie da się cofnąć. [t/N] ",
     "Also delete the data in {0} (profiles, conversations, knowledge base, keys, models)? This can't be undone. [y/N] "),
    ("Usunąć mimo to pliki Jarva? {}[t/N] ",
     "Delete Jarvo's files anyway? You would have to undo those changes by hand. [y/N] "),
    ("Dane zostają.", "The data stays."), ("Anulowano: niczego nie zmieniłem.", "Cancelled: nothing was changed."),
    ("Jarvo: odinstalowanie z {} razem z danymi", "Uninstalling Jarvo from {0} together with the data"),
    ("Jarvo: odinstalowanie z {} (dane zostają)", "Uninstalling Jarvo from {0} (the data stays)"),
    ("Odinstalowanie przerwano. Uruchom jarvo uninstall jeszcze raz, żeby dokończyć.",
     "The uninstallation was interrupted. Run jarvo uninstall again to finish it."),
    ("Odinstalowanie przerwano podczas usuwania programu. Sprawdź pozostałe pliki w {}.",
     "Uninstallation was interrupted while removing the program. Check the remaining files in {=0}."),
    ("[Zatrzymanie serwisu]", "[Stopping the service]"), ("[Procesy Jarva]", "[Jarvo's processes]"),
    ("[Dziennik zmian hosta]", "[Changes on this computer]"), ("[Wpis w „Aplikacje”]", "[Entry in Apps]"),
    ("[Klucz GitHuba]", "[GitHub key]"), ("[Pliki]", "[Files]"),
    ("zatrzymuję serwis (brama kończy trwające tury)…", "stopping the service (the gateway finishes its answers first)…"),
    ("serwis zatrzymany", "service stopped"), ("serwis nie działa ({})", "the service isn't running"),
    ("Jarvo odinstalowane z {}.", "Jarvo is uninstalled from {0}."),
    ("Zostaje celowo:", "Kept on purpose:"), ("Ślady do usunięcia ręcznie:", "Left to remove by hand:"),
    ("Śladów Jarva na komputerze nie ma (poza tym, co zostaje celowo).", "No other traces of Jarvo remain."),
    ("Śladów Jarva na komputerze nie ma{}", "Nothing of Jarvo is left on this computer."),
    ("Przerwano: pliki Jarva zostają, {}", "Stopped: Jarvo's files stay, you can run jarvo uninstall again."),
    ("bez terminala nie mogę zapytać o zgodę: {}",
     "can't ask for your consent without a terminal: add --yes (with --all it also deletes the data)"),
    ("Jarvo nie jest zainstalowane w {} (brak {}). Sprawdzam tylko ślady.",
     "Jarvo is not installed in {=0}. Checking for leftover files only."),
    ("Zachowano program i dziennik zmian w {}. Sprawdź usunięte pliki wymienione powyżej.",
     "The program and change log were kept in {=0}. Review the files already removed above."),
    ("- {}: bez --all dane zostają {}", "- {=0}: data kept because --all was not specified."),
    ("- {}: usunie go proces sprzątający {}", "- {=0}: scheduled for removal when this command exits."),
    ("- w {}: {}: nie należą do Jarva, więc ich nie ruszam", "- in {=0}: {=1}: files not owned by Jarvo."),
    ("- PATH użytkownika: {}: tego samego wpisu używa stara instalacja z WSL", "- User PATH: {=0}: used by the WSL installation."),
    ("- wpis „Aplikacje” {}: nie wskazuje tej instalacji {}", "- Apps entry {=0}: belongs to another installation."),
    ("- klucz GitHuba {} w magazynie systemu: bez --all dane i klucz zostają; ręcznie: {}",
     "- GitHub key {=0} kept in the system key store because --all was not specified."),
    ("- klucz GitHuba {} w magazynie systemu: korzysta z niego też {}; ręcznie: {}",
     "- GitHub key {=0} kept in the system key store: also used by {=1}."),
    ("- {}: stara instalacja z Dockerem lub WSL nie jest usuwana automatycznie",
     "- {0}: old Docker or WSL installations are not removed automatically."),
    ("- {}: {}. Sprawdź zawartość przed ręcznym usunięciem albo ponów jarvo uninstall po ponownej instalacji.",
     "- {=1}: check the contents before removing this folder, or reinstall and run jarvo uninstall again."),
    ("- {}. Usuń plik polecenia po sprawdzeniu jego zawartości.", "- {=0}: check this launcher before removing it."),
    ("- blok jarvo w {}. Usuń z {} wiersze od {}", "- Remove the block from # >>> jarvo >>> to # <<< jarvo <<< in {=0}."),
    ("- PATH użytkownika: {}. Usuń wpis: {}", "- Remove {=0} from your user Path in Environment Variables."),
    ("- wpis „Aplikacje” {}. Usuń go w Ustawienia > Aplikacje albo regedit.", "- Remove {=0} in Settings > Apps or regedit."),
    ("- klucz GitHuba {} w magazynie systemu. Usuń go: {}.", "- Remove GitHub key {=0} from your system key store."),
    ("- {}. Wyłącz: jarvo autostart off {}", "- {=0}: run jarvo autostart off before uninstalling or disable autostart manually."),
    ("- {}. Zamknij ten program (korzysta z katalogu Jarva).", "- {=0}: close this program, it is using Jarvo's folder."),
    ("- {}. Cofnij tę zmianę ręcznie (opis wyżej).", "- Undo this change manually: {=0}."),
    ("- proces sprzątający nie wystartował ({}). Usuń ręcznie po zakończeniu tego polecenia: {}",
     "- Cleanup could not start ({=0}). Check these paths after this command exits: {=1}"),
    ("- {}. Zobacz opis i usuń ręcznie.", "- Check this item and remove it manually: {=0}."),
    # --- ogólne, na końcu
    ("Uwaga: {}", "Note: {0}"), ("uwaga: {}", "note: {0}"), ("BŁĄD: {}", "ERROR: {0}"),
    ("{} {}: już jest ({})", "{0} {1}: already there ({2})"), ("{} {}: zainstalowany ({})", "{0} {1}: installed ({2})"),
)

_SLOWA = frozenset(("nie", "brak", "jest", "albo", "kod", "dla", "uruchom", "potrzebny", "zostaje", "zostaje:", "pomijam",
                    "bez", "przez", "pliki", "nowa", "nowy", "zapis"))
_KROK = re.compile(r"(\[[#-]+\] +\d+/\d+  )(.*)", re.S)


# ---------------------------------------------------------------- język komputera

def _z_locale(tekst: str) -> str:
    return "pl" if re.match(r"pl(?:[-_.@]|$)", tekst, re.I) else "en"


@functools.lru_cache(maxsize=1)
def _systemu() -> str:
    if os.name == "nt":
        import ctypes
        try:
            return "pl" if ctypes.windll.kernel32.GetUserDefaultUILanguage() & 0x3FF == 0x15 else "en"
        except (AttributeError, OSError):
            return "en"
    if sys.platform == "darwin":
        try:
            w = subprocess.run(["/usr/bin/defaults", "read", "-g", "AppleLanguages"], stdin=subprocess.DEVNULL,
                               capture_output=True, text=True, timeout=5).stdout
        except (OSError, subprocess.SubprocessError):
            w = ""
        m = re.search(r"[A-Za-z][A-Za-z-]*", w)
        return _z_locale(m.group(0) if m else "")
    return _z_locale(next((os.environ[n] for n in ("LC_ALL", "LC_MESSAGES", "LANG") if os.environ.get(n)), ""))


def jezyk() -> str:
    """„pl” albo „en”: JARVO_JEZYK albo język systemu."""
    wybrany = os.environ.get(ZMIENNA, "").strip().lower()
    return wybrany if wybrany in ("pl", "en") else _systemu()


# ---------------------------------------------------------------- tłumaczenie

@functools.lru_cache(maxsize=1)
def _wzory() -> tuple[tuple[re.Pattern, str], ...]:
    wynik = []
    for pl, en in TEKSTY:
        ogon = pl.endswith(":\n{}")
        czesci = (pl[:-3] if ogon else pl).split("{}")
        wzor = "(.*?)".join(re.escape(c) for c in czesci) + (r"(?:\n(.*))?" if ogon else "")
        wynik.append((re.compile(wzor, re.S), en))
    return tuple(wynik)


# ścieżka od początku tekstu, także ze spacjami i polskimi literami; dwukropek albo słowo ze _ZDANIA mówi, że to
# zdanie zaczynające się od ścieżki
_SCIEZKA = re.compile(r"(?:[A-Za-z]:[\\/]|\\\\|~?/)[^:\n]*")
_ZDANIA = frozenset(("nie", "brak", "jest", "są", "ma", "albo", "uruchom", "potrzebny", "zostaje", "pomijam", "należy"))


def _sciezka(tekst: str) -> bool:
    return bool(_SCIEZKA.fullmatch(tekst)) and not _ZDANIA & set(tekst.lower().split())


def po_polsku(tekst: str) -> bool:
    """Czy to zdanie Jarva, a nie wyjście programu, nazwa albo ścieżka."""
    for slowo in tekst.split():
        if "/" in slowo or "\\" in slowo:
            continue
        if slowo.strip(".,:;()[]„”\"'`…").lower() in _SLOWA or re.search("[ąćęłńóśźżĄĆĘŁŃÓŚŹŻ]", slowo):
            return True
    return False


def przetlumacz(tekst: str) -> str | None:
    """Tekst Jarva po angielsku; to, co nie jest po polsku, bez zmian; None = polski, którego tabela nie zna."""
    for wzor, en in _wzory():
        m = wzor.fullmatch(tekst)
        if m is None:
            continue

        def czesc(x: re.Match) -> str:
            tresc = m.group(int(x[2]) + 1) or ""
            if x[1] == ",":  # {,0}: lista zmian, nawet gdy pierwsza ścieżka wygląda jak cała wstawka
                return ", ".join(c if _SCIEZKA.fullmatch(c) else przetlumacz(c) or W_DZIENNIKU
                                 for c in tresc.split(", "))
            wynik = tresc if x[1] or not tresc else przetlumacz(tresc)
            return W_DZIENNIKU if wynik is None else wynik
        return re.sub(r"\{([=,]?)(\d)\}", czesc, en).rstrip("\n")
    if _sciezka(tekst):
        return tekst
    if ", " in tekst:                         # wyliczenie („katalogi, uv, flota”): każda część osobno
        czesci = [przetlumacz(c) for c in tekst.split(", ")]
        if None not in czesci:
            return ", ".join(czesci)
    return None if po_polsku(tekst) else tekst


def opis(tekst: str, dziennik: str = "") -> str:
    """Powód błędu dla angielskiego panelu: tłumaczenie albo odesłanie do dziennika (`jarvo logs <dziennik>`)."""
    if not tekst:
        return ""
    return przetlumacz(tekst) or (f"details: `jarvo logs {dziennik}`" if dziennik else W_DZIENNIKU)


def na_ekran(tekst: str) -> str | None:
    """Wiersz dziennika do pokazania w terminalu po angielsku; None = polski szczegół tylko dla dziennika."""
    wciecie = tekst[:len(tekst) - len(tekst.lstrip(" "))]
    tresc = tekst[len(wciecie):]
    if m := _KROK.fullmatch(tresc):
        return wciecie + m[1] + (przetlumacz(m[2]) or m[2])
    wynik = przetlumacz(tresc)
    if wynik is not None:
        return wciecie + wynik
    return None if wciecie else W_DZIENNIKU[0].upper() + W_DZIENNIKU[1:] + "."


def wiersz(tekst: str, strumien) -> str | None:
    """To, co ma iść na `strumien`: tłumaczymy tylko dla człowieka przy terminalu. Potok zostaje po polsku także przy
    JARVO_JEZYK=en: `jarvo update` czyta z niego instalator i pisze go do dziennika."""
    try:
        terminal = bool(strumien.isatty())
    except (AttributeError, ValueError):
        terminal = False
    if terminal and jezyk() == "en":
        return na_ekran(tekst)
    return tekst
