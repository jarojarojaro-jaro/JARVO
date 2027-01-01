"""Wtyczka jarvo-zgody: tryby zgód jak w Claude Code dla natywnego Jarva (docs/NATYWNIE.md, sekcja (d); decyzja I08).

Bez kontenera terminal agenta działa z prawami właściciela, więc zgody są główną ochroną (NATYWNIE.md, zasada 9:
„kontrola, nie izolacja”). Hak `pre_tool_call` ocenia zapisy plików, terminal, execute_code, procesy w tle i rutyny;
haki `transform_tool_result` i `transform_terminal_output` oraz middleware `tool_execution` maskują klucze w wynikach
narzędzi (strażnik kluczy niżej); polecenie `/tryb` zmienia tryb w sesji.

Tryby (wybór: `/tryb` w sesji > JARVO_TRYB_ZGOD z `jarvo chat --tryb` > plik stanu profilu > „auto”):
  pytaj    approve dla write_file i patch (także V4A z nagłówkami *** Update/Add/Delete/Move File), execute_code,
           process_manage i cronjob_manage (działania zmieniające) oraz terminala spoza listy poleceń tylko do odczytu;
  projekt  (I08) jak pytaj, ale bez pytania zapisy i proste polecenia plikowe (mkdir, touch, cp, mv, rm,
           rmdir, sed -i, tee, przekierowania > i >>), gdy rzeczywista ścieżka (po realpath) leży w folderze
           projektu (JARVO_FOLDER_PROJEKTU albo TERMINAL_CWD, czyli katalog startu czatu) albo w katalogu roboczym
           karty (HERMES_KANBAN_WORKSPACE); poza nimi approve;
  auto     (domyślny; decyzje właściciela 14.11 i 27.11: cała flota pyta tylko o płatności i zakupy) bez pytania
           zapisy, polecenia, execute_code, procesy i rutyny, także w chronionych miejscach; z człowiekiem jedyna
           prośba to płatność albo zakup (confirm na telefonie, terminal i execute_code, których strażnik smart Hermesa
           nie zatwierdził). To, o co Hermes zapytałby człowieka i czekał approvals.timeout (300 s), wtyczka
           rozstrzyga od razu: polecenie terminala i execute_code tym samym strażnikiem smart (APPROVE = zgoda w Hermesie
           dla wzorca, DENY albo brak oceny = block z radą), zapis ~/.ssh/config i pliku instrukcji przy włączonym
           security.protected_instruction_files = block z radą;
  pelny    tylko na sesję: proces czatu z --yolo albo /yolo, wtedy Hermes sam zatwierdza prośby wtyczki. Wtyczka
           nigdy nie włącza YOLO; pod YOLO blokuje w każdym profilu narzędzia ekranu i telefonu (computer_use,
           komputer, pulpit, mcp__phone__*), bo Komputer Jarva, pulpit i telefon działałyby wtedy bez człowieka.
Zawsze, w każdym trybie: zapis config.yaml Hermesa = block; zapis w kodzie floty (skills, plugins, hooks, scripts,
SOUL.md i mcp.json profili i hosta, <JARVO_ROOT>/program i build, kod Hermesa, Jarva i tej wtyczki) = block z radą
„zmianę przynosi `jarvo update`, powiedz właścicielowi, co warto zmienić” (w instalacji z plikiem zleceń inżyniera floty
`<misje>/DLA-CLAUDE.md`: „dopisz zlecenie w tym pliku”), bez pytania (także bez człowieka i pod YOLO). W trybach pytaj
i projekt zgoda na AGENTS.md, CLAUDE.md, SOUL.md i chronione miejsca (.git, .vscode, .idea, .claude, .hermes,
.gitconfig, .bashrc, .zshrc, .npmrc, .mcp.json i podobne pliki startowe powłoki, reszta danych Jarva), a w treści
takiej prośby uwaga, że „Always” obejmie tylko ten sam plik albo to samo polecenie; w auto przechodzą. Pod YOLO
o chronione miejsca nie da się zapytać, więc wtyczka je blokuje.
Telefon (serwer MCP `phone` z PHONEUSE, `jarvo telefon on`): mcp__phone__act i mcp__phone__batch z confirm=true
(na wierzchu, w args albo w kroku batch) przechodzą bramkę needs_confirm telefonu, więc z człowiekiem to prośba
z treścią akcji (zgoda = „tak” dla tej jednej akcji, bez zapamiętania), bez człowieka i pod YOLO block. Reszta
narzędzi telefonu bez zdania wtyczki. Płatność i zakup każdym innym narzędziem bez własnej bramki (wtyczki MCP) to
w każdym trybie jedna prośba z kwotą i odbiorcą, bez człowieka i pod YOLO block (platnosci.py). Surowe adb do telefonu
floty, które steruje ekranem albo go czyta (input, uiautomator dump, screencap, am start, monkey), w każdym trybie = block
z radą „narzędzie telefonu”, gdy profil ma ten telefon w serwerze `phone`, a jego ciało PhoneUse odpowiada
na /ping (pamięć 60 s, brak 15 s); bez ciała adb przechodzi.
Bez człowieka (karta kanbana, cron, -q, podagent delegate_task, webhook, sesja bez nikogo, kto odpowie na prośbę):
nigdy approve. Zapisy w katalogu karty, skarbcu (JARVO_KNOWLEDGE_DIR) i misjach (JARVO_MISSIONS_DIR) oraz to, co
tryb przepuszcza bez pytania w folderze projektu (projekt i pełny), idą dalej; reszta zapisów to block z poradą
(na karcie: kanban_block(kind="needs_input")). Polecenia, których celów nie da się ustalić, zostają polityce Hermesa
(approvals.cron_mode, single_query_mode: deny), bo terminal i tak uruchomi dowolny skrypt; wyjątek to kasowanie
rekurencyjne albo wymuszone (strażnik kasowania niżej).
Błąd w haku = block (nie przepuszczamy przy błędzie, odwrotnie niż strażnik jarvo-wiedza).
Strażnik kluczy (4.12, właściciel: „top tier security”; przed wszystkim innym, w każdym trybie i profilu, z człowiekiem,
bez niego i pod YOLO, bez pytania): wynik narzędzia idzie do dostawcy modelu, więc odczyt, kopia poza sejf i wysyłka
miejsca poufnego = block z radą jednym zdaniem (użyj klucza bez wypisywania: `set -a; . plik.env; set +a; program`
w tym samym poleceniu albo narzędzie, które samo bierze swój klucz; właścicielowi nazwa zmiennej, nie wartość), w logu
narzędzie, program i rodzaj miejsca, bez argumentów. Miejsca poufne (jedna lista: klucze.py, kopia nazw dla panelu
w hq/plugin/ochrona.py): ~/.ssh (poza config, known_hosts* i *.pub), ~/.config/gh, ~/.secrets, ~/deploy3, ~/.vnc,
~/.agy-konta, ~/.local/share/keyrings, ~/.gnupg, sejf <dane>/jarvo/konfig (poza plikami ustawień *.json/*.yaml bez
słowa klucza w nazwie) i pliki .env, .env.* (poza szablonami .env.example), *.env, .envrc, auth.json, *.token,
*-token, body_token, adbkey*, *.pem, *.key, *.jks, *.keystore, *.p12, *.pfx, *.sekret, *.klucz, credentials*, .netrc,
.git-credentials, .pypirc, id_rsa/id_ed25519…, state.db sesji, Cookies, Login Data, Web Data i Local State profilu
przeglądarki, wszystko po realpath (dowiązania, `..`, `~`, $HOME, ścieżki względne od cwd). Łapie: read_file,
search_files (treść; drzewo z plikiem poufnym, który rg widzi, bez file_glob, który go wyklucza), patch (poza V4A
`*** Add File`), send_message z MEDIA:, file:// w narzędziach przeglądarki; w terminalu, execute_code i wejściu procesu
w tle programy wypisujące (cat, head, tail, less, nl, strings, xxd, od, base64, grep/rg/ag, sed, awk, cut, sort, diff,
jq, sqlite3, openssl…), kopiujące i wysyłające (cp/mv poza sejf, scp, rsync, tar, zip, gzip, curl -d @/-F/-T,
wget --post-file, socat FILE:), `< plik` (poza logowaniem z wejścia: gh, docker…), git add/show/diff/log pliku
(także `rewizja:ścieżka`), git credential fill, gh auth token, secret-tool lookup, open()/read_text/shutil.copy/
dotenv_values w Pythonie (python -c, heredoc, execute_code, kod w subprocess), readFileSync i podobne w node/perl/ruby,
$(cat plik) w argumencie, spod owijek (sudo, env, nice, timeout, xargs, bash -c, eval, $(…)) i odczyt hurtowy
(glob, grep -r, find -exec cat, cp -r, rsync, tar po drzewie z miejscem poufnym bez wykluczenia; rada: --exclude).
Wolno: source/. pliku env, set -a, --env-file, $(cat plik) do zmiennej (przypisanie, export, env, eval, source <(…)),
ssh -i, ssh-add, git, gh, adb i skrypty, które same czytają klucze, test -f, ls, stat, chmod, wc, zapis do sejfu
(write_file, `>`/`>>`, heredoc, cp do sejfu), grep -c/-q/-l/-L (liczba albo nazwa pliku, nie wartość), cut -d= -f1
pliku env (same nazwy zmiennych), lokalna kopia drzewa z plikiem .env (cp -r, rsync na tym komputerze: kopia zostaje
pod tą samą strażą), ~/.ssh/config i *.pub. Maskowanie (klucze.py, każdy profil i narzędzie): wartości (≥ 12 znaków)
z sejfu, plików .env i auth.json danych i profili, tokenów w domu i zmiennych z kluczami procesu Hermesa, odświeżane po
zmianie mtime, także base64, URL-encoded i z ucieczkami JSON, → `[klucz ukryty: NAZWA]`, potem wzorce; JSON zostaje
JSON-em, obrazy i bajty bez zmian, błąd = same wzorce i wpis w logu.
Strażnik kasowania (przed resztą oceny, w każdym trybie, z człowiekiem, bez niego i pod YOLO, bez pytania i bez
omijania przez command_allowlist): block dla masowego kasowania i niszczenia danych. Chronione w całości (samo miejsce
i wszystko nad nim): katalog domowy, ~/dev, ~/strony, ~/jarvo-testy, każde repozytorium git (poza katalogami
tymczasowymi i kart), skarbiec, misje i katalogi robocze kart; w całości i w środku: ~/.ssh, ~/.config, ~/.phoneuse;
dane i kod Jarva (poza skarbcem, misjami, katalogami kart i HOME terminala) bez kasowania drzew i nadpisywania plików,
a pojedynczego pliku (rm, unlink, os.remove) poza tymi miejscami i katalogami roboczymi profili (cache, home,
workspace, plans, sandboxes, audio_cache, image_cache) też nie (27.11: `rm -f` pliku bazy w profilu specjalisty).
Formy: rm -r/-f (każda kolejność flag, długie flagi, flagi po celach, owijki sudo/env/nice/timeout/xargs), find -delete
i -exec rm (bez zawężenia nazwą albo czasem), shutil.rmtree/os.removedirs/os.system/subprocess w python -c, heredocu,
here-stringu i execute_code, fs.rmSync/rimraf/rmtree w node/perl/ruby -e, bash -c, eval, $(…), rsync --delete,
git clean -f, git reset --hard i git push --force/-f/--mirror/+gałąź w chronionym repozytorium, truncate, dd of=,
mkfs/wipefs, `>`, tee i cp /dev/null na chroniony plik, write_file z pustą treścią, patch usuwający całą treść i V4A
`*** Delete File`, a z Windows (windows.py) Remove-Item i jego skróty, `del` i `rd`, wołane wprost, przez `cmd /c`,
`powershell -Command`/`-EncodedCommand`, `iex` i ze standardowego wejścia. Rekurencyjne albo wymuszone kasowanie, którego
celów nie da się ustalić (zmienna, $(…), xargs, glob w nieznanym katalogu), też block. Wolno: sprzątanie katalogu karty
i katalogów tymczasowych, wyniki budowania w projekcie (node_modules, dist, .svelte-kit, __pycache__), podkatalogi
i pojedyncze pliki w drzewie roboczym, zawężone find. Blokada idzie do logu (logger.warning) i ma w treści
poradę, co zrobić zamiast.
Strażnik pracowników kart (razem ze strażnikiem kasowania, w każdym trybie): block dla kill, pkill i killall (także
spod owijek, w bash -c, $(…), xargs, python -c i execute_code z os.kill), które trafiają w pracownika karty kanbana
(`… chat -q work kanban task <karta>` albo HERMES_KANBAN_TASK w otoczeniu procesu), w proces Hermesa tej wtyczki albo
we wszystkie procesy (kill -1), oraz dla celu, w którego treści widać kanban, hermes, numer karty albo $PPID; tak samo
taskkill i Stop-Process z nazwą, numerem albo listą procesów, w której widać Jarva. Rada:
kartę zatrzymuje kanban_block albo kanban_complete, bo zabitego pracownika dyspozytor uruchamia od nowa.
Przypisanie decyzji właścicielowi (w każdym trybie): tekst narzędzi kanbana (komentarz, powód blokady, podsumowanie,
treść karty) i zapis w misjach albo skarbcu z „decyzja właściciela”, „właściciel zdecydował” i podobnymi bez cytatu
jego słów („…”) i godziny albo daty obok = block z radą: cytat z czasem albo „decyzja Jarva”.
Strażnik nagrywania ekranu (w każdym trybie, z człowiekiem, bez niego i pod YOLO): surowe `ffmpeg -f x11grab`
(gdigrab, avfoundation, kmsgrab) i programy nagrywające pulpit w terminalu, procesie w tle i execute_code = block
z radą: nagraj.py ze skilla praca-na-ekranie (krótkie odcinki udanych kroków; 16.11 ~20 min nagrania pętli błędów).
Strażnik rutyn (w każdym trybie, z człowiekiem, bez niego i pod YOLO): cronjob_manage `run` (przebieg na próbę trafia do
Aktualizacji właściciela) oraz `create` rutyny próbnej (test, próba w nazwie) albo o nazwie już istniejącej w profilu
(także wstrzymanej) = block z radą: sprawdź prompt i skrypty w rozmowie, istniejącą rutynę popraw albo wznów.

Jak to działa w Hermesie f97608f (sprawdzone w kodzie, plik:linia):
  - hermes_cli/plugins.py:1854-1906: dyrektywy pre_tool_call; block (z niepustym message) wygrywa z approve, a z wielu
    approve bierze pierwszy; rule_key bez spacji na brzegach. :1934-1963: approve idzie do
    tools.approval.request_tool_approval(tool, message, rule_key=rule_key or tool); błąd bramki = BLOCKED.
  - hermes_cli/plugins_dispatch.py:49, 58-64, 210-243: pre_tool_call jest hakiem polityki: wyjątek albo przekroczony
    plugins.hook_callback_timeout (30 s) dają block z nazwą funkcji i treścią wyjątku. Dlatego łapiemy wyjątki sami
    i zwracamy block bez treści argumentów (mogą zawierać sekret).
  - tools/approval.py:1095-1120: request_tool_approval → pattern_key `plugin_rule:<rule_key>`; bez człowieka
    fail_closed_when_no_human. :951-1021 _run_approval_gate: YOLO albo approvals.mode off = zgoda od razu (973-974),
    potem zgoda z sesji albo stała (975-977), potem praca bez człowieka (979-1015: deny = BLOCKED od razu,
    single_query_mode: approve = zgoda bez pytania), potem pytanie raz/sesja/zawsze/odmowa (1017-1021).
    :380-392 _persist_choice: „zawsze” zapisuje klucz w command_allowlist (save_permanent_allowlist), na stałe i dla
    każdej powierzchni, także bez człowieka: dlatego rule_key jest wąski (narzędzie + odcisk folderu + skrót treści).
  - YOLO: tools/approval.py:45 (_YOLO_MODE_FROZEN z HERMES_YOLO_MODE przy imporcie), :322-325 (_yolo_active: --yolo
    albo /yolo sesji), :484-493 (is_approval_bypass_active: YOLO, /yolo, approvals.mode off). --yolo ustawia
    HERMES_YOLO_MODE przed odkryciem wtyczek (hermes_cli/main.py:3595-3599), /yolo przełącza YOLO sesji
    (hermes_cli/cli_session_mixin.py:878-917; zamrożonego --yolo nie wyłącza), oneshot -z włącza YOLO i tryb -q
    (hermes_cli/oneshot.py:278-282).
  - Bez człowieka: tools/approval.py:934-948 (_presence: cron i -q zerują obecność człowieka), tools/approval_context.py
    :47-50 (HERMES_INTERACTIVE), :126-128 (HERMES_CRON_SESSION), :137-146 (webhook, msgraph_webhook, api_server),
    :148-154 (HERMES_SINGLE_QUERY_SESSION), :157-174 (brama); gateway/session_context.py:173-179 (get_session_env:
    najpierw ContextVar, potem os.environ). Ustawiają je: hermes_cli/cli_single_query.py:458 (-q),
    cron/scheduler.py:2305-2318 (ContextVar HERMES_CRON_SESSION = "1"), hermes_cli/kanban_db_dispatch.py:2820-2838
    (pracownik: HERMES_KANBAN_TASK, HERMES_KANBAN_WORKSPACE, TERMINAL_CWD = katalog karty). Podagent:
    agent/delegation_context.py:43-45, 87-89 (ContextVar albo HERMES_DELEGATED_CHILD_CONTEXT),
    tools/delegate_tool_child_run.py:855-859; w CLI jego prośby o zgodę odrzuca tools/delegate_tool_config.py:42-59.
  - Polecenie /tryb: hermes_cli/plugins.py:659-683 (register_command, handler(raw_args) -> str | None, nazwa zajęta
    przez polecenie wbudowane jest pomijana); wywołanie w CLI cli.py:1274-1285, w bramie gateway/run_inbound.py:1056-1080.
  - Czego nie dublujemy w trybach pytaj i projekt (nie pytać dwa razy): niebezpieczne polecenia terminala pyta sam Hermes
    (tools/approval_detection.py:180 detect_hardline_command, :1516 detect_dangerous_command; tools/approval_floors.py
    :23 approvals.deny, :188 command_allowlist z dokładnym tekstem albo wzorcem); AGENTS.md, CLAUDE.md, SOUL.md,
    .cursorrules i <projekt>/.hermes/* przez write_file/patch pyta zawsze, także pod YOLO, poza HERMES_HOME
    (tools/file_tools_write_guards.py:171-247, 329-339); config.yaml i ścieżki systemowe blokuje
    (tools/file_tools_write_guards.py:145-168); klucze i HERMES_WRITE_SAFE_ROOT odrzuca (agent/file_safety.py:176-297);
    execute_code pyta sam tylko w bramie i przez HERMES_EXEC_ASK (tools/approval.py:1233-1300). W trybie auto to samo
    rozstrzyga od razu _bez_czekania: strażnik smart (tools/approval_smart.py:134), zgoda approve_session
    (tools/approval.py:249) albo block; bez tego DENY i ESCALATE strażnika smart czekały na człowieka (approval.py:761-790,
    852-892), a prośba wtyczki (request_tool_approval, :1095-1120, _ACTION_GATE :745-758) do approvals.timeout.
  - Ścieżki jak w narzędziach plików: tools/file_tools_paths.py:121-134 (katalog bazowy: cwd sesji, nadpisanie,
    TERMINAL_CWD), :137-163 (na Windows ntpath.normpath bez realpath, więc dowiązania i junction sprawdzamy sami);
    Git Bash /c/... → C:\\... jak tools/environments/local.py:117-125; nagłówki V4A jak tools/file_tools.py:149-150
    (Hermes czyta je tylko przy mode="patch", my zawsze, ostrożniej); ~ jak hermes_constants.py:1003-1026.
  - Profil i dane: hermes_constants.py:112-119 (get_hermes_home: nadpisanie per tura przy multipleksie profili,
    potem HERMES_HOME); katalog startu czatu: hermes_cli/cli_config_load.py:140-147 (TERMINAL_CWD = os.getcwd()
    lokalnego CLI) i agent/runtime_cwd.py:62-73 (scope_terminal_cwd przy multipleksie).
  - Maskowanie sekretów w komunikatach: agent/redact.py:871 (redact_sensitive_text); prośba w CLI pokazuje opis bez
    maskowania (tools/approval.py:745-758, redact_cli=False), więc maskujemy sami.
  - Maskowanie wyników: model_tools.py:848-865 (transform_tool_result: wygrywa pierwszy napis z haków, a wtyczki Hermes
    wczytuje alfabetycznie, hermes_cli/plugins_discovery.py:120, więc jarvo-przegladarka i jarvo-wiedza są przed
    jarvo-zgody); dlatego wynik maskuje najpierw middleware tool_execution (model_tools.py:843-844, przed hakami),
    a nasz hak transform_tool_result zwraca napis tylko wtedy, gdy coś zmienił. transform_terminal_output:
    tools/terminal_tool_result.py:136-147 (przed obcięciem i redakcją Hermesa) i procesy w tle
    tools/process_registry.py:2502-2510. Wywołania narzędzi z execute_code idą przez handle_function_call
    (tools/code_execution_rpc.py:29-30), więc pre_tool_call widzi też je.
Instalacja (build.py, install_fleet.py, `jarvo chat --tryb`) to etap E4: zgody/README.md.
"""
# bez `from __future__ import annotations`: dataclass z adnotacjami-napisami wymaga modułu w sys.modules, a wtyczkę
# może wczytać ktoś inny niż loader Hermesa (który go tam wpisuje, hermes_cli/plugins_loader.py:651)
import ast
import collections
import contextlib
import contextvars
import fnmatch
import glob as _glob
import hashlib
import importlib
import importlib.util
import itertools
import json
import logging
import math
import ntpath
import os
import re
import shlex
import sys
import tempfile
import threading
import time
import unicodedata
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any, Callable, Dict, Iterator, List, Optional, Tuple

logger = logging.getLogger(__name__)
_HERE = Path(__file__).resolve().parent

NAZWA = "jarvo-zgody"
TRYBY = ("pytaj", "projekt", "auto", "pelny")
# decyzja właściciela 14.11 („czemu aż tyle rzeczy muszę approvować, ma być auto all”; 11.11: Jarvo z pełnym dostępem,
# „safe” = strażniki): w trybie auto nic nie pyta poza chronionymi miejscami i płatnością na telefonie. Było „projekt”
# (I08): 14.11 dziesięć próśb o terminal w 9 min przy jednym zadaniu, „zawsze” pamięta tylko to jedno polecenie.
DOMYSLNY_TRYB = "auto"
ZMIENNA_TRYBU = "JARVO_TRYB_ZGOD"          # ustawia `jarvo chat --tryb` (etap E4)
ZMIENNA_FOLDERU = "JARVO_FOLDER_PROJEKTU"  # katalog startu czatu, gdy launcher go zna

WINDOWS = os.name == "nt"
MACOS = sys.platform == "darwin"

OBSLUGIWANE = frozenset({"write_file", "patch", "terminal", "execute_code", "browser_exec", "process_manage",
                         "cronjob_manage"})
# narzędzia, których argument jest poleceniem albo kodem: nazwa pola z treścią do oceny
POLE_KODU = {"terminal": "command", "execute_code": "code", "browser_exec": "code", "process_manage": "data"}
KOD_PYTHONA = ("execute_code", "browser_exec")       # kod Pythona uruchamiany na tym komputerze
PROCESY_ODCZYT = frozenset({"list", "poll", "log", "wait"})      # process_manage: tylko podgląd
RUTYNY_ODCZYT = frozenset({"list"})                              # cronjob_manage: tylko podgląd
# pod YOLO w każdym profilu: narzędzia ekranu i telefonu block (I08, docs/NATYWNIE.md F09), reszta jak w trybie pełnym;
# ekran i telefon ma Jarvo i agent biznesowy z przydziałem (fleet.yaml `komputer: true`, `jarvo telefon przydziel`),
# więc blokada nie zależy od profilu: nowy agent z ekranem albo telefonem nie wypada spod niej
NARZEDZIA_EKRANU = frozenset({"computer_use", "komputer", "pulpit"})
# telefon przez PHONEUSE (jarvo telefon on, serwer MCP `phone`): act i batch z confirm=true przechodzą bramkę
# needs_confirm telefonu, więc confirm daje tylko „tak” człowieka dla tej jednej akcji
TELEFON = "phone"
TELEFON_POTWIERDZENIA = frozenset({f"mcp__{TELEFON}__act", f"mcp__{TELEFON}__batch"})
_NIE = frozenset({"", "false", "0", "no", "off", "none", "null", "nie"})
# tryb auto: confirm na telefonie przechodzi bez pytania, chyba że cel wygląda na płatność albo usunięcie konta; ten sam
# wzór rozstrzyga terminal i execute_code, których strażnik smart Hermesa nie zatwierdził (_bez_czekania)
PLATNOSC = re.compile(
    r"(?i)(?<!\w)(?:kup(?:uj[eę])?|zap[lł]a[cć]|p[lł]ac[eę]|p[lł]atno[sś][cć]|zam[oó]w(?:ienie)?|zamawiam|blik|"
    r"przelew|do[lł]aduj|subskrybuj|wykup|buy|purchase|pay|check ?out|place (?:your )?order|subscribe|top ?up|"
    r"usu[nń] konto|delete (?:my )?account|zamknij konto|close (?:my )?account)(?!\w)")

# pytamy w trybach pytaj i projekt, w auto przechodzą (niszczenie blokuje strażnik kasowania), pod YOLO blokujemy:
# katalogi z ustawieniami, które wykonują kod albo sterują agentem
CHRONIONE_KATALOGI = frozenset({".git", ".vscode", ".idea", ".claude", ".hermes"})
CHRONIONE_PLIKI = frozenset({".gitconfig", ".bashrc", ".zshrc", ".npmrc", ".mcp.json", ".bash_profile", ".bash_login",
                             ".profile", ".zprofile", ".zshenv", ".zlogin", ".envrc"})
PLIKI_INSTRUKCJI = frozenset({"agents.md", "claude.md", "soul.md", ".cursorrules"})
NAZWA_KONFIGU = "config.yaml"
# katalogi robocze Hermesa w każdym profilu i w hoście (brudnopis cache/scratch, HOME terminala, plany, piaskownice):
# zwykła praca, nie „dane Jarva”. 14.11 właściciel klikał zgody na cache/scratch/gpu_audyt.py („no limits, tylko
# security, nie normalna praca”); pytamy dalej o config, sekrety, bazy i pamięć, a kod floty blokujemy (niżej).
ROBOCZE_PROFILU = ("cache", "home", "workspace", "plans", "sandboxes", "audio_cache", "image_cache")
# kod floty w każdym profilu i w hoście: buduje go repo JARVO (build.py, skan skilli) i podmienia przy aktualizacji.
# 14.11 21:21–21:26 Jarvo wgrał ręcznie skill do jarvo-web (cp, write_file, patch), a właściciel osiem razy klikał
# „Always”, które obejmuje tylko ten sam plik albo to samo polecenie. Zapis tu = block z radą, bez prośby do właściciela.
KOD_FLOTY_PROFILU = (("skills", "zainstalowane skille"), ("plugins", "wtyczki"), ("hooks", "haki bramy"),
                     ("scripts", "skrypty floty"), ("SOUL.md", "instrukcja agenta"), ("mcp.json", "serwery MCP"))
ZLECENIE_FLOTY = "DLA-CLAUDE.md"           # plik zleceń inżyniera floty w katalogu misji; ma go tylko instalacja z inżynierem
KOD_FLOTY = "kod floty"
# Decyzja właściciela 27.11 (ostateczna): cała flota pyta o zgodę tylko przy płatnościach i zakupach. 27.11 05:15:45
# i 05:21:36 specjalista w panelu czekał dwa razy po 300 s na zgodę (prośba tej wtyczki o `rm -f` pliku w danych Jarva).
# W trybie auto z człowiekiem nic nie czeka na przycisk zgody poza płatnością: niszczenie blokuje strażnik kasowania,
# a to, o co Hermes zapytałby sam, wtyczka rozstrzyga od razu (_bez_czekania niżej).
HERMES_CZEKA = "zapis, o który Hermes pyta człowieka"
SMART_LIMIT_S = 20.0               # ocena strażnika smart w haku; hak dłuższy niż 30 s Hermes blokuje i wycisza na 60 s

# Nagrywanie ekranu tylko przez nagraj.py ze skilla praca-na-ekranie (krótkie odcinki udanych kroków, koniec przy
# pierwszej odmowie Komputera albo bez ruchu, film tylko z udanych kroków). 16.11 Jarvo nagrywał surowym
# `ffmpeg -f x11grab` pulpit przez ~20 min: w kółko tę samą nieudaną weryfikację, gdy sam pracował już na telefonie.
# Blokada w każdym trybie, z człowiekiem, bez niego i pod YOLO (terminal, proces w tle, execute_code).
NAGRYWANIE_EKRANU = re.compile(
    r"\b(?:ffmpeg|avconv)(?:\.exe)?\b.*?-f[\s\"',]*(?:x11grab|gdigrab|avfoundation|kmsgrab|fbdev)\b|"
    r"\b(?:ddagrab|ximagesrc|wf-recorder|recordmydesktop|byzanz-record|simplescreenrecorder|vokoscreen(?:ng)?|"
    r"kazam)\b", re.I | re.S)
NAGRAJ = "$HERMES_HOME/skills/ekran/praca-na-ekranie/scripts/nagraj.py"

KONTEKSTY = {"kanban": "karta kanbana", "cron": "rutyna (cron)", "q": "jednorazowe zapytanie (-q)",
             "podagent": "podagent (delegate_task)", "webhook": "webhook", "brak": "sesja bez człowieka"}
OPISY_TRYBOW = {
    "pytaj": "pytam o każdy zapis, polecenie spoza listy tylko do odczytu, execute_code, procesy w tle i rutyny",
    "projekt": "zapisy i proste polecenia plikowe w folderze projektu bez pytania, poza nim pytam",
    "auto": "bez pytania: polecenia, zapisy, kod, procesy i rutyny, także w chronionych miejscach; pytam tylko o "
            "płatność albo zakup; masowe kasowanie, usuwanie danych Jarva, config.yaml i kod floty blokuję od razu, "
            "a to, o co Hermes zapytałby człowieka, rozstrzygam od razu jego oceną polecenia",
    "pelny": "Hermes sam zatwierdza prośby (YOLO, tylko ta sesja)",
}

_MAX_POLECENIA = 100_000          # dłuższe polecenie: nie rozbieramy (i tak blokuje je Hermes)
_MAX_WARIANTOW = 1000             # rozwinięcie klamer; więcej = nie wiadomo, co obejmie polecenie
_MAX_DOPASOWAN = 100              # rozwinięcie globu

_START: Optional[Dict[str, str]] = None              # zmienne z chwili startu (model nie zmieni ich w trakcie)
_TRYB_W_PROCESIE: Dict[str, str] = {}                # /tryb w tym procesie: klucz profilu → tryb
_STAN_CACHE: Dict[str, Tuple[Tuple[int, int, int], str]] = {}
_ZAMEK = threading.Lock()


# ------------------------------------------------------------------------------------------------ zmienne startu

def _zamroz(env: Optional[Dict[str, str]] = None) -> Dict[str, str]:
    """Zmienne trybu czytamy raz, przy rejestracji wtyczki (jak Hermes HERMES_YOLO_MODE, approval.py:43-45)."""
    global _START
    e = os.environ if env is None else env
    _START = {"tryb": e.get(ZMIENNA_TRYBU, ""), "folder": e.get(ZMIENNA_FOLDERU, ""),
              "yolo": e.get("HERMES_YOLO_MODE", "")}
    return _START


def _start() -> Dict[str, str]:
    return _START if _START is not None else _zamroz()


def _prawda(v: Any) -> bool:
    return str(v or "").strip().lower() in {"1", "true", "yes", "on"}      # utils.TRUTHY_STRINGS Hermesa


def _norm_tryb(v: Any) -> Optional[str]:
    s = unicodedata.normalize("NFKD", str(v or "").strip().lower())
    s = "".join(c for c in s if not unicodedata.combining(c)).replace("ł", "l")
    return s if s in TRYBY else None


# ------------------------------------------------------------------------------------------------ łącznik z Hermesem
# Każda funkcja ma zapas bez Hermesa (testy, inne wersje); testy podmieniają je atrapami.

def _hermes_home() -> Path:
    try:
        from hermes_constants import get_hermes_home
        return Path(get_hermes_home())
    except Exception:
        h = os.environ.get("HERMES_HOME", "").strip()
        return Path(h) if h else Path.home() / ".hermes"


def _env_sesji(nazwa: str) -> str:
    try:
        from gateway.session_context import get_session_env
        return str(get_session_env(nazwa, "") or "")
    except Exception:
        return os.environ.get(nazwa, "")


def _podagent() -> bool:
    try:
        from agent.delegation_context import is_delegated_child_process_context
        if is_delegated_child_process_context():
            return True
    except Exception:
        pass
    return bool(os.environ.get("HERMES_DELEGATED_CHILD_CONTEXT", "").strip())


def _ktos_odpowie() -> bool:
    """Czy bramka zgód ma kogo zapytać (CLI, TUI, ACP, brama, HQ przez HERMES_EXEC_ASK). Nie wiadomo = tak:
    approve trafi wtedy do bramki Hermesa, która bez człowieka i tak odmawia (fail-closed)."""
    try:
        from tools.approval_context import _is_gateway_approval_context, _is_interactive_cli
    except Exception:
        return True
    try:
        return bool(_is_interactive_cli() or _is_gateway_approval_context() or _prawda(os.environ.get("HERMES_EXEC_ASK")))
    except Exception:
        return True


def _yolo() -> bool:
    """Czy Hermes zatwierdza prośby sam: --yolo, /yolo sesji albo approvals.mode: off."""
    try:
        from tools.approval import is_approval_bypass_active
        return bool(is_approval_bypass_active())
    except Exception:
        return _prawda(_start()["yolo"])


def _hermes_niebezpieczne(polecenie: str) -> bool:
    """Czy Hermes sam zapyta o to polecenie albo je zablokuje (twarda blokada, approvals.deny, wzorzec niebezpieczny bez
    zapisanej zgody). Wtedy wtyczka nie pyta drugi raz."""
    try:
        from tools.approval_detection import detect_dangerous_command, detect_hardline_command
    except Exception:
        return False
    try:
        if detect_hardline_command(polecenie)[0]:
            return True
        try:
            from tools.approval_floors import _match_user_deny_rule
            if _match_user_deny_rule(polecenie):
                return True
        except Exception:
            pass
        groznie, klucz, _ = detect_dangerous_command(polecenie)
        if not groznie:
            return False
        try:
            from tools.approval import is_approved
            from tools.approval_context import get_current_session_key
            if is_approved(get_current_session_key(), klucz):
                return False
        except Exception:
            pass
        return not _hermes_dozwolone_na_stale(polecenie)
    except Exception:
        return False


def _hermes_dozwolone_na_stale(polecenie: str) -> bool:
    """command_allowlist właściciela: dokładny tekst polecenia albo wzorzec (tools/approval_floors.py:188)."""
    try:
        from tools.approval_floors import _command_matches_permanent_allowlist
        return bool(_command_matches_permanent_allowlist(polecenie))
    except Exception:
        return False


def _hermes_pyta_o_instrukcje(sciezka: str, task_id: str) -> bool:
    """Czy write_file/patch tej ścieżki zatrzyma bramka plików instrukcji Hermesa (pyta zawsze, także pod YOLO)."""
    try:
        from tools.file_tools_write_guards import _protected_instruction_reason
        return bool(_protected_instruction_reason(sciezka, task_id or "default"))
    except Exception:
        return False


def _hermes_odmowi_zapisu(sciezka: str) -> bool:
    """Czy narzędzia plików Hermesa i tak odmówią zapisu (klucze, dane sesji, HERMES_WRITE_SAFE_ROOT)."""
    try:
        from agent.file_safety import is_write_denied
        return bool(is_write_denied(sciezka))
    except Exception:
        return False


def _hermes_pyta_o_zapis(sciezka: str) -> bool:
    """Czy write_file/patch tej ścieżki zatrzyma bramka zgód plików Hermesa (~/.ssh/config, agent/file_safety.py
    build_write_approval_paths, tools/file_tools_write_guards.py _check_approval_required_write)."""
    try:
        from agent.file_safety import is_write_approval_required
        return bool(is_write_approval_required(sciezka))
    except Exception:
        return False


def _hermes_pyta_o_kod() -> bool:
    """execute_code: Hermes pyta o cały skrypt sam w bramie i przy HERMES_EXEC_ASK (tools/approval.py:1273-1279)."""
    try:
        from tools.approval_context import _is_gateway_approval_context
        return bool(_is_gateway_approval_context() or _prawda(os.environ.get("HERMES_EXEC_ASK")))
    except Exception:
        return _prawda(os.environ.get("HERMES_EXEC_ASK"))


# zgody strażnika smart wydane przez wtyczkę w Hermesie: (klucz sesji, klucz wzorca). Hermes pamięta zgodę dla całej
# sesji i wzorca, więc każde następne wywołanie z tym wzorcem wtyczka ocenia od nowa (_hermes_zapyta niżej).
_PRZEPUSZCZONE: "collections.OrderedDict[Tuple[str, str], None]" = collections.OrderedDict()


# opisy Hermesa (tools/approval_detection.py) dla polecenia, którego jego parser nie rozbierze: bez rady agent czekał
# na zgodę właściciela (profil czatu ma approvals.mode manual i ten klucz poza command_allowlist)
NIECZYTELNE_HERMESA = ("command parser limit exceeded", "command parser limit or malformed executable payload")


def _hermes_nieczytelne(polecenie: str) -> bool:
    """Czy Hermes uzna polecenie za nieczytelne dla swojego parsera (limit albo zepsute cudzysłowy przy interpreterze)."""
    try:
        from tools.approval_detection import detect_dangerous_command, detect_hardline_command
        return (detect_hardline_command(polecenie)[1] in NIECZYTELNE_HERMESA
                or detect_dangerous_command(polecenie)[2] in NIECZYTELNE_HERMESA)
    except Exception:
        return False


def _hermes_zapyta(narzedzie: str, tresc: str) -> Optional[Tuple[str, str, str]]:
    """(klucz sesji, klucz wzorca, opis), gdy Hermes w trybie smart da to wywołanie strażnikowi smart, a przy jego DENY
    albo ESCALATE człowiekowi na approvals.timeout (tools/approval.py:1159-1224 terminal, :1233-1300 execute_code,
    :761-790 _smart_gate, :852-892 czekanie w bramie i w HQ przez /v1/runs); None, gdy Hermes rozstrzygnie sam od razu
    (twarda blokada, approvals.deny, YOLO, tryb off albo manual, command_allowlist, zgoda człowieka w sesji, praca bez
    człowieka, execute_code na platformie bez człowieka, np. api_server)."""
    try:
        from tools import approval as ap
        from tools.approval_context import _get_approval_mode
        from tools.approval_detection import detect_dangerous_command, detect_hardline_command
        from tools.approval_floors import _command_matches_permanent_allowlist, _match_user_deny_rule
        if _get_approval_mode() != "smart" or ap._yolo_active():
            return None
        _, cli, brama, pyta = ap._presence()
        if narzedzie == "execute_code":
            if ap._unattended_contexts() or not (brama or pyta):
                return None
            klucz, opis = "execute_code", ap._EXECUTE_CODE_DESCRIPTION
        else:
            if not (cli or brama or pyta) or detect_hardline_command(tresc)[0] or _match_user_deny_rule(tresc) \
                    or _command_matches_permanent_allowlist(tresc):
                return None
            groznie, klucz, opis = detect_dangerous_command(tresc)
            if not groznie:
                return None
        sesja = ap.get_current_session_key()
        with _ZAMEK:
            nasza = (sesja, klucz) in _PRZEPUSZCZONE
        if ap.is_approved(sesja, klucz) and not nasza:
            return None
        return sesja, klucz, opis
    except Exception:
        logger.debug("jarvo-zgody: nie ustaliłem, czy Hermes zapyta o %s", narzedzie, exc_info=True)
        return None


def _smart_werdykt(tresc: str, opis: str, klucz: str, sesja: str) -> str:
    """Werdykt strażnika smart Hermesa: approve, deny albo escalate (ten sam model i approvals.smart_policy profilu,
    tools/approval_smart.py:134 _smart_verdict); „brak”, gdy nie odpowie w SMART_LIMIT_S albo go nie ma."""
    try:
        from tools.approval_smart import _smart_verdict
    except Exception:
        return "brak"
    wynik: Dict[str, str] = {}
    gotowe = threading.Event()
    kontekst = contextvars.copy_context()

    def ocen() -> None:
        try:
            wynik["werdykt"] = kontekst.run(_smart_verdict, tresc, opis, klucz, [klucz], sesja)
        except Exception:
            logger.debug("jarvo-zgody: strażnik smart zawiódł", exc_info=True)
        finally:
            gotowe.set()

    threading.Thread(target=ocen, name="jarvo-zgody-smart", daemon=True).start()
    if not gotowe.wait(SMART_LIMIT_S):
        return "brak"
    return str(wynik.get("werdykt") or "brak")


def _hermes_przepusc(sesja: str, klucz: str) -> None:
    """Zgoda w Hermesie dla wzorca w tej sesji (tools/approval.py:249 approve_session), żeby bramka nie pytała."""
    from tools.approval import approve_session
    approve_session(sesja, klucz)
    with _ZAMEK:
        _PRZEPUSZCZONE[(sesja, klucz)] = None
        _PRZEPUSZCZONE.move_to_end((sesja, klucz))
        while len(_PRZEPUSZCZONE) > 512:
            _PRZEPUSZCZONE.popitem(last=False)


def _terminal_cwd() -> str:
    try:
        from agent.runtime_cwd import scope_terminal_cwd
        return str(scope_terminal_cwd() or "").strip()
    except Exception:
        return os.environ.get("TERMINAL_CWD", "").strip()


def _baza(task_id: str) -> Optional[str]:
    """Katalog, od którego Hermes liczy ścieżki względne (cwd sesji po `cd`, nadpisanie, TERMINAL_CWD)."""
    try:
        from tools.file_tools_paths import _authoritative_workspace_root
        k = _authoritative_workspace_root(task_id or "default")
        if k:
            return str(k)
    except Exception:
        pass
    t = _terminal_cwd()
    if t and t.lower() not in {".", "./", "auto", "cwd"}:
        return t
    try:
        return os.getcwd()
    except OSError:
        return None


def _dom() -> str:
    """HOME procesów terminala (przy terminal.home_mode: profile to katalog profilu)."""
    try:
        from hermes_constants import get_subprocess_home
        h = get_subprocess_home()
        if h:
            return str(h)
    except Exception:
        pass
    return os.path.expanduser("~")


def _plik_konfigu() -> Optional[str]:
    try:
        from hermes_cli.config import get_config_path
        return str(get_config_path())
    except Exception:
        return None


# maski na wypadek braku agent.redact (i druga warstwa po nim)
_MASKI = [
    (re.compile(r"(?i)(authorization:\s*(?:bearer|token|basic)\s+)[^\s'\"]+"), r"\1***"),
    (re.compile(r"(?i)(\bbearer\s+)[A-Za-z0-9._~+/=-]{8,}"), r"\1***"),
    (re.compile(r"(?i)\b([A-Z0-9_]*(?:API_?KEY|TOKEN|SECRET|PASSWORD|PASSWD|PASS|PWD|CREDENTIAL|AUTH)[A-Z0-9_]*)"
                r"(\s*[=:]\s*)(['\"]?)(?!(?:bearer|basic|token)\b)([^\s'\"]+)\3"), r"\1\2\3***\3"),
    (re.compile(r"(?i)(--?(?:token|password|passwd|pass|api[-_]?key|secret|auth)(?:=|\s+))(?!-)\S+"), r"\1***"),
    (re.compile(r"\b(sk-|ghp_|gho_|ghs_|github_pat_|glpat-|xox[abprs]-|hf_|AKIA|AIza)[A-Za-z0-9_-]{8,}"), r"\1***"),
    (re.compile(r"(://)[^/\s:@]+:[^/\s@]+@"), r"\1***@"),
    (re.compile(r"(?<![\w/\\.-])[A-Za-z0-9_+=-]{40,}(?![\w/\\.-])"), "***"),
]


def _filtr_hermesa() -> Optional[Callable[..., str]]:
    # W samodzielnym CLI nie ma Hermesa. Nie szukaj go na dysku dla każdego argumentu polecenia.
    try:
        from agent.redact import redact_sensitive_text
    except ImportError:
        return None
    return redact_sensitive_text


def _zamaskuj(t: str, filtr: Optional[Callable[..., str]]) -> str:
    if filtr is not None:
        try:
            t = filtr(t, force=True)
        except Exception:
            pass
    for wzor, zamiana in _MASKI:
        t = wzor.sub(zamiana, t)
    return t


def _maskuj(tekst: Any) -> str:
    return _zamaskuj(str(tekst), _filtr_hermesa())


# ------------------------------------------------------------------------------------------------ ścieżki

_MSYS = re.compile(r"^/(?:(?:cygdrive|mnt)/)?([a-zA-Z])(/.*)?$")
_URZADZENIA_PUSTE = {"/dev/null", "/dev/stdout", "/dev/stderr", "/dev/tty", "/dev/fd/1", "/dev/fd/2"}


def _z_msys(s: str) -> str:
    """Git Bash /c/Users/x, /cygdrive/c/..., /mnt/c/... → C:\\Users\\x (tylko Windows; jak local.py:117-125)."""
    if not WINDOWS:
        return s
    m = _MSYS.match(s)
    if not m:
        return s
    ogon = (m.group(2) or "").replace("/", "\\")
    return f"{m.group(1).upper()}:{ogon or chr(92)}"


def _przestrzen_nt(s: str) -> bool:
    t = s.replace("/", "\\")
    return t.startswith("\\??\\") or t.startswith("\\\\.\\") or t.startswith("\\\\?\\")


def _unc(s: str) -> bool:
    return WINDOWS and (s.startswith("\\\\") or s.startswith("//")) and not _przestrzen_nt(s)


def _klucz(p: str) -> str:
    """Postać do porównań: bez \\\\?\\, bez wielkości liter na Windows i macOS (+ NFC na macOS), bez końcowego ukośnika."""
    s = str(p)
    if WINDOWS:
        if s.startswith("\\\\?\\UNC\\"):
            s = "\\\\" + s[8:]
        elif s.startswith("\\\\?\\"):
            s = s[4:]
        s = os.path.normcase(s)
    elif MACOS:
        s = unicodedata.normalize("NFC", s).casefold()
    while len(s) > 1 and s[-1] in "\\/" and os.path.dirname(s) != s:
        s = s[:-1]
    return s


def _wewnatrz(k: str, korzen: str) -> bool:
    if not korzen:
        return False
    if k == korzen:
        return True
    pref = korzen if korzen[-1] in "\\/" else korzen + os.sep
    return k.startswith(pref)


def _realna(surowa: str, baza: Optional[str], *, powloka: bool = False, dom: Optional[str] = None) -> Optional[str]:
    """Rzeczywista ścieżka (realpath: dowiązania, junction, `..`); None = nie wiadomo, gdzie leży.

    Ścieżek UNC nie rozwiązujemy (samo otwarcie \\\\serwer\\udzial wysyła skrót NTLM), tylko normalizujemy.
    `powloka`: ścieżka z polecenia Git Bash, gdzie /tmp i /usr to montowania Git, nie dysk C:."""
    s = str(surowa or "").strip()
    if not s or "\x00" in s or _przestrzen_nt(s):
        return None
    if s == "~" or s.startswith("~/") or (WINDOWS and s.startswith("~\\")):
        s = os.path.join(dom or _dom(), s[2:]) if len(s) > 1 else (dom or _dom())
    elif s.startswith("~"):
        s = os.path.expanduser(s)
        if s.startswith("~"):
            return None
    s = _z_msys(s)
    if WINDOWS:
        if _unc(s):
            return ntpath.normpath(s)
        if powloka and s[:1] in "/\\":
            return None
    if not os.path.isabs(s):
        if not baza:
            return None
        b = _z_msys(str(baza))
        if WINDOWS and (_unc(b) or _przestrzen_nt(b)):
            return None
        s = os.path.join(b, s)
    try:
        return os.path.realpath(s)
    except (OSError, ValueError, RuntimeError):
        return None


def _skladnik(s: str) -> str:
    """Nazwa do porównań: bez wielkości liter; na Windows bez strumienia ADS (`.git::$INDEX_ALLOCATION`) i bez końcowych
    kropek i spacji, które Windows i tak obcina (`.git.` = `.git`)."""
    if WINDOWS:
        s = s.split(":", 1)[0].rstrip(" .") or s
    return unicodedata.normalize("NFC", s).casefold()


def _skladniki(k: str, korzen: Optional[str]) -> List[str]:
    rel = k[len(korzen):] if korzen and _wewnatrz(k, korzen) else (ntpath.splitdrive(k)[1] if WINDOWS else k)
    return [_skladnik(c) for c in re.split(r"[\\/]+", rel) if c]


def _zbyt_szeroki(k: str) -> bool:
    """Folder startu, który nie może być „projektem”: korzeń dysku, katalog domowy i jego przodkowie."""
    if os.path.dirname(k) == k:
        return True
    domy = {os.path.expanduser("~"), os.environ.get("USERPROFILE", ""), os.environ.get("HOME", "")}
    for d in filter(None, domy):
        try:
            kd = _klucz(os.path.realpath(d))
        except (OSError, ValueError):
            continue
        if k == kd or _wewnatrz(kd, k):
            return True
    return False


@dataclass
class _Miejsca:
    """Katalogi tej decyzji (klucze do porównań + postać do komunikatów)."""
    tryb: str                                   # pytaj | projekt (pełny ocenia się jak projekt)
    bez_czl: Optional[str]                      # None albo klucz KONTEKSTY
    yolo: bool
    folder: Optional[str] = None
    folder_k: Optional[str] = None
    karta: Optional[str] = None
    karta_k: Optional[str] = None
    wiedza: str = ""
    misje: str = ""
    dozwolone: List[str] = field(default_factory=list)
    dane: List[str] = field(default_factory=list)
    robocze: List[str] = field(default_factory=list)
    flota: List[Tuple[str, str]] = field(default_factory=list)   # (klucz, opis): kod floty, zapis = block z radą
    konfig_k: Optional[str] = None


def _profil(home: Path) -> str:
    return home.name if home.parent.name.lower() == "profiles" else "host"


def _korzen_danych(home: Path) -> Path:
    return home.parent.parent if home.parent.name.lower() == "profiles" else home


def _k_realny(p: Any) -> Optional[str]:
    if not p:
        return None
    r = _realna(str(p), None)
    return _klucz(r) if r else None


def _folder_projektu(karta: Optional[str]) -> Optional[str]:
    if karta:                                   # pracownik karty: folderem jest katalog karty, nie folder czatu
        return karta
    f = _start()["folder"] or _terminal_cwd()
    if not f or f.strip().lower() in {".", "./", "auto", "cwd"}:
        return None
    r = _realna(f, None)
    if not r or _zbyt_szeroki(_klucz(r)):
        return None
    return r


def _miejsca(tryb: str, bez_czl: Optional[str], yolo: bool) -> _Miejsca:
    home = _hermes_home()
    root = _korzen_danych(home)
    m = _Miejsca(tryb=tryb if tryb in ("pytaj", "auto") else "projekt", bez_czl=bez_czl, yolo=yolo)
    ws = os.environ.get("HERMES_KANBAN_WORKSPACE", "").strip()
    if ws and os.path.isabs(_z_msys(ws)):
        m.karta = _realna(ws, None)
        m.karta_k = _klucz(m.karta) if m.karta else None
    pracownik = bool(os.environ.get("HERMES_KANBAN_TASK", "").strip())
    m.folder = _folder_projektu(m.karta if pracownik else None)
    m.folder_k = _klucz(m.folder) if m.folder else None
    m.wiedza = os.environ.get("JARVO_KNOWLEDGE_DIR") or str(root / "jarvo" / "knowledge")
    m.misje = os.environ.get("JARVO_MISSIONS_DIR") or str(root / "jarvo" / "missions")
    wiedza_k, misje_k = _k_realny(m.wiedza), _k_realny(m.misje)
    m.robocze = [k for k in (_k_realny(root / "jarvo" / "workspaces"), wiedza_k, misje_k, m.karta_k) if k]
    profile = [root, home, *(p for p in (root / "profiles").glob("*") if p.is_dir())] if (root / "profiles").is_dir() \
        else [root, home]
    m.robocze += [k for d in dict.fromkeys(profile) for n in ROBOCZE_PROFILU if (k := _k_realny(d / n))]
    # kod floty: zawsze block z radą (_rada_floty), bez pytania właściciela i bez zgody „zawsze”
    jarvo_root = Path(os.environ["JARVO_ROOT"]) if os.environ.get("JARVO_ROOT") else \
        (root.parent if root.name.lower() == "dane" else None)               # <root>/dane, <root>/program (sciezki.py)
    flota = [(d / n, opis) for d in dict.fromkeys(profile) for n, opis in KOD_FLOTY_PROFILU]
    flota += [(jarvo_root / n, "program Jarva") for n in ("program", "build")] if jarvo_root else []
    flota += [(os.environ.get("HERMES_SRC"), "kod Hermesa"), (os.environ.get("JARVO_REPO"), "kod Jarva"),
              (_HERE, "kod wtyczki zgód")]
    m.flota = list({k: opis for p, opis in flota if (k := _k_realny(p))}.items())
    # reszta danych i kodu Jarva: zawsze pytamy (stan zgód, sekrety, sesje, pamięć)
    m.dane = [k for k in (_k_realny(home), _k_realny(root), _k_realny(os.environ.get("JARVO_ROOT")),
                          _k_realny(os.environ.get("HERMES_SRC")), _k_realny(os.environ.get("JARVO_REPO")),
                          _k_realny(_HERE)) if k]
    if bez_czl:
        m.dozwolone = [k for k in (m.karta_k, wiedza_k, misje_k) if k]
        if m.tryb != "pytaj" and m.folder_k:   # to, co tryb przepuszcza bez pytania, przechodzi też bez człowieka
            m.dozwolone.append(m.folder_k)
    else:
        # z człowiekiem: tryb projekt nie pyta też o skarbiec i misje (dziennik Jarva). Bez tego czat w HQ pytał
        # o każdy MISSION.md i INDEX.md, a odmowa albo brak odpowiedzi gubiły dziennik (26.10: 6 próśb w 96 s).
        # Tryb pytaj dalej pyta o każdy zapis (sprawdzany przed `korzen` w _ocen_sciezke).
        m.dozwolone = [k for k in (m.folder_k, m.karta_k, wiedza_k, misje_k) if k]
    konf = _plik_konfigu()
    m.konfig_k = _k_realny(konf) if konf else None
    return m


@dataclass
class _Werdykt:
    rodzaj: str          # ok | pytaj | blokuj | hermes (Hermes zapyta albo odmówi sam) | nieznana
    sciezka: str         # do komunikatu
    powod: str = ""
    zawsze: bool = False  # powód z listy „zawsze pytaj”: nie omija go stała zgoda na polecenie


def _pokaz(p: str, limit: int = 110) -> str:
    """Ścieżka do komunikatu: zamaskowana, z końcem (nazwa pliku) zawsze widocznym."""
    s = _maskuj(p)
    return s if len(s) <= limit else "…" + s[-(limit - 1):]


def _poczatek(tekst: str, limit: int = 160) -> str:
    """Polecenie do komunikatu: zamaskowane, w jednej linii, z początkiem (program) zawsze widocznym."""
    s = _maskuj(" ".join(str(tekst).split()))
    return s if len(s) <= limit else s[:limit - 1] + "…"


def _ocen_sciezke(realna: Optional[str], surowa: str, m: _Miejsca, *, plikowe: bool, task_id: str = "") -> _Werdykt:
    """Werdykt dla jednej ścieżki zapisu (plikowe = write_file/patch, inaczej cel polecenia terminala)."""
    if realna is None:
        if plikowe and _przestrzen_nt(str(surowa)):
            return _Werdykt("hermes", _pokaz(surowa), "przestrzeń NT (odrzuca Hermes)")
        return _Werdykt("nieznana", _pokaz(surowa), "ścieżki nie da się sprawdzić")
    k = _klucz(realna)
    w_danych = any(_wewnatrz(k, d) for d in m.dane) and not any(_wewnatrz(k, r) for r in m.robocze)
    nazwa = _skladnik(os.path.basename(k) or k)
    pokaz = _pokaz(realna)
    flota = next((opis for r, opis in m.flota if _wewnatrz(k, r)), None)
    if flota:
        return _Werdykt("blokuj", pokaz, f"{KOD_FLOTY}: {flota}", zawsze=True)
    if (m.konfig_k and k == m.konfig_k) or (nazwa == NAZWA_KONFIGU and w_danych):
        return _Werdykt("blokuj", pokaz, "config.yaml", zawsze=True)
    korzen = next((r for r in m.dozwolone if _wewnatrz(k, r)), None)
    skl = _skladniki(k, korzen)
    chronione = next((c for c in skl if c in CHRONIONE_KATALOGI), None)
    if not chronione and skl and (skl[-1] in CHRONIONE_PLIKI or skl[-1] in PLIKI_INSTRUKCJI):
        chronione = os.path.basename(realna)
    if not chronione and w_danych:
        chronione = "dane Jarva"
    if m.bez_czl:
        if korzen and not chronione:
            return _Werdykt("ok", pokaz)
        return _Werdykt("blokuj", pokaz, f"chronione: {chronione}" if chronione else "poza dozwolonymi katalogami",
                        zawsze=bool(chronione))
    if plikowe:
        czeka = ((skl and skl[-1] in PLIKI_INSTRUKCJI and _hermes_pyta_o_instrukcje(surowa or realna, task_id))
                 or _hermes_pyta_o_zapis(realna))
        if czeka:          # Hermes zapyta sam (pliki instrukcji przy security.protected_instruction_files, ~/.ssh/config)
            if m.tryb == "auto":                      # auto nie czeka na człowieka: od razu blokada z radą
                return _Werdykt("blokuj", pokaz, HERMES_CZEKA)
            return _Werdykt("hermes", pokaz, "zapis z prośbą Hermesa")
        if _hermes_odmowi_zapisu(realna):
            return _Werdykt("hermes", pokaz, "zapis odrzuca Hermes")
    if chronione:
        if m.tryb == "auto" and not m.yolo:   # decyzja 27.11: pytamy tylko o płatności; niszczenie łapie strażnik kasowania
            return _Werdykt("ok", pokaz)
        return _Werdykt("blokuj" if m.yolo else "pytaj", pokaz, f"chronione: {chronione}", zawsze=True)
    if m.tryb == "pytaj":
        return _Werdykt("pytaj", pokaz, "zapis")
    if m.tryb == "auto":                      # auto: każdy zapis poza chronionymi miejscami bez pytania
        return _Werdykt("ok", pokaz)
    if korzen:
        return _Werdykt("ok", pokaz)
    return _Werdykt("pytaj", pokaz, "poza folderem projektu" if m.folder_k else "brak folderu projektu")


# ------------------------------------------------------------------------------------------------ powłoka: rozbiór
# Rozbiór polecenia bash na proste polecenia (słowa, przekierowania, łącznik). Wszystkiego, czego nie umiemy ocenić
# ($(...), `...`, <(...), podpowłoki, pętle, eval), nie zgadujemy: polecenie jest „złożone”, a cele nieznane.

class _Skladnia(Exception):
    """Polecenie, którego nie rozbieramy (niezamknięty cudzysłów, przekierowanie bez celu)."""


@dataclass
class _Slowo:
    czesci: List[Tuple[str, str]]   # (u = bez cudzysłowu, d = w "…", s = dosłownie, x = podstawienie), tekst

    def surowe(self) -> str:
        return "".join(t for _, t in self.czesci)

    def zwykle(self) -> Optional[str]:
        """Tekst słowa bez cudzysłowu i podstawień ($ zostaje); None, gdy ma $(…) albo `…`."""
        if any(r == "x" for r, _ in self.czesci):
            return None
        return "".join(t for _, t in self.czesci)


@dataclass
class _Polecenie:
    slowa: List[_Slowo] = field(default_factory=list)
    przekierowania: List[Tuple[str, _Slowo]] = field(default_factory=list)
    lacznik: str = ""
    heredoki: List[str] = field(default_factory=list)   # treść heredoców (dane; strażnik kasowania czyta kod w nich)
    jezyk: str = ""                                     # "" = powłoka, windows.CMD albo windows.POWERSHELL
    do_zmiennej: bool = False                           # PowerShell: `$x = polecenie`
    z_potoku: bool = False                             # treści wejścia uruchamianego jako kod nie znamy


_SEPARATORY = ("&&", "||", ";;", "|&", ";", "|", "&", "(", ")")
_PRZEKIEROWANIA = ("&>>", "&>", "<<<", "<<-", "<<", "<>", "<&", ">>", ">|", ">&", "<", ">")
_ZAPISUJACE = frozenset({">", ">>", ">|", "&>", "&>>", ">&", "<>"})


def _koniec_nawiasu(t: str, i: int) -> int:
    """Indeks `)` zamykającego `$(` (i za `$(`), z zagnieżdżeniem i cudzysłowami; -1, gdy brak."""
    gl, n = 1, len(t)
    while i < n:
        c = t[i]
        if c == "\\":
            i += 2
            continue
        if c == "'":
            j = t.find("'", i + 1)
            if j < 0:
                return -1
            i = j + 1
            continue
        if c == '"':
            i += 1
            while i < n and t[i] != '"':
                i += 2 if t[i] == "\\" else 1
            i += 1
            continue
        if c == "(":
            gl += 1
        elif c == ")":
            gl -= 1
            if gl == 0:
                return i
        i += 1
    return -1


def _koniec_backticku(t: str, i: int) -> int:
    n = len(t)
    while i < n:
        if t[i] == "\\":
            i += 2
            continue
        if t[i] == "`":
            return i
        i += 1
    return -1


def _rozbierz(tekst: str) -> Tuple[List[_Polecenie], bool]:
    """Polecenie powłoki → (proste polecenia, złożone). Treść heredoców to dane: nie rozbieramy jej, tylko zapisujemy
    przy poleceniu (`heredoki`), bo dla python3 albo bash to kod."""
    polecenia: List[_Polecenie] = []
    stan: Dict[str, Any] = {"biez": _Polecenie(), "czesci": [], "w_slowie": False, "oczekuje": None, "zlozone": False}
    heredoki: List[Tuple[str, bool, bool, _Polecenie]] = []
    i, n = 0, len(tekst)

    def dodaj(rodzaj: str, t: str) -> None:
        cz = stan["czesci"]
        if cz and cz[-1][0] == rodzaj and rodzaj != "x":
            cz[-1] = (rodzaj, cz[-1][1] + t)
        else:
            cz.append((rodzaj, t))
        stan["w_slowie"] = True

    def zamknij_slowo() -> None:
        if not stan["w_slowie"]:
            return
        slowo = _Slowo(list(stan["czesci"]))
        stan["czesci"], stan["w_slowie"] = [], False
        op = stan["oczekuje"]
        if op is not None:
            stan["oczekuje"] = None
            if op in ("<<", "<<-"):
                cytowany = any(r in ("s", "d") for r, _ in slowo.czesci)
                heredoki.append((slowo.surowe(), op == "<<-", cytowany, stan["biez"]))
            else:
                stan["biez"].przekierowania.append((op, slowo))
        else:
            stan["biez"].slowa.append(slowo)

    def zamknij_polecenie(lacznik: str) -> None:
        zamknij_slowo()
        if stan["oczekuje"] is not None:
            raise _Skladnia("przekierowanie bez celu")
        b = stan["biez"]
        if b.slowa or b.przekierowania:
            b.lacznik = lacznik
            polecenia.append(b)
        stan["biez"] = _Polecenie()

    def podwojny(i: int) -> int:
        bufor: List[str] = []

        def wypusc() -> None:
            if bufor:
                dodaj("d", "".join(bufor))
                bufor.clear()

        while i < n:
            c = tekst[i]
            if c == '"':
                wypusc()
                dodaj("d", "")
                return i + 1
            if c == "\\" and i + 1 < n:
                nx = tekst[i + 1]
                if nx == "\n":
                    i += 2
                    continue
                if nx in '$`"\\':
                    wypusc()
                    dodaj("s", nx)
                    i += 2
                    continue
            if c == "`":
                wypusc()
                j = _koniec_backticku(tekst, i + 1)
                if j < 0:
                    raise _Skladnia("niezamknięty `")
                dodaj("x", tekst[i:j + 1])
                stan["zlozone"] = True
                i = j + 1
                continue
            if c == "$" and tekst.startswith("$(", i):
                wypusc()
                j = _koniec_nawiasu(tekst, i + 2)
                if j < 0:
                    raise _Skladnia("niezamknięte $(")
                dodaj("x", tekst[i:j + 1])
                stan["zlozone"] = True
                i = j + 1
                continue
            bufor.append(c)
            i += 1
        raise _Skladnia("niezamknięty cudzysłów")

    def wczytaj_heredoki(i: int) -> int:
        for ogr, bez_tabow, cytowany, wlasciciel in heredoki:
            linie: List[str] = []
            while i < n:
                j = tekst.find("\n", i)
                linia = (tekst[i:] if j < 0 else tekst[i:j]).rstrip("\r")
                i = n if j < 0 else j + 1
                if (linia.lstrip("\t") if bez_tabow else linia) == ogr:
                    break
                linie.append(linia.lstrip("\t") if bez_tabow else linia)
                if not cytowany and ("$(" in linia or "`" in linia):
                    stan["zlozone"] = True
            wlasciciel.heredoki.append("\n".join(linie))
        heredoki.clear()
        return i

    while i < n:
        c = tekst[i]
        if c == "\\":
            if i + 1 < n and tekst[i + 1] == "\n":
                i += 2
            elif i + 1 < n:
                dodaj("s", tekst[i + 1])
                i += 2
            else:
                i += 1
            continue
        if c == "'":
            j = tekst.find("'", i + 1)
            if j < 0:
                raise _Skladnia("niezamknięty cudzysłów")
            dodaj("s", tekst[i + 1:j])
            i = j + 1
            continue
        if c == '"':
            i = podwojny(i + 1)
            continue
        if c == "`":
            j = _koniec_backticku(tekst, i + 1)
            if j < 0:
                raise _Skladnia("niezamknięty `")
            dodaj("x", tekst[i:j + 1])
            stan["zlozone"] = True
            i = j + 1
            continue
        if c == "$":
            if tekst.startswith("$(", i):
                j = _koniec_nawiasu(tekst, i + 2)
                if j < 0:
                    raise _Skladnia("niezamknięte $(")
                dodaj("x", tekst[i:j + 1])
                stan["zlozone"] = True
                i = j + 1
                continue
            if tekst.startswith("$'", i) or tekst.startswith('$"', i):
                q = tekst[i + 1]
                j = i + 2
                while j < n and tekst[j] != q:
                    j += 2 if tekst[j] == "\\" else 1
                if j >= n:
                    raise _Skladnia("niezamknięty cudzysłów")
                dodaj("x", tekst[i:j + 1])
                stan["zlozone"] = True
                i = j + 1
                continue
            dodaj("u", "$")
            i += 1
            continue
        if c == "#" and not stan["w_slowie"]:
            j = tekst.find("\n", i)
            i = n if j < 0 else j
            continue
        if c in " \t\r":
            zamknij_slowo()
            i += 1
            continue
        if c == "\n":
            zamknij_polecenie("\n")
            i += 1
            if heredoki:
                i = wczytaj_heredoki(i)
            continue
        if c in "<>" and i + 1 < n and tekst[i + 1] == "(":        # <(…) i >(…)
            j = _koniec_nawiasu(tekst, i + 2)
            if j < 0:
                raise _Skladnia("niezamknięte <(")
            zamknij_slowo()
            dodaj("x", tekst[i:j + 1])
            stan["zlozone"] = True
            i = j + 1
            continue
        if c in "<>&":
            op = next((o for o in _PRZEKIEROWANIA if tekst.startswith(o, i)), None)
            if op:
                cz = stan["czesci"]
                if stan["w_slowie"] and len(cz) == 1 and cz[0][0] == "u" and cz[0][1].isdigit():
                    stan["czesci"], stan["w_slowie"] = [], False      # deskryptor, np. 2>
                else:
                    zamknij_slowo()
                if stan["oczekuje"] is not None:
                    raise _Skladnia("dwa przekierowania")
                stan["oczekuje"] = op
                i += len(op)
                continue
        sep = next((s for s in _SEPARATORY if tekst.startswith(s, i)), None)
        if sep:
            if sep in ("(", ")"):
                stan["zlozone"] = True
            zamknij_polecenie(";" if sep in ("(", ")", ";;") else sep)
            i += len(sep)
            continue
        dodaj("u", c)
        i += 1
    zamknij_polecenie("")
    return polecenia, bool(stan["zlozone"])


def _rozbierz_windows(tekst: str, jezyk: str) -> List[_Polecenie]:
    """Kod cmd albo PowerShella (windows.py) jako te same proste polecenia, które daje rozbiór powłoki."""
    rozbierz = _windows.rozbierz_cmd if jezyk == _windows.CMD else _windows.rozbierz_powershell
    try:
        polecenia = rozbierz(tekst)
    except _windows.Nieczytelny as e:
        raise _Skladnia(str(e)) from e
    return [_Polecenie([_Slowo(s) for s in p.slowa], [(op, _Slowo(c)) for op, c in p.przekierowania], p.lacznik,
                       jezyk=jezyk, do_zmiennej=p.do_zmiennej) for p in polecenia]


# ------------------------------------------------------------------------------------------------ powłoka: rozwinięcie

_NAZWA_ZM = re.compile(r"[A-Za-z_][A-Za-z0-9_]*")
_GLOB = {"*": "\ue000", "?": "\ue001", "[": "\ue002"}
_ODGLOB = {v: k for k, v in _GLOB.items()}
_ZNACZNIKI = {**_ODGLOB, "\ue003": ","}      # razem z windows.PRZECINEK: rozdzielacz listy celów
_PRZYPISANIE = re.compile(r"^([A-Za-z_][A-Za-z0-9_]*)\+?=")


# zmienne środowiska, które proces terminala ma na pewno takie jak wtyczka (reszta = nie wiadomo: Hermes i pliki
# shell_init Jarva zmieniają w terminalu np. USERPROFILE, APPDATA i XDG_CONFIG_HOME, a sekrety usuwa)
_ZMIENNE_ZNANE = re.compile(r"^(?:HERMES_\w+|JARVO_\w+|TERMINAL_CWD)$")
# przypisanie tych zmiennych zmienia działanie programów z listy tylko do odczytu (LESSOPEN, GIT_PAGER, PATH,
# LD_PRELOAD, HOME → ~/.gitconfig…) albo samą powłokę (IFS, CDPATH): polecenie jest wtedy „złożone”
_ZMIENNE_GROZNE = re.compile(
    r"^(?:PATH|LD_\w*|DYLD_\w*|BASH_ENV|ENV|SHELLOPTS|BASHOPTS|IFS|CDPATH|GLOBIGNORE|PS4|PROMPT_COMMAND|LESS\w*|PAGER"
    r"|MANPAGER|MANOPT|GIT_\w*|EDITOR|VISUAL|PYTHON\w*|NODE_\w*|NPM_CONFIG_\w*|PERL\w*|RUBY\w*|HOME|USERPROFILE"
    r"|XDG_CONFIG_\w*|GCONV_PATH|LOCPATH|SSH_ASKPASS|SUDO_ASKPASS|BROWSER|TERMINFO\w*|INPUTRC|ZDOTDIR|COMSPEC|PATHEXT"
    r"|MSYS\w*|CYGWIN)$", re.I)


def _dom_powloki(dom: str) -> str:
    """HOME tak, jak widzi go Git Bash: C:\\Users\\x → /c/Users/x, \\\\serwer\\u → //serwer/u. Bez tego tekst po
    rozwinięciu $HOME albo ~ w `sh -c "…"` czy `eval` zgubiłby ukośniki odwrotne przy drugim czytaniu przez powłokę."""
    if not WINDOWS:
        return dom
    s = dom.replace("\\", "/")
    m = re.match(r"^([A-Za-z]):(/.*)?$", s)
    return f"/{m.group(1).lower()}{(m.group(2) or '').rstrip('/')}" if m else s


def _wartosc(nazwa: str, zmienne: Dict[str, Optional[str]], dom: str) -> Optional[str]:
    if nazwa in zmienne:
        return zmienne[nazwa]
    if nazwa == "HOME":
        return _dom_powloki(dom)
    return os.environ.get(nazwa) if _ZMIENNE_ZNANE.match(nazwa) else None


def _zmienne_w(t: str, zmienne: Dict[str, Optional[str]], dom: str, *, nieosloniete: bool) -> Optional[str]:
    """$NAZWA i ${NAZWA}; wszystko inne ($1, ${X:-y}, nieznana zmienna) = nie wiadomo (None)."""
    if "$" not in t:
        return t
    wynik: List[str] = []
    i, n = 0, len(t)
    while i < n:
        c = t[i]
        if c != "$" or i + 1 >= n:
            wynik.append(c)
            i += 1
            continue
        if t[i + 1] == "{":
            j = t.find("}", i + 2)
            if j < 0 or not _NAZWA_ZM.fullmatch(t[i + 2:j]):
                return None
            nazwa, i = t[i + 2:j], j + 1
        else:
            m = _NAZWA_ZM.match(t, i + 1)
            if not m:
                if t[i + 1] in "0123456789@*#?$!-":
                    return None
                wynik.append(c)
                i += 1
                continue
            nazwa, i = m.group(0), m.end()
        w = _wartosc(nazwa, zmienne, dom)
        if w is None or (nieosloniete and any(ch.isspace() for ch in w)):
            return None
        wynik.append(w)
    return "".join(wynik)


class _ZaDuzoKlamer(Exception):
    """Zakres w klamrach dłuższy niż _MAX_WARIANTOW: nie wiadomo, co obejmie polecenie."""


def _pierwsza_klamra(t: str) -> Optional[Tuple[int, int, List[str]]]:
    i, n = 0, len(t)
    while i < n:
        if t[i] == "$" and i + 1 < n and t[i + 1] == "{":
            j = t.find("}", i + 2)
            i = n if j < 0 else j + 1
            continue
        if t[i] == "{":
            gl, j, czesci, ost = 1, i + 1, [], i + 1
            while j < n and gl:
                if t[j] == "{":
                    gl += 1
                elif t[j] == "}":
                    gl -= 1
                elif t[j] == "," and gl == 1:
                    czesci.append(t[ost:j])
                    ost = j + 1
                j += 1
            if gl:
                return None
            srodek = t[i + 1:j - 1]
            if czesci:
                return i, j - 1, czesci + [t[ost:j - 1]]
            sek = re.fullmatch(r"([+-]?[0-9]+)\.\.([+-]?[0-9]+)(?:\.\.([+-]?[0-9]+))?", srodek)
            if sek:
                if any(len(g) > 18 for g in sek.groups() if g):
                    raise _ZaDuzoKlamer
                a, b = int(sek.group(1)), int(sek.group(2))
                krok = abs(int(sek.group(3) or 1)) or 1
                if abs(b - a) // krok >= _MAX_WARIANTOW:
                    raise _ZaDuzoKlamer
                zakres = range(a, b + 1, krok) if a <= b else range(a, b - 1, -krok)
                # `{01..10}`: gdy koniec ma zero wiodące, bash dopełnia zerami wszystkie liczby do szerokości dłuższego
                # końca razem ze znakiem; `+01` nie dopełnia (test porównuje z prawdziwym bashem)
                konce = sek.group(1, 2)
                zera = max(map(len, konce)) if any(re.match(r"-?0[0-9]", k) for k in konce) else 0
                liczby = [f"{x:0{zera}d}" for x in zakres]
                if MACOS and zera:                        # bash 3.2 z macOS nie dopełnia: sprawdzamy obie postaci
                    liczby = list(dict.fromkeys(liczby + [str(x) for x in zakres]))
                return i, j - 1, liczby
            lit = re.fullmatch(r"([A-Za-z])\.\.([A-Za-z])", srodek)
            if lit:
                a, b = ord(lit.group(1)), ord(lit.group(2))
                zakres = range(a, b + 1) if a <= b else range(a, b - 1, -1)
                return i, j - 1, [chr(x) for x in zakres]
            i = j
            continue
        i += 1
    return None


def _klamry(t: str, glebokosc: int = 0) -> Optional[List[str]]:
    """Rozwinięcie klamer bash ({a,b}, {1..3}, {01..03}); None, gdy wynik byłby niepewny (niedomknięte klamry
    z przecinkiem) albo za długi."""
    if "{" not in t and "}" not in t:
        return [t]
    if glebokosc > 8:
        return None
    try:
        k = _pierwsza_klamra(t)
    except _ZaDuzoKlamer:
        return None
    if k is None:
        bez_zm = re.sub(r"\$\{[^}]*\}", "", t)
        if bez_zm.count("{") != bez_zm.count("}") and ("," in bez_zm or ".." in bez_zm):
            return None
        return [t]
    a, b, czesci = k
    wynik: List[str] = []
    for c in czesci:
        dalej = _klamry(t[:a] + c + t[b + 1:], glebokosc + 1)
        if dalej is None:
            return None
        wynik.extend(dalej)
        if len(wynik) > _MAX_WARIANTOW:
            return None
    return wynik


def _rozwin(slowo: _Slowo, zmienne: Dict[str, Optional[str]], dom: str) -> Optional[List[str]]:
    """Warianty słowa po rozwinięciu (klamry, ~, zmienne); znaki globu bez cudzysłowu zamienione na \\ue000-\\ue002.
    None = nie wiadomo (podstawienie, nieznana zmienna, $1)."""
    warianty = [""]
    for idx, (rodzaj, t) in enumerate(slowo.czesci):
        if rodzaj == "x":
            return None
        if rodzaj == "s":
            kawalki = [t]
        elif rodzaj == ",":
            kawalki = [_windows.PRZECINEK]
        else:
            if rodzaj == "u" and idx == 0 and t.startswith("~"):
                koniec = 1 if WINDOWS and t.startswith("~\\") else t.find("/")
                glowa = t if koniec < 0 else t[:koniec]
                if glowa == "~":
                    t = _dom_powloki(dom) + ("" if koniec < 0 else t[koniec:])
                elif _NAZWA_ZM.fullmatch(glowa[1:]):
                    rozw = os.path.expanduser(glowa)
                    if rozw == glowa:
                        return None
                    t = rozw + ("" if koniec < 0 else t[koniec:])
                else:
                    return None                     # ~+, ~-, ~1: katalogi ze stosu powłoki
            surowe = _klamry(t) if rodzaj == "u" else [t]
            if surowe is None:
                return None
            kawalki = []
            for s in surowe:
                r = _zmienne_w(s, zmienne, dom, nieosloniete=(rodzaj == "u"))
                if r is None:
                    return None
                kawalki.append("".join(_GLOB.get(ch, ch) for ch in r) if rodzaj == "u" else r)
        warianty = [w + k for w in warianty for k in kawalki]
        if len(warianty) > _MAX_WARIANTOW:
            return None
    return warianty


@dataclass
class _Arg:
    """Jedno słowo polecenia po rozwinięciu (wariant klamer to osobny argument, jak w bash)."""
    tekst: Optional[str]          # ze znacznikami globu -; None = nie wiadomo
    pokaz: str                    # do komunikatu (zamaskowane)

    @property
    def plaski(self) -> Optional[str]:
        return None if self.tekst is None else "".join(_ZNACZNIKI.get(ch, ch) for ch in self.tekst)


def _argumenty(slowo: _Slowo, zmienne: Dict[str, Optional[str]], dom: str, filtr: Optional[Callable[..., str]]) -> List[_Arg]:
    pokaz = _zamaskuj(slowo.surowe(), filtr)[:120]
    warianty = _rozwin(slowo, zmienne, dom)
    if warianty is None:
        return [_Arg(None, pokaz)]
    return [_Arg(w, pokaz) for w in warianty]


def _plaski(slowo: _Slowo, zmienne: Dict[str, Optional[str]], dom: str) -> Optional[str]:
    """Jedna postać słowa (nazwa programu, wartość przypisania); None = nie wiadomo albo kilka wariantów."""
    w = _rozwin(slowo, zmienne, dom)
    if not w or len(w) != 1:
        return None
    return "".join(_ZNACZNIKI.get(ch, ch) for ch in w[0])


def _sciezki_celu(tekst: str, cwd: Optional[str], dom: str) -> Optional[List[str]]:
    """Rzeczywiste ścieżki jednego wariantu celu; glob: katalog przed pierwszym znakiem globu + to, co pasuje."""
    if tekst in _URZADZENIA_PUSTE or (WINDOWS and tekst.lower() in ("nul", "nul:")):
        return []
    tekst = tekst.replace(_windows.PRZECINEK, ",")
    znaki = [i for i, ch in enumerate(tekst) if ch in _ODGLOB]
    if not znaki:
        r = _realna(tekst, cwd, powloka=True, dom=dom)
        return None if r is None else [r]
    pierwszy = znaki[0]
    sep = max(tekst.rfind("/", 0, pierwszy), tekst.rfind("\\", 0, pierwszy))
    reszta = re.split(r"[\\/]+", tekst[pierwszy:])
    if any(c == ".." for c in reszta[1:]) or ".." in tekst[pierwszy:].replace("\\", "/").split("/"):
        return None
    if sep < 0:
        prefiks = "."
    elif sep == 0:
        prefiks = tekst[0]
    else:
        prefiks = tekst[:sep]
        if prefiks.endswith(":"):
            prefiks += "\\"
    baza = _realna(prefiks, cwd, powloka=True, dom=dom)
    if baza is None:
        return None
    wynik = [baza]
    if WINDOWS and _unc(baza):
        return None  # nie pytaj udziału sieciowego o dopasowania
    # Po oddzieleniu opcji od ścieżki także wzorzec ma ten sam rozwiązany prefiks, w tym katalog domowy.
    ogon = "".join(_ODGLOB[ch] if ch in _ODGLOB else (_glob.escape(ch) if ch in "*?[" else ch) for ch in tekst[sep + 1:])
    wzor = os.path.join(_glob.escape(baza), ogon)
    try:
        trafienia = list(itertools.islice(_glob.iglob(wzor), _MAX_DOPASOWAN))    # leniwie: katalog bywa ogromny
    except (OSError, ValueError, re.error):
        trafienia = []
    for t in trafienia:
        try:
            wynik.append(os.path.realpath(t))
        except (OSError, ValueError):
            return None
    return wynik


def _sciezki_arg(arg: _Arg, cwd: Optional[str], dom: str) -> Optional[List[str]]:
    if arg.tekst is None:
        return None
    if arg.tekst == "":
        return []                    # pusty argument ('') nie jest plikiem
    return _sciezki_celu(arg.tekst, cwd, dom)


# ------------------------------------------------------------------------------------------------ powłoka: klasyfikacja

_ODCZYT = frozenset({
    "ls", "dir", "vdir", "cat", "tac", "head", "tail", "wc", "grep", "egrep", "fgrep", "file", "stat", "du", "df",
    "pwd", "echo", "printf", "which", "whereis", "type", "true", "false", ":", "test", "[", "[[", "whoami", "id",
    "uname", "printenv", "basename", "dirname", "realpath", "readlink", "cut", "tr", "nl", "column", "sleep", "diff",
    "cmp", "comm", "md5sum", "sha1sum", "sha256sum", "sha512sum", "cksum", "b2sum", "tree", "jq", "less", "more", "ps",
    "seq", "od", "strings", "nproc", "cygpath", "where", "tasklist", "locale", "exit", "return", "wait", "jobs",
    "help", "rev", "fold", "fmt", "expand", "unexpand", "join", "paste", "numfmt", "uptime", "free", "groups",
})
# programy z listy, które jedną opcją zapisują (tree -o plik, file -C, less -o plik): litery krótkich opcji, długie
_ODCZYT_ZAKAZANE_OPCJE = {"tree": ("o", ("--output",)), "file": ("C", ("--compile",)),
                          "less": ("oO", ("--log-file", "--LOG-FILE"))}
_PLIKOWE = frozenset({"mkdir", "touch", "cp", "mv", "rm", "rmdir", "tee"})      # + sed -i
_STAN_POWLOKI = frozenset({"export", "unset", "set", "shopt", "declare", "typeset", "local", "readonly", "umask"})
_KLUCZOWE = frozenset({"if", "then", "else", "elif", "fi", "for", "while", "until", "do", "done", "case", "esac",
                       "select", "function", "time", "!", "coproc", "]]", "in"})
_NAGLOWKI = frozenset({"for", "select", "case", "function"})
_GIT_ODCZYT = frozenset({"status", "log", "diff", "show", "rev-parse", "ls-files", "ls-tree", "cat-file", "blame",
                         "describe", "shortlog", "grep", "rev-list", "name-rev", "show-ref", "for-each-ref",
                         "merge-base", "count-objects", "check-ignore", "var", "help", "version", "whatchanged"})
_GIT_BRANCH_ODCZYT = frozenset({"-a", "-r", "-v", "-vv", "--all", "--remotes", "--list", "-l", "--show-current",
                                "--verbose", "--no-color", "--color", "--no-column", "--column"})
_FIND_ZAPIS = frozenset({"-delete", "-exec", "-execdir", "-ok", "-okdir", "-fprint", "-fprint0", "-fprintf", "-fls"})
_WERSJA = frozenset({"--version", "-V", "-v", "--help", "-h"})
# opcje z wartością w osobnym słowie (krótkie litery, długie nazwy), żeby wartości nie brać za ścieżkę
_OPCJE_Z_WARTOSCIA = {
    "mkdir": ("m", {"--mode"}), "touch": ("dtr", {"--date", "--reference", "--time"}),
    "cp": ("tS", {"--target-directory", "--suffix"}), "mv": ("tS", {"--target-directory", "--suffix"}),
    "rm": ("", set()), "rmdir": ("", set()), "tee": ("", set()),
}


def _sed_do_ogranicznika(s: str, i: int, d: str) -> int:
    while i < len(s):
        if s[i] == "\\":
            i += 2
            continue
        if s[i] == d:
            return i
        if s[i] == "\n":
            return -1
        i += 1
    return -1


def _sed_bezpieczny(skrypt: str) -> bool:
    """Skrypt sed bez zapisu i wykonywania: adresy (N, $, N,M, /re/) i polecenia p d q = l n N P D g G h H x z F
    oraz s/…/…/[gIipMm0-9] i y/…/…/ (bez flag w i e). Wszystko inne = nie wiadomo."""
    s, i, n = skrypt, 0, len(skrypt)

    def spacje(i: int) -> int:
        while i < n and s[i] in " \t":
            i += 1
        return i

    def adres(i: int) -> int:
        i = spacje(i)
        if i < n and s[i].isdigit():
            while i < n and s[i].isdigit():
                i += 1
            if i < n and s[i] == "~":
                i += 1
                while i < n and s[i].isdigit():
                    i += 1
        elif i < n and s[i] == "$":
            i += 1
        elif i < n and s[i] == "/":
            j = _sed_do_ogranicznika(s, i + 1, "/")
            if j < 0:
                return -1
            i = j + 1
            while i < n and s[i] in "IM":
                i += 1
        return i

    while True:
        while i < n and s[i] in " \t;\n":
            i += 1
        if i >= n:
            return True
        i = adres(i)
        if i < 0:
            return False
        i = spacje(i)
        if i < n and s[i] == ",":
            i = adres(i + 1)
            if i < 0:
                return False
        i = spacje(i)
        if i < n and s[i] == "!":
            i = spacje(i + 1)
        if i >= n:
            return False
        c = s[i]
        if c in "pd=lnNPDgGhHxzF":
            i += 1
        elif c in "qQ":
            i += 1
            while i < n and s[i].isdigit():
                i += 1
        elif c in "sy":
            d = s[i + 1] if i + 1 < n else ""
            if not d or d in "\\\n " or d.isalnum():
                return False
            j = _sed_do_ogranicznika(s, i + 2, d)
            k = _sed_do_ogranicznika(s, j + 1, d) if j >= 0 else -1
            if k < 0:
                return False
            i = k + 1
            if c == "s":
                while i < n and s[i] in "gGiIpPmM0123456789":
                    i += 1
        else:
            return False
        i = spacje(i)
        if i < n and s[i] not in ";\n":
            return False


def _opcje(argi: List[_Arg], krotkie: str, dlugie: set) -> Tuple[List[_Arg], Dict[str, List[_Arg]], bool]:
    """Pozycyjne argumenty, wartości opcji (klucz: litera albo długa nazwa) i czy był argument o nieznanej treści."""
    pozycyjne: List[_Arg] = []
    wartosci: Dict[str, List[_Arg]] = {}
    nieznane = False
    po_kreskach = False
    i = 0
    while i < len(argi):
        arg = argi[i]
        t = arg.plaski
        i += 1
        if t is None:
            pozycyjne.append(arg)
            nieznane = True
            continue
        if po_kreskach or t == "-" or not t.startswith("-"):
            pozycyjne.append(arg)
            continue
        if t == "--":
            po_kreskach = True
            continue
        if t.startswith("--"):
            nazwa, rowna, wart = t.partition("=")
            if nazwa in dlugie:
                if rowna:
                    wartosci.setdefault(nazwa, []).append(_Arg(wart, arg.pokaz))
                elif i < len(argi):
                    wartosci.setdefault(nazwa, []).append(argi[i])
                    i += 1
            continue
        for j, litera in enumerate(t[1:], start=1):
            if litera in krotkie:
                reszta = t[j + 1:]
                if reszta:
                    wartosci.setdefault(litera, []).append(_Arg(reszta, arg.pokaz))
                elif i < len(argi):
                    wartosci.setdefault(litera, []).append(argi[i])
                    i += 1
                break
    return pozycyjne, wartosci, nieznane


def _plikowe(prog: str, argi: List[_Arg]) -> Tuple[List[_Arg], bool]:
    """Cele zapisu prostych poleceń plikowych: mkdir/touch/rm/rmdir/tee = wszystkie pozycyjne, cp = cel, mv = wszystko
    (źródła też znikają ze swojego miejsca)."""
    krotkie, dlugie = _OPCJE_Z_WARTOSCIA[prog]
    poz, wart, nieznane = _opcje(argi, krotkie, dlugie)
    katalog = wart.get("t", []) + wart.get("--target-directory", [])
    if prog == "cp":
        cele = (katalog or poz[-1:]) if (katalog or len(poz) >= 2) else []
    elif prog == "mv":
        cele = (poz + katalog) if (katalog or len(poz) >= 2) else []
    elif prog == "rmdir" and any((a.plaski or "") == "--parents" or re.fullmatch(r"-[a-z]*p[a-z]*", a.plaski or "")
                                 for a in argi):
        cele = []
        for a in poz:                             # -p usuwa też katalogi nadrzędne podanej ścieżki
            t = a.tekst
            if t is None or any(ch in t for ch in _ODGLOB):
                cele.append(a)
                continue
            while t and t not in ("/", ".", "\\") and not re.fullmatch(r"[A-Za-z]:[\\/]?", t):
                cele.append(_Arg(t, a.pokaz))
                nowy = os.path.dirname(t.rstrip("/\\"))
                if nowy == t:
                    break
                t = nowy
    else:
        cele = poz
    return cele, nieznane


def _sed(argi: List[_Arg]) -> Tuple[str, List[_Arg], bool]:
    """sed: z -i (--in-place) to polecenie plikowe (cele = pliki), bez -i odczyt, gdy skrypt nie pisze i nie wykonuje."""
    w_miejscu, skrypty, z_pliku, nieznane = False, [], False, False
    pozycyjne: List[_Arg] = []
    po_kreskach = False
    i = 0
    while i < len(argi):
        arg = argi[i]
        t = arg.plaski
        i += 1
        if t is None:
            pozycyjne.append(arg)
            nieznane = True
            continue
        if po_kreskach or t == "-" or not t.startswith("-"):
            pozycyjne.append(arg)
            continue
        if t == "--":
            po_kreskach = True
            continue
        if t.startswith("--"):
            nazwa, rowna, wart = t.partition("=")
            if nazwa == "--in-place":
                w_miejscu = True
            elif nazwa in ("--expression", "--file", "--line-length"):
                tresc = wart if rowna else (argi[i].plaski if i < len(argi) else None)
                if not rowna:
                    i += 1
                if nazwa == "--expression":
                    skrypty.append(tresc)
                elif nazwa == "--file":
                    z_pliku = True
            continue
        for j, litera in enumerate(t[1:], start=1):
            if litera == "i":                       # GNU: reszta słowa to przyrostek kopii (-i.bak, -ie)
                w_miejscu = True
                break
            if litera in "efl":
                tresc = t[j + 1:] or (argi[i].plaski if i < len(argi) else None)
                if not t[j + 1:]:
                    i += 1
                if litera == "e":
                    skrypty.append(tresc)
                elif litera == "f":
                    z_pliku = True
                break
    if not skrypty and not z_pliku and pozycyjne:
        skrypty.append(pozycyjne[0].plaski)
        pozycyjne = pozycyjne[1:]
    bezpieczny = not z_pliku and all(s is not None and _sed_bezpieczny(s) for s in skrypty)
    if w_miejscu:
        return ("plikowe" if bezpieczny else "inne"), pozycyjne, nieznane
    return ("odczyt" if bezpieczny else "inne"), [], nieznane


def _git_opcja_z_dzialaniem(sub: str, opcja: str) -> bool:
    """Opcja, z którą odczyt gita uruchamia program albo pisze do pliku. Git przyjmuje też skrót długiej opcji
    (`--open=program`), a `git grep` kilka krótkich razem (`-nOprogram`)."""
    if opcja.startswith("--"):
        nazwa = opcja.split("=", 1)[0]
        return any(opcja.startswith(p) or (len(nazwa) > 2 and p.startswith(nazwa))
                   for p in ("--output", "--open-files-in-pager", "--ext-diff"))
    # po -e, -f, -A, -B, -C i -m reszta słowa jest wartością tej opcji
    return opcja.startswith("-O") or (sub == "grep" and re.match(r"-[^efABCmO]*O", opcja) is not None)


def _git_odczyt(teksty: List[Optional[str]]) -> bool:
    i = 0
    while i < len(teksty) and (teksty[i] or "").startswith("-"):
        o = teksty[i]
        if o == "-C":
            i += 2
            continue
        if o in ("--no-pager", "-P", "--no-optional-locks", "--version", "--help"):
            i += 1
            continue
        return False                # -c, --git-dir, --work-tree, --exec-path…: mogą wykonać kod albo zmienić repo
    if i >= len(teksty):
        return True
    sub, reszta = teksty[i], teksty[i + 1:]
    if sub is None or any(r is None or _git_opcja_z_dzialaniem(sub, r) for r in reszta):
        return False
    if sub in _GIT_ODCZYT:
        return True
    if sub == "branch":                           # bez nazwy (nazwa = nowa gałąź)
        return all(r in _GIT_BRANCH_ODCZYT or r.startswith(("--contains", "--merged", "--no-merged", "--format",
                                                            "--sort", "--points-at")) for r in reszta)
    if sub == "remote":
        return not reszta or all(r in ("-v", "--verbose") for r in reszta) or reszta[0] in ("show", "get-url")
    if sub == "tag":
        return not reszta or reszta[0] in ("-l", "--list", "-n")
    if sub == "config":
        return any(r in ("--get", "--get-all", "--get-regexp", "--list", "-l", "--get-urlmatch") for r in reszta)
    if sub == "stash":
        return bool(reszta) and reszta[0] in ("list", "show")
    if sub == "worktree":
        return bool(reszta) and reszta[0] == "list"
    if sub == "reflog":
        return not reszta or reszta[0] == "show"
    return False


def _klasyfikuj(prog: str, goly: bool, argi: List[_Arg]) -> Tuple[str, List[_Arg], bool]:
    """(rodzaj, cele zapisu, nieznane): rodzaj = odczyt | plikowe | zapis (odczyt z zapisem do pliku) | cd | stan | inne."""
    teksty = [a.plaski for a in argi]
    if not goly:                                  # ./skrypt, /usr/bin/x: nie wiemy, co to jest
        return "inne", [], False
    if prog in ("cd", "pushd", "popd"):
        return "cd", [], False
    if prog in _STAN_POWLOKI:
        return "stan", [], False
    if prog == "command":
        return ("odczyt" if teksty[:1] in (["-v"], ["-V"]) else "inne"), [], False
    if prog == "env":
        return ("odczyt" if not argi else "inne"), [], False
    if len(teksty) == 1 and teksty[0] in _WERSJA:
        return "odczyt", [], False
    if prog == "git":
        return ("odczyt" if _git_odczyt(teksty) else "inne"), [], False
    if prog == "find":
        return ("inne" if any(t is None or t in _FIND_ZAPIS for t in teksty) else "odczyt"), [], False
    if prog == "rg":
        return ("inne" if any(t is None or t.startswith("--pre") for t in teksty) else "odczyt"), [], False
    if prog == "sort":
        if any(t is None or t.startswith("--compress-program") for t in teksty):
            return "inne", [], False
        _, wart, niez = _opcje(argi, "otkSTy", {"--output", "--key", "--buffer-size", "--temporary-directory",
                                                "--field-separator", "--parallel", "--files0-from", "--batch-size"})
        cele = wart.get("o", []) + wart.get("--output", [])
        return ("zapis" if cele else "odczyt"), cele, niez
    if prog == "uniq":                            # uniq WEJŚCIE WYJŚCIE: drugi argument to plik wyniku
        poz, _, niez = _opcje(argi, "fsw", {"--skip-fields", "--skip-chars", "--check-chars", "--group",
                                            "--all-repeated"})
        return ("zapis" if len(poz) >= 2 else "odczyt"), poz[1:2], niez
    if prog == "date":
        return ("inne" if any(t is None or t == "-s" or t.startswith("--set") for t in teksty) else "odczyt"), [], False
    if prog == "hostname":
        return ("inne" if any(t is None or not t.startswith("-") for t in teksty) else "odczyt"), [], False
    if prog == "sed":
        return _sed(argi)
    if prog in _PLIKOWE:
        cele, niez = _plikowe(prog, argi)
        return ("plikowe" if cele or niez else "odczyt"), cele, niez       # `tee` bez plików pisze tylko na ekran
    if prog in _ODCZYT:
        if prog in _ODCZYT_ZAKAZANE_OPCJE:
            litery, dlugie = _ODCZYT_ZAKAZANE_OPCJE[prog]
            for t in teksty:
                if t is None or t.startswith(dlugie) or (t.startswith("-") and not t.startswith("--")
                                                         and any(c in litery for c in t[1:])):
                    return "inne", [], False
        return "odczyt", [], False
    return "inne", [], False


@dataclass
class _Analiza:
    cele: List[Tuple[str, Optional[List[str]]]] = field(default_factory=list)   # (pokaz, ścieżki albo None)
    inne: List[str] = field(default_factory=list)                              # programy spoza listy
    nieznane: bool = False
    tylko_odczyt: bool = True


def _jedno_slowo(slowo: _Slowo, wartosci: Any) -> bool:
    return len(slowo.czesci) == 1 and slowo.czesci[0][0] == "u" and slowo.czesci[0][1] in wartosci


def _program_i_opcje(nazwa: str, argi: List[_Arg]) -> Tuple[str, List[_Arg]]:
    """Jedno rozpoznanie programu dla odczytu, zapisu i polecenia pod owijką."""
    if "/" in nazwa:
        podzial = _windows.program_z_opcjami(nazwa, _Arg("", ""))
        if podzial and (argi or ":" in podzial[1].pokaz):
            nazwa, opcje = podzial
            argi = [opcje, *argi]
    return _nazwa_programu(nazwa), argi


def _analizuj_terminal(polecenie: str, cwd0: Optional[str], dom: str, kasowania: Optional[List["_Kasowanie"]] = None,
                       glebokosc: int = 0, jezyk: str = "") -> _Analiza:
    """Cele zapisu, programy spoza listy tylko do odczytu i to, czego nie da się ocenić; cwd idzie za `cd`.
    `kasowania`: lista, do której strażnik kasowania zbiera usunięcia i nadpisania (także z $(…), bash -c, python -c,
    cmd /c, powershell -c i heredoców); `glebokosc` liczy te zagnieżdżenia, a `jezyk` mówi, czyj to kod."""
    a = _Analiza()
    ps = jezyk == _windows.POWERSHELL
    # wpisy polecenia nadrzędnego rozstrzyga jego treść, a nie kod z `iex` albo `cmd /c`
    wczesniejsze = len(kasowania) if jezyk and kasowania is not None else 0
    if len(polecenie) > _MAX_POLECENIA:
        a.nieznane, a.tylko_odczyt = True, False
        if kasowania is not None:
            _kasowanie_nierozebrane(polecenie, "polecenie za długie, żeby je rozebrać", kasowania)
        return a
    try:
        polecenia, zlozone = (_rozbierz_windows(polecenie, jezyk), True) if jezyk else _rozbierz(polecenie)
    except _Skladnia as e:
        a.nieznane, a.tylko_odczyt = True, False
        if kasowania is not None:
            _kasowanie_nierozebrane(polecenie, f"polecenia nie da się rozebrać ({e})", kasowania)
        return a
    a.nieznane = zlozone
    filtr = _filtr_hermesa()
    cwd: Optional[str] = cwd0
    zmienne: Dict[str, Optional[str]] = {"PWD": cwd0}
    if jezyk:
        zmienne["USERPROFILE"] = _dom_powloki(dom)
    w_potoku = False
    odlozone: List[Optional[str]] = []        # katalogi z pushd w cmd i PowerShellu
    for p in polecenia:
        p.z_potoku = w_potoku
        if kasowania is not None and not jezyk:       # cmd i PowerShell oddają treść nawiasów jako osobne polecenia
            _kasowania_podstawien(p, cwd, dom, kasowania, glebokosc)
        slowa = list(p.slowa)
        przypisania: List[_Slowo] = []
        while not jezyk and slowa and slowa[0].czesci[0][0] == "u" and _PRZYPISANIE.match(slowa[0].czesci[0][1]):
            przypisania.append(slowa.pop(0))
        for s in przypisania:                 # X=… przed poleceniem albo samo: groźna zmienna zmienia programy
            if _ZMIENNE_GROZNE.match(_PRZYPISANIE.match(s.czesci[0][1]).group(1)):
                a.nieznane = True
        while slowa and _jedno_slowo(slowa[0], _KLUCZOWE | {"{", "}"}):
            if not _jedno_slowo(slowa[0], {"{", "}"}):
                a.nieznane = True             # if/for/while/case…: pętli i warunków nie śledzimy
            if _jedno_slowo(slowa[0], _NAGLOWKI):
                slowa = []                    # `for x in …`, `case … in`, `function f`: to nie polecenie
                break
            slowa.pop(0)
        if ps and slowa and slowa[0].surowe().lower() == "return":
            slowa.pop(0)
        cele: List[_Arg] = []
        rodzaj = "pusty"
        if not slowa:
            for s in przypisania:             # X=wartość bez polecenia: zmienna powłoki na dalszą część polecenia
                surowy = s.czesci[0][1]
                m = _PRZYPISANIE.match(surowy)
                reszta = _Slowo([("u", surowy[m.end():])] + s.czesci[1:])
                zmienne[m.group(1)] = None if m.group(0).endswith("+=") else _plaski(reszta, zmienne, dom)
        else:
            if ps:
                for m in _ZAPIS_NET.finditer(slowa[0].surowe()):
                    cel = _z_domem_ps(m.group(1), dom)
                    # Lokalizacja dostawcy PowerShella i katalog procesu .NET mogą się różnić.
                    for baza in (cwd0, cwd) if cwd != cwd0 and not os.path.isabs(cel) else (cwd0,):
                        a.cele.append((_maskuj(m.group(1))[:120], _sciezki_celu(cel, baza, dom)))
                    a.tylko_odczyt = False
            nazwa = _plaski(slowa[0], zmienne, dom)
            if nazwa is None:
                rodzaj = "inne"
                a.inne.append(_maskuj(slowa[0].surowe())[:40])
                a.nieznane = True
            else:
                goly = not re.search(r"[\\/]", nazwa)
                argi = [x for s in slowa[1:] for x in _argumenty(s, zmienne, dom, filtr)]
                prog, argi = _program_i_opcje(nazwa, argi)
                if jezyk:
                    prog, argi = _windows.przejscie(jezyk, prog, argi)
                rodzaj, cele, niez = _klasyfikuj(prog, goly, argi)
                if jezyk:                     # `cp` i `mkdir` mają tu inne parametry niż w Uniksie
                    cele = _zapisy_windows(prog, argi, jezyk, dom)
                if kasowania is not None:
                    wewnatrz = _kasowania_polecenia(prog, argi, p, cwd, dom, kasowania, glebokosc)
                    if wewnatrz:              # zapis z `bash -c` i `eval` ma te same granice co zapis wprost
                        a.cele += wewnatrz
                        a.tylko_odczyt = False
                a.nieznane = a.nieznane or niez
                if rodzaj == "inne":
                    a.inne.append(_maskuj(prog)[:40])
                elif rodzaj == "stan":
                    for x in argi:
                        t = x.plaski
                        if t is None:
                            a.nieznane = True
                            continue
                        m = _PRZYPISANIE.match(t)
                        nazwa_zm = m.group(1) if m else (t if prog in ("unset", "export", "declare", "typeset",
                                                                       "local", "readonly") else "")
                        if nazwa_zm and _ZMIENNE_GROZNE.match(nazwa_zm):
                            a.nieznane = True
                        if prog == "set" and (t in ("allexport", "-a") or re.fullmatch(r"-[a-zA-Z]*a[a-zA-Z]*", t)):
                            a.nieznane = True     # set -a: każde przypisanie trafia do środowiska programów
                        if m and prog != "unset":
                            zmienne[m.group(1)] = None if m.group(0).endswith("+=") else t[m.end():]
                        elif prog == "unset" and t:
                            zmienne[t] = None
                elif rodzaj == "cd" and (ps or (p.lacznik in ("", ";", "&&", "||", "\n") and not w_potoku)):
                    # w PowerShellu zmiana katalogu w potoku i w bloku { } zostaje po nich
                    cel_cd = argi[0].plaski if argi else None
                    if prog == "pushd":
                        odlozone.append(cwd)
                    if prog == "popd" and jezyk:
                        cwd = odlozone.pop() if odlozone else None
                    elif prog == "popd" or cel_cd == "-" or (not argi and w_potoku):
                        cwd = None
                    elif not argi:
                        if jezyk != _windows.CMD:              # `cd` bez celu w cmd tylko wypisuje katalog
                            cwd = _realna(dom, None)
                    elif (os.environ.get("CDPATH") and cel_cd and not os.path.isabs(_z_msys(cel_cd))
                          and not cel_cd.startswith((".", "~"))):
                        cwd = None            # CDPATH: `cd x` może trafić w zupełnie inny katalog
                    else:
                        sc = _sciezki_arg(argi[0], cwd, dom)
                        cwd = sc[0] if sc and len(sc) == 1 else None
                    zmienne["PWD"] = cwd
        for op, cel in p.przekierowania:
            if op not in _ZAPISUJACE:
                continue
            t = cel.zwykle()
            if op == ">&" and t is not None and (t.isdigit() or t == "-"):
                continue                      # >&2, >&-: deskryptor, nie plik
            if kasowania is not None and op in _NADPISUJACE:
                for x in _argumenty(cel, zmienne, dom, filtr):
                    _dodaj_cel(kasowania, x, cwd, dom, f"przekierowanie {op}", "oproznij",
                               pusto=_bez_tresci(slowa, zmienne, dom))
            cele += _argumenty(cel, zmienne, dom, filtr)
        if jezyk:                             # `> nul` i `> $null` to nie plik
            cele = [x for x in cele if (x.plaski or x.pokaz).lower() not in ("nul", "nul:", "$null")]
        zapisy = [(cel.pokaz, _sciezki_arg(cel, cwd, dom)) for cel in cele]
        zapisy = [(pokaz, s) for pokaz, s in zapisy if s != []]      # /dev/null, '' to nie zapis
        if rodzaj not in ("odczyt", "cd", "stan", "pusty") or zapisy:
            a.tylko_odczyt = False
        a.cele += zapisy
        w_potoku = p.lacznik in ("|", "|&")
    if a.nieznane:
        a.tylko_odczyt = False
    if kasowania is not None:
        _zabijanie_z_potoku(polecenie, kasowania, jezyk, wczesniejsze)
    return a


# ------------------------------------------------------------------------------------------------ strażnik kasowania
# Masowe kasowanie i niszczenie danych blokujemy w każdym trybie: z człowiekiem (pytaj, projekt), bez niego (karta,
# cron, -q, podagent) i pod YOLO, przed resztą oceny, bez pytania i bez omijania przez command_allowlist albo zgodę
# „zawsze”. Hermes łapie sam tylko część form (tools/approval_detection.py: detect_dangerous_command pyta o rm -r,
# find -delete, git reset --hard bez -C, git clean -f, git push --force, python -c; twarda blokada detect_hardline_command
# tylko dla /, katalogów systemowych, samego ~ i mkfs), a pod YOLO, przy approvals.mode: off, po zgodzie „zawsze” albo
# zgodzie strażnika smart przepuszcza je bez człowieka. rsync --delete, truncate, git push --mirror, git -C … reset
# --hard i unlink nie są dla Hermesa groźne wcale.

_NADPISUJACE = frozenset({">", ">|", "&>", ">&"})
# katalogi, w których nie szukamy zagnieżdżonych repozytoriów git (wyniki budowania i zależności: duże, odtwarzalne)
_WYNIKI_BUDOWANIA = frozenset({"node_modules", "dist", "build", ".svelte-kit", "__pycache__", ".next", ".nuxt",
                               ".turbo", ".parcel-cache", ".pytest_cache", ".mypy_cache", ".ruff_cache", ".tox",
                               ".nox", "coverage", "htmlcov", "target", ".gradle", ".venv", "venv", ".cache"})
# tyle najwyżej trwa w jednym wywołaniu szukanie repozytoriów w kasowanych drzewach; drzewa niesprawdzonego do końca nie
# przepuszczamy (hak dłuższy niż 30 s Hermes blokuje i wycisza)
_SKAN_CZAS_S = 6.0
_MAX_ZAGNIEZDZEN = 4              # $(…), bash -c, python -c z os.system… w sobie
_POWLOKI = frozenset({"sh", "bash", "zsh", "dash", "ksh", "ash", "mksh", "yash"})
_PYTHON = re.compile(r"^(?:python|pypy|py)(?:\d+(?:\.\d+)*)?w?$")
_INNE_JEZYKI = {"node": ("-e", "--eval", "-p", "--print"), "bun": ("-e", "--eval", "-p", "--print"),
                "deno": ("eval",), "perl": ("-e", "-E"), "ruby": ("-e",), "php": ("-r",)}
_KASUJACE_PROGRAMY = frozenset({"rm", "shred", "unlink"})
# kasowanie w PowerShellu (`Remove-Item` i skróty) i w cmd (`del`, `rd`)
_KASUJACE_WINDOWS = frozenset({"remove-item", "del", "erase", "rd"})
_FORMATUJACE = re.compile(r"^(?:mkfs(?:\..+)?|mke2fs|mkswap|wipefs|blkdiscard|mkntfs|mkdosfs|newfs(?:_.+)?)$")
# owijki, pod którymi działa inny program: (krótkie opcje z wartością, długie opcje z wartością, ile pozycyjnych
# argumentów owijki przed programem)
_OWIJKI: Dict[str, Tuple[str, Tuple[str, ...], int]] = {
    "sudo": ("ugCDhprtUT", ("--user", "--group", "--chdir", "--host", "--prompt", "--role", "--type", "--other-user",
                            "--close-from", "--command-timeout"), 0),
    "doas": ("uC", (), 0), "env": ("uCS", ("--unset", "--chdir", "--split-string"), 0),
    "nice": ("n", ("--adjustment",), 0), "ionice": ("cnpPu", ("--class", "--classdata", "--pid", "--pgid", "--uid"), 0),
    "nohup": ("", (), 0), "time": ("fo", ("--format", "--output"), 0), "exec": ("a", (), 0), "builtin": ("", (), 0),
    "command": ("", (), 0), "stdbuf": ("ioe", ("--input", "--output", "--error"), 0), "setsid": ("", (), 0),
    "chronic": ("", (), 0), "unbuffer": ("", (), 0), "busybox": ("", (), 0), "catchsegv": ("", (), 0),
    "timeout": ("sk", ("--signal", "--kill-after"), 1), "flock": ("wE", ("--timeout", "--conflict-exit-code"), 1),
    "taskset": ("", (), 1), "chrt": ("", (), 1),
    "xargs": ("adEILnPs", ("--arg-file", "--delimiter", "--eof", "--replace", "--max-lines", "--max-args",
                           "--max-procs", "--max-chars", "--process-slot-var"), 0),
}
_URUCHAMIACZE = frozenset({"uv", "poetry", "pipenv", "pdm", "rye", "hatch"})       # `uv run python -c …`
_URUCHAMIACZE_Z_WARTOSCIA = frozenset({"--with", "--python", "-p", "--directory", "-C", "--project", "-P",
                                       "--package", "--extra", "--group", "--env-file", "--index", "-e", "--env"})
_FIND_NAZWY = frozenset({"-name", "-iname", "-path", "-ipath", "-wholename", "-iwholename", "-regex", "-iregex",
                         "-lname", "-ilname"})
_FIND_FILTRY = frozenset({"-newer", "-anewer", "-cnewer", "-mtime", "-mmin", "-atime", "-amin", "-ctime", "-cmin",
                          "-size", "-user", "-group", "-uid", "-gid", "-perm", "-links", "-inum", "-samefile", "-used",
                          "-newermt", "-newerct", "-newerat", "-fstype"})
_FIND_FILTRY_BEZ_WARTOSCI = frozenset({"-empty", "-nouser", "-nogroup", "-executable", "-readable", "-writable"})
_FIND_Z_WARTOSCIA = frozenset({"-maxdepth", "-mindepth", "-type", "-xtype", "-printf", "-fprint", "-fprintf",
                               "-fprint0", "-fls", "-regextype", "-D"})
_RSYNC_Z_WARTOSCIA = frozenset({
    "-e", "--rsh", "--rsync-path", "--exclude", "--include", "--filter", "-f", "--files-from", "--exclude-from",
    "--include-from", "--link-dest", "--compare-dest", "--copy-dest", "--backup-dir", "--suffix", "--chmod", "--chown",
    "--usermap", "--groupmap", "--log-file", "--log-file-format", "--partial-dir", "--temp-dir", "-T", "--timeout",
    "--contimeout", "--port", "--password-file", "--bwlimit", "--max-size", "--min-size", "--max-delete",
    "--out-format", "--info", "--debug", "-B", "--block-size", "-M", "--remote-option", "--iconv", "--checksum-choice",
    "--compress-choice", "--compress-level", "--skip-compress", "--modify-window", "--sockopts", "--outbuf",
    "--stop-after", "--stop-at", "--write-batch", "--only-write-batch", "--read-batch", "--protocol", "--address",
    "--checksum-seed", "--copy-as", "--early-input"})
# słowa, po których w poleceniu, którego nie umiemy rozebrać, widać kasowanie
_KASUJACE_RE = re.compile(
    r"(?<![\w.-])(?:rm|shred|unlink|truncate|wipefs|mkfs(?:\.\w+)?|rmtree|removedirs|rm_rf|rmSync)(?![\w-])"
    r"|(?<![\w-])-delete\b|--del(?:ete)?\b|\bgit\b[^\n]*?\b(?:clean|reset|push)\b|\bdd\b[^\n]*?\bof="
    r"|(?i:\bRemove-Item\b|\b(?:rd|rmdir|del|erase)\s+//?[sqf]\b|(?<![\w./\\-])(?:rd|rmdir|del|erase)//?[sqf]\b)")
_OBCE_KASOWANIE = re.compile(
    r"(?:\.(?:rmSync|rmdirSync|rm|rmdir)\b|\brimraf(?:\.sync)?|\bFileUtils\.(?:rm_rf|rm_r|remove_dir|"
    r"remove_entry(?:_secure)?)|\brmtree|\bremove_tree|\bDeno\.remove)\s*\(?\s*(?:(['\"])([^'\"\n]*)\1)?")
_PY_SCIEZKI = frozenset({"Path", "PurePath", "PosixPath", "WindowsPath", "PurePosixPath", "PureWindowsPath", "fspath",
                         "str", "abspath", "realpath", "normpath", "expanduser", "join"})
_PY_METODY = frozenset({"expanduser", "resolve", "absolute", "as_posix", "__fspath__", "__str__"})
_PY_POWLOKA = frozenset({"system", "popen", "run", "call", "check_call", "check_output", "Popen", "getoutput",
                         "getstatusoutput"})


@dataclass
class _Kasowanie:
    """Jedno usunięcie albo nadpisanie znalezione w poleceniu, kodzie albo zapisie pliku; także zabicie pracownika
    karty (rodzaj `zabij`: strażnik pracowników kart) albo `xargs kill` o celach z potoku (`zabij_xargs`)."""
    forma: str                       # jak kasuje (do komunikatu): rm -rf, find -delete, rmtree (Python), git clean…
    rodzaj: str                      # usun | zawartosc | filtr | plik | oproznij | repo | urzadzenie | xargs | zabij…
    sciezki: Optional[List[str]]     # rzeczywiste ścieżki; None = nie wiadomo (zmienna, $(…), nieznany katalog)
    pokaz: str                       # argument do komunikatu
    rekurencyjne: bool = False
    wymuszone: bool = False
    pusto: bool = False              # oproznij: po zmianie plik na pewno jest pusty
    uwaga: str = ""                  # powód, gdy celu nie da się ustalić (zabij: powód blokady)
    karta: str = ""                  # zabij: karta kanbana zabijanego pracownika, gdy wiadomo


@dataclass
class _Krytyczne:
    """Miejsca, których nie wolno skasować hurtem (klucze do porównań + opis do komunikatu)."""
    cale: List[Tuple[str, str]]       # chronione w całości: samo miejsce i wszystko nad nim
    wnetrze: List[Tuple[str, str]]    # chronione całe i w środku: także pojedyncze pliki
    jarvo: List[Tuple[str, str]]      # dane i kod Jarva: w środku bez kasowania drzew i nadpisywania plików
    robocze: List[str]                # wyjątki w danych Jarva: skarbiec, misje, katalogi kart, HOME terminala
    jednorazowe: List[str]            # katalogi tymczasowe i kart: repozytoria git w nich nie są chronione
    konfig_k: Optional[str] = None
    # pojedynczy plik w danych Jarva wolno usunąć tylko tu: robocze wyżej i katalogi robocze profili (ROBOCZE_PROFILU)
    robocze_plikow: List[str] = field(default_factory=list)
    termin: float = 0.0               # do kiedy (time.monotonic) wolno szukać repozytoriów w kasowanych drzewach


def _domy() -> List[str]:
    """Katalogi domowe: HOME terminala (przy terminal.home_mode: profile w danych Jarva) i właściciela."""
    wynik: List[str] = []
    for d in (_dom(), os.path.expanduser("~"), os.environ.get("HOME", ""), os.environ.get("USERPROFILE", "")):
        r = _realna(d, None) if d else None
        if r and r not in wynik:
            wynik.append(r)
    return wynik


def _tymczasowe() -> List[str]:
    """Katalogi tymczasowe (istniejące), w których klon repozytorium można skasować."""
    wynik: List[str] = []
    for d in (tempfile.gettempdir(), os.environ.get("TMPDIR", ""), "/tmp", "/var/tmp"):
        r = _realna(d, None) if d else None
        if r and os.path.isdir(r) and r not in wynik:
            wynik.append(r)
    return wynik


def _krytyczne(m: _Miejsca) -> _Krytyczne:
    cale: List[Tuple[str, str]] = []
    wnetrze: List[Tuple[str, str]] = []
    jarvo: List[Tuple[str, str]] = []

    def dodaj(lista: List[Tuple[str, str]], sciezka: Any, opis: str) -> None:
        k = _k_realny(sciezka)
        if k and all(k != x for x, _ in lista):
            lista.append((k, opis))

    for d in _domy():
        dodaj(cale, d, "katalog domowy")
        for nazwa in ("dev", "strony", "jarvo-testy"):
            dodaj(cale, os.path.join(d, nazwa), f"~/{nazwa}")
        for nazwa in (".ssh", ".config", ".phoneuse"):
            dodaj(wnetrze, os.path.join(d, nazwa), f"~/{nazwa}")
        for sciezka in (os.path.join(d, ".local", "share", "jarvo"), os.path.join(d, ".jarvo")):
            dodaj(jarvo, sciezka, "dane Jarva")
    if os.environ.get("LOCALAPPDATA"):
        dodaj(jarvo, os.path.join(os.environ["LOCALAPPDATA"], "Jarvo"), "dane Jarva")
    home = _hermes_home()
    korzen = _korzen_danych(home)
    for sciezka in (home, korzen, os.environ.get("JARVO_ROOT"), os.environ.get("HERMES_SRC")):
        dodaj(jarvo, sciezka, "dane Jarva")
    ws = korzen / "jarvo" / "workspaces"
    for sciezka, opis in ((m.wiedza, "skarbiec wiedzy"), (m.misje, "misje"), (ws, "katalogi robocze kart")):
        dodaj(cale, sciezka, opis)
    for r, _ in list(jarvo):                     # układ instalacji (<korzeń>/dane/jarvo/…), gdy HERMES_HOME jest inny
        for dane in (os.path.join(r, "dane", "jarvo"), os.path.join(r, "jarvo")):
            for nazwa, opis in (("knowledge", "skarbiec wiedzy"), ("missions", "misje"),
                                ("workspaces", "katalogi robocze kart")):
                if os.path.isdir(os.path.join(dane, nazwa)):
                    dodaj(cale, os.path.join(dane, nazwa), opis)
    robocze = [k for k, _ in cale if any(_wewnatrz(k, j) for j, _ in jarvo)]
    jednorazowe = [k for k in (_k_realny(t) for t in _tymczasowe()) if k] + \
        [k for k, opis in cale if opis == "katalogi robocze kart"]
    return _Krytyczne(cale, wnetrze, jarvo, robocze, jednorazowe, m.konfig_k, robocze + list(m.robocze),
                      time.monotonic() + _SKAN_CZAS_S)


def _korzen_repo(p: str) -> Optional[str]:
    """Katalog repozytorium git, w którym leży p (z `.git` w środku albo repozytorium bez drzewa roboczego)."""
    d = p
    for _ in range(64):
        if os.path.lexists(os.path.join(d, ".git")):
            return d
        if os.path.isfile(os.path.join(d, "HEAD")) and os.path.isdir(os.path.join(d, "objects")):
            return d
        wyzej = os.path.dirname(d)
        if wyzej == d:
            return None
        d = wyzej
    return None


def _repo_w_srodku(katalog: str, termin: float) -> Tuple[Optional[str], bool]:
    """(pierwsze repozytorium git w całym drzewie, czy zdążyliśmy przejrzeć wszystko do `termin`); bez dowiązań
    i wyników budowania."""
    kolejka = collections.deque([katalog])
    while kolejka:
        if time.monotonic() >= termin:
            return None, False
        d = kolejka.popleft()
        try:
            with os.scandir(d) as it:
                wpisy = list(it)
        except OSError:
            return None, False
        if any(_skladnik(e.name) == ".git" for e in wpisy):
            return d, True
        for e in wpisy:
            try:
                if e.name in _WYNIKI_BUDOWANIA or not e.is_dir(follow_symlinks=False):
                    continue
            except OSError:
                return None, False
            kolejka.append(e.path)
    return None, True


def _caly_glob(tekst: str) -> bool:
    """Glob, który bierze wszystko w katalogu (`*`, `.*`, `*.*`, `?*`) jako ostatni składnik ścieżki."""
    skl = [c for c in re.split(r"[\\/]+", tekst) if c]
    idx = next((i for i, c in enumerate(skl) if any(ch in c for ch in _ODGLOB)), None)
    return (idx is not None and idx == len(skl) - 1
            and re.fullmatch("\\.?[\ue000\ue001]+(?:\\.[\ue000\ue001]+)?", skl[idx]) is not None)


def _lacze(plaski: str, cwd: Optional[str], dom: str) -> Optional[str]:
    """Ścieżka samego dowiązania (bez rozwiązania ostatniego składnika), gdy cel nim jest: rm kasuje wtedy łącze."""
    nazwa = os.path.basename(plaski.rstrip("/\\"))
    if nazwa in ("", ".", ".."):
        return None
    rodzic = _realna(os.path.dirname(plaski.rstrip("/\\")) or ".", cwd, powloka=True, dom=dom)
    if rodzic is None:
        return None
    sciezka = os.path.join(rodzic, nazwa)
    return sciezka if os.path.islink(sciezka) else None


def _dodaj_cel(wynik: List[_Kasowanie], arg: "_Arg", cwd: Optional[str], dom: str, forma: str, rodzaj: str, *,
               rek: bool = False, wym: bool = False, pusto: bool = False) -> None:
    """Cel kasowania (słowo po rozwinięciu) → _Kasowanie z rzeczywistymi ścieżkami; glob: dopasowania, a glob na
    wszystko w katalogu (albo ze 100 trafieniami) to też skasowanie zawartości tego katalogu."""
    t = arg.tekst
    if t is None:
        wynik.append(_Kasowanie(forma, rodzaj, None, arg.pokaz, rek, wym, pusto))
        return
    if t == "" or t in _URZADZENIA_PUSTE:
        return
    if any(ch in t for ch in _ODGLOB):
        sc = _sciezki_celu(t, cwd, dom)
        if sc is None:
            wynik.append(_Kasowanie(forma, rodzaj, None, arg.pokaz, rek, wym, pusto))
            return
        baza, trafienia = sc[0], sc[1:]
        if rodzaj in ("usun", "zawartosc", "filtr") and (_caly_glob(t) or len(trafienia) >= _MAX_DOPASOWAN):
            wynik.append(_Kasowanie(forma, "zawartosc", [baza], arg.pokaz, True, wym))
        if trafienia:
            wynik.append(_Kasowanie(forma, rodzaj, trafienia, arg.pokaz, rek, wym, pusto))
        return
    plaski = arg.plaski or ""
    if rodzaj in ("usun", "plik") and not plaski.endswith(("/", "\\")):
        lacze = _lacze(plaski, cwd, dom)
        if lacze:
            wynik.append(_Kasowanie(forma, "plik", [lacze], arg.pokaz))
            return
    r = _realna(plaski, cwd, powloka=True, dom=dom)
    wynik.append(_Kasowanie(forma, rodzaj, [r] if r else None, arg.pokaz, rek, wym, pusto))


def _kasowanie_nierozebrane(tekst: str, powod: str, wynik: List[_Kasowanie]) -> None:
    """Polecenie albo kod, którego nie rozbieramy: jeśli widać w nim kasowanie, to kasowanie o nieznanych celach."""
    if _KASUJACE_RE.search(tekst):
        wynik.append(_Kasowanie("kasowanie", "usun", None, _poczatek(tekst, 80), True, True,
                                uwaga=f"{powod}, a widać w nim kasowanie"))


def _zagniezdzone_polecenie(tekst: str, cwd: Optional[str], dom: str, wynik: List[_Kasowanie], glebokosc: int,
                            jezyk: str = "") -> List[Tuple[str, Optional[List[str]]]]:
    """Kasowania z kodu w kodzie idą do `wynik`; oddaje cele jego zapisów (jak _Analiza.cele)."""
    if glebokosc >= _MAX_ZAGNIEZDZEN:
        _kasowanie_nierozebrane(tekst, "polecenie zagnieżdżone zbyt głęboko", wynik)
        return []
    return _analizuj_terminal(tekst, cwd, dom, wynik, glebokosc + 1, jezyk).cele


def _kasowania_podstawien(p: _Polecenie, cwd: Optional[str], dom: str, wynik: List[_Kasowanie],
                          glebokosc: int) -> None:
    """Polecenia w $(…), `…`, <(…) i >(…) (także w przypisaniach i celach przekierowań) wykonują się naprawdę."""
    for slowo in list(p.slowa) + [s for _, s in p.przekierowania]:
        for rodzaj, t in slowo.czesci:
            if rodzaj != "x":
                continue
            if t.startswith(("$(", "<(", ">(")):
                _zagniezdzone_polecenie(t[2:-1], cwd, dom, wynik, glebokosc)
            elif t.startswith("`"):
                _zagniezdzone_polecenie(t[1:-1], cwd, dom, wynik, glebokosc)


def _kod_z_wejscia(p: _Polecenie) -> List[str]:
    """Treść heredoców i here-stringów (<<<) polecenia: dla python3, bash i node to kod."""
    wynik = list(p.heredoki)
    for op, slowo in p.przekierowania:
        if op == "<<<":
            t = slowo.zwykle()
            if t is not None:
                wynik.append(t)
    return wynik


def _bez_tresci(slowa: List[_Slowo], zmienne: Dict[str, Optional[str]], dom: str) -> bool:
    """Czy przekierowanie `>` zapisze pusty plik (`> f`, `: > f`, `true > f`, `cat /dev/null > f`, `echo -n > f`)."""
    if not slowa:
        return True
    nazwa = _plaski(slowa[0], zmienne, dom)
    if nazwa is None:
        return False
    prog = _nazwa_programu(nazwa)
    reszta = [_plaski(s, zmienne, dom) for s in slowa[1:]]
    if prog in (":", "true", "false"):
        return True
    if prog == "cat":
        return bool(reszta) and all(r in _URZADZENIA_PUSTE for r in reszta)
    if prog == "echo":
        return bool(reszta) and all(r == "-n" for r in reszta)
    if prog == "printf":
        return all(r == "" for r in reszta)
    return False


def _kod_powloki(argi: List["_Arg"], p: _Polecenie) -> List["_Arg"]:
    """Kod, który wykona powłoka: pierwsze zwykłe słowo po `-c` (`bash -euo pipefail -c kod`), a bez niego wejście
    (`bash <<EOF`, `bash -s parametr <<EOF`). Skryptu z pliku (`bash plik.sh`) strażnicy nie czytają."""
    argument = z_wejscia = False
    i = 0
    while i < len(argi):
        t = argi[i].plaski
        koniec_opcji = t in ("-", "--")
        if koniec_opcji:
            i += 1
        elif t is None and not argument and not z_wejscia:
            i += 1                                 # `bash $OPCJE -c kod`: nieznane słowo może być opcją
            if i == len(argi):
                return []
            continue
        if koniec_opcji or t is None or not t.startswith(("-", "+")):
            if argument:
                return argi[i:i + 1]
            if not z_wejscia and i < len(argi):
                return []
            break
        if t in ("--rcfile", "--init-file"):
            i += 1
        elif not t.startswith("--"):
            i += t.count("o") + t.count("O")      # `-o pipefail`, `-O extglob`
            if t[0] == "-":
                argument, z_wejscia = argument or "c" in t, z_wejscia or "s" in t
        i += 1
    return [] if argument else [_Arg(kod, _poczatek(kod, 80)) for kod in _kod_z_wejscia(p)]


def _pomin_opcje(argi: List["_Arg"], krotkie: str, dlugie: Tuple[str, ...], *, przypisania: bool = False,
                 katalog: Tuple[str, str] = ("", "")) -> Tuple[int, Optional["_Arg"]]:
    """Indeks pierwszego argumentu po opcjach owijki (z wartościami opcji, `--` i przypisaniami env) i wartość opcji
    `katalog`, która zmienia katalog programu: `-C kat`, `-Ckat`, `-iC kat`, `--chdir kat`, `--chdir=kat`."""
    i = 0
    cel: Optional[_Arg] = None
    while i < len(argi):
        a = argi[i]
        t = a.plaski
        if t is None:
            if not a.pokaz.startswith("-"):
                return i, cel
            t = a.pokaz                            # `-C$X`: wartości nie znamy, ale to dalej opcja
        if przypisania and _PRZYPISANIE.match(t):
            i += 1
            continue
        if t == "--":
            return i + 1, cel
        if not t.startswith("-") or t == "-":
            return i, cel
        if t.startswith("--"):
            if t == katalog[1]:
                cel = argi[i + 1] if i + 1 < len(argi) else None
            elif katalog[1] and t.startswith(katalog[1] + "="):
                cel = _reszta(a, len(katalog[1]) + 1)
            i += 2 if (t in dlugie and "=" not in t) else 1
            continue
        i += 1
        for j, litera in enumerate(t[1:], start=1):
            if litera in krotkie:
                osobno = not t[j + 1:]
                if litera == katalog[0]:
                    cel = _reszta(a, j + 1) if not osobno else argi[i] if i < len(argi) else None
                i += osobno
                break
    return i, cel


def _reszta(a: "_Arg", ile: int) -> "_Arg":
    """Argument bez pierwszych `ile` znaków; nieznany zostaje nieznany."""
    return _Arg(None if a.tekst is None else a.tekst[ile:], a.pokaz[ile:])


def _za_uruchamiaczem(prog: str, argi: List["_Arg"]) -> Optional[Tuple[int, Optional["_Arg"]]]:
    """Miejsce programu w `uv run program`, także za opcjami przed `run`, i katalog, który zmieniają te opcje."""
    run, cel, i = False, None, 0
    while i < len(argi):
        a = argi[i]
        t = a.plaski if a.plaski is not None else a.pokaz
        if not run and t == "run":
            run, i = True, i + 1
            continue
        if not t.startswith("-"):
            break
        if t == "--directory" or (t == "-C" and prog == "poetry"):
            cel = argi[i + 1] if i + 1 < len(argi) else None
        elif t.startswith("--directory="):
            cel = _reszta(a, len("--directory="))
        elif t.startswith("-C") and prog == "poetry":
            cel = _reszta(a, 2)
        i += 2 if t in _URUCHAMIACZE_Z_WARTOSCIA else 1
    return (i, cel) if run else None


def _bez_owijek(prog: str, argi: List["_Arg"], cwd: Optional[str], dom: str
                ) -> Tuple[str, List["_Arg"], Optional[str], bool]:
    """Program spod sudo, env, nice, timeout, xargs, `uv run`…: (program, argumenty, katalog, czy spod xargs)."""
    xargs = False
    for _ in range(8):
        uruchamiacz = _za_uruchamiaczem(prog, argi) if prog in _URUCHAMIACZE else None
        if uruchamiacz:
            i, katalog = uruchamiacz
        elif prog in _OWIJKI:
            if prog == "command" and argi and argi[0].plaski in ("-v", "-V"):
                return "", [], cwd, xargs
            krotkie, dlugie, pozycyjne = _OWIJKI[prog]
            xargs = xargs or prog == "xargs"
            i, katalog = _pomin_opcje(argi, krotkie, dlugie, przypisania=prog in ("env", "sudo", "doas"),
                                      katalog={"env": ("C", "--chdir"), "sudo": ("D", "--chdir")}.get(prog, ("", "")))
            i += pozycyjne
        else:
            break
        if katalog is not None:                      # program za owijką liczy ścieżki od tego katalogu
            sc = _sciezki_arg(katalog, cwd, dom)
            cwd = sc[0] if sc and len(sc) == 1 else None
        if i >= len(argi) or argi[i].plaski is None:
            return "", [], cwd, xargs
        prog, argi = _program_i_opcje(argi[i].plaski, argi[i + 1:])
    return prog, argi, cwd, xargs


def _rm(argi: List["_Arg"], cwd: Optional[str], dom: str, wynik: List[_Kasowanie]) -> None:
    """rm: flagi w dowolnej kolejności, także po celach (GNU) i w długiej postaci; -r/-R/--recursive, -f/--force."""
    rek = wym = po_kreskach = False
    cele: List[_Arg] = []
    for a in argi:
        t = a.plaski
        if t is None or po_kreskach or t == "-" or not t.startswith("-"):
            cele.append(a)
        elif t == "--":
            po_kreskach = True
        elif t.startswith("--"):
            rek = rek or t == "--recursive"
            wym = wym or t == "--force"
        else:
            rek = rek or "r" in t or "R" in t
            wym = wym or "f" in t
    forma = "rm -" + ("r" if rek else "") + ("f" if wym else "") if (rek or wym) else "rm"
    for a in cele:
        _dodaj_cel(wynik, a, cwd, dom, forma, "usun" if rek else "plik", rek=rek, wym=wym)


def _czysty_wzorzec(v: Optional[str]) -> bool:
    """Wzorzec find, który pasuje do wszystkiego (`*`, `.*`, `*.*`; dla -regex `.*`)."""
    return v is not None and (re.fullmatch(r"\.?[*?]+(?:\.[*?]+)?", v) is not None or v in (".*", ".+", "^.*$"))


def _find(argi: List["_Arg"], cwd: Optional[str], dom: str, wynik: List[_Kasowanie]) -> None:
    """find … -delete / -exec rm: bez zawężenia (nazwa, czas, rozmiar) kasuje całe drzewo od punktu startu."""
    i = 0
    while i < len(argi) and argi[i].plaski in ("-H", "-L", "-P") or (i < len(argi)
                                                                     and (argi[i].plaski or "").startswith("-O")):
        i += 1
    starty: List[_Arg] = []
    while i < len(argi) and not ((argi[i].plaski or "x")[0] in "-(!)" or argi[i].plaski == ","):
        starty.append(argi[i])
        i += 1
    wyr = argi[i:]
    kasuje = rek = filtr = negacja = False
    j = 0
    while j < len(wyr):
        t = wyr[j].plaski
        if t == "-delete":
            kasuje = True
        elif t in ("-exec", "-execdir", "-ok", "-okdir"):
            k = j + 1
            while k < len(wyr) and wyr[k].plaski not in (";", "+"):
                k += 1
            polecenie = wyr[j + 1:k]
            nazwa = _nazwa_programu(polecenie[0].plaski or "") if polecenie else ""
            tekst = " ".join(a.plaski or a.pokaz for a in polecenie)
            if nazwa in _KASUJACE_PROGRAMY or (nazwa in _POWLOKI and _KASUJACE_RE.search(tekst)):
                kasuje = True
                rek = rek or any(re.fullmatch(r"-[a-zA-Z]*[rR][a-zA-Z]*|--recursive", a.plaski or "")
                                 for a in polecenie[1:])
            j = k
        elif t in ("!", "-not", "-o", "-or"):
            negacja = True
        elif t in _FIND_NAZWY:
            filtr = filtr or not _czysty_wzorzec(wyr[j + 1].plaski if j + 1 < len(wyr) else None)
            j += 1
        elif t in _FIND_FILTRY:
            filtr = True
            j += 1
        elif t in _FIND_FILTRY_BEZ_WARTOSCI:
            filtr = True
        elif t in _FIND_Z_WARTOSCIA:
            j += 1
        j += 1
    if not kasuje:
        return
    rodzaj = "filtr" if filtr and not negacja else "usun"
    forma = "find -delete" if not rek else "find -exec rm -r"
    for a in starty or [_Arg(".", ".")]:
        _dodaj_cel(wynik, a, cwd, dom, forma, rodzaj, rek=True, wym=True)


def _rsync(argi: List["_Arg"], cwd: Optional[str], dom: str, wynik: List[_Kasowanie]) -> None:
    """rsync --delete (--del, --delete-*): kasuje w katalogu docelowym wszystko, czego nie ma w źródle."""
    teksty = [a.plaski for a in argi]
    if not any(t and (t == "--del" or t.startswith("--delete")) for t in teksty):
        return
    poz: List[_Arg] = []
    i = 0
    while i < len(argi):
        t = teksty[i]
        if t is not None and t.startswith("-"):
            i += 2 if (t in _RSYNC_Z_WARTOSCIA and "=" not in t) else 1
            continue
        poz.append(argi[i])
        i += 1
    if len(poz) < 2:
        return
    cel, zrodla = poz[-1], poz[:-1]
    if cel.plaski is not None and (re.match(r"^[^/\\]*:", cel.plaski) and not re.match(r"^[A-Za-z]:[\\/]",
                                                                                         cel.plaski)):
        return                                    # host:ścieżka, rsync://: kasuje na innym komputerze
    for z in zrodla:
        zt = z.plaski
        if cel.tekst is None or zt is None or zt.endswith(("/", "\\", "/.")) or zt == ".":
            efekt = _Arg(cel.tekst, cel.pokaz)
        else:
            efekt = _Arg(cel.tekst.rstrip("/\\") + "/" + re.split(r"[\\/:]", zt.rstrip("/\\"))[-1], cel.pokaz)
        _dodaj_cel(wynik, efekt, cwd, dom, "rsync --delete", "zawartosc", rek=True, wym=True)


def _git(argi: List["_Arg"], cwd: Optional[str], dom: str, wynik: List[_Kasowanie]) -> None:
    """git clean -f, git reset --hard, git push --force/-f/--mirror/+gałąź (także z -C, --git-dir, --work-tree)."""
    sciezka, i, n = cwd, 0, len(argi)
    while i < n:
        t = argi[i].plaski
        if t is None:
            sciezka, i = None, i + 1
            continue
        if t == "-C":
            x = argi[i + 1].plaski if i + 1 < n else None
            sciezka = _realna(x, sciezka, powloka=True, dom=dom) if x and sciezka else None
            i += 2
            continue
        if t.startswith(("--git-dir", "--work-tree")):
            if "=" in t:
                x, i = t.split("=", 1)[1], i + 1
            else:
                x, i = (argi[i + 1].plaski if i + 1 < n else None), i + 2
            r = _realna(x, sciezka, powloka=True, dom=dom) if x else None
            if r and t.startswith("--git-dir") and os.path.basename(r) == ".git":
                r = os.path.dirname(r)
            sciezka = r
            continue
        if t in ("-c", "--namespace", "--exec-path", "--config-env", "--super-prefix"):
            i += 2
            continue
        if t.startswith("-"):
            i += 1
            continue
        break
    if i >= n:
        return
    pod, reszta = argi[i].plaski, [a.plaski for a in argi[i + 1:]]
    krotkie = [x for x in reszta if x and x.startswith("-") and not x.startswith("--")]
    forma = ""
    if pod == "clean":
        sila = None in reszta or "--force" in reszta or any("f" in x[1:] for x in krotkie)
        proba = "--dry-run" in reszta or any("n" in x[1:] for x in krotkie)
        forma = "git clean -f" if sila and not proba else ""
    elif pod == "reset":
        forma = "git reset --hard" if any(x and len(x) >= 3 and "--hard".startswith(x) for x in reszta) else ""
    elif pod == "push":
        if "--mirror" in reszta:
            forma = "git push --mirror"
        elif any(x and (x.startswith("--force") or (x.startswith("+") and len(x) > 1)) for x in reszta) or \
                any("f" in x[1:] for x in krotkie):
            forma = "git push --force"
    if forma:
        wynik.append(_Kasowanie(forma, "repo", [sciezka] if sciezka else None, forma, True, True,
                                uwaga="nie wiadomo, w którym repozytorium (katalog ze zmiennej albo po `cd -`)"))


def _usun_windows(prog: str, argi: List["_Arg"], jezyk: str, cwd: Optional[str], dom: str,
                  wynik: List[_Kasowanie]) -> None:
    """Remove-Item (`ri`, `rm`, `del`…) z parametrami PowerShella i `del`/`rd` z opcjami cmd, także sklejonymi."""
    rek = wym = False
    cele: List[_Arg] = []
    i = 0
    while i < len(argi):
        a = argi[i]
        i += 1
        opcje = [] if prog == "rm" else _windows.opcje_cmd(a)     # `rm` nie jest poleceniem cmd: `/s` to jego ścieżka
        if len(argi) == 1 and [o for o, _ in opcje] == ["?"]:
            return
        if opcje and all(_windows.opcja_kasowania(o, len(opcje) > 1) for o, _ in opcje):
            rek = rek or any(o == "s" for o, _ in opcje)
            wym = wym or any(o in ("q", "f") for o, _ in opcje)
            continue
        # cmd nie zna parametrów PowerShella: `rd /s /q C:\kat -WhatIf` kasuje katalog i szuka drugiego o nazwie `-WhatIf`
        parametr = None if jezyk == _windows.CMD and prog != "rm" else _windows.parametr(a)
        if parametr is None:
            cele += _cele_windows(a, jezyk)
            continue
        o, wartosc = parametr
        # pwsh na Linuksie i macOS woła `rm` z Uniksa: `-rf`, `--recursive`
        if prog == "rm" and (o.startswith("-") or all(z in "rfidv" for z in o)):
            rek = rek or o == "-recursive" or (not o.startswith("-") and "r" in o)
            wym = wym or o == "-force" or (not o.startswith("-") and "f" in o)
        elif o == "wi" or (len(o) > 1 and "whatif".startswith(o)):
            if _windows.przelacznik(wartosc):
                return
        elif "recurse".startswith(o):
            rek = _windows.przelacznik(wartosc) is not False
        elif "force".startswith(o) and o != "f":
            wym = _windows.przelacznik(wartosc) is not False
        elif _windows.skrot(o, _windows.REMOVE_ITEM):
            cel, i = _windows.wartosc_opcji(wartosc, argi, i)
            if cel is not None:
                cele += _cele_windows(cel, jezyk, doslownie=o == "lp" or "literalpath".startswith(o))
        elif wartosc is None and _windows.skrot(o, _windows.Z_WARTOSCIA):
            i += 1
    if not cele:
        wynik.append(_Kasowanie(prog, "xargs", None, "", rek, wym))
    forma = prog + (" (rekurencyjnie)" if rek else "") + (" (na siłę)" if wym else "")
    for a in cele:
        _dodaj_cel(wynik, a, cwd, dom, forma, "usun" if rek else "plik", rek=rek, wym=wym)


def _cele_windows(a: "_Arg", jezyk: str, *, doslownie: bool = False) -> List["_Arg"]:
    """Cele jednego słowa: `Remove-Item a,b` ma dwa, `Remove-Item 'a, b'` jeden. W samym bashu cudzysłowów już nie widać,
    więc liczy się i całe słowo, i jego części. Gwiazdka działa w cmd i PowerShellu także w cudzysłowie, a po
    `-LiteralPath` (`doslownie`) wcale."""
    if a.tekst is None:
        return [a]
    kawalki = a.tekst.split(_windows.PRZECINEK if jezyk else ",")
    if not jezyk and len(kawalki) > 1:
        kawalki.append(a.tekst)
    if doslownie:
        zamiana = _ODGLOB
    else:
        zamiana = {z: g for z, g in _GLOB.items() if z != "[" or jezyk == _windows.POWERSHELL}
    cele = [_Arg("".join(zamiana.get(z, z) for z in k), "") for k in kawalki if k]
    for cel in cele:
        cel.pokaz = _maskuj(cel.plaski)[:120]
    return cele


def _kod_z_argumentow(argi: List["_Arg"], wynik: List[_Kasowanie]) -> List[str]:
    """Kod cmd albo PowerShella z argumentów; kod o nieznanej treści trafia do `wynik` tak jak w bashu."""
    if any(a.plaski is None for a in argi):
        wynik.append(_Kasowanie("powłoka", "nieczytelne", None, ""))
        return []
    slowa = [a.plaski for a in argi]
    if len(slowa) > 1:                        # `cmd /c rd "C:\Moje pliki"`: słowo ze spacją zostaje jednym słowem
        slowa = [f'"{s}"' if " " in s and '"' not in s else s for s in slowa]
    return [" ".join(slowa)]


def _kod_powershella(argi: List["_Arg"], p: _Polecenie, wynik: List[_Kasowanie]) -> List[str]:
    """Kod z `-Command`, z `-EncodedCommand` i ze standardowego wejścia. Skrypt z pliku (`-File`) jest tym samym, czym
    `bash plik.sh`: strażnik kasowania go nie czyta, o zgodę pyta ogólna reguła dla programów."""
    i = 0
    przyklejony = None
    while i < len(argi):
        parametr = _windows.parametr_powershella(argi[i])
        if parametr is None:
            break
        i += 1
        o, wartosc = parametr
        if o == "cwa" or "commandwithargs".startswith(o):
            przyklejony = wartosc
            break
        if o == "ec" or "encodedcommand".startswith(o):
            zakodowany, i = _windows.wartosc_opcji(wartosc, argi, i)
            kod = _windows.kod_z_base64(zakodowany.plaski) if zakodowany and zakodowany.plaski else None
            if not kod:
                wynik.append(_Kasowanie("PowerShell", "nieczytelne", None, ""))
                return []
            return [kod]
        if "file".startswith(o):
            plik, i = _windows.wartosc_opcji(wartosc, argi, i)
            if plik is None or plik.plaski != "-":
                return []
        elif (wartosc is None and not _windows.przelacznik_programu(o) and i < len(argi)
              and _windows.parametr(argi[i]) is None):
            i += 1
    kod = ([przyklejony] if przyklejony is not None else []) + argi[i:]
    if p.z_potoku and (not kod or kod[0].plaski == "-"):
        wynik.append(_Kasowanie("PowerShell", "nieczytelne", None, ""))
    return _kod_z_argumentow(kod, wynik) + _kod_z_wejscia(p)


def _kod_powloki_windows(prog: str, argi: List["_Arg"], p: _Polecenie,
                         wynik: List[_Kasowanie]) -> Optional[Tuple[str, List[str]]]:
    """(język, kod), który wykona `cmd`, `powershell` albo `iex`; None, gdy `prog` to inny program."""
    if prog == "cmd":
        for i, a in enumerate(argi):
            kod = _windows.kod_po_opcji_cmd(a)
            if kod:
                return _windows.CMD, _kod_z_argumentow([k for k in kod if k is not None] + argi[i + 1:], wynik)
        if p.z_potoku:
            wynik.append(_Kasowanie("cmd", "nieczytelne", None, ""))
        return _windows.CMD, _kod_z_wejscia(p)
    if prog in ("powershell", "pwsh"):
        return _windows.POWERSHELL, _kod_powershella(argi, p, wynik)
    if p.jezyk != _windows.POWERSHELL or prog not in ("iex", "invoke-expression"):
        return None
    slowa: List[_Arg] = []                    # `-Command` nazywa jedyny parametr, a kod stoi po nim albo po dwukropku
    i = 0
    while i < len(argi):
        parametr = _windows.parametr(argi[i])
        if parametr is None:
            slowa.append(argi[i])
        elif "command".startswith(parametr[0]):
            slowa += [w for w in parametr[1:] if w is not None]
        elif parametr[1] is None and _windows.skrot(parametr[0], _windows.Z_WARTOSCIA):
            i += 1
        i += 1
    if not slowa and p.z_potoku:
        wynik.append(_Kasowanie("Invoke-Expression", "nieczytelne", None, ""))
    return _windows.POWERSHELL, _kod_z_argumentow(slowa, wynik)


_ZAPIS_NET = re.compile(r"(?i)::(?:Write|Append)All(?:Text|Lines|Bytes)\(\s*['\"]([^'\"\n]{1,300})['\"]")
_ZAPIS_PS = frozenset({"set-content", "sc", "add-content", "ac", "clear-content", "clc", "out-file", "tee-object", "tee",
                       "new-item", "ni", "md", "mkdir", "remove-item", "ri", "rm", "del", "erase", "rd", "rmdir",
                       "export-csv", "epcsv", "export-clixml", "rename-item", "rni", "ren", "start-transcript"})
_KOPIA_PS = frozenset({"copy-item", "cpi", "cp", "copy"})
_PRZENOSZENIE_PS = frozenset({"move-item", "mi", "mv", "move"})
_POBIERANIE_PS = frozenset({"invoke-webrequest", "iwr", "invoke-restmethod", "irm", "wget", "curl"})
_WARTOSCI_ZAPISU_PS = ("value", "encoding", "itemtype", "type", "inputobject", "width", "delimiter", "depth", "newname")


def _zapisy_windows(prog: str, argi: List["_Arg"], jezyk: str, dom: str) -> List["_Arg"]:
    """Pliki, które zapisze, przeniesie albo usunie polecenie cmd lub PowerShella (przekierowania liczy wołający)."""
    pliki: List[_Arg] = []
    cel: Optional[_Arg] = None
    if jezyk == _windows.CMD or prog in ("xcopy", "robocopy"):
        if prog not in ("copy", "move", "xcopy", "robocopy", "ren", "rename", "md", "mkdir", "del", "erase", "rd", "rmdir"):
            return []
        for a in argi:
            t = a.pokaz if a.plaski is None else a.plaski
            if prog in _KASUJACE_WINDOWS or prog == "rmdir":
                opcje = _windows.opcje_cmd(a)
                if opcje and all(_windows.opcja_kasowania(o, len(opcje) > 1) for o, _ in opcje):
                    continue
            if not t.startswith("/") or "/" in t[1:]:      # `/y` to opcja, a `/home/…` ścieżka
                pliki += _cele_windows(a, jezyk)
        if prog in ("copy", "xcopy", "robocopy"):
            pliki = pliki[1:2] if prog == "robocopy" else pliki[-1:] if len(pliki) > 1 else []
    elif prog in _ZAPIS_PS | _KOPIA_PS | _PRZENOSZENIE_PS | _POBIERANIE_PS:
        zwykle: List[_Arg] = []
        nazwa: Optional[_Arg] = None
        i = 0
        while i < len(argi):
            a = argi[i]
            i += 1
            parametr = _windows.parametr(a)
            if parametr is None:
                zwykle.append(a)
                continue
            o, wartosc = parametr
            if prog in _POBIERANIE_PS:
                if len(o) > 3 and "outfile".startswith(o):
                    cel, i = _windows.wartosc_opcji(wartosc, argi, i)
            elif "destination".startswith(o) and prog not in _ZAPIS_PS:
                cel, i = _windows.wartosc_opcji(wartosc, argi, i)
            elif _windows.skrot(o, ("path", "literalpath", "lp", "pspath", "filepath")):
                wartosc, i = _windows.wartosc_opcji(wartosc, argi, i)
                if wartosc is not None:
                    pliki += _cele_windows(wartosc, jezyk, doslownie=o == "lp" or "literalpath".startswith(o))
            elif "name".startswith(o) and prog in ("new-item", "ni"):
                nazwa, i = _windows.wartosc_opcji(wartosc, argi, i)
            elif wartosc is None and _windows.skrot(o, _WARTOSCI_ZAPISU_PS + _windows.Z_WARTOSCIA):
                i += 1
        if prog in _POBIERANIE_PS:
            zwykle = []
        if prog in _KOPIA_PS | _PRZENOSZENIE_PS and cel is None:       # `cp skąd dokąd`, `cp -Path skąd dokąd`
            cel = zwykle.pop(0 if pliki else 1) if len(zwykle) > (not pliki) else None
        if not pliki and zwykle:
            pliki = _cele_windows(zwykle[0], jezyk)
        if prog in _KOPIA_PS:
            pliki = []
        if nazwa is not None:
            katalogi = pliki or [_Arg(".", ".")]
            pliki = [_Arg(None if k.tekst is None or nazwa.tekst is None else os.path.join(k.tekst, nazwa.tekst),
                          f"{k.pokaz} {nazwa.pokaz}") for k in katalogi]
        if cel is not None:
            pliki.append(cel)
    wynik = []
    for a in pliki:
        t = _z_domem_ps(a.pokaz, dom) if a.tekst is None else ""
        wynik.append(a if not t or re.search(r"[$%!(]", t) else _Arg(t, a.pokaz))
    return wynik


def _polecenie_windows(prog: str, argi: List["_Arg"], p: _Polecenie, cwd: Optional[str], dom: str,
                       wynik: List[_Kasowanie], glebokosc: int, cele: List[Tuple[str, Optional[List[str]]]]) -> bool:
    """Polecenia cmd i PowerShella, także wołane z basha; False, gdy `prog` nie jest z Windows. Zapisy z kodu w kodzie
    idą do `cele`, jak przy `bash -c`."""
    def parametry_ps(nazwy: Tuple[str, ...]) -> bool:
        # `rm`, `rmdir`, `kill` i `ri` (dokumentacja Ruby) są też w Uniksie: po opcji widać, które to, a w PowerShellu
        # znaczą zawsze jedno
        if p.jezyk == _windows.POWERSHELL:
            return True
        for a in itertools.takewhile(lambda a: a.tekst != "--", argi):
            parametr = _windows.parametr(a)
            if not parametr or not _windows.skrot(parametr[0], nazwy):
                continue
            if len(parametr[0]) > 1 or parametr[1] is not None:
                return True
            if prog == "kill" and parametr[0] == "n" and len(argi) > 1 and not (argi[1].plaski or "").isdecimal():
                return True
        return False

    def rmdir_cmd() -> bool:
        opcje = [[o for o, _ in _windows.opcje_cmd(a)] for a in argi]
        return any("s" in o and all(_windows.opcja_kasowania(x, len(o) > 1) for x in o) for o in opcje)

    if (prog in _KASUJACE_WINDOWS or (prog in ("rm", "rmdir", "ri") and parametry_ps(_windows.REMOVE_ITEM + ("confirm", "whatif")))
            or (prog == "rmdir" and rmdir_cmd())):
        _usun_windows(prog, argi, p.jezyk, cwd, dom, wynik)
        return True
    if prog == "taskkill":
        _taskkill(argi, wynik)
        return True
    if prog in ("stop-process", "spps") or (prog == "kill" and parametry_ps(("name", "processname", "id", "force"))):
        _stop_process(argi, wynik)
        # pwsh na Linuksie i macOS woła tu `kill` z Uniksa (`kill -9 -1`)
        sygnal = (argi[0].plaski or "") if argi else ""
        if prog == "kill" and sygnal.startswith("-") and (sygnal == "-s" or _SYGNAL.fullmatch(sygnal[1:])):
            _kill(argi, wynik)
        return True
    kod = _kod_powloki_windows(prog, argi, p, wynik)
    if kod is None:
        return False
    for tresc in kod[1]:
        cele += _zagniezdzone_polecenie(tresc, cwd, dom, wynik, glebokosc, kod[0])
    return True


def _kasowania_polecenia(prog: str, argi: List["_Arg"], p: _Polecenie, cwd: Optional[str], dom: str,
                         wynik: List[_Kasowanie], glebokosc: int) -> List[Tuple[str, Optional[List[str]]]]:
    """Usunięcia i nadpisania jednego prostego polecenia (po rozwinięciu słów), także spod owijek i w kodzie. Oddaje cele
    zapisów z kodu powłoki, który to polecenie wykona (`bash -c`, `eval`, heredoc)."""
    cele: List[Tuple[str, Optional[List[str]]]] = []
    _zbierz_kasowania(prog, argi, p, cwd, dom, wynik, glebokosc, cele)
    return cele


def _zbierz_kasowania(prog: str, argi: List["_Arg"], p: _Polecenie, cwd: Optional[str], dom: str,
                      wynik: List[_Kasowanie], glebokosc: int, cele: List[Tuple[str, Optional[List[str]]]]) -> None:
    prog, argi, cwd, xargs = _bez_owijek(prog, argi, cwd, dom)
    if not prog or _polecenie_windows(prog, argi, p, cwd, dom, wynik, glebokosc, cele):
        return
    if prog in _ZABIJAJACE:
        if xargs:                                  # cele z potoku: ocenia je _analizuj_terminal po treści polecenia
            pokaz = _poczatek(" ".join(a.pokaz for a in argi), 80)
            wynik.append(_Kasowanie(f"xargs {prog}", "zabij_xargs", None, pokaz))
        _zabijanie(prog, argi, wynik)
        return
    if xargs and (prog in _KASUJACE_PROGRAMY or prog in _POWLOKI):
        wynik.append(_Kasowanie(f"xargs {prog}", "xargs", None, _poczatek(" ".join(a.pokaz for a in argi), 80)))
    teksty = [a.plaski for a in argi]
    if prog == "rm":
        _rm(argi, cwd, dom, wynik)
    elif prog == "unlink":
        for a in argi:
            if not (a.plaski or "").startswith("-"):
                _dodaj_cel(wynik, a, cwd, dom, "unlink", "plik")
    elif prog == "shred":
        poz, _, _ = _opcje(argi, "ns", {"--iterations", "--size", "--random-source"})
        for a in poz:
            if (a.plaski or "").startswith("/dev/") and a.plaski not in _URZADZENIA_PUSTE:
                wynik.append(_Kasowanie("shred", "urzadzenie", None, a.pokaz))
            else:
                _dodaj_cel(wynik, a, cwd, dom, "shred", "oproznij", pusto=True)
    elif prog == "find":
        _find(argi, cwd, dom, wynik)
    elif prog == "rsync":
        _rsync(argi, cwd, dom, wynik)
    elif prog == "git":
        _git(argi, cwd, dom, wynik)
    elif prog == "truncate":
        poz, wart, _ = _opcje(argi, "sr", {"--size", "--reference"})
        rozmiar = [x.plaski for x in wart.get("s", []) + wart.get("--size", [])]
        if any(r and r.startswith("+") for r in rozmiar):
            return                                 # truncate -s +N wydłuża plik
        pusto = any(r is not None and re.fullmatch(r"0+[a-zA-Z]*", r) for r in rozmiar)
        for a in poz:
            _dodaj_cel(wynik, a, cwd, dom, "truncate", "oproznij", pusto=pusto)
    elif prog == "dd":
        for a in argi:
            if a.plaski and a.plaski.startswith("of="):
                cel = _Arg(a.tekst[3:] if a.tekst else None, a.pokaz)
                if (cel.plaski or "").startswith("/dev/") and cel.plaski not in _URZADZENIA_PUSTE:
                    wynik.append(_Kasowanie("dd of=", "urzadzenie", None, a.pokaz))
                else:
                    _dodaj_cel(wynik, cel, cwd, dom, "dd of=", "oproznij")
    elif _FORMATUJACE.match(prog):
        wynik.append(_Kasowanie(prog, "urzadzenie", None, _poczatek(" ".join(a.pokaz for a in argi), 80)))
    elif prog == "tee":
        if not any(t is not None and (t == "--append" or re.fullmatch(r"-[a-z]*a[a-z]*", t)) for t in teksty):
            for a in argi:
                if not (a.plaski or "").startswith("-"):
                    _dodaj_cel(wynik, a, cwd, dom, "tee", "oproznij")
    elif prog == "cp":
        poz, wart, _ = _opcje(argi, *_OPCJE_Z_WARTOSCIA["cp"])
        katalog = wart.get("t", []) + wart.get("--target-directory", [])
        zrodla = poz if katalog else poz[:-1]
        if any(a.plaski in _URZADZENIA_PUSTE for a in zrodla) and (katalog or len(poz) >= 2):
            for a in katalog or poz[-1:]:
                _dodaj_cel(wynik, a, cwd, dom, "cp /dev/null", "oproznij", pusto=True)
    elif prog in _POWLOKI:
        for kod in _kod_powloki(argi, p):
            if kod.plaski is None:
                _kasowanie_nierozebrane(kod.pokaz, "polecenie z nieznaną treścią ($…)", wynik)
            else:
                cele += _zagniezdzone_polecenie(kod.plaski, cwd, dom, wynik, glebokosc)
    elif prog == "eval":
        if any(t is None for t in teksty):
            _kasowanie_nierozebrane(" ".join(a.pokaz for a in argi), "eval z nieznaną treścią ($…)", wynik)
        else:
            cele += _zagniezdzone_polecenie(" ".join(t for t in teksty if t is not None), cwd, dom, wynik, glebokosc)
    elif _PYTHON.match(prog):
        i = 0
        while i < len(argi):
            t = argi[i].plaski
            if t is None or t == "-m" or not t.startswith("-"):
                return                             # moduł, skrypt z pliku albo nieznany argument
            if t == "-":
                break
            if re.fullmatch(r"-[a-zA-Z]*c", t):
                if i + 1 < len(argi):
                    kod = argi[i + 1]
                    if kod.plaski is None:
                        _kasowanie_nierozebrane(kod.pokaz, "kod Pythona z nieznaną treścią ($…)", wynik)
                    else:
                        _kasowania_pythona(kod.plaski, cwd, dom, wynik, glebokosc)
                return
            i += 2 if t in ("-X", "-W", "-Q") else 1
        for tresc in _kod_z_wejscia(p):
            _kasowania_pythona(tresc, cwd, dom, wynik, glebokosc)
    elif prog in _INNE_JEZYKI:
        flagi = _INNE_JEZYKI[prog]
        kody = [k for k in _kod_z_wejscia(p)]
        for i, a in enumerate(argi[:-1]):
            t = a.plaski
            if t is not None and (t in flagi or (prog in ("perl", "ruby") and re.fullmatch(r"-[a-zA-Z]*[eE]", t))):
                kody.append(argi[i + 1].plaski if argi[i + 1].plaski is not None else argi[i + 1].pokaz)
        for kod in kody:
            _kasowania_obcego_kodu(kod, prog, cwd, dom, wynik)


def _kasowania_obcego_kodu(kod: str, prog: str, cwd: Optional[str], dom: str, wynik: List[_Kasowanie]) -> None:
    """node/bun/deno/perl/ruby/php: fs.rmSync, rimraf, rmtree, remove_tree, FileUtils.rm_rf z dosłowną ścieżką."""
    for m in _OBCE_KASOWANIE.finditer(kod):
        sciezka = m.group(2) if m.group(1) else None
        _dodaj_cel(wynik, _Arg(sciezka, _maskuj(m.group(0))[:80]), cwd, dom, f"{prog}: {m.group(0).split('(')[0].strip()}",
                   "usun", rek=True, wym=True)


def _py_nazwa(n: Any) -> str:
    """Nazwa z kropkami (os.path.join, shutil.rmtree); "" gdy u podstawy nie stoi nazwa."""
    czesci: List[str] = []
    while isinstance(n, ast.Attribute):
        czesci.append(n.attr)
        n = n.value
    if not isinstance(n, ast.Name):
        return ""
    czesci.append(n.id)
    return ".".join(reversed(czesci))


class _PyWartosci:
    """Wartości napisów w kodzie Pythona bez jego uruchamiania: stałe, f-napisy ze znanymi zmiennymi, Path(…) / „x”,
    os.path.join, expanduser, Path.home(), os.environ["HOME"], tempfile.mkdtemp(). Reszta = None (nie wiadomo)."""

    def __init__(self, cwd: Optional[str], dom: str) -> None:
        self.cwd, self.dom = cwd, dom
        tmp = _tymczasowe()
        self.tmp = os.path.join(tmp[0] if tmp else tempfile.gettempdir(), "jarvo-zgody-tmp")
        self.zm: Dict[str, Optional[str]] = {}
        self.przejscia: List[Tuple[Tuple[int, int], Any]] = []      # os.chdir(…): miejsce w kodzie i cel

    def katalog(self, w: Any) -> Optional[str]:
        """Katalog, od którego wywołanie `w` liczy ścieżki: po wcześniejszych os.chdir i z argumentem `cwd=`."""
        kat = self.cwd
        for cel in [c for miejsce, c in self.przejscia if miejsce < (w.lineno, w.col_offset)] + \
                [k.value for k in w.keywords if k.arg == "cwd" and not (isinstance(k.value, ast.Constant)
                                                                       and k.value.value is None)]:
            sciezka = self.wartosc(cel)
            kat = _realna(sciezka, kat, powloka=True, dom=self.dom) if sciezka else None
        return kat

    def _env(self, nazwa: Optional[str]) -> Optional[str]:
        if nazwa in ("HOME", "USERPROFILE"):
            return self.dom
        if nazwa in ("TMPDIR", "TEMP", "TMP"):
            return self.tmp
        if nazwa == "PWD":
            return self.cwd
        return os.environ.get(nazwa) if nazwa and _ZMIENNE_ZNANE.match(nazwa) else None

    def zbierz(self, drzewo: Any) -> None:
        """Przypisania w kolejności z kodu; nazwa przypisana dwa razy różnie, w pętli albo jako parametr = None."""
        wiazania: List[Tuple[int, int, str, Any, bool]] = []      # (linia, kolumna, nazwa, wyrażenie, tymczasowy)

        def nazwy(cel: Any) -> List[str]:
            return [w.id for w in ast.walk(cel) if isinstance(w, ast.Name)]

        for w in ast.walk(drzewo):
            poz = (getattr(w, "lineno", 0), getattr(w, "col_offset", 0))
            if isinstance(w, ast.Call) and w.args and _py_nazwa(w.func) in ("os.chdir", "chdir", "contextlib.chdir"):
                self.przejscia.append((poz, w.args[0]))
            if isinstance(w, ast.Assign):
                for cel in w.targets:
                    for nz in nazwy(cel):
                        wiazania.append((*poz, nz, w.value if isinstance(cel, ast.Name) else None, False))
            elif isinstance(w, (ast.AnnAssign, ast.NamedExpr)) and isinstance(w.target, ast.Name):
                wiazania.append((*poz, w.target.id, w.value, False))
            elif isinstance(w, (ast.AugAssign, ast.For, ast.AsyncFor, ast.comprehension)):
                for nz in nazwy(w.target):
                    wiazania.append((*poz, nz, None, False))
            elif isinstance(w, ast.withitem) and w.optional_vars is not None:
                tymczasowy = isinstance(w.context_expr, ast.Call) and \
                    _py_nazwa(w.context_expr.func).endswith("TemporaryDirectory")
                for nz in nazwy(w.optional_vars):
                    wiazania.append((getattr(w.context_expr, "lineno", 0), 0, nz, None, tymczasowy))
            elif isinstance(w, (ast.FunctionDef, ast.AsyncFunctionDef, ast.Lambda)):
                for a in w.args.args + w.args.posonlyargs + w.args.kwonlyargs + \
                        [x for x in (w.args.vararg, w.args.kwarg) if x]:
                    wiazania.append((*poz, a.arg, None, False))
            elif isinstance(w, ast.ExceptHandler) and w.name:
                wiazania.append((*poz, w.name, None, False))
        self.przejscia.sort(key=lambda x: x[0])
        for _, _, nz, wyr, tymczasowy in sorted(wiazania, key=lambda x: (x[0], x[1])):
            wartosc = self.tmp if tymczasowy else (self.wartosc(wyr) if wyr is not None else None)
            self.zm[nz] = wartosc if (nz not in self.zm or self.zm[nz] == wartosc) else None

    def wartosc(self, n: Any, gl: int = 0) -> Optional[str]:
        if n is None or gl > 30:
            return None
        w = lambda x: self.wartosc(x, gl + 1)          # noqa: E731
        if isinstance(n, ast.Constant):
            return n.value if isinstance(n.value, str) else None
        if isinstance(n, ast.JoinedStr):
            czesci = []
            for v in n.values:
                x = str(v.value) if isinstance(v, ast.Constant) else (w(v.value) if isinstance(v, ast.FormattedValue)
                                                                       else None)
                if x is None:
                    return None
                czesci.append(x)
            return "".join(czesci)
        if isinstance(n, ast.Name):
            return self.zm.get(n.id)
        if isinstance(n, ast.BinOp) and isinstance(n.op, (ast.Div, ast.Add)):
            a, b = w(n.left), w(n.right)
            if a is None or b is None:
                return None
            return os.path.join(a, b) if isinstance(n.op, ast.Div) else a + b
        if isinstance(n, ast.Subscript) and _py_nazwa(n.value) in ("os.environ", "environ"):
            return self._env(w(n.slice))
        if isinstance(n, ast.Attribute) and n.attr == "parent":
            x = w(n.value)
            return os.path.dirname(x.rstrip("/\\")) if x else None
        if not isinstance(n, ast.Call):
            return None
        f, pelna = n.func, _py_nazwa(n.func)
        argi = [w(a) for a in n.args]
        if isinstance(f, ast.Attribute) and f.attr in _PY_METODY and not n.args:
            return w(f.value)                           # Path(…).expanduser(), p.resolve()
        if isinstance(f, ast.Attribute) and f.attr == "joinpath":
            baza = w(f.value)
            return None if baza is None or None in argi else os.path.join(baza, *argi)
        if pelna in ("Path.home", "pathlib.Path.home"):
            return self.dom
        if pelna in ("Path.cwd", "pathlib.Path.cwd", "os.getcwd"):
            return self.cwd
        if pelna in ("os.environ.get", "environ.get", "os.getenv", "getenv") and argi:
            return self._env(argi[0]) or (argi[1] if len(argi) > 1 else None)
        if pelna.rsplit(".", 1)[-1] in ("mkdtemp", "gettempdir") and pelna.startswith(("tempfile.", "mkdtemp",
                                                                                         "gettempdir")):
            return self.tmp
        ostatnia = pelna.rsplit(".", 1)[-1] if pelna else ""
        if ostatnia in _PY_SCIEZKI:
            if not n.args:
                return self.cwd if ostatnia.endswith("Path") else None
            return None if None in argi else os.path.join(*argi)
        return None

    def polecenie(self, n: Any) -> Optional[str]:
        """Polecenie powłoki z os.system(…)/subprocess.run(…): napis albo lista (nieznany element → $(:))."""
        if isinstance(n, (ast.List, ast.Tuple)):
            czesci = [self.wartosc(e) for e in n.elts]
            return " ".join(shlex.quote(c) if c is not None else "$(:)" for c in czesci) if czesci else None
        return self.wartosc(n)


def _kasowania_pythona(kod: str, cwd: Optional[str], dom: str, wynik: List[_Kasowanie], glebokosc: int) -> None:
    """shutil.rmtree, os.removedirs, os.remove/unlink, Path.unlink i os.system/subprocess w kodzie Pythona."""
    try:
        drzewo = ast.parse(kod)
    except (SyntaxError, ValueError, RecursionError, MemoryError):
        _kasowanie_nierozebrane(kod, "kodu Pythona nie da się rozebrać", wynik)
        return
    ocena = _PyWartosci(cwd, dom)
    ocena.zbierz(drzewo)
    drzewa, start = 0, cwd
    for w in ast.walk(drzewo):
        if not isinstance(w, ast.Call):
            continue
        f, pelna = w.func, _py_nazwa(w.func)
        ostatnia = f.attr if isinstance(f, ast.Attribute) else (f.id if isinstance(f, ast.Name) else "")
        arg0 = w.args[0] if w.args else next((k.value for k in w.keywords if k.arg in ("path", "name", "args", "cmd")),
                                             None)
        pokaz = _maskuj(ast.unparse(arg0) if arg0 is not None else "?")[:80]
        cwd = ocena.katalog(w) if ocena.przejscia or w.keywords else start
        if ostatnia in ("rmtree", "removedirs"):
            drzewa += 1
            _dodaj_cel(wynik, _Arg(ocena.wartosc(arg0), pokaz), cwd, dom, f"{ostatnia} (Python)", "usun", rek=True,
                       wym=True)
        elif pelna in ("os.remove", "os.unlink", "remove", "unlink"):
            sciezka = ocena.wartosc(arg0)
            if sciezka:
                _dodaj_cel(wynik, _Arg(sciezka, pokaz), cwd, dom, f"{pelna} (Python)", "plik")
        elif isinstance(f, ast.Attribute) and f.attr == "unlink":
            sciezka = ocena.wartosc(f.value)
            if sciezka:
                _dodaj_cel(wynik, _Arg(sciezka, sciezka), cwd, dom, "Path.unlink (Python)", "plik")
        elif pelna in ("os.kill", "os.killpg", "kill", "killpg") and arg0 is not None:
            _zabijanie_pid(f"{pelna} (Python)", _py_pid(arg0, grupa=ostatnia == "killpg"), pokaz, wynik)
        elif ostatnia in _PY_POWLOKA and arg0 is not None:
            polecenie = ocena.polecenie(arg0)
            if polecenie:
                _zagniezdzone_polecenie(polecenie, cwd, dom, wynik, glebokosc)
    if not drzewa and re.search(r"\b(?:rmtree|removedirs)\b", kod):
        wynik.append(_Kasowanie("rmtree (Python)", "usun", None, "rmtree", True, True,
                                uwaga="rmtree albo removedirs pod inną nazwą, więc nie wiadomo, co skasuje"))


# ------------------------------------------------------------------------------------------------ strażnik pracowników
# 16.11 22:35 wtyczka odmówiła rozmowie kanban_block na karcie w toku (t_87d11e3a), więc Jarvo zabił jej pracownika
# poleceniem kill. Dyspozytor kanbana uznaje zabitego pracownika za awarię (protocol violation) i uruchamia kartę od
# nowa: trzy takie awarie z rzędu. Pracownika rozpoznajemy po tym, jak uruchamia go Hermes
# (hermes_cli/kanban_db_dispatch.py:2676-2706: `… chat -q "work kanban task <karta>"`, :2821: HERMES_KANBAN_TASK).
# Kartę kończy kanban_block albo kanban_complete; po końcu przebiegu pracownika zamyka sam dyspozytor
# (reap_terminal_workers, kanban_db_dispatch.py:503).

_ZABIJAJACE = frozenset({"kill", "pkill", "killall"})
# cel albo wzorzec, w którym widać Hermesa, kanban, numer karty albo rodzica powłoki terminala (proces Hermesa)
_SLOWA_PRACOWNIKA = re.compile(r"kanban|hermes|\bt_[0-9a-f]{8}\b|\$\{?PPID\b|getppid", re.I)
_KARTA_PRACOWNIKA = re.compile(r"\bwork kanban task\s+(\S+)")
_SYGNAL = re.compile(r"(?:SIG)?(?:HUP|INT|QUIT|ILL|TRAP|ABRT|IOT|BUS|FPE|KILL|USR1|SEGV|USR2|PIPE|ALRM|TERM|STKFLT|CHLD|"
                     r"CONT|STOP|TSTP|TTIN|TTOU|URG|XCPU|XFSZ|VTALRM|PROF|WINCH|IO|POLL|PWR|SYS|RTMIN(?:\+\d+)?|"
                     r"RTMAX(?:-\d+)?)|\d+")
# krótkie opcje z wartością (procps-ng pkill, psmisc killall) i długie opcje z wartością
_PKILL_Z_WARTOSCIA = {"pkill": "sugGPtFrq", "killall": "suoynZ"}
_PKILL_DLUGIE_Z_WARTOSCIA = frozenset({"--signal", "--session", "--euid", "--uid", "--group", "--parent", "--pgroup",
                                       "--terminal", "--pidfile", "--ns", "--nslist", "--runstates", "--queue",
                                       "--user", "--older-than", "--younger-than", "--context", "--cgroup", "--env"})


@dataclass
class _Proces:
    pid: int
    ppid: int
    pgid: int
    nazwa: str                 # comm (pkill bez -f, killall), najwyżej 15 znaków
    polecenie: str             # pełna linia poleceń (pkill -f)
    program: str = ""          # nazwa pliku z argv[0] (killall)
    karta: str = ""            # karta kanbana, gdy to jej pracownik


def _ja() -> int:
    return os.getpid()


def _procesy() -> List[_Proces]:
    """Procesy komputera: /proc na Linuksie, `ps` na macOS, migawka systemu na Windows (nazwy i rodzice, bez całych
    poleceń, więc karty pracownika tam nie widać)."""
    wynik: List[_Proces] = []
    if WINDOWS:
        return [_Proces(pid, rodzic, -1, _nazwa_programu(exe), "", exe) for pid, rodzic, exe in _windows.procesy()]
    if os.path.isdir("/proc/self"):
        for wpis in os.scandir("/proc"):
            if not wpis.name.isdigit():
                continue
            try:
                with open(f"/proc/{wpis.name}/stat", "rb") as f:
                    stat = f.read().decode("utf-8", "replace")
                with open(f"/proc/{wpis.name}/cmdline", "rb") as f:
                    argv = [a.decode("utf-8", "replace") for a in f.read().split(b"\0") if a]
            except OSError:
                continue
            pola = stat[stat.rfind(")") + 2:].split()
            if len(pola) < 3:
                continue
            p = _Proces(int(wpis.name), int(pola[1]), int(pola[2]), stat[stat.find("(") + 1:stat.rfind(")")],
                        " ".join(argv), os.path.basename(argv[0]) if argv else "")
            m = _KARTA_PRACOWNIKA.search(p.polecenie)
            if m:
                p.karta = m.group(1)
            elif p.nazwa == "hermes" or "hermes_cli" in p.polecenie:
                try:
                    with open(f"/proc/{wpis.name}/environ", "rb") as f:
                        m2 = re.search(rb"(?:^|\0)HERMES_KANBAN_TASK=([^\0]+)", f.read())
                    p.karta = m2.group(1).decode("utf-8", "replace").strip() if m2 else ""
                except OSError:
                    pass
            wynik.append(p)
    else:
        import subprocess
        try:
            wyjscie = subprocess.run(["ps", "-axww", "-o", "pid=,ppid=,pgid=,args="], capture_output=True, text=True,
                                     timeout=5, check=False).stdout
        except (OSError, subprocess.SubprocessError):
            return wynik
        for linia in wyjscie.splitlines():
            pola = linia.split(None, 3)
            if len(pola) < 4 or not all(x.isdigit() for x in pola[:3]):
                continue
            program = os.path.basename(pola[3].split()[0])
            m = _KARTA_PRACOWNIKA.search(pola[3])
            wynik.append(_Proces(int(pola[0]), int(pola[1]), int(pola[2]), program[:15], pola[3], program,
                                 m.group(1) if m else ""))
    return wynik


def _chronione() -> List[Tuple[_Proces, str]]:
    """Procesy, których agent nie zabija, z opisem: pracownicy kart i proces Hermesa, w którym działa ta wtyczka."""
    ja = _ja()
    wynik: List[Tuple[_Proces, str]] = []
    procesy = _procesy()
    nasze = _windows.chronione_pidy([(p.pid, p.ppid, p.program) for p in procesy], ja) if WINDOWS else set()
    for p in procesy:
        if p.pid in nasze and p.pid != ja:
            wynik.append((p, f"proces Jarva albo Hermesa ({p.program})"))
        elif p.karta:
            wynik.append((p, f"pracownika karty {p.karta}" + (" (to Ty)" if p.pid == ja else "")))
        elif p.pid == ja:
            wynik.append((p, "proces Hermesa, w którym działasz (rozmowa albo brama)"))
    if not any(p.pid == ja for p, _ in wynik):
        wynik.append((_Proces(ja, -1, -1, "", ""), "proces Hermesa, w którym działasz"))
    return wynik


def _zabij(wynik: List[_Kasowanie], forma: str, pokaz: str, powod: str, karta: str = "") -> None:
    wynik.append(_Kasowanie(forma, "zabij", None, pokaz, uwaga=powod, karta=karta))


def _zabijanie_pid(forma: str, pid: Optional[int], pokaz: str, wynik: List[_Kasowanie],
                   chronione: Optional[List[Tuple[_Proces, str]]] = None) -> None:
    """Jeden cel kill/os.kill: PID (ujemny = grupa procesów) albo None, gdy celu nie znamy (zmienna, $(…))."""
    if pid is None:
        slad = _SLOWA_PRACOWNIKA.search(pokaz)
        if slad:
            _zabij(wynik, forma, pokaz, f"`{forma} {pokaz}` celuje w proces Hermesa albo pracownika karty (widać "
                                        f"`{slad.group(0)}`)")
        return
    if pid == -1:
        _zabij(wynik, forma, pokaz, f"`{forma} -1` wysyła sygnał do wszystkich Twoich procesów, także do Hermesa "
                                    "i pracowników kart")
        return
    for p, opis in (_chronione() if chronione is None else chronione):
        if (pid > 0 and p.pid == pid) or (pid < -1 and p.pgid == -pid):
            co = f"grupę procesów {-pid}, a w niej {opis}" if pid < 0 else opis
            _zabij(wynik, forma, pokaz, f"`{forma} {pid}` zabija {co}", p.karta)
            return


def _py_pid(n: Any, *, grupa: bool = False) -> Optional[int]:
    """PID z os.kill(…)/os.killpg(…) w kodzie Pythona: stała liczba (killpg: grupa, czyli ujemny); None = nie wiadomo."""
    znak = 1
    if isinstance(n, ast.UnaryOp) and isinstance(n.op, ast.USub):
        znak, n = -1, n.operand
    if not (isinstance(n, ast.Constant) and isinstance(n.value, int) and not isinstance(n.value, bool)):
        return None
    pid = znak * n.value
    return -pid if grupa and pid > 0 else pid


def _bez_sygnalu(sygnal: str) -> bool:
    """Sygnał 0 (kill -0, pkill -0) tylko sprawdza, czy proces żyje."""
    s = sygnal.strip().upper()
    return (s[3:] if s.startswith("SIG") else s) == "0"


def _kill(argi: List["_Arg"], wynik: List[_Kasowanie]) -> None:
    """kill [-SYGNAŁ | -s SYGNAŁ | -n NUMER] [--] PID… (jeden sygnał, jak w bash); %zadanie to zadanie powłoki."""
    sygnal, i = "", 0
    while i < len(argi):
        t = argi[i].plaski
        if t is None or not t.startswith("-") or t == "-":
            break
        i += 1
        if t == "--":
            break
        if t in ("-l", "-L", "--list", "--table"):
            return                                 # lista sygnałów
        if t in ("-s", "-n", "--signal"):
            sygnal = (argi[i].plaski or "?") if i < len(argi) else ""
            i += 1
        elif t.startswith("--signal="):
            sygnal = t.split("=", 1)[1]
        else:
            sygnal = t[1:]
        break                                      # po sygnale same cele (kill -9 -1: -1 to wszystkie procesy)
    if _bez_sygnalu(sygnal):
        return
    forma = "kill" + (f" -{sygnal}" if sygnal else "")
    chronione: Optional[List[Tuple[_Proces, str]]] = None
    for a in argi[i:]:
        t = a.plaski
        if t is not None and t.startswith("%"):
            continue
        if t is not None and re.fullmatch(r"-?\d+", t):
            chronione = _chronione() if chronione is None else chronione
            _zabijanie_pid(forma, int(t), a.pokaz, wynik, chronione)
        else:
            _zabijanie_pid(forma, None, a.pokaz if t is None else t, wynik)


def _liczby(wartosc: str) -> Optional[set]:
    """Lista PID-ów po przecinku (pkill -P, -g); None = nie wiadomo (wtedy bez zawężenia)."""
    try:
        return {int(x) for x in wartosc.split(",") if x.strip()} or None
    except ValueError:
        return None


def _pasuje(wzorzec: str, tekst: str, bez_wielkosci: bool, dokladnie: bool) -> bool:
    try:
        r = re.compile(wzorzec, re.I if bez_wielkosci else 0)
    except re.error:
        return (wzorzec.lower() in tekst.lower()) if bez_wielkosci else wzorzec in tekst
    return bool(r.fullmatch(tekst) if dokladnie else r.search(tekst))


def _pkill(prog: str, argi: List["_Arg"], wynik: List[_Kasowanie]) -> None:
    """pkill (wzorzec na nazwie albo z -f na całej linii poleceń, -x, -i, -v, -P rodzic, -g grupa) i killall (nazwy,
    -r wzorce, -I bez wielkości liter): czy trafia w pracownika karty albo proces Hermesa tej wtyczki."""
    z_wartoscia = _PKILL_Z_WARTOSCIA[prog]
    pelny = dokladnie = bez_wielkosci = odwrotnie = wyrazenie = po = False
    sygnal = ""
    rodzice: Optional[set] = None
    grupy: Optional[set] = None
    wzorce: List[_Arg] = []
    i = 0
    while i < len(argi):
        a, t = argi[i], argi[i].plaski
        i += 1
        if t is None or po or not t.startswith("-") or t == "-":
            wzorce.append(a)
            continue
        if t == "--":
            po = True
            continue
        if t.startswith("--"):
            nazwa, rowna, wart = t.partition("=")
            if not rowna and nazwa in _PKILL_DLUGIE_Z_WARTOSCIA and i < len(argi):
                wart, i = argi[i].plaski or "", i + 1
            pelny = pelny or nazwa == "--full"
            dokladnie = dokladnie or nazwa == "--exact"
            bez_wielkosci = bez_wielkosci or nazwa == "--ignore-case"
            odwrotnie = odwrotnie or nazwa == "--inverse"
            wyrazenie = wyrazenie or nazwa == "--regexp"
            if nazwa == "--parent":
                rodzice = _liczby(wart)
            elif nazwa == "--pgroup":
                grupy = _liczby(wart)
            elif nazwa == "--signal":
                sygnal = wart
            continue
        if _SYGNAL.fullmatch(t[1:]):               # -9, -KILL, -SIGTERM
            sygnal = t[1:]
            continue
        for j, litera in enumerate(t[1:], start=1):
            if litera in z_wartoscia:
                wart = t[j + 1:]
                if not wart and i < len(argi):
                    wart, i = argi[i].plaski or "", i + 1
                if prog == "pkill" and litera == "P":
                    rodzice = _liczby(wart)
                elif prog == "pkill" and litera == "g":
                    grupy = _liczby(wart)
                elif prog == "killall" and litera == "s":
                    sygnal = wart
                break
            if prog == "pkill":
                pelny = pelny or litera == "f"
                dokladnie = dokladnie or litera == "x"
                bez_wielkosci = bez_wielkosci or litera == "i"
                odwrotnie = odwrotnie or litera == "v"
            else:
                dokladnie = dokladnie or litera == "e"
                bez_wielkosci = bez_wielkosci or litera == "I"
                wyrazenie = wyrazenie or litera == "r"
    if _bez_sygnalu(sygnal):
        return
    forma = prog + (f" -{sygnal}" if sygnal else "") + (" -f" if pelny else "")
    for a in wzorce:
        slad = _SLOWA_PRACOWNIKA.search(a.pokaz if a.plaski is None else a.plaski)
        if slad:
            _zabij(wynik, forma, a.pokaz, f"`{forma} {a.pokaz}`: wzorzec trafia w procesy Hermesa albo pracowników "
                                          f"kart (widać `{slad.group(0)}`)")
            return
    if any(a.plaski is None for a in wzorce) or (not wzorce and rodzice is None and grupy is None):
        return                                     # nieznany wzorzec bez śladu Hermesa albo brak celu (błąd pkill)
    for p, opis in _chronione():
        if prog == "pkill":
            if (rodzice is not None and p.ppid not in rodzice) or (grupy is not None and p.pgid not in grupy):
                continue
            trafia = not wzorce or _pasuje(wzorce[0].plaski, p.polecenie if pelny else p.nazwa, bez_wielkosci,
                                           dokladnie)
            trafia = trafia != (odwrotnie and bool(wzorce))
        elif wyrazenie:
            trafia = any(_pasuje(a.plaski, p.nazwa, bez_wielkosci, False) for a in wzorce)
        else:
            male = (lambda s: s.lower()) if bez_wielkosci else (lambda s: s)       # noqa: E731
            nazwy = {male(n) for n in (p.nazwa, p.program) if n}
            trafia = any(male(a.plaski) in nazwy or male(a.plaski[:15]) in nazwy for a in wzorce)
        if trafia:
            cel = _poczatek(" ".join(a.pokaz for a in argi), 80)
            _zabij(wynik, forma, cel, f"`{prog} {cel}` zabija {opis}", p.karta)
            return


def _zabijanie(prog: str, argi: List["_Arg"], wynik: List[_Kasowanie]) -> None:
    if prog == "kill":
        _kill(argi, wynik)
    else:
        _pkill(prog, argi, wynik)


def _nazwa_naszego(wzorzec: str) -> bool:
    """Czy nazwa programu z taskkill albo Stop-Process (`*` = dowolna reszta) trafia w Jarva, Hermesa albo proces,
    w którym działa agent. Na Windows wszystkie usługi Jarva działają jako `jarvo.exe`."""
    w = wzorzec.strip().lower()
    w = w[:-4] if w.endswith(".exe") else w
    if w.startswith(("jarvo", "hermes")):
        return True
    poczatek, gwiazdka, _ = w.partition("*")
    nazwy = ["jarvo", "hermes"] + [_nazwa_programu(p.nazwa) for p, _ in _chronione() if p.nazwa]
    return any(n.startswith(poczatek) if gwiazdka else n == w for n in nazwy)


def _zabij_nazwe(forma: str, cel: "_Arg", wynik: List[_Kasowanie]) -> None:
    nazwa = cel.pokaz if cel.plaski is None else cel.plaski
    if any(_nazwa_naszego(n) for n in nazwa.split(",") if n.strip()) or _SLOWA_PRACOWNIKA.search(nazwa):
        _zabij(wynik, forma, cel.pokaz, f"`{forma} {cel.pokaz}` zabija Jarva albo Hermesa")


def _zabij_pidy(forma: str, cel: "_Arg", wynik: List[_Kasowanie]) -> None:
    if cel.plaski is None:
        _zabijanie_pid(forma, None, cel.pokaz, wynik)
        return
    for pid in re.findall(r"(?:^|,)\s*([0-9]{1,10})\s*(?=,|$)", cel.plaski):
        if int(pid):
            _zabijanie_pid(forma, int(pid), cel.pokaz, wynik)


def _taskkill(argi: List["_Arg"], wynik: List[_Kasowanie]) -> None:
    """taskkill z celem po nazwie (/IM), numerze (/PID) i w filtrze (/FI), także po dwukropku i ze sklejonymi opcjami."""
    i = 0
    while i < len(argi):
        a = argi[i]
        i += 1
        parametr = _windows.parametr(a)
        for o, wartosc in _windows.opcje_cmd(a) + ([parametr] if parametr else []):
            if o not in ("im", "pid", "fi", "s", "u"):
                continue
            cel, i = _windows.wartosc_opcji(wartosc, argi, i)
            if o in ("pid", "im", "fi") and (cel is None or cel.tekst is None):
                wynik.append(_Kasowanie("taskkill /" + o.upper(), "zabij_xargs", None, cel.pokaz if cel else ""))
            if cel is None:
                continue
            if o == "im":
                _zabij_nazwe("taskkill /IM", cel, wynik)
            elif o == "pid":
                _zabij_pidy("taskkill /PID", cel, wynik)
            elif o == "fi":                   # `/FI "IMAGENAME eq jarvo*"`: ostatnie słowo filtra to nazwa albo PID
                m = re.fullmatch(r"\s*(?:imagename|pid)\s+eq\s+(\S+)\s*", cel.plaski or "", re.I)
                if m:
                    _zabij_nazwe("taskkill /FI", _Arg(m.group(1), cel.pokaz), wynik)
                    _zabij_pidy("taskkill /FI", _Arg(m.group(1), cel.pokaz), wynik)


def _stop_process(argi: List["_Arg"], wynik: List[_Kasowanie]) -> None:
    """Stop-Process i skróty (`spps`, `kill`): cel po nazwie, numerze, w zmiennej albo z potoku."""
    ma_cel = False
    i = 0
    while i < len(argi):
        a = argi[i]
        i += 1
        parametr = _windows.parametr(a)
        nazwa = pid = parametr is None        # `-Name notepad, jarvo`: druga nazwa z listy stoi jako osobne słowo
        cel = a
        if parametr:
            o, wartosc = parametr
            nazwa, pid = _windows.skrot(o, ("name", "processname")), "id".startswith(o)
            if not (nazwa or pid or (len(o) > 1 and "inputobject".startswith(o))):
                i += wartosc is None and _windows.skrot(o, ("erroraction", "ea"))
                continue
            cel, i = _windows.wartosc_opcji(wartosc, argi, i)
        if cel is None:
            continue
        if nazwa:
            _zabij_nazwe("Stop-Process -Name", cel, wynik)
        if pid:
            _zabij_pidy("Stop-Process -Id", cel, wynik)
        if cel.tekst is None:
            wynik.append(_Kasowanie("Stop-Process", "zabij_xargs", None, cel.pokaz))
        ma_cel = True
    if not ma_cel:
        wynik.append(_Kasowanie("Stop-Process", "zabij_xargs", None, ""))


def _zabijanie_z_potoku(polecenie: str, kasowania: List[_Kasowanie], jezyk: str = "", od: int = 0) -> None:
    """`… | xargs kill`, `… | Stop-Process`, `taskkill /PID $p.Id`: celu w samym poleceniu nie widać (pusty `pokaz` = idzie
    z potoku), więc rozstrzyga reszta polecenia: blokada, gdy widać w niej Jarva, Hermesa, kanban albo numer karty.
    `od` = ile wpisów dodało polecenie nadrzędne: te rozstrzyga jego własna treść."""
    for i in range(len(kasowania) - 1, od - 1, -1):
        k = kasowania[i]
        if k.rodzaj != "zabij_xargs":
            continue
        slowo = _SLOWA_PRACOWNIKA.search(polecenie)
        slowo = slowo.group(0) if slowo else None
        if k.forma != "Stop-Process" and not k.forma.startswith("taskkill /"):
            slad = slowo or _windows.slad_get_process(polecenie)
        else:
            slad = _windows.slad_listy_procesow(polecenie, jezyk)
            if not k.pokaz:      # `Stop-Process $p` ma cel, więc samo `hermes` gdzieś w poleceniu o niczym nie mówi
                slad = slad or slowo
        if slad:
            kasowania[i] = _Kasowanie(k.forma, "zabij", None, k.pokaz,
                                      uwaga=f"`{k.forma}` bierze procesy z potoku albo ze zmiennej, a w poleceniu widać "
                                            f"`{_poczatek(slad, 80)}` (proces Hermesa albo pracownik karty)")
        else:
            del kasowania[i]


def _straznik_zabijania(narzedzie: str, zabicia: List[_Kasowanie], m: _Miejsca) -> Dict[str, str]:
    """Blokada zabicia pracownika karty albo Hermesa: w każdym trybie, z radą, jak zatrzymać kartę."""
    powody = "; ".join(dict.fromkeys(k.uwaga for k in zabicia[:3]))
    karta = next((k.karta for k in zabicia if k.karta), "") or "<karta>"
    kontekst = KONTEKSTY.get(m.bez_czl or "", "pełny (YOLO)" if m.yolo else f"tryb {m.tryb} z człowiekiem")
    logger.warning("jarvo-zgody: zablokowane zabicie pracownika karty (%s, %s): %s", narzedzie, kontekst,
                   _maskuj(powody)[:600])
    if m.bez_czl == "kanban":
        rada = ("swoją kartę kończysz narzędziem kanbana: kanban_block(kind=\"needs_input\", reason=\"…\"), gdy czekasz "
                "na właściciela albo coś Cię blokuje, albo kanban_complete(summary=\"…\"), gdy praca jest skończona")
    else:
        rada = (f"kartę zatrzymaj narzędziem kanbana: kanban_block(task_id=\"{karta}\", kind=\"needs_input\", "
                "reason=\"…\") (pracownika zamknie sam dyspozytor), a skończoną kończy kanban_complete")
    return _blok(f"zabicie pracownika karty albo Hermesa ({narzedzie}): {_maskuj(powody)}. Dyspozytor kanbana uznaje "
                 "zabitego pracownika za awarię (protocol violation) i uruchamia kartę od nowa (16.11 trzy razy "
                 "z rzędu). Ta blokada działa w każdym trybie i nie da się jej zatwierdzić. Co zrobić: "
                 f"{rada}. Proces, który sam uruchomiłeś (nagrywanie, serwer), zatrzymasz przez "
                 "process_manage(action=\"kill\") albo kill jego własnego PID.")



def _powod_kasowania(ks: _Kasowanie, kr: _Krytyczne) -> Optional[str]:
    """Dlaczego to kasowanie jest masowe albo niszczy chronione dane; None = wolno."""
    if ks.rodzaj == "urzadzenie":
        return f"`{ks.pokaz}`: formatowanie albo zapis wprost na dysk niszczy cały system plików"
    if ks.rodzaj == "xargs":
        return f"{ks.forma} bierze cele z wejścia (potoku), więc nie wiadomo, co skasuje"
    if ks.sciezki is None:
        if ks.rekurencyjne or ks.wymuszone or ks.rodzaj in ("zawartosc", "filtr", "repo"):
            return f"`{ks.pokaz}`: " + (ks.uwaga or "nie da się ustalić, co skasuje (zmienna, $(…), glob albo nieznany "
                                                   "katalog), a kasowanie jest rekurencyjne albo wymuszone (-r/-f)")
        return None
    for p in ks.sciezki:
        powod = _powod_sciezki(ks, p, kr)
        if powod:
            return powod
    return None


def _powod_sciezki(ks: _Kasowanie, p: str, kr: _Krytyczne) -> Optional[str]:
    k = _klucz(p)
    nad = lambda lista: next((opis for r, opis in lista if _wewnatrz(r, k)), None)     # noqa: E731  k = r albo nad r
    w = lambda lista: next((opis for r, opis in lista if _wewnatrz(k, r)), None)       # noqa: E731
    roboczy = any(_wewnatrz(k, r) for r in kr.robocze)
    jednorazowy = any(_wewnatrz(k, r) for r in kr.jednorazowe)
    pokaz = _pokaz(p)
    if ks.rodzaj == "repo":
        repo = _korzen_repo(p)
        if repo is None or any(_wewnatrz(_klucz(repo), r) for r in kr.jednorazowe):
            return None
        return f"{ks.forma} w repozytorium {_pokaz(repo)} niszczy niezatwierdzoną pracę albo historię"
    if ks.rodzaj in ("oproznij", "plik"):
        if not os.path.lexists(p) or (ks.rodzaj == "oproznij" and not os.path.isfile(p)):
            return None
        nazwa = _skladnik(os.path.basename(k))
        opis = w(kr.wnetrze) or ("dane Jarva" if ks.rodzaj == "oproznij" and not roboczy and w(kr.jarvo) else None)
        # 27.11 specjalista chciał usunąć `rm -f` plik bazy w profilu i czekał 300 s na zgodę: plik w danych Jarva poza
        # katalogami roboczymi (stan, sesje, bazy, pamięć) jest nie do odtworzenia, więc to blokada, a nie prośba
        if not opis and ks.rodzaj == "plik" and w(kr.jarvo) and not any(_wewnatrz(k, r) for r in kr.robocze_plikow):
            opis = "dane Jarva"
        if not opis and nazwa in CHRONIONE_PLIKI:
            opis = os.path.basename(p)
        if ks.rodzaj == "oproznij" and not opis:
            if ".git" in _skladniki(k, None)[:-1]:
                opis = "wnętrze .git"
            elif ks.pusto and nazwa in PLIKI_INSTRUKCJI:
                opis = f"plik instrukcji {os.path.basename(p)}"
            elif kr.konfig_k and k == kr.konfig_k:
                opis = "config.yaml Hermesa"
        if not opis:
            return None
        co = "usunie" if ks.rodzaj == "plik" else "opróżni albo nadpisze"
        return f"`{ks.forma}` {co} chroniony plik {pokaz} ({opis})"
    opis = nad(kr.wnetrze)
    if opis:
        return f"`{ks.forma}` skasuje {pokaz}, a w nim {opis} (klucze, tokeny, konfiguracja)"
    opis = w(kr.wnetrze)
    if opis:
        return f"`{ks.forma}` skasuje {pokaz} w {opis} (klucze, tokeny, konfiguracja)"
    opis = nad(kr.jarvo)
    if opis:
        return f"`{ks.forma}` skasuje {pokaz}, a w nim {opis} (profile, sesje, kod Jarva)"
    if not roboczy and w(kr.jarvo):
        return f"`{ks.forma}` skasuje {pokaz} w danych Jarva (profile, sesje, kod Jarva)"
    if ks.rodzaj == "filtr":
        return None                     # zawężone find w projekcie, skarbcu albo misjach: wolno
    opis = nad(kr.cale)
    if opis:
        cale = any(r == k for r, _ in kr.cale)
        return (f"`{ks.forma}` skasuje {'całe chronione miejsce' if cale else 'katalog nad chronionym miejscem'} "
                f"{pokaz} ({opis})")
    if jednorazowy or not os.path.isdir(p):
        return None
    if _skladnik(os.path.basename(k)) == ".git":
        return f"`{ks.forma}` skasuje historię repozytorium {pokaz}"
    if os.path.lexists(os.path.join(p, ".git")):
        return f"`{ks.forma}` skasuje całe repozytorium git {pokaz} (projekt z historią)"
    zagniezdzone, cale_drzewo = _repo_w_srodku(p, kr.termin)
    if zagniezdzone:
        return f"`{ks.forma}` skasuje {pokaz}, a w środku jest repozytorium git {_pokaz(zagniezdzone)}"
    if not cale_drzewo:
        return (f"`{ks.forma}` skasuje {pokaz}, a nie udało się sprawdzić całego katalogu pod kątem repozytoriów git "
                "(could not check the entire folder for Git repositories)")
    return None


def _rada_kasowania(kasowania: List[_Kasowanie], m: _Miejsca) -> str:
    rady: List[str] = []
    formy = {k.forma for k in kasowania}
    if any(f.startswith("git ") for f in formy):
        rady.append("przy git zamiast reset --hard i clean użyj `git stash` albo nowej gałęzi, a zamiast push --force "
                    "zwykłego push albo nowej gałęzi")
    if any(k.rodzaj == "oproznij" for k in kasowania):
        rady.append("chroniony plik zmieniaj konkretnymi liniami (patch) albo dopisuj (`>>`), nie opróżniaj go")
    if any(k.rodzaj == "plik" for k in kasowania):
        rady.append("chroniony plik (dane Jarva, ~/.ssh, pliki startowe powłoki) zostaw, a zbędny opisz właścicielowi "
                    "jednym zdaniem ze ścieżką, to usunie go sam")
    if any(k.sciezki is None for k in kasowania):
        rady.append("podaj jawne ścieżki (bez zmiennych, $(…), xargs i globów spoza projektu)")
    rady.append("skasuj konkretne pliki albo wyniki budowania w projekcie (node_modules, dist, .svelte-kit, "
                "__pycache__) po ścieżce")
    if m.bez_czl == "kanban":
        rady.append("a jeśli naprawdę trzeba usunąć całość, zatrzymaj kartę: kanban_block(kind=\"needs_input\", "
                    "reason=\"potrzebne kasowanie …: zrobi je właściciel\")")
    elif m.bez_czl == "podagent":
        rady.append("a jeśli naprawdę trzeba usunąć całość, opisz to w wyniku: właściciel zrobi to sam")
    else:
        rady.append("a jeśli naprawdę trzeba usunąć całość, poproś właściciela, żeby zrobił to sam")
    return "; ".join(rady) + "."


def _straznik_kasowania(narzedzie: str, kasowania: List[_Kasowanie], m: _Miejsca) -> Optional[Dict[str, str]]:
    """Blokada masowego kasowania i niszczenia danych: w każdym trybie, z człowiekiem i pod YOLO, bez pytania.
    Najpierw zabicie pracownika karty albo Hermesa (strażnik pracowników, zbierany razem z kasowaniami)."""
    zabicia = [k for k in kasowania if k.rodzaj == "zabij"]
    if zabicia:
        return _straznik_zabijania(narzedzie, zabicia, m)
    if any(k.rodzaj == "nieczytelne" for k in kasowania):
        return _blok(f"nie da się sprawdzić pełnej treści polecenia ({narzedzie}). Podaj jawne polecenie "
                     f"zamiast dynamicznego kodu lub uszkodzonej treści.{BEZ_ZGODY}")
    kasowania = [k for k in kasowania if k.rodzaj != "zabij_xargs"]
    if not kasowania:
        return None
    kr = _krytyczne(m)
    zle = [(k, p) for k in kasowania for p in [_powod_kasowania(k, kr)] if p]
    if not zle:
        return None
    powody = "; ".join(dict.fromkeys(p for _, p in zle[:3])) + (f" (i {len(zle) - 3} innych)" if len(zle) > 3 else "")
    kontekst = KONTEKSTY.get(m.bez_czl or "", "pełny (YOLO)" if m.yolo else f"tryb {m.tryb} z człowiekiem")
    logger.warning("jarvo-zgody: zablokowane kasowanie (%s, %s): %s", narzedzie, kontekst, _maskuj(powody)[:600])
    return _blok(f"masowe kasowanie albo zniszczenie danych ({narzedzie}): {_maskuj(powody)}. Ta blokada działa w "
                 "każdym trybie (z człowiekiem, na karcie, w rutynie i pod YOLO) i nie da się jej zatwierdzić. "
                 f"Co zrobić: {_rada_kasowania([k for k, _ in zle], m)}")


def _kasowania_zapisu(narzedzie: str, args: Dict[str, Any], baza: Optional[str], dom: str) -> List[_Kasowanie]:
    """write_file z pustą treścią, patch zastępujący (prawie) całą treść pustą i V4A `*** Delete File:`."""
    wynik: List[_Kasowanie] = []
    p = args.get("path")
    sciezka = _realna(p, baza) if isinstance(p, str) and p.strip() else None
    if narzedzie == "write_file":
        tresc = args.get("content")
        if sciezka and isinstance(tresc, str) and not tresc.strip():
            wynik.append(_Kasowanie("write_file z pustą treścią", "oproznij", [sciezka], p, pusto=True))
        return wynik
    stare, nowe = args.get("old_string"), args.get("new_string")
    if sciezka and isinstance(stare, str) and stare.strip() and (nowe is None or (isinstance(nowe, str)
                                                                                  and not nowe.strip())):
        try:
            rozmiar = os.path.getsize(sciezka)
        except OSError:
            rozmiar = -1
        if rozmiar >= 0 and len(stare.encode("utf-8", "surrogatepass")) * 2 >= rozmiar:
            wynik.append(_Kasowanie("patch usuwający treść", "oproznij", [sciezka], p, pusto=True))
    latka = args.get("patch")
    if isinstance(latka, str):
        for nazwa in re.findall(r"^\*\*\*\s*Delete\s+File:\s*(.+?)\s*$", latka.replace("\r\n", "\n"), re.M):
            r = _realna(nazwa, baza)
            if r:
                wynik.append(_Kasowanie("patch *** Delete File", "oproznij", [r], nazwa, pusto=True))
    return wynik


# ------------------------------------------------------------------------------------------------ decyzje

def _klucz_reguly(narzedzie: str, m: _Miejsca, tresc: str) -> str:
    """Wąski klucz „zawsze”: narzędzie + odcisk folderu projektu + skrót treści (Hermes zapisze plugin_rule:<klucz>)."""
    odcisk = hashlib.sha256((m.folder_k or "-").encode("utf-8", "surrogatepass")).hexdigest()[:10]
    skrot = hashlib.sha256(tresc.encode("utf-8", "surrogatepass")).hexdigest()[:16]
    return f"{NAZWA}:{narzedzie}:{odcisk}:{skrot}"


def _lista(werdykty: List[_Werdykt], ile: int = 3) -> str:
    sciezki = list(dict.fromkeys(w.sciezka for w in werdykty))
    s = ", ".join(sciezki[:ile])
    return s + (f" i {len(sciezki) - ile} innych" if len(sciezki) > ile else "")


def _porada_bez_czlowieka(m: _Miejsca) -> str:
    if m.bez_czl == "kanban":
        gdzie = _pokaz(m.karta) if m.karta else "$HERMES_KANBAN_WORKSPACE"
        return (f"Zapisuj w katalogu roboczym karty ({gdzie}), w skarbcu albo w misjach. Jeśli zadanie naprawdę wymaga "
                "tego zapisu, zatrzymaj kartę: kanban_block(kind=\"needs_input\", reason=\"potrzebna zgoda na …\").")
    if m.bez_czl == "podagent":
        return ("Zapisuj w folderze projektu, w skarbcu albo w misjach, a resztę opisz w wyniku dla agenta, który Cię "
                "wywołał: on zapyta właściciela.")
    return "Zapisuj w skarbcu albo w misjach, a resztę opisz w odpowiedzi; zgodę da właściciel w czacie."


def _blok(tresc: str) -> Dict[str, str]:
    return {"action": "block", "message": f"Zablokowane (jarvo-zgody): {tresc}"}


# 30.11, pierwsza instalacja u obcej osoby: po odmowie terminala agent poprosił właściciela o „odblokowanie kroku
# w zabezpieczeniu terminala”, a takiego miejsca nie ma. Każda odmowa terminala i execute_code z radą kończy się tym zdaniem.
BEZ_ZGODY = (" Zgody na to polecenie nie ma gdzie dać, więc nie prosisz o nią właściciela i nie zatrzymujesz zadania, "
             "tylko robisz to, co radzi ten komunikat.")


def _rada_floty(m: _Miejsca) -> str:
    """Co zrobić ze zmianą kodu floty. Instalacja z inżynierem floty ma plik zleceń `<misje>/DLA-CLAUDE.md`: zlecenie
    w tym pliku. Bez pliku nie ma komu zlecać (30.11 agent „zgłosił” sprawę osobie, której w instalacji nie było),
    więc zmianę przynosi aktualizacja, a właściciel dostaje jedno zdanie."""
    zlecenia = os.path.join(m.misje, ZLECENIE_FLOTY)
    if os.path.isfile(zlecenia):
        return ("Zmiana floty (nowy albo zmieniony skill, wtyczka, config agenta) = zlecenie dla Claude Code: dopisz "
                f"`- [ ] data · co · po co · plik` w {_pokaz(zlecenia)} (repo JARVO, skan bezpieczeństwa, wdrożenie) "
                "i powiedz właścicielowi jednym zdaniem, że zlecenie czeka.")
    return ("Zmianę floty (nowy albo zmieniony skill, wtyczka, config agenta) przynosi repo JARVO przez `jarvo update` "
            "(skan bezpieczeństwa, wdrożenie), więc powiedz właścicielowi jednym zdaniem, co warto zmienić i po co; "
            "nikomu innemu tego nie zlecasz.")


def _nagrywanie_ekranu(narzedzie: str, tekst: str) -> Optional[Dict[str, str]]:
    """Block dla surowego nagrywania ekranu (NAGRYWANIE_EKRANU) z radą: nagraj.py ze skilla praca-na-ekranie."""
    if not NAGRYWANIE_EKRANU.search(tekst[:_MAX_POLECENIA]):
        return None
    logger.warning("jarvo-zgody: zablokowane surowe nagrywanie ekranu (%s)", narzedzie)
    return _blok(f"surowe nagrywanie ekranu ({narzedzie}: ffmpeg x11grab, gdigrab, avfoundation albo inny program "
                 "nagrywający) jest wyłączone w każdym trybie: nagrywa pulpit bez końca, także pętlę nieudanych kroków. "
                 f"Nagrywaj tylko przez `python3 \"{NAGRAJ}\"` (skill praca-na-ekranie): `start \"<krok>\"` przed "
                 "krokiem, który ma się udać, `stop` po jego potwierdzeniu, `film` na końcu. Skrypt nagrywa krótkie "
                 "odcinki, sam kończy przy odmowie Komputera albo bez ruchu na ekranie, a film skleja tylko z udanych "
                 "kroków. Przy pierwszej blokadzie przestań nagrywać.")


# Telefon prowadzi jedno zadanie naraz (_telefon_wolny); jedno zadanie może działać na kilku telefonach. Odczyt (ekran,
# lista aplikacji, dumpsys, getprop) nie zajmuje telefonu i nie jest blokowany (27.11: Jarvo nie mógł sprawdzić, czy na
# którymś telefonie jest OLX). `find` i `read_list` przewijają listę, więc zajmują telefon jak stuknięcie.
TELEFON_DOMYSLNY = "first"
TELEFON_AKCJE = frozenset(f"mcp__{TELEFON}__{n}" for n in ("act", "batch", "find", "read_list", "run_recipe", "task"))
_ADB = re.compile(r"\badb\b|ANDROID_SERIAL", re.I)
_ODST = r"['\"]?(?:\s*,\s*|\s+)['\"]?"                  # odstęp w powłoce albo w liście argumentów (subprocess)
_ADB_AKCJA = re.compile(
    rf"\binput{_ODST}|\bam{_ODST}(?:start|broadcast|force-stop|kill|startservice)\b|\bmonkey\b|\bsendevent\b"
    rf"|\bsettings{_ODST}put\b|\bcontent{_ODST}(?:insert|update|delete|call)\b|\bpm{_ODST}(?:install|grant|enable)\b"
    rf"|[\s'\"](?:push|install|install-multiple){_ODST}|\bsvc{_ODST}|\bcmd{_ODST}(?:connectivity|wifi|statusbar|notification)\b",
    re.I)
_HOST = re.compile(r"(?<![\w.-])[A-Za-z0-9](?:[\w.-]*[A-Za-z0-9])?(?![\w-])")          # IP albo nazwa hosta z `adresy`
_ZAJETY_S = 600.0                 # inne zadanie z krokiem na telefonie w tym czasie = telefon zajęty
_ZAMEK_S = 5.0                    # tyle najdłużej czekamy na inne zadanie, które właśnie zapisuje rezerwację
_PO_TURZE_S = 60.0                # po końcu tury zadanie trzyma telefon i pulpit już tylko tyle (odpowiedź właściciela)
_MAPA: Dict[str, Any] = {}


def _stan_telefonow() -> Dict[str, Any]:
    """<stan>/telefon.json (ten sam plik co `stan_telefonu` w jarvo/telefon.py; <stan> = <korzeń>/stan obok
    <korzeń>/dane): `ip` = IP adb telefonu floty → nazwa (z `adresy`, {"first": "100.x.y.z:5555"}), `wlaczony`,
    `przydzialy` (`profile`: agent biznesowy → telefon), `domyslny` (`telefon`, z `--telefon`). Po atomowej podmianie
    pliku nowy przydział obowiązuje od razu, nawet gdy inny wątek korzysta jeszcze z poprzedniego odczytu."""
    global _MAPA
    plik = _korzen_danych(_hermes_home()).parent / "stan" / "telefon.json"
    try:
        stat = plik.stat()
        wersja = (plik, stat.st_ino, stat.st_mtime_ns, stat.st_size)
        st = _MAPA
        if st.get("wersja") == wersja:
            return st
        dane = json.loads(plik.read_text(encoding="utf-8"))
        mapa: Dict[str, str] = {}
        adresy = dane.get("adresy")
        for nazwa, adres in (adresy.items() if isinstance(adresy, dict) else ()):
            ip = str(adres).rsplit(":", 1)[0].strip()
            if ip:
                mapa[ip] = str(nazwa)
        wlaczony = dane.get("wlaczony") is True
        domyslny = str(dane.get("telefon") or "")
        profile = dane.get("profile")
        przydzialy = {p: t for p, t in (profile.items() if isinstance(profile, dict) else ())
                      if p.startswith("jarvo-") and isinstance(t, str)}
    except (OSError, ValueError, AttributeError):
        return {"ip": {}, "wlaczony": False, "przydzialy": {}, "domyslny": ""}
    st = dict(wersja=wersja, ip=mapa, wlaczony=wlaczony, przydzialy=przydzialy, domyslny=domyslny)
    _MAPA = st
    return st


def _mapa_ip() -> Dict[str, str]:
    """IP adb telefonu floty → nazwa (_stan_telefonow)."""
    return _stan_telefonow()["ip"]


def _telefony_wywolania(tool_name: str, args: Dict[str, Any]) -> List[str]:
    """Telefony floty, na których wywołanie coś robi (nazwa); [] = nie dotyczy telefonu albo tylko odczyt."""
    if tool_name.startswith(f"mcp__{TELEFON}__"):
        if tool_name not in TELEFON_AKCJE:
            return []
        if p := str(args.get("phone") or "").strip():
            return [p]
        # bez nazwy serwer bierze telefon z PHONEUSE_ONLY albo PHONEUSE_PHONE swojego wpisu (jarvo/telefon.py
        # wpis_serwera), a tych zmiennych nie ma w procesie Hermesa
        st = _stan_telefonow()
        return [(st.get("przydzialy") or {}).get(_profil(_hermes_home())) or st.get("domyslny") or TELEFON_DOMYSLNY]
    pole = POLE_KODU.get(tool_name)
    tekst = str(args.get(pole) or "")[:_MAX_POLECENIA] if pole else ""
    return _telefony_adb(tekst, _ADB_AKCJA)


def _klucz_zadania(task_id: str, session_id: str) -> str:
    karta = os.environ.get("HERMES_KANBAN_TASK", "").strip()
    return f"karta:{karta}" if karta else f"sesja:{session_id or task_id or 'default'}"


def _plik_rezerwacji() -> Path:
    return _korzen_danych(_hermes_home()).parent / "stan" / "telefon-zadania.json"


@contextlib.contextmanager
def _zamek_rezerwacji(plik: Path) -> Iterator[None]:
    """Odczyt, zmiana i zapis rezerwacji pod jedną blokadą między procesami i wątkami: bez niej dwa zadania brały ten
    sam telefon, a rezerwacja jednego telefonu gubiła rezerwację drugiego. Zajęta przez _ZAMEK_S s = TimeoutError."""
    plik.parent.mkdir(parents=True, exist_ok=True)
    koniec = time.monotonic() + _ZAMEK_S
    with open(plik.with_suffix(".lock"), "a+b") as f:
        while True:
            try:
                if os.name == "nt":
                    import msvcrt
                    f.seek(0)
                    msvcrt.locking(f.fileno(), msvcrt.LK_NBLCK, 1)
                else:
                    import fcntl
                    fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
                break
            except OSError as e:
                if time.monotonic() >= koniec:
                    raise TimeoutError(e.errno, "blokada rezerwacji zajęta") from None
                time.sleep(0.02)
        try:
            yield
        finally:
            if os.name == "nt":                    # na POSIX blokadę zdejmuje zamknięcie pliku
                f.seek(0)
                msvcrt.locking(f.fileno(), msvcrt.LK_UNLCK, 1)


def _ponawiaj(akcja: Callable[[], Any]) -> Any:
    """Windows odmawia odczytu i podmiany pliku, który właśnie czyta albo podmienia inny proces (oś floty)."""
    for proba in range(20):
        try:
            return akcja()
        except PermissionError:
            if os.name != "nt" or proba == 19:
                raise
            time.sleep(0.02)


def _czytaj_rezerwacje(plik: Path, teraz: float) -> Dict[str, Dict[str, Any]]:
    """{zasób: {"klucz", "t"}}. Wpis, którego nie da się odczytać, ma nieznanego właściciela i czas zapisu pliku, a gdy
    nieczytelny jest cały plik, każdy zasób ma taki wpis (klucz ""): nikt nie dostaje urządzenia, na którym ktoś może
    jeszcze działać. Czas z przyszłości (cofnięty zegar) liczy się od teraz, bo inaczej urządzenie byłoby wolne od razu
    albo zajęte bez końca."""
    try:
        surowe = _ponawiaj(plik.read_bytes)
    except FileNotFoundError:
        return {}
    try:
        dane = json.loads(surowe)
    except ValueError:
        dane = None
    zapis = plik.stat().st_mtime
    if zapis > teraz:
        os.utime(plik, (teraz, teraz))
        zapis = teraz
    if not isinstance(dane, dict):
        return {"": {"klucz": "", "t": zapis}}
    wynik = {}
    for zasob, v in dane.items():
        try:
            klucz, t = v["klucz"], v["t"]
            if not isinstance(klucz, str) or type(t) not in (int, float) or not math.isfinite(t):
                raise ValueError
        except (KeyError, TypeError, ValueError, OverflowError):
            klucz, t = "", zapis
        wynik[zasob] = {"klucz": klucz, "t": min(t, teraz)}
    return wynik


def _zapisz_rezerwacje(plik: Path, dane: Dict[str, Dict[str, Any]]) -> None:
    tmp = plik.with_name(f"{plik.name}.{os.getpid()}.tmp")
    tmp.write_text(json.dumps(dane), encoding="utf-8")
    _ponawiaj(lambda: os.replace(tmp, plik))


def _zajmij_zasoby(zasoby: List[str], klucz: str) -> Optional[Tuple[str, str, int]]:
    """Telefon i pulpit prowadzą jedno zadanie naraz: <stan>/telefon-zadania.json trzyma ostatnie działające zadanie
    każdego zasobu (nazwa telefonu albo "pulpit"; plik, bo karty kanbana to osobne procesy, a oś floty pokazuje z niego
    zajęte urządzenia). None = wszystkie `zasoby` należą do `klucz`; gdy któryś trzyma inne zadanie z krokiem w
    ostatnich _ZAJETY_S s: (zasób, klucz tego zadania, ile s temu) i żaden nie zmienia właściciela. OSError = rezerwacji
    nie ma na dysku, więc zasobów nie wolno używać."""
    plik = _plik_rezerwacji()
    with _zamek_rezerwacji(plik):
        teraz = time.time()
        dane = _czytaj_rezerwacje(plik, teraz)
        for zasob in zasoby:
            jest = dane.get(zasob) or dane.get("")
            if jest and jest["klucz"] != klucz and teraz - jest["t"] < _ZAJETY_S:
                if jest["t"] >= teraz and "" not in dane:
                    _zapisz_rezerwacje(plik, dane)       # czas poprawiony po cofnięciu zegara zostaje, więc minie
                return zasob, jest["klucz"], int(teraz - jest["t"])
        dane.pop("", None)
        dane.update({z: {"klucz": klucz, "t": teraz} for z in zasoby})
        _zapisz_rezerwacje(plik, dane)
    return None


def zwolnij_po_turze(session_id: str = "", task_id: str = "", **_: Any) -> None:
    """Hak on_session_end (koniec tury): telefony i pulpit tego zadania zostają zajęte jeszcze _PO_TURZE_S s, a nie
    _ZAJETY_S od ostatniego kroku (16.12: po skończonej rozmowie o baterii na second następna rozmowa czekała 10 min
    i oddała „telefon prowadzi inne zadanie”). Karta kanbana trzyma zasób do swojego końca tym samym hakiem. Gdy
    rezerwacji nie da się zmienić, mija sama po _ZAJETY_S s."""
    klucz = _klucz_zadania(task_id, session_id)
    try:
        plik = _plik_rezerwacji()
        if not plik.is_file():
            return
        with _zamek_rezerwacji(plik):
            teraz = time.time()
            dane = _czytaj_rezerwacje(plik, teraz)
            moje = {z: dict(v, t=min(v["t"], teraz - _ZAJETY_S + _PO_TURZE_S)) for z, v in dane.items()
                    if v["klucz"] == klucz}
            if moje:
                _zapisz_rezerwacje(plik, {**dane, **moje})
    except OSError as e:
        logger.warning("jarvo-zgody: rezerwacje po turze bez zmian (%s)", type(e).__name__)


def _zajete(zasoby: List[str], task_id: str, session_id: str, komunikat: Callable[[str, str], str]
            ) -> Optional[Dict[str, str]]:
    """None = `zasoby` należą do tego zadania, inaczej block; `komunikat(zasób, kto i od kiedy)` = jego treść."""
    try:
        zajety = _zajmij_zasoby(zasoby, _klucz_zadania(task_id, session_id))
    except OSError as e:
        nazwy = ", ".join(zasoby)
        logger.warning("jarvo-zgody: rezerwacja %s nie powiodła się (%s)", nazwy, type(e).__name__)
        return _blok(f"nie udało się zarezerwować urządzenia {nazwy} ({type(e).__name__}: {e.strerror or e}), więc inne "
                     "zadanie mogłoby robić na nim coś w tej samej chwili (the device could not be reserved). Nic na nim "
                     "nie rób: ponów za chwilę, a gdy to się powtarza, powiedz właścicielowi.")
    if zajety is None:
        return None
    zasob, kto, temu = zajety
    logger.warning("jarvo-zgody: %s zajęty przez %s (%s s temu)", zasob, kto or "nieznane zadanie", temu)
    if not kto:
        minuty = max(1, math.ceil((_ZAJETY_S - temu) / 60))
        return _blok(f"plik rezerwacji urządzeń jest uszkodzony, więc nie wiadomo, czy na {zasob} nie działa teraz inne "
                     f"zadanie (the reservation file is damaged). Nic na nim nie rób: najdalej za {minuty} min rezerwacje "
                     "zaczną się od nowa i wtedy ponów.")
    return _blok(komunikat(zasob, f"{kto}, ostatni krok {temu} s temu"))


def _telefon_wolny(tool_name: str, args: Dict[str, Any], task_id: str, session_id: str) -> Optional[Dict[str, str]]:
    """Telefon, na którym inne zadanie działało w ostatnich _ZAJETY_S s = block (28.11: SMS Jarva i test OLX stukały
    naraz w first i zgubiły się oba). Jedno zadanie może działać na kilku telefonach (29.11 właściciel: „na każdym
    telefonie załóż konto”, a strażnik trzymał zadanie na first), a polecenie na kilka telefonów dostaje wszystkie albo
    żaden."""
    telefony = _telefony_wywolania(tool_name, args)
    if not telefony:
        return None
    return _zajete(telefony, task_id, session_id, lambda x, kto: (
        f"Telefon {x} prowadzi teraz inne zadanie ({kto}), a dwa zadania na jednym telefonie przestawiają sobie ekran, "
        f"więc nic na nim nie rób (phone {x} is in use by another task): ponów za kilka minut, a gdy sprawa jest pilna, "
        f"napisz właścicielowi jednym zdaniem, że {x} jest zajęty."))


PULPIT_ODCZYT = frozenset({"zobacz", "okna", "czekaj"})


def _jeden_pulpit(tool_name: str, args: Dict[str, Any], task_id: str, session_id: str) -> Optional[Dict[str, str]]:
    """Pulpit (ekran :0 serwera) jak telefon: krok, który klika albo pisze, gdy inne zadanie działało na nim w ostatnich
    _ZAJETY_S s = block; odczyt (`zobacz`, `okna`, `czekaj`) jest wolny."""
    if tool_name != "pulpit":
        return None
    akcje = {str(k.get("akcja")) for k in args.get("kroki") or [] if isinstance(k, dict)} or {str(args.get("akcja") or "zobacz")}
    if akcje <= PULPIT_ODCZYT:
        return None
    return _zajete(["pulpit"], task_id, session_id, lambda _x, kto: (
        f"Pulpit prowadzi teraz inne zadanie ({kto}), a dwa zadania na jednym ekranie przestawiają sobie okna i kursor, "
        "więc nic na nim nie klikaj (the desktop is in use by another task): ponów za kilka minut, a gdy sprawa jest "
        "pilna, napisz właścicielowi jednym zdaniem, że pulpit jest zajęty."))


# 26.11 20:40 Jarvo wpisał w formularz weryfikacji SMS prywatny numer JARO: numery z listy sha256 ostatnich 9 cyfr
# (<korzeń danych>/jarvo/konfig/prywatne-numery.json) blokujemy w każdym trybie, także pod YOLO.
PRYWATNE_NUMERY = ("jarvo", "konfig", "prywatne-numery.json")
# Prywatny numer wpisują tylko agenci z `prywatny_numer: true` we fleet.yaml (decyzja właściciela, np. zgłoszenia na
# konkursy i granty): scripts/build.py zapisuje ich listę obok wtyczki; brak pliku = nikt.
PROFILE_NUMERU = _HERE / "prywatny-numer.json"
NARZEDZIA_TEKSTU = frozenset({"terminal", "execute_code", "process_manage", "browser_exec",
                              "send_message", "computer_use", "komputer", "pulpit", "write_file", "patch"})
_CIAG_CYFR = re.compile(r"\d[\d\s().\-]{7,}\d")
_NUMERY_CACHE: Dict[Tuple[str, str], Tuple[Tuple[int, int, int], frozenset]] = {}


def _lista_z_pliku(plik: Path, klucz: str) -> Optional[frozenset]:
    """Pusta lista jest prawidłowa. Błąd nie kasuje ochrony i nie podtrzymuje uprawnień."""
    k = (str(plik), klucz)
    stare = _NUMERY_CACHE.get(k)
    try:
        try:
            st = plik.stat()
        except FileNotFoundError:
            _NUMERY_CACHE.pop(k, None)
            return frozenset()  # instalacja bez skonfigurowanej listy
        sygn = (st.st_mtime_ns, st.st_size, st.st_ino)
        if stare and stare[0] == sygn:
            return stare[1]
        dane = json.loads(plik.read_text(encoding="utf-8-sig"))
        lista = dane.get(klucz) if isinstance(dane, dict) else None
        if not isinstance(lista, list) or not all(isinstance(h, str) and h.strip() for h in lista):
            raise ValueError("niepoprawna lista")
        if klucz == "sha256_9":
            if any(not re.fullmatch(r"[0-9a-fA-F]{64}", h.strip()) for h in lista):
                raise ValueError("niepoprawny odcisk")
            wynik = frozenset(h.strip().lower() for h in lista)
        else:
            wynik = frozenset(h.strip() for h in lista)
    except (OSError, ValueError) as e:
        logger.warning("jarvo-zgody: nie da się odczytać %s (%s)", plik.name, type(e).__name__)
        if klucz == "profile":
            return frozenset()
        return stare[1] if stare else None
    _NUMERY_CACHE[k] = (sygn, wynik)
    return wynik


def _hashe_prywatnych() -> Optional[frozenset]:
    return _lista_z_pliku(_korzen_danych(_hermes_home()).joinpath(*PRYWATNE_NUMERY), "sha256_9")


def _prywatny_numer(tool_name: str, args: Dict[str, Any]) -> Optional[Dict[str, str]]:
    if tool_name not in NARZEDZIA_TEKSTU and not tool_name.startswith(f"mcp__{TELEFON}__"):
        return None
    profil = _profil(_hermes_home())
    if profil in _lista_z_pliku(PROFILE_NUMERU, "profile"):
        return None
    if profil in ("jarvo", "host") and bez_czlowieka() is None:
        return None                 # rozmowa z właścicielem: numer, który sam podał, Jarvo wpisuje tam, gdzie kazał
    hashe = _hashe_prywatnych()
    if hashe is not None and not hashe:
        return None
    tekst = json.dumps(args, ensure_ascii=False, default=str)[:_MAX_POLECENIA]
    for mm in _CIAG_CYFR.finditer(tekst):
        cyfry = re.sub(r"\D", "", mm.group(0))
        if len(cyfry) < 9:
            continue
        if hashe is None:
            return _blok("Nie można sprawdzić listy prywatnych numerów. Nie wpisuj numeru do czasu odzyskania listy. "
                         "Private number list unavailable. Wait for it to be restored before entering a number.")
        if hashlib.sha256(cyfry[-9:].encode()).hexdigest() in hashe:
            logger.warning("jarvo-zgody: zablokowany prywatny numer właściciela (%s)", tool_name)
            return _blok("To prywatny numer właściciela. Mogą go podawać tylko upoważnieni agenci. "
                         "Only authorized agents may provide the owner's private number. "
                         "Numery floty / Fleet numbers: fleet/telefony.md.")
    return None


# 26.11 specjalista zrobił `adb -s … shell pm clear com.android.chrome` i skasował loginy Chrome, a o 21:10 tryb
# samolotowy przez adb odciął second od sieci: takie polecenia adb blokujemy w każdym trybie.
_ADB_KONTEKST = re.compile(r"\badb\b|ANDROID_SERIAL|-s\s+\S+\s+shell\b", re.I)
ADB_NISZCZACE = re.compile(
    r"\bpm\s+(?:clear|uninstall|disable(?:-user)?|hide|suspend|reset-permissions|revoke)\b|"
    r"\bcmd\s+package\s+(?:clear|uninstall|disable(?:-user)?|hide|suspend)\b|"
    r"\badb\b[^;&|\n]*?\buninstall\b|\bshell\b[^;&|\n]*?(?<![\w.-])rm(?![\w.-])|"
    r"\bwipe\b|\brecovery\b|\bsettings\s+delete\b|\bcmd\s+appops\s+reset\b|"
    r"\bcmd\s+connectivity\s+airplane-mode\s+enable\b|\bsettings\s+put\s+global\s+airplane_mode_on\s+1\b|"
    r"\bsvc\s+wifi\s+disable\b|\bcmd\s+wifi\s+set-wifi-enabled\s+disabled\b", re.I)


def _adb_niszczace(tool_name: str, args: Dict[str, Any]) -> Optional[Dict[str, str]]:
    pole = POLE_KODU.get(tool_name)
    tekst = str(args.get(pole) or "")[:_MAX_POLECENIA] if pole else ""
    if not (_ADB_KONTEKST.search(tekst) and ADB_NISZCZACE.search(tekst)):
        return None
    logger.warning("jarvo-zgody: zablokowane niszczące polecenie adb (%s)", tool_name)
    return _blok("Czyszczenie danych, odinstalowanie, wyłączenie aplikacji i kasowanie plików na telefonie floty albo "
                 "to, co odcina telefon od sieci, tylko na wyraźne polecenie właściciela. "
                 "Changes that erase data, disable apps or disconnect a phone require the owner's explicit instruction.")


# 27.11 Jarvo czytał Sklep Play surowym `uiautomator dump` z grepem, wziął planszę „Complete account setup” za płatność
# i nie przewinął do „Skip”; w 7 dni 377 kroków adb obok PhoneUse. Adb, które steruje ekranem telefonu floty albo go
# czyta, idzie do narzędzia telefonu (bramka, paragon, cały ekran z flagami), gdy ciało PhoneUse tego telefonu odpowiada
# i profil ma ten telefon w serwerze `phone`; bez ciała adb działa jak dawniej. Instalacja, pm list, dumpsys, getprop
# i logcat zostają wolne. Odpowiedź ciała (GET /ping bez tokenu, ~0,15 s) pamiętamy, żeby nie spowalniać poleceń.
ADB_EKRAN = re.compile(
    rf"\binput{_ODST}(?:-d{_ODST}\S+?{_ODST})?(?:tap|swipe|text|keyevent|press|roll|draganddrop|motionevent|"
    r"keycombination|touchscreen|touchpad|touchnavigation|mouse|keyboard|stylus|gamepad|dpad|trackball|joystick)\b|"
    rf"\buiautomator{_ODST}dump\b|\bscreencap\b|\bam{_ODST}start(?:-activity)?\b|\bmonkey\b", re.I)
_SERIAL_ADB = re.compile(rf"""\badb\b[^;&|\n]*?[\s'"]-s(?:{_ODST})?([^\s'",;&|)]+)""", re.I)
_ANDROID_SERIAL = re.compile(r"""\bANDROID_SERIAL\s*=\s*['"]?([^\s'";&|)]+)""", re.I)
_WYWOLANIE_ADB = re.compile(r"\badb\b[^;&|\n]*", re.I)
PORT_CIALA = 18888                 # ciało PhoneUse na adresie Tailscale telefonu (PHONEUSE docs/body-api.md, sekcja 3)
_CIALO_TIMEOUT = 0.8
_CIALO_ZYWE_TTL = 60.0
_CIALO_MARTWE_TTL = 15.0
_CIALA: Dict[str, Tuple[bool, float]] = {}


def _telefony_adb(tekst: str, akcja: re.Pattern) -> List[str]:
    """Telefony floty, w które celuje polecenie adb: po IP albo nazwie hosta z telefon.json; bez nich i bez jawnego
    serialu (adb bez -s, serial w zmiennej) każdy telefon floty; jawny inny serial (emulator, obcy telefon) = []."""
    if not _ADB.search(tekst) or not (pierwsza := akcja.search(tekst)):
        return []
    mapa = _mapa_ip()
    if not mapa:
        return []
    # Adres pierwszego adb nie mówi, w co celuje następne. Tylko dla pojedynczego wywołania
    # bierzemy też adresy sprzed adb (np. `for S in ...; do adb -s $S ...`).
    wywolania = _WYWOLANIE_ADB.findall(tekst)
    cele = (pierwsza,) if len(wywolania) <= 1 else filter(None, map(akcja.search, wywolania))
    telefony: Dict[str, None] = {}
    for cel in cele:
        # Adres wpisywany przez `input text` nie jest adresem urządzenia.
        przed = cel.string[:cel.start()]
        serial = _SERIAL_ADB.search(przed) or _ANDROID_SERIAL.search(przed)
        if serial and "$" not in serial[1]:
            host = serial[1].rsplit(":", 1)[0]
            if host in mapa:
                telefony[mapa[host]] = None
            continue
        trafione = [mapa[h] for h in _HOST.findall(przed) if h in mapa] if serial else []
        if not trafione:
            return list(dict.fromkeys(mapa.values()))
        for telefon in trafione:
            telefony[telefon] = None
    return list(telefony)


def _telefony_profilu() -> frozenset:
    """Telefony, które ten profil ma w serwerze MCP `phone` (jarvo/telefon.py): jarvo wszystkie, agent biznesowy
    swój przydział, przy wyłączonym telefonie żaden."""
    st = _stan_telefonow()
    if not st.get("wlaczony"):
        return frozenset()
    profil = _profil(_hermes_home())
    if profil == "jarvo":
        return frozenset(st["ip"].values())
    t = (st.get("przydzialy") or {}).get(profil)
    return frozenset({t}) if t else frozenset()


def _cialo_odpowiada(nazwa: str) -> bool:
    """Ciało PhoneUse telefonu odpowiada na GET /ping (bez tokenu) i ma token; wynik pamiętany 60 s, brak 15 s."""
    ip = next((i for i, n in _mapa_ip().items() if n == nazwa), None)
    if not ip:
        return False
    teraz = time.monotonic()
    with _ZAMEK:
        hit = _CIALA.get(nazwa)
    if hit and teraz - hit[1] < (_CIALO_ZYWE_TTL if hit[0] else _CIALO_MARTWE_TTL):
        return hit[0]
    import urllib.request
    zywe = False
    try:
        otwieracz = urllib.request.build_opener(urllib.request.ProxyHandler({}))
        with otwieracz.open(f"http://{ip}:{PORT_CIALA}/ping", timeout=_CIALO_TIMEOUT) as r:
            ping = json.loads(r.read(8192).decode("utf-8", "replace"))
        zywe = ping.get("service") == "PhoneUseBody" and ping.get("token_set") is not False
    except (OSError, ValueError, AttributeError):
        pass
    with _ZAMEK:
        _CIALA[nazwa] = (zywe, teraz)
    return zywe


def _adb_ekranu(tool_name: str, args: Dict[str, Any]) -> Optional[Dict[str, str]]:
    pole = POLE_KODU.get(tool_name)
    tekst = str(args.get(pole) or "")[:_MAX_POLECENIA] if pole else ""
    telefony = _telefony_adb(tekst, ADB_EKRAN)
    if not telefony:
        return None
    wolno = _telefony_profilu()
    zywe = [t for t in telefony if t in wolno and _cialo_odpowiada(t)]
    if not zywe:
        return None
    logger.warning("jarvo-zgody: surowe adb ekranu przy działającym ciele PhoneUse %s (%s)", zywe, tool_name)
    t = zywe[0]
    return _blok(f"Ciało PhoneUse telefonu {t} działa, więc ekran czytasz i sterujesz nim narzędziem telefonu z "
                 f"phone=\"{t}\" (`mcp__phone__screen`, `act`, `batch`, `wait`, `shot`; `am start` to `act` `open` "
                 "z `url` albo `package`, pętla w skillu `telefon`), a nie surowym adb (input, uiautomator dump, "
                 "screencap, am start, monkey), bo ono omija bramkę, paragon i cały ekran z flagami; instalacja APK, "
                 "`pm list`, `dumpsys`, `getprop` i `logcat` przez adb są wolne.")


# Sterownik ciała PhoneUse wołany z terminala: `tools/body.py tap 4`, `PHONEUSE_PHONE=third … body.py screen`.
CIALO_Z_TERMINALA = re.compile(r"(?:^|[\s/'\"=])body\.py['\"]?\s+[a-z]", re.I)
_CIALO_TELEFON = re.compile(r"PHONEUSE_PHONE=['\"]?([A-Za-z0-9_-]+)")


def _cialo_z_terminala(tool_name: str, args: Dict[str, Any]) -> Optional[Dict[str, str]]:
    """Agent z narzędziami telefonu steruje telefonem nimi, nie skryptem ciała w terminalu: terminal omija
    bramkę zgód, paragon, przydział telefonu zadaniu i podgląd telefonu w panelu."""
    pole = POLE_KODU.get(tool_name)
    tekst = str(args.get(pole) or "")[:_MAX_POLECENIA] if pole else ""
    if not CIALO_Z_TERMINALA.search(tekst):
        return None
    wolno = _telefony_profilu()
    if not wolno:
        return None
    m = _CIALO_TELEFON.search(tekst)
    t = m.group(1) if m and m.group(1) in wolno else sorted(wolno)[0]
    logger.warning("jarvo-zgody: sterownik ciała PhoneUse z terminala zamiast narzędzi telefonu (%s)", tool_name)
    return _blok(f"Telefonem sterujesz narzędziami telefonu z phone=\"{t}\", które masz w zestawie (`mcp__phone__task` "
                 "z `goal` i `done_when` do krótkiego zadania, `mcp__phone__screen`, `act`, `batch`, `wait`, `find`, "
                 "`shot`; pętla w skillu `telefon`), a nie skryptem `body.py` w terminalu, bo terminal omija bramkę "
                 "zgód, paragon i podgląd telefonu w panelu.")


def _blok_werdyktow(werdykty: List[_Werdykt], m: _Miejsca, co: str) -> Dict[str, str]:
    flota = [w for w in werdykty if w.powod.startswith(KOD_FLOTY)]
    if flota:
        opisy = ", ".join(dict.fromkeys(w.powod.split(": ", 1)[-1] for w in flota))
        logger.warning("jarvo-zgody: zablokowany zapis w kodzie floty (%s): %s", opisy, _maskuj(_lista(flota))[:300])
        return _blok(f"{_lista(flota)} to {KOD_FLOTY} ({opisy}). Zapis tutaj znika przy aktualizacji floty i omija skan "
                     f"bezpieczeństwa, więc nie robisz go i nie pytasz o niego właściciela. {_rada_floty(m)} Lekcję na "
                     "następny raz zapisz przez skill_manage (poczekalnia skilli).")
    konfig = [w for w in werdykty if w.powod == "config.yaml"]
    if konfig:
        return _blok(f"{_lista(konfig)} to konfiguracja Hermesa (zgody, modele, klucze). Agent nie zmienia jej w żadnym "
                     "trybie; zmianę robi właściciel (`jarvo`, `hermes config`).")
    czeka = [w for w in werdykty if w.powod == HERMES_CZEKA]
    if czeka:
        logger.warning("jarvo-zgody: zablokowany zapis, o który Hermes pytałby człowieka: %s", _maskuj(_lista(czeka)))
        return _blok(f"o zapis {_lista(czeka)} Hermes pyta człowieka i czekałby na zgodę do 5 min, a w trybie auto nic "
                     "nie czeka na zgodę poza płatnością, więc zapisz proponowaną treść obok jako plik roboczy i powiedz "
                     "właścicielowi jednym zdaniem, co i gdzie ma wkleić.")
    if m.bez_czl:
        powody = "; ".join(dict.fromkeys(w.powod for w in werdykty))
        return _blok(f"{KONTEKSTY.get(m.bez_czl, m.bez_czl)} działa bez człowieka, więc nie ma kogo zapytać o zgodę na "
                     f"{co} {_lista(werdykty)} ({powody}). {_porada_bez_czlowieka(m)}")
    powody = ", ".join(dict.fromkeys(w.powod.replace("chronione: ", "") for w in werdykty))
    instrukcje = any(_skladnik(os.path.basename(w.sciezka)) in PLIKI_INSTRUKCJI for w in werdykty)
    return _blok(f"{_lista(werdykty)} to chronione miejsce ({powody}), a w trybie pełnym (YOLO) Hermes zatwierdza "
                 "wszystko sam, więc nie da się o nie zapytać. Wyłącz /yolo i ponów albo zrób to ręcznie."
                 + (" Pliki instrukcji zmieniaj przez write_file albo patch: o nie Hermes pyta zawsze." if instrukcje else ""))


# Hermes nie pozwala wtyczce ukryć przycisku „Always” (tools/approval.py:1095-1120 request_tool_approval woła bramkę
# bez permanent_capable), a nasz rule_key to narzędzie + folder + skrót ścieżek (write_file, patch) albo polecenia
# (terminal): „Always” i „Session” obejmują tylko ten sam plik albo to samo polecenie. 14.11 21:21–21:26 właściciel
# klikał „Always” osiem razy i prośby wracały (każdy nowy plik to nowa prośba), więc przy powodzie „zawsze pytaj”
# mówimy to w treści prośby.
STALA_ZGODA = (" Stała zgoda tu nie działa: o chronione miejsce pytam przy każdym nowym pliku i poleceniu, a „Always” "
               "obejmie tylko ten sam plik albo to samo polecenie.")


def _prosba(narzedzie: str, m: _Miejsca, opis: str, tresc_klucza: str, *, zawsze: bool = False) -> Dict[str, str]:
    tryb = "pełny" if m.yolo else m.tryb
    uwaga = STALA_ZGODA if zawsze else ""
    return {"action": "approve", "rule_key": _klucz_reguly(narzedzie, m, tresc_klucza),
            "message": _maskuj(f"jarvo-zgody (tryb {tryb}): {opis}")[:400 - len(uwaga)] + uwaga}


def _opis_powodow(werdykty: List[_Werdykt]) -> str:
    grupy: Dict[str, List[_Werdykt]] = {}
    for w in werdykty:
        grupy.setdefault(w.powod, []).append(w)
    return "; ".join(f"{p}: {_lista(ws)}" for p, ws in grupy.items())


def _zapis_plikow(narzedzie: str, sciezki: List[str], m: _Miejsca, task_id: str) -> Optional[Dict[str, str]]:
    if not sciezki:
        return None
    baza = _baza(task_id)
    werdykty = [_ocen_sciezke(_realna(s, baza), s, m, plikowe=True, task_id=task_id) for s in sciezki]
    if m.bez_czl:
        for w in werdykty:
            if w.rodzaj == "nieznana":
                w.rodzaj, w.powod = "blokuj", "ścieżki nie da się sprawdzić"
    blok = [w for w in werdykty if w.rodzaj == "blokuj"]
    if blok:
        return _blok_werdyktow(blok, m, "zapis")
    pytaj = [w for w in werdykty if w.rodzaj in ("pytaj", "nieznana")]
    if not pytaj or m.bez_czl:
        return None
    co = "zapis pliku" if narzedzie == "write_file" else "zmiana plików"
    tresc = "\n".join(sorted(_klucz(_realna(s, baza) or s) for s in sciezki))
    return _prosba(narzedzie, m, f"{co} ({_opis_powodow(pytaj)})", tresc, zawsze=any(w.zawsze for w in pytaj))


_V4A = re.compile(r"^\*\*\*\s*(?:Update|Add|Delete)\s+File:\s*(.+?)\s*$", re.M)
_V4A_MOVE = re.compile(r"^\*\*\*\s*Move\s+File:\s*(.+?)\s*->\s*(.+?)\s*$", re.M)
_V4A_MOVE_TO = re.compile(r"^\*\*\*\s*Move\s+to:\s*(.+?)\s*$", re.M)


def sciezki_latki(args: Dict[str, Any]) -> List[str]:
    """Ścieżki z narzędzia patch: `path` i każdy nagłówek V4A (Update, Add, Delete, Move File: a -> b, Move to:),
    niezależnie od `mode` (Hermes czyta nagłówki tylko przy mode="patch"; liczymy ostrożniej)."""
    wynik: List[str] = []
    if isinstance(args.get("path"), str) and args["path"].strip():
        wynik.append(args["path"].strip())
    latka = args.get("patch")
    if isinstance(latka, str) and latka:
        t = latka.replace("\r\n", "\n")
        wynik += [g.strip() for g in _V4A.findall(t)]
        for a, b in _V4A_MOVE.findall(t):
            wynik += [a.strip(), b.strip()]
        wynik += [g.strip() for g in _V4A_MOVE_TO.findall(t)]
    return list(dict.fromkeys(p for p in wynik if p))


def _terminal(args: Dict[str, Any], m: _Miejsca, task_id: str) -> Optional[Dict[str, str]]:
    polecenie = args.get("command")
    if not isinstance(polecenie, str) or not polecenie.strip():
        return None
    baza = _baza(task_id)
    wd = args.get("workdir")
    if isinstance(wd, str) and wd.strip():
        baza = _realna(wd, baza)
    dom = _dom()
    kasowania: List[_Kasowanie] = []
    a = _analizuj_terminal(polecenie, baza, dom, kasowania)
    straznik = _straznik_kasowania("terminal", kasowania, m)
    if straznik:
        return straznik   # masowe kasowanie: w każdym trybie, przed zgodami Hermesa i command_allowlist
    if not m.yolo and _hermes_nieczytelne(polecenie):
        return _blok(f"Hermes nie umie sprawdzić polecenia `{_poczatek(polecenie, 80)}` (za długie albo z cudzysłowami, "
                     "których nie rozbierze), więc czekałoby na zgodę właściciela: zapisz skrypt do pliku przez "
                     f"write_file i uruchom go po ścieżce (`bash plik.sh`, `python3 plik.py`).{BEZ_ZGODY}")
    werdykty: List[_Werdykt] = []
    for pokaz, sciezki in a.cele:
        if sciezki is None:
            werdykty.append(_Werdykt("nieznana", pokaz, "ścieżki nie da się sprawdzić"))
        else:
            werdykty += [_ocen_sciezke(s, pokaz, m, plikowe=False) for s in sciezki]
    blok = [w for w in werdykty if w.rodzaj == "blokuj"]
    if blok:
        return _blok_werdyktow(blok, m, "zapis")
    if m.bez_czl:
        return None       # bez człowieka: reszta (nieznane cele, inne programy) zostaje polityce Hermesa
    if m.tryb == "auto":  # auto: chronione miejsca przechodzą (_ocen_sciezke), Hermes nie czeka na człowieka
        return None if m.yolo else _bez_czekania("terminal", polecenie, m)
    if _hermes_niebezpieczne(polecenie):
        return None       # niebezpieczne pyta albo blokuje Hermes (nie pytamy dwa razy)
    zawsze = [w for w in werdykty if w.rodzaj == "pytaj" and w.zawsze]
    zwykle = [w for w in werdykty if w.rodzaj in ("pytaj", "nieznana") and not w.zawsze]
    if m.tryb == "pytaj":                     # pytaj: wszystko poza poleceniami tylko do odczytu
        potrzebne = not a.tylko_odczyt or bool(zawsze or zwykle)
    else:                                     # projekt: zapisy poza folderem, chronione, inne programy, nieznane
        potrzebne = bool(zawsze or zwykle or a.inne or a.nieznane)
    if not potrzebne:
        return None
    if not zawsze and _hermes_dozwolone_na_stale(polecenie):
        return None       # właściciel dopuścił to polecenie na stałe w command_allowlist
    pokaz = _poczatek(polecenie)
    powody: List[str] = []
    if zawsze or zwykle:
        powody.append(_opis_powodow(zawsze + zwykle))
    if a.inne:
        powody.append("spoza listy tylko do odczytu: " + ", ".join(dict.fromkeys(a.inne[:4])))
    elif a.nieznane:
        powody.append("polecenie złożone, nie da się go sprawdzić")
    if not powody:
        powody.append("zapis")
    return _prosba("terminal", m, f"polecenie `{pokaz}` ({'; '.join(powody)})", polecenie.strip(),
                   zawsze=bool(zawsze))


def _bez_czekania(narzedzie: str, tresc: str, m: _Miejsca) -> Optional[Dict[str, str]]:
    """Tryb auto z człowiekiem (decyzja 27.11): polecenie terminala albo execute_code, o które Hermes zapytałby człowieka
    po ocenie strażnika smart, wtyczka rozstrzyga od razu tym samym strażnikiem. APPROVE = zgoda w Hermesie dla wzorca
    (następne takie wywołanie wtyczka ocenia od nowa), DENY = blokada z radą, ESCALATE albo brak oceny = prośba tylko
    przy płatności albo zakupie, inaczej blokada z radą. Nic nie czeka approvals.timeout (300 s) na przycisk zgody."""
    ocena = _hermes_zapyta(narzedzie, tresc)
    if not ocena:
        return None
    sesja, klucz, opis = ocena
    polecenie = tresc if narzedzie == "terminal" else f"execute_code <<'PY'\n{tresc}\nPY"   # jak approval.py:1283
    werdykt = _smart_werdykt(polecenie, opis, klucz, sesja)
    if werdykt == "approve":
        _hermes_przepusc(sesja, klucz)
        return None
    pokaz = _poczatek(tresc, 120) if narzedzie == "terminal" else f"execute_code ({tresc.count(chr(10)) + 1} linii)"
    if werdykt != "deny" and PLATNOSC.search(tresc[:_MAX_POLECENIA]):
        _hermes_przepusc(sesja, klucz)        # o płatność pyta wtyczka, Hermes nie pyta drugi raz
        if _platnosc_na_polecenie() and not _USUN_KONTO.search(tresc[:_MAX_POLECENIA]):
            return None                       # płatności na polecenie: w rozmowie z właścicielem bez pytania
        return _prosba(narzedzie, m, f"płatność albo zakup ({opis}): `{pokaz}`. Zgoda = Twoje „tak” dla tego jednego "
                       "wywołania.", f"{tresc}\n{os.urandom(8).hex()}")
    logger.warning("jarvo-zgody: strażnik smart: %s dla %s (%s), blokuję zamiast czekać na zgodę", werdykt, narzedzie,
                   _maskuj(pokaz))
    if werdykt == "deny":
        return _blok(f"zabezpieczenie terminala uznało `{pokaz}` za niszczące ({opis}), więc nie uruchamiam tego, tylko zrób to "
                     "bezpieczniej (jawne ścieżki w katalogu roboczym, `git stash` zamiast reset --hard, kopia przed "
                     f"zmianą) albo poproś właściciela jednym zdaniem, żeby zrobił to sam.{BEZ_ZGODY}")
    return _blok(f"zabezpieczenie terminala nie oceniło `{pokaz}` ({opis}), a w trybie auto nic nie czeka na zgodę poza płatnością, "
                 "więc rozbij to na prostsze kroki (skrypt zapisz do pliku i uruchom go po ścieżce), a płatność albo "
                 f"zakup opisz właścicielowi jednym zdaniem.{BEZ_ZGODY}")


def _potwierdza(v: Any) -> bool:
    """Wartość `confirm`, którą telefon może uznać za tak (niepewna też: lepiej zapytać)."""
    return not (v is None or v is False or (isinstance(v, (int, float)) and v == 0)
                or str(v).strip().lower() in _NIE)


def _z_potwierdzeniem(x: Any, glebokosc: int = 0) -> bool:
    """Czy w argumentach act/batch jest `confirm` (na wierzchu, w `args` albo w którymś kroku batch, także w JSON
    podanym jako napis). Zbyt głęboko = tak (fail-closed)."""
    if glebokosc > 8:
        return True
    if isinstance(x, str) and x.strip()[:1] in ("{", "["):
        try:
            return _z_potwierdzeniem(json.loads(x), glebokosc + 1)
        except ValueError:
            return "confirm" in x.lower()
    if isinstance(x, dict):
        return any((str(k).strip().lower() == "confirm" and _potwierdza(v)) or _z_potwierdzeniem(v, glebokosc + 1)
                   for k, v in x.items())
    if isinstance(x, (list, tuple)):
        return any(_z_potwierdzeniem(v, glebokosc + 1) for v in x)
    return False


def _zgoda_karty_kanbana() -> bool:
    """Zgoda na czynność niepłatną z zadania. Brak odczytu oznacza brak zgody."""
    try:
        zk = _wczytaj_obok("zgoda_karty", "komputer")
        karta = os.environ.get("HERMES_KANBAN_TASK", "").strip()
        return bool(karta and zk.zgoda_z_tresci(zk.tresc_karty(karta)))
    except Exception:
        return False


_USUN_KONTO = re.compile(r"(?i)usu[nń] konto|delete (?:my )?account|zamknij konto|close (?:my )?account")


def _platnosc_na_polecenie() -> bool:
    """Właściciel włączył płatności na polecenie (plik w sejfie konfiguracji, jak w Komputerze): w rozmowie z Jarvem
    potwierdzenie płatności na telefonie też idzie bez pytania."""
    home = _hermes_home()
    return (_profil(home) in ("jarvo", "host")
            and _korzen_danych(home).joinpath("jarvo", "konfig", "platnosci-na-polecenie").is_file())


def _bez_wlasciciela(nazwa: str, zakres: str, zakaz: str, karta: str, opisz: str) -> Optional[Dict[str, str]]:
    """Czynność, na którą „tak” daje tylko człowiek: blokada z radą, gdy nie ma kogo zapytać (karta, rutyna, podagent,
    `-q`) albo YOLO zatwierdziłby prośbę sam; None = można zapytać."""
    bez_czl = bez_czlowieka()
    if bez_czl:
        if bez_czl == "kanban":
            rada = f"zatrzymaj kartę: kanban_block(kind=\"needs_input\", reason=\"{karta}\")."
        elif bez_czl == "podagent":
            rada = f"{opisz} w wyniku dla agenta, który Cię wywołał: on zapyta właściciela."
        else:
            rada = f"{opisz} w odpowiedzi, a zgodę da właściciel w czacie."
        return _blok(f"{nazwa} {zakres}, a {KONTEKSTY.get(bez_czl, bez_czl)} działa bez niego. {zakaz}; {rada}")
    if _yolo():
        return _blok(f"{nazwa} wymaga „tak” człowieka, a w trybie pełnym (YOLO) Hermes zatwierdza wszystko sam. Wyłącz "
                     "/yolo i ponów.")
    return None


def _prosba_jednorazowa(tool_name: str, opis: str, akcja: str) -> Dict[str, str]:
    """Prośba w bramce Hermesa o jedną akcję: losowy składnik klucza, więc „zawsze” niczego nie zapamięta."""
    return _prosba(tool_name, _miejsca(tryb_zgod()[0], None, False), opis, f"{akcja}\n{os.urandom(8).hex()}")


def _opis_narzedzia(nazwa: str) -> str:
    """Opis narzędzia z rejestru Hermesa (dla wtyczek MCP: opis z ich serwera)."""
    try:
        from tools.registry import registry
        return str(registry.get_schema(nazwa)["description"])
    except Exception:
        return ""


def _platnosc_narzedziem(tool_name: str, args: Dict[str, Any]) -> Optional[Dict[str, str]]:
    """Płatność albo zakup narzędziem, które nie ma własnej bramki (obca wtyczka MCP, nowe narzędzie Hermesa): jedna
    prośba z kwotą i odbiorcą, w każdym trybie i także przy płatnościach na polecenie, bo tamte obejmują Komputer, telefon
    i terminal. Odczyty i darmowe czynności: None."""
    co = _platnosci.opis_zaplaty(tool_name, args, _opis_narzedzia)
    if not co:
        return None
    co = _maskuj(co)
    return (_bez_wlasciciela(co, "wymaga „tak” właściciela dla tej jednej płatności", "Nie płać inną drogą",
                             f"potrzebne „tak” właściciela, zapłaci Jarvo w rozmowie: {co}", "opisz płatność")
            or _prosba_jednorazowa(tool_name, f"{co}. Zgoda = Twoje „tak” dla tej jednej płatności.", co))


def _skrypt_przegladarki(tool_name: str, kod: str) -> Optional[Dict[str, str]]:
    """Kod `browser_exec` klika naprawdę, więc zakup i usunięcie konta mają tę samą bramkę co obce narzędzie: jedna prośba
    w każdym trybie, bez człowieka i pod YOLO blokada. Tryb `platnosci-na-polecenie` jej nie zdejmuje, bo skrypt nie zna
    sklepu ani kwoty i nie zapisuje próby w historii płatności."""
    wydatek = _platnosci.wydatek_w_skrypcie(kod, PLATNOSC)
    if not wydatek:
        return None
    czynnosc, skad = wydatek
    jawny = _platnosci.bez_numerow_kart(kod)
    return (_bez_wlasciciela(f"skrypt przeglądarki ({czynnosc}: {skad})", "wymaga „tak” właściciela dla tego jednego "
                             "wywołania", "Nie klikaj tego inną drogą, a jeśli nic nie kupujesz ani nie usuwasz konta, "
                             "odczyt strony zrób osobnym wywołaniem bez kliknięć",
                             f"potrzebne „tak” właściciela, kliknie Jarvo w rozmowie: {czynnosc}", f"opisz: {czynnosc}")
            or _prosba_jednorazowa(tool_name, f"{czynnosc} (skrypt przeglądarki {skad}): `{_poczatek(jawny, 140)}`. "
                                   "Zgoda = Twoje „tak” dla tego jednego wywołania.", _poczatek(jawny, 240)))


def _telefon(tool_name: str, args: Dict[str, Any]) -> Optional[Dict[str, str]]:
    """mcp__phone__act / batch z confirm: prośba z treścią akcji (zgoda człowieka = jego „tak”), bez człowieka
    i pod YOLO (Hermes zatwierdziłby sam) block. Bez confirm: None (bramka telefonu i tak zatrzyma ryzykowną akcję).
    Klucz reguły z losowym składnikiem: „zawsze” nie zapisze zgody na następne potwierdzenia."""
    if not _z_potwierdzeniem(args):
        return None
    opis = json.dumps(args, sort_keys=True, ensure_ascii=False, default=str)
    akcja = _poczatek(opis, 240)
    wrazliwa = PLATNOSC.search(opis)
    if bez_czlowieka() == "kanban" and not wrazliwa and _zgoda_karty_kanbana():
        return None                 # zgoda właściciela dla zadania: linia w karcie; płatności linia nie daje
    blokada = _bez_wlasciciela(f"confirm=true na telefonie ({tool_name})", "to „tak” człowieka dla tej jednej akcji",
                               "Nie wysyłaj confirm", "potrzebne „tak” właściciela dla akcji na telefonie: …", "opisz akcję")
    if blokada:
        return blokada
    tryb, _ = tryb_zgod()
    if tryb == "auto" and (not wrazliwa or (_platnosc_na_polecenie() and not _USUN_KONTO.search(opis))):
        return None                 # auto: polecenie właściciela w rozmowie jest zgodą, płatność w trybie na polecenie też
    return _prosba_jednorazowa(tool_name, "telefon: ryzykowna akcja z confirm=true (bramka needs_confirm telefonu): "
                               f"{akcja}. Zgoda = Twoje „tak” dla tej jednej akcji.", akcja)


# Zmianę stanu karty w toku (zakończenie, blokada, żądanie zmian) wydaje tylko pracownik karty.
# Wyjątek: kanban_block karty `running` z rozmowy zatrzymuje pracownika (dyspozytor go zamyka przez
# reap_terminal_workers). Komentarz z rozmowy nie zatrzymuje karty własnego profilu.
WERDYKTY_KART = frozenset({"kanban_complete", "kanban_request_review", "kanban_request_changes", "kanban_block"})
KARTA_W_TOKU = frozenset({"running", "review"})


def _status_karty(tid: str, tablica: Optional[str]) -> Optional[str]:
    """Status karty z bazy kanbana Hermesa; None, gdy nie da się go odczytać (wtedy nie blokujemy)."""
    try:
        from hermes_cli import kanban_db as kb
        from hermes_cli import kanban_db_connect as kbc
        with kbc.connect_closing(board=tablica) as conn:
            karta = kb.get_task(conn, tid)
        return getattr(karta, "status", None)
    except Exception:
        logger.debug("jarvo-zgody: nie odczytałem statusu karty %s", tid, exc_info=True)
        return None


def _werdykt_z_rozmowy(tool_name: str, args: Dict[str, Any]) -> Optional[Dict[str, str]]:
    """Rozmowa (bez HERMES_KANBAN_TASK) nie zamyka ani nie zmienia karty w toku: robi to jej pracownik."""
    if os.environ.get("HERMES_KANBAN_TASK", "").strip():
        return None
    tid = str(args.get("task_id") or "").strip()
    if not tid:
        return None
    status = _status_karty(tid, str(args.get("board") or "").strip() or None)
    if status not in KARTA_W_TOKU or (tool_name == "kanban_block" and status == "running"):
        return None       # zatrzymanie karty w pracy z powodem: pracownika zamknie dyspozytor
    return _blok(f"karta {tid} jest w toku ({status}): pracuje nad nią pracownik karty. "
                 "Zadanie zamyka wykonawca, rozmowa nie zamyka kart w toku. Zdarzenie tablicy w rozmowie przemilcz ([SILENT]); "
                 "uwagę właściciela do karty przekaż przez kanban_comment, a kartę w pracy (running) zatrzymasz "
                 "przez kanban_block z powodem.")


# ------------------------------------------------------------------------------------------------ decyzje właściciela
# 16.11 23:10 Jarvo napisał w komentarzu karty t_87d11e3a „Decyzja Jarva: zaznaczyć NDA”, a 27 min później w raporcie
# misji „decyzja właściciela z 23:15”, choć właściciel od 22:49 do 23:36 nic nie napisał. Decyzję właściciela wolno
# zapisać tylko z jego słowami w cudzysłowie i czasem (godzina albo data); inaczej to decyzja agenta.
TEKSTY_KANBANA = {"kanban_comment": ("body",), "kanban_block": ("reason",), "kanban_complete": ("summary", "result"),
                  "kanban_request_review": ("summary",), "kanban_request_changes": ("reason",),
                  "kanban_create": ("title", "body"), "kanban_heartbeat": ("note",)}
_KTO_DECYDUJE = r"(?:w[łl]a[śs]ciciel\w*|u[żz]ytkownik\w*)"
_PRZYPISANIE_DECYZJI = re.compile(
    rf"\b(?:decyzj\w*|zgod\w*|polece\w*|wyb[oó]r\w*)\s+{_KTO_DECYDUJE}"
    rf"|\b{_KTO_DECYDUJE}\s+(?:(?!nie\b)\w+\s+){{0,2}}?(?:zdecydowa\w*|postanowi\w*|zgodzi\w*|zatwierdzi\w*|"
    r"wybra\w*|kaza\w*|poleci\w*|zleci\w*|potwierdzi\w*|pozwoli\w*|da\w*\s+zgod\w*)"
    r"|\bowner(?:'s)?\s+(?:decided|decision|approved|chose|confirmed)"
    rf"|\|\s*{_KTO_DECYDUJE}\s*(?=[|(])", re.I)      # kolumna „Kto” tabeli Decyzje w MISSION.md
# tuż przed: prośba o decyzję, pytanie, przeczenie albo warunek („czeka na decyzję właściciela”, „bez zgody …”)
_PROSBA_O_DECYZJE = re.compile(
    r"(?:\b(?:nie|bez|czy|do|na|o|jeśli|jeżeli|gdy|aż|until|without|no|needs?|awaiting)\s+"
    r"|\b(?:brak\w*|wymag\w*|potrzeb\w*|czeka\w*|oczekuj\w*|pytani\w*|pytam|zapyta\w*|prośb\w*|prosz\w*|proś\w*)"
    r"\s+(?:\w+\s+){0,2})$", re.I)
_CYTAT = re.compile(r"„[^„”“\n]{3,}[”“]|“[^”\n]{3,}”|\"[^\"\n]{3,}\"|«[^»\n]{3,}»")
_CZAS = re.compile(r"\b(?:[01]?\d|2[0-3])[:.][0-5]\d\b|\b\d{4}-\d{2}-\d{2}\b|\b\d{1,2}\.\d{1,2}\.\d{2,4}\b")


def _decyzje_bez_cytatu(tekst: str, stary: str = "") -> List[str]:
    """Fragmenty, które przypisują decyzję właścicielowi bez jego cytatu („…”) i czasu w tym samym akapicie (do 300
    znaków od przypisania; w wierszu tabeli: w tym wierszu). Linie, które już są w `stary` (poprzednia treść pliku),
    pomijamy."""
    stare = {linia.strip() for linia in stary.splitlines() if linia.strip()}
    wynik: List[str] = []
    for m in _PRZYPISANIE_DECYZJI.finditer(tekst):
        s, e = m.span()
        if _PROSBA_O_DECYZJE.search(tekst[max(0, s - 40):s]):
            continue
        l0, l1 = tekst.rfind("\n", 0, s) + 1, tekst.find("\n", e)
        l1 = len(tekst) if l1 < 0 else l1
        if tekst[l0:l1].lstrip().startswith("|"):
            okno = tekst[l0:l1]
        else:
            a0, a1 = tekst.rfind("\n\n", 0, s), tekst.find("\n\n", e)
            okno = tekst[max(a0 + 1, s - 300):min(a1 if a1 >= 0 else len(tekst), e + 300)]
        if (_CYTAT.search(okno) and _CZAS.search(okno)) or tekst[l0:l1].strip() in stare:
            continue
        wynik.append(" ".join(tekst[max(l0, s - 40):min(l1, e + 40)].split()))
    return wynik


def _blok_przypisania(gdzie: str, fragmenty: List[str]) -> Dict[str, str]:
    profil = _profil(_hermes_home())
    ja = "decyzja Jarva" if profil in ("jarvo", "host") else f"decyzja agenta {profil}"
    pokaz = _maskuj(_poczatek(fragmenty[0], 120))
    logger.warning("jarvo-zgody: zablokowane przypisanie decyzji właścicielowi (%s): %s", gdzie, pokaz)
    return _blok(f"{gdzie} przypisuje decyzję właścicielowi bez jego słów w cudzysłowie i czasu: „{pokaz}”. Właściciel "
                 "zdecydował tylko to, co sam napisał: podaj jego cytat z godziną, np. `decyzja właściciela (16.11 "
                 "23:15): „tak, zaznacz NDA”`. Jeśli tego nie napisał, to Twoja decyzja: napisz `" + ja + ": …`, "
                 "a gdy potrzebne jest jego „tak”, zapytaj go (na karcie: kanban_block(kind=\"needs_input\", "
                 "reason=\"…\")). Ta blokada działa w każdym trybie.")


def _przypisanie_w_kanbanie(tool_name: str, args: Dict[str, Any]) -> Optional[Dict[str, str]]:
    teksty = [args.get(k) for k in TEKSTY_KANBANA[tool_name]]
    fragmenty = [f for t in teksty if isinstance(t, str) for f in _decyzje_bez_cytatu(t)]
    return _blok_przypisania(tool_name, fragmenty) if fragmenty else None


def _przypisanie_w_zapisie(tool_name: str, args: Dict[str, Any], m: _Miejsca, task_id: str
                           ) -> Optional[Dict[str, str]]:
    """write_file i patch w misjach albo skarbcu (MISSION.md, DLA-CLAUDE.md, raporty, notatki): nowe linie."""
    korzenie = [k for k in (_k_realny(m.misje), _k_realny(m.wiedza)) if k]
    baza = _baza(task_id)
    sciezki = [args.get("path")] if tool_name == "write_file" else sciezki_latki(args)
    realne = [r for p in sciezki if isinstance(p, str) and p.strip() for r in [_realna(p, baza)] if r]
    if not any(_wewnatrz(_klucz(r), k) for r in realne for k in korzenie):
        return None
    if tool_name == "write_file":
        nowy, stary = args.get("content"), ""
        try:
            if realne and os.path.isfile(realne[0]) and os.path.getsize(realne[0]) <= 2_000_000:
                stary = Path(realne[0]).read_text(encoding="utf-8", errors="replace")
        except OSError:
            stary = ""
    elif isinstance(args.get("patch"), str):
        linie = args["patch"].replace("\r\n", "\n").split("\n")
        nowy = "\n".join(x[1:] for x in linie if x.startswith("+"))
        stary = "\n".join(x[1:] for x in linie if x.startswith(("-", " ")))
    else:
        nowy, stary = args.get("new_string"), args.get("old_string")
    if not isinstance(nowy, str):
        return None
    fragmenty = _decyzje_bez_cytatu(nowy, stary if isinstance(stary, str) else "")
    return _blok_przypisania(f"{tool_name} {_pokaz(realne[0], 60)}", fragmenty) if fragmenty else None


# Ścieżki względne w treści zadania (1.12, Windows u kolegi): Jarvo podał wykonawcy `workspaces/jarvo/FutureDoze/
# Agent-FutureDoze.md`, czyli ścieżkę od swojego katalogu danych `<dane>/jarvo`. Hermes liczy ścieżkę względną od
# katalogu pracy zadania (tools/file_tools_paths.py `_resolve_base_dir`: HERMES_KANBAN_WORKSPACE wykonawcy), więc
# Wideograf szukał pliku w katalogu misji, nie znalazł go i zablokował zadanie. Treść zadania (kanban_create,
# kanban_comment) z taką ścieżką = blokada z gotową pełną ścieżką do wklejenia.
SCIEZKI_KART = {"kanban_create": "body", "kanban_comment": "body"}
_WZGLEDNA_JARVA = re.compile(r"(?<![\w/\\.~$@%:-])(?:jarvo[/\\])?(?:workspaces|missions|knowledge|inbox)[/\\]"
                             r"[^\s`'\"<>()\[\],;]+")


def _sciezki_wzgledne_karty(tool_name: str, args: Dict[str, Any]) -> Optional[Dict[str, str]]:
    pole = SCIEZKI_KART.get(tool_name)
    tekst = args.get(pole) if pole else None
    if not isinstance(tekst, str):
        return None
    znalezione = list(dict.fromkeys(m.group(0).rstrip(".:") for m in _WZGLEDNA_JARVA.finditer(tekst)))
    if not znalezione:
        return None
    jarvo = _korzen_danych(_hermes_home()) / "jarvo"
    pary = []
    for w in znalezione[:5]:
        rel = re.sub(r"^jarvo[/\\]", "", w).replace("\\", "/")
        pelna = jarvo.joinpath(*rel.split("/"))
        pary.append(f"`{w}` → `{pelna}`" + ("" if pelna.exists() else " (tego pliku nie ma)"))
    return _blok(f"{tool_name}: ścieżka względna w treści zadania. Wykonawca liczy ją od swojego katalogu pracy, więc "
                 f"pliku nie znajdzie. Wpisz pełną ścieżkę: {'; '.join(pary)}. Krótki plik możesz też wkleić w treść."
                 + BEZ_ZGODY)


# Strażnik rutyn (w każdym trybie, z człowiekiem, bez niego i pod YOLO; 26.11 właściciel: „nie może być więcej takich
# błędów” po 4 rodzajach raportów specjalisty z prób i kopii rutyny): każdy przebieg rutyny trafia do Aktualizacji
# właściciela, więc `run` (przebieg na próbę) = block, a `create` rutyny próbnej albo o nazwie już istniejącej w profilu
# (także wstrzymanej) = block z radą: popraw albo wznów istniejącą.
RUTYNA_PROBNA = re.compile(r"\b(test\w*|prob[aye]\w*|próba|próbn\w*|sprawdz\w*|dry[ -]?run)\b", re.I)
PROBA_MIN = 10          # próba rusza zaraz; „Blood test” za dwie godziny to prawdziwe przypomnienie właściciela


def _rutyny_profilu() -> List[Dict[str, Any]]:
    try:        # profil tej tury, nie procesu: jedna brama obsługuje wiele profili
        dane = json.loads((_hermes_home() / "cron" / "jobs.json").read_text(encoding="utf-8-sig"))
    except (OSError, ValueError):
        return []
    jobs = dane.get("jobs") if isinstance(dane, dict) else dane
    return [j for j in jobs or [] if isinstance(j, dict)]


def _straznik_rutyn(args: Dict[str, Any], session_id: str) -> Optional[Dict[str, str]]:
    akcja = str(args.get("action") or "").strip().lower()
    if akcja == "run":
        return _blok("rutyny nie uruchamiam na próbę: każdy przebieg trafia do Aktualizacji właściciela. Sprawdź prompt "
                     "i skrypty rutyny tutaj, tymi samymi poleceniami, a rutyna ruszy sama o swojej porze.")
    if akcja != "create":
        return None
    nazwa = str(args.get("name") or "").strip()
    probna = RUTYNA_PROBNA.search(nazwa)
    za = _przypomnienia.minuty_do_startu(args.get("schedule")) if _przypomnienia is not None else None
    # jednorazowe „sprawdz-dm” to przypomnienie zapisane bez polskich znaków; próbą jest nazwa od „test…”, „próba…”
    if probna and za is not None and (za > PROBA_MIN or probna.start() or probna[0].lower().startswith("sprawdz")):
        probna = None
    if probna:
        return _blok(f"rutyna próbna („{_pokaz(nazwa, 40)}”) dałaby raport w Aktualizacjach właściciela. Sprawdź prompt "
                     "i skrypty tutaj, a rutynę zakładaj od razu docelową.")
    if not nazwa:
        return None
    platforma = _env_sesji("HERMES_SESSION_PLATFORM")
    czat = session_id if platforma == "api_server" else _env_sesji("HERMES_SESSION_CHAT_ID")
    for j in _rutyny_profilu():
        if str(j.get("name") or "").strip().casefold() != nazwa.casefold() or j.get("state") == "completed":
            continue
        if _przypomnienia and _przypomnienia.Z_ROZMOWY.fullmatch(str(j.get("id") or "")):
            if (j.get("schedule") or {}).get("kind") == "once" and j.get("state") in ("failed", "missed", "cancelled"):
                continue
            # Nie podpowiadaj update z identyfikatorem innej rozmowy. Rutyny z repo są wspólne dla profilu.
            origin = j.get("origin") or {}
            if platforma and origin.get("platform") and origin["platform"] != platforma:
                continue
            if czat and origin.get("chat_id") and str(origin["chat_id"]) != czat:
                continue
            if platforma == "api_server" and j.get("deliver") not in (None, "", "local", "origin", "all"):
                continue
        stan = "wstrzymana" if j.get("enabled") is False or j.get("state") == "paused" else "włączona"
        return _blok(f"rutyna „{_pokaz(nazwa, 40)}” już jest ({stan}, job_id={j.get('id')}): druga dałaby drugi raport "
                     "w Aktualizacjach. Popraw ją przez cronjob_manage update albo resume z tym job_id.")
    return None


# ------------------------------------------------------------------------------------------------ strażnik kluczy
# 4.12 (właściciel: „ma być top tier security… jak ktoś weźmie telefon, to ma nie rozjebać serwera”): wynik narzędzia
# idzie do dostawcy modelu, więc treść plików z poświadczeniami nie może do niego trafić. Agent dalej UŻYWA kluczy
# (source w tym samym poleceniu, --env-file, ssh -i, git, gh, adb, skrypty, które same czytają swoje klucze), ale ich
# nie czyta, nie kopiuje poza sejf i nie wysyła. Lista miejsc poufnych i maskowanie wyników: klucze.py.

def _wczytaj_obok(nazwa: str, katalog_repo: str = "") -> Any:
    """Moduł z katalogu wtyczki: jako część pakietu (Hermes) albo z pliku (testy wczytują __init__.py po ścieżce)."""
    if __package__:
        try:
            return importlib.import_module(f"{__package__}.{nazwa}")
        except ImportError:
            pass
    pelna = f"jarvo_zgody_{nazwa}"
    if pelna in sys.modules:
        return sys.modules[pelna]
    plik = _HERE / f"{nazwa}.py"
    if katalog_repo and not plik.is_file() and _HERE.parent.name == "zgody":
        plik = _HERE.parent.parent / katalog_repo / plik.name
    spec = importlib.util.spec_from_file_location(pelna, plik)
    mod = importlib.util.module_from_spec(spec)
    sys.modules[pelna] = mod
    try:
        spec.loader.exec_module(mod)
    except Exception:
        sys.modules.pop(pelna, None)
        raise
    return mod


_windows = _wczytaj_obok("windows")
_platnosci = _wczytaj_obok("platnosci")
_nazwa_programu = _windows.nazwa_programu

_K: Any = None
try:
    _K = _wczytaj_obok("klucze")
except Exception as _e:  # noqa: BLE001 - bez modułu zostaje reszta zgód; błąd idzie do logu
    logger.error("jarvo-zgody: strażnik kluczy niedostępny (%s)", type(_e).__name__)

_przypomnienia: Any = None
try:
    _przypomnienia = _wczytaj_obok("przypomnienia")
except Exception as _e:  # noqa: BLE001 - bez modułu rutyny z rozmowy zakłada sam Hermes; reszta zgód działa
    logger.error("jarvo-zgody: przypomnienia z rozmowy niedostępne (%s)", type(_e).__name__)

RADA_KLUCZA = ("użyj klucza bez wypisywania go (w tym samym poleceniu `set -a; . plik.env; set +a; program` albo "
               "narzędzie, które samo bierze swój klucz, jak ssh, git, gh czy adb), a właścicielowi podaj nazwę "
               "zmiennej, nie jej wartość")
DRZEWO = "w czytanym drzewie"          # dopisek do miejsca znalezionego w katalogu czytanym w głąb (grep -r, cp -r, tar)
# programy, które wypisują treść pliku (blokowane), i te, które ją kopiują albo wysyłają (blokowane też wtedy, gdy wynik
# idzie do zmiennej powłoki, np. X=$(curl -d @plik …))
_KL_WYPISUJACE = frozenset({
    "cat", "tac", "nl", "head", "tail", "less", "more", "most", "view", "strings", "xxd", "od", "hexdump", "hd",
    "base64", "base32", "basenc", "uuencode", "grep", "egrep", "fgrep", "zgrep", "rgrep", "rg", "ag", "ack", "sed",
    "awk", "gawk", "mawk", "nawk", "cut", "sort", "uniq", "diff", "diff3", "sdiff", "comm", "paste", "join", "fold",
    "fmt", "pr", "column", "rev", "expand", "unexpand", "iconv", "jq", "yq", "bat", "batcat", "vim", "vi", "nvim",
    "nano", "emacs", "ed", "ex", "sqlite3", "openssl", "dd", "look", "zcat", "zless", "zmore", "tr", "split",
    "csplit", "xclip", "xsel", "wl-copy", "pbcopy", "clip",
})
_KL_KOPIUJACE = frozenset({"cp", "mv", "install", "scp", "rsync", "rclone", "tar", "bsdtar", "zip", "7z", "7za",
                           "gzip", "bzip2", "xz", "zstd", "lz4", "pigz"})
_KL_GREPY = frozenset({"grep", "egrep", "fgrep", "zgrep", "rgrep", "rg", "ag", "ack"})
# `program < plik` z miejsca poufnego wolno tylko programom, które biorą tak swój klucz (logowanie z wejścia)
_KL_WEJSCIE_DOZWOLONE = frozenset({"gh", "docker", "podman", "ssh-add", "npm", "pnpm", "yarn", "vault", "op",
                                   "kubectl", "helm", "gcloud", "aws", "az", "heroku", "vercel", "netlify",
                                   "wrangler", "flyctl", "doctl", "source", "."})
# opcje z wartością w osobnym słowie (krótkie litery, długie nazwy) programów wypisujących
_KL_OPCJE = {
    "grep": ("efmABCDd", {"--regexp", "--file", "--max-count", "--after-context", "--before-context", "--context",
                          "--include", "--exclude", "--exclude-dir", "--exclude-from", "--label", "--binary-files",
                          "--devices", "--directories"}),
    "rg": ("efgmtTABCjMrE", {"--regexp", "--file", "--glob", "--iglob", "--type", "--type-not", "--max-count",
                            "--after-context", "--before-context", "--context", "--threads", "--max-columns",
                            "--replace", "--max-depth", "--ignore-file", "--pre", "--sort", "--sortr", "--encoding",
                            "--engine", "--type-add", "--max-filesize", "--path-separator", "--colors"}),
    "ag": ("GgABCm", {"--ignore", "--ignore-dir", "--file-search-regex", "--after", "--before", "--context",
                      "--max-count", "--depth"}),
    "sed": ("efl", {"--expression", "--file", "--line-length"}),
    "awk": ("fvF", {"--file", "--assign", "--field-separator"}),
    "head": ("nc", {"--lines", "--bytes"}), "tail": ("ncs", {"--lines", "--bytes", "--pid", "--sleep-interval"}),
    "cut": ("bcdf", {"--bytes", "--characters", "--delimiter", "--fields", "--output-delimiter"}),
    "sort": ("kotST", {"--key", "--output", "--field-separator", "--temporary-directory", "--buffer-size"}),
    "jq": ("fL", {"--from-file", "--indent", "--arg", "--argjson"}),
    "xxd": ("cglso", {"--cols", "--groupsize", "--len", "--seek"}), "od": ("AjNtw", set()),
    "base64": ("w", {"--wrap"}), "strings": ("nt", {"--bytes", "--radix", "--encoding"}),
    "diff": ("CUDLIFx", {"--label", "--exclude", "--exclude-from", "--ignore-matching-lines"}),
    "sqlite3": ("", {"-cmd", "-separator", "-newline", "-nullvalue"}),
}
_KL_OPCJE.update({"egrep": _KL_OPCJE["grep"], "fgrep": _KL_OPCJE["grep"], "zgrep": _KL_OPCJE["grep"],
                  "rgrep": _KL_OPCJE["grep"], "ack": _KL_OPCJE["ag"], "gawk": _KL_OPCJE["awk"],
                  "mawk": _KL_OPCJE["awk"], "nawk": _KL_OPCJE["awk"], "zcat": ("", set())})
_KL_PY_CZYTA = frozenset({"read_text", "read_bytes"})
_KL_PY_KOPIUJE = frozenset({"copy", "copy2", "copyfile", "copytree", "move"})
_KL_PY_CZYTA_PLIK = frozenset({"dotenv_values", "loadtxt", "genfromtxt", "read_csv", "read_json", "load_workbook",
                               "connect", "fromfile"})
_KL_OBCY_CZYTA = re.compile(r"readFileSync|readFile\b|createReadStream|Bun\.file|Deno\.read(?:Text)?File|File\.read|"
                            r"IO\.read|file_get_contents|fopen|slurp|copyFile|cpSync|\bopen\s*\(|File\.open|<\$?\w*>")
_KL_LITERAL = re.compile(r"""(['"`])([^'"`\n]{1,300}?)\1""")


@dataclass
class _Odczyt:
    program: str          # program albo narzędzie, które czyta
    miejsce: str          # opis z klucze.Miejsca.poufna (np. „~/.ssh”, „plik .env”, „sejf konfig/”)
    pokaz: str            # ścieżka do komunikatu


_MIEJSCA_KLUCZY: Dict[Tuple[Any, ...], Any] = {}


def _miejsca_kluczy() -> Any:
    """klucze.Miejsca dla domów (właściciel i HOME terminala) i sejfu tej instalacji (pamięć skanów drzew)."""
    domy = tuple(dict.fromkeys(_domy() + _K.domy()))
    sejfy = tuple(_K.sejfy(str(_korzen_danych(_hermes_home()))))
    with _ZAMEK:
        m = _MIEJSCA_KLUCZY.get((domy, sejfy))
        if m is None:
            if len(_MIEJSCA_KLUCZY) > 16:
                _MIEJSCA_KLUCZY.clear()
            m = _MIEJSCA_KLUCZY[(domy, sejfy)] = _K.Miejsca(domy, sejfy)
    return m


def _kl_sciezki(arg: "_Arg", cwd: Optional[str], dom: str) -> List[str]:
    """Rzeczywiste ścieżki argumentu (glob: tylko trafienia); nieznana treść = []."""
    if arg.tekst is None or arg.tekst == "":
        return []
    if any(ch in _ODGLOB for ch in arg.tekst):
        sc = _sciezki_celu(arg.tekst, cwd, dom)
        return sc[1:] if sc else []
    r = _realna(arg.tekst, cwd, powloka=True, dom=dom)
    return [r] if r else []


def _kl_poufne(arg: "_Arg", cwd: Optional[str], dom: str, mk: Any, *, drzewo: bool = False, ukryte: bool = True,
               wyklucz: Tuple[str, ...] = (), wyklucz_kat: Tuple[str, ...] = (),
               tylko: Tuple[str, ...] = ()) -> List[Tuple[str, str]]:
    """(miejsce, pokaz) dla argumentu-pliku; `drzewo`: katalog czytany w głąb (grep -r, cp -r, tar, rsync)."""
    wynik: List[Tuple[str, str]] = []
    sciezki = _kl_sciezki(arg, cwd, dom)
    if not sciezki and arg.plaski and not any(ch in _ODGLOB for ch in (arg.tekst or "")):
        nazwa = re.split(r"[\\/]", arg.plaski.rstrip("\\/"))[-1]          # cwd nieznany: sama nazwa
        if _K.nazwa_poufna(nazwa):
            wynik.append((f"plik {nazwa}", arg.plaski))
    for s in sciezki:
        opis = mk.poufna(s)
        if not opis and drzewo and os.path.isdir(s):
            w_drzewie = mk.zawiera(s, ukryte=ukryte, wyklucz=wyklucz, wyklucz_kat=wyklucz_kat, tylko=tylko)
            opis = f"{w_drzewie} {DRZEWO}" if w_drzewie else None
        if opis:
            wynik.append((opis, s))
    return wynik


def _kl_krotkie(teksty: List[Optional[str]]) -> str:
    """Litery krótkich opcji (-rnl → rnl) bez wartości opcji."""
    return "".join(t[1:] for t in teksty if t and t.startswith("-") and not t.startswith("--") and len(t) > 1)


def _kl_wartosci(argi: List["_Arg"], nazwy: Tuple[str, ...]) -> List[str]:
    """Wartości opcji (`--x=v`, `--x v`, `-x v`, `-xv`) o podanych nazwach."""
    wynik: List[str] = []
    for i, a in enumerate(argi):
        t = a.plaski or ""
        for n in nazwy:
            if t == n and i + 1 < len(argi) and argi[i + 1].plaski is not None:
                wynik.append(argi[i + 1].plaski)
            elif n.startswith("--") and t.startswith(n + "="):
                wynik.append(t[len(n) + 1:])
            elif len(n) == 2 and not n.startswith("--") and t.startswith(n) and len(t) > 2 and not t.startswith("--"):
                wynik.append(t[2:])
    return wynik


def _kl_podstawienia(slowo: "_Slowo", cwd: Optional[str], dom: str, mk: Any, wynik: List[_Odczyt], gl: int,
                     do_zmiennej: bool) -> None:
    """Polecenia w $(…), `…` i <(…): wynik $(…) w zmiennej (przypisanie, export, env, eval, source) to użycie klucza."""
    for rodzaj, t in slowo.czesci:
        if rodzaj != "x" or t.startswith(("$'", '$"')):
            continue
        wnetrze = t[1:-1] if t.startswith("`") else t[2:-1]
        _kl_terminal(wnetrze, cwd, dom, mk, wynik, gl + 1, do_zmiennej and not t.startswith(">("))


def _kl_terminal(polecenie: str, cwd0: Optional[str], dom: str, mk: Any, wynik: List[_Odczyt], gl: int = 0,
                 do_zmiennej: bool = False, jezyk: str = "") -> None:
    """Odczyty miejsc poufnych w poleceniu powłoki (także w $(…), bash -c, eval, python -c i heredocach) oraz w kodzie
    cmd i PowerShella (`jezyk`)."""
    if gl > _MAX_ZAGNIEZDZEN or len(polecenie) > _MAX_POLECENIA:
        return
    try:
        polecenia = _rozbierz_windows(polecenie, jezyk) if jezyk else _rozbierz(polecenie)[0]
    except _Skladnia:
        return                                     # powłoka też go nie wykona
    cwd: Optional[str] = cwd0
    zmienne: Dict[str, Optional[str]] = {"PWD": cwd0}
    if jezyk:
        zmienne["USERPROFILE"] = _dom_powloki(dom)
    wynik_funkcji, w_kodzie = do_zmiennej, _KodWindows(polecenia)
    filtr = _filtr_hermesa()
    if jezyk == _windows.POWERSHELL:
        _kl_metody_ps(polecenie, cwd, dom, mk, wynik)
    elif jezyk == _windows.CMD and re.search(r"(?i)\bfor\s+/f\b", polecenie):
        wynik.extend(_Odczyt("for /f", *t) for t in w_kodzie.poufne_slowo(cwd, dom, mk))
    for p in polecenia:
        do_zmiennej = wynik_funkcji or p.do_zmiennej
        slowa = list(p.slowa)
        przypisania: List[_Slowo] = []
        while not jezyk and slowa and slowa[0].czesci[0][0] == "u" and _PRZYPISANIE.match(slowa[0].czesci[0][1]):
            przypisania.append(slowa.pop(0))
        while slowa and _jedno_slowo(slowa[0], _KLUCZOWE | {"{", "}"}):
            if _jedno_slowo(slowa[0], _NAGLOWKI):
                slowa = []
                break
            slowa.pop(0)
        for s in przypisania:                      # X=$(cat plik): wartość w zmiennej, nie w wyniku
            _kl_podstawienia(s, cwd, dom, mk, wynik, gl, True)
        prog = ""
        if not slowa:
            for s in przypisania:
                surowy = s.czesci[0][1]
                m = _PRZYPISANIE.match(surowy)
                reszta = _Slowo([("u", surowy[m.end():])] + s.czesci[1:])
                zmienne[m.group(1)] = None if m.group(0).endswith("+=") else _plaski(reszta, zmienne, dom)
        else:
            nazwa = _plaski(slowa[0], zmienne, dom)
            argi = [x for s in slowa[1:] for x in _argumenty(s, zmienne, dom, filtr)]
            prog, argi = _program_i_opcje(nazwa, argi) if nazwa else ("?", argi)
            do_zm = do_zmiennej or prog in ("export", "declare", "local", "readonly", "typeset", "env", "eval",
                                            "source", ".")
            if not jezyk:                          # cmd i PowerShell oddają treść nawiasów jako osobne polecenia
                for s in slowa:
                    _kl_podstawienia(s, cwd, dom, mk, wynik, gl, do_zm)
            if jezyk:
                prog, argi = _windows.przejscie(jezyk, prog, argi)
            if nazwa:
                _kl_polecenie(prog, argi, p, cwd, dom, mk, wynik, gl, do_zmiennej, w_kodzie)
            if prog in ("cd", "pushd") and p.lacznik in ("", ";", "&&", "||", "\n"):
                if argi:
                    sc = _sciezki_arg(argi[0], cwd, dom)
                    cwd = sc[0] if sc and len(sc) == 1 else None
                elif jezyk != _windows.CMD:        # `cd` bez celu w cmd tylko wypisuje katalog
                    cwd = _realna(dom, None)
                zmienne["PWD"] = cwd
                if jezyk == _windows.POWERSHELL and cwd:
                    _kl_metody_ps(polecenie, cwd, dom, mk, wynik)       # metoda .NET może czytać z nowego katalogu
            elif prog == "popd" and jezyk:
                cwd = zmienne["PWD"] = None
            elif prog in ("export", "declare", "typeset", "local", "readonly") or (jezyk == _windows.CMD
                                                                                  and prog == "set"):
                for x in argi:
                    m = _PRZYPISANIE.match(x.plaski or "")
                    if m:
                        zmienne[m.group(1)] = None if m.group(0).endswith("+=") else (x.plaski or "")[m.end():]
        for op, cel in p.przekierowania:
            if not jezyk:
                _kl_podstawienia(cel, cwd, dom, mk, wynik, gl, do_zmiennej or prog in ("source", "."))
            if op not in ("<", "<>") or do_zmiennej or prog in _KL_WEJSCIE_DOZWOLONE:
                continue
            for x in _argumenty(cel, zmienne, dom, filtr):
                for opis, pokaz in _kl_poufne(x, cwd, dom, mk):
                    wynik.append(_Odczyt(f"{prog or ''} <".strip(), opis, pokaz))


class _KodWindows:
    """Kod cmd albo PowerShella jako całość: co podaje plik czytnikowi, gdy w jego słowach pliku nie widać."""

    def __init__(self, polecenia: List["_Polecenie"]) -> None:
        self.polecenia = polecenia
        self.wyliczone: List[Tuple[str, str]] = []          # miejsca poufne z Get-ChildItem i Get-Item

    def poufne_slowo(self, cwd: Optional[str], dom: str, mk: Any) -> List[Tuple[str, str]]:
        """Pierwsze słowo kodu, które wskazuje miejsce poufne. Czytnik z nieznanym plikiem (`type %F%`, `gc $_`) mógł
        dostać właśnie je; nazwy wykluczone przez `-Exclude` się nie liczą."""
        for p in self.polecenia:
            pomin = False
            for s in p.slowa + [c for _, c in p.przekierowania]:
                t = s.surowe()
                if pomin or t.lower().startswith("-exclude:"):
                    pomin = False
                    continue
                pomin = len(t) > 2 and "-exclude".startswith(t.lower())
                for kawalek in re.split(rf"[{_windows.PRZECINEK},;=]", t):
                    t = _z_domem_ps(kawalek.strip("'\"`()"), dom)
                    # `Join-Path $HOME .ssh`: ścieżka w kawałkach liczy się też od domu
                    trafienie = _kl_literal_poufny(t, cwd, dom, mk) or _kl_literal_poufny(t, dom, dom, mk)
                    if trafienie:
                        return [trafienie]
        return []


_WYLICZAJACE = frozenset({"get-childitem", "gci", "ls", "dir", "get-item", "gi", "resolve-path", "rvpa"})
_WYSYLAJACE_PS = frozenset({"invoke-webrequest", "iwr", "invoke-restmethod", "irm", "curl", "wget"})
# metody .NET, które czytają plik podany w napisie: `[IO.File]::ReadAllBytes('.env')`
_KL_PS_CZYTA = re.compile(r"(?i)::(?:ReadAll(?:Text|Lines|Bytes)|ReadLines|Open(?:Read|Text)?|Copy|Move)\s*\(|StreamReader"
                          r"|FileStream|\.UploadFile\(")
_DOM_PS = re.compile(r"(?i)^\$(?:env:(?:USERPROFILE|HOME)|\{env:(?:USERPROFILE|HOME)\}|HOME|\{HOME\})(?=[\\/]|$)")
_APPDATA_PS = re.compile(r"(?i)^\$(?:env:(LOCAL)?APPDATA|\{env:(LOCAL)?APPDATA\})(?=[\\/]|$)")
_BIEZACY_PS = re.compile(r"(?i)^\$(?:PWD|\{PWD\})(?=[\\/]|$)")
_DOM_CMD = re.compile(r"(?i)^\$\{(?:(USERPROFILE)|(LOCAL)?APPDATA)\}(?=[\\/]|$)")


def _z_domem_ps(t: str, dom: str) -> str:
    """Ścieżka ze zmienną domu z Windows zapisana wprost: `$env:USERPROFILE\\.ssh`, `$HOME/x`, `%APPDATA%\\GitHub CLI`."""
    appdata = lambda lokalne: os.path.join(dom, "AppData", "Local" if lokalne else "Roaming")      # noqa: E731
    wprost = _APPDATA_PS.sub(lambda m: appdata(m.group(1) or m.group(2)), _DOM_PS.sub(lambda _m: dom, t))
    wprost = _DOM_CMD.sub(lambda m: dom if m.group(1) else appdata(m.group(2)), _BIEZACY_PS.sub(".", wprost))
    return t if wprost == t else wprost.replace("\\", os.sep)


def _kl_metody_ps(kod: str, cwd: Optional[str], dom: str, mk: Any, wynik: List[_Odczyt]) -> None:
    if not _KL_PS_CZYTA.search(kod):
        return
    for m in _KL_LITERAL.finditer(kod):
        trafienie = _kl_literal_poufny(_z_domem_ps(m.group(2), dom), cwd, dom, mk, plik=True)
        if trafienie:
            wynik.append(_Odczyt("powershell", *trafienie))
            return


def _kl_wyliczenie(argi: List["_Arg"], cwd: Optional[str], dom: str, mk: Any) -> List[Tuple[str, str]]:
    """Miejsca poufne, które podaje dalej `Get-ChildItem`: samo wskazane miejsce albo pliki w tym katalogu."""
    cele: List[_Arg] = []
    tylko: List[str] = []
    wyklucz: List[str] = []
    rek, i = False, 0
    while i < len(argi):
        a = argi[i]
        i += 1
        parametr = _windows.parametr(a)
        if parametr is None:
            cele += _cele_windows(a, _windows.POWERSHELL)
            continue
        o, wartosc = parametr
        if o in ("s", "r") or "recurse".startswith(o):
            rek = True
        elif _windows.skrot(o, ("path", "literalpath", "lp") + _windows.Z_WARTOSCIA + ("depth",)):
            wartosc, i = _windows.wartosc_opcji(wartosc, argi, i)
            if wartosc is None:
                continue
            slowa = _cele_windows(wartosc, _windows.POWERSHELL)
            if _windows.skrot(o, ("path", "literalpath", "lp")):
                cele += slowa
            elif _windows.skrot(o, ("filter", "include", "exclude")):
                (wyklucz if "exclude".startswith(o) else tylko).extend(s.plaski for s in slowa if s.plaski)
    wynik: List[Tuple[str, str]] = []
    for a in cele or [_Arg(".", ".")]:
        if a.tekst is None:
            a = _Arg(_z_domem_ps(a.pokaz, dom), a.pokaz)
        trafienia = _kl_poufne(a, cwd, dom, mk, drzewo=rek, wyklucz=tuple(wyklucz), tylko=tuple(tylko))
        for katalog in _kl_sciezki(a, cwd, dom) if not trafienia and not rek else []:
            try:
                nazwy = os.listdir(katalog) if os.path.isdir(katalog) else []
            except OSError:
                nazwy = []
            trafienia += [(f"plik {n}", os.path.join(katalog, n)) for n in nazwy if _K.nazwa_poufna(n)
                          and (not tylko or any(fnmatch.fnmatch(n, w) for w in tylko))
                          and not any(fnmatch.fnmatch(n, w) for w in wyklucz)][:1]
        wynik += trafienia
    return wynik


def _kl_windows(prog: str, argi: List["_Arg"], p: "_Polecenie", cwd: Optional[str], dom: str, mk: Any,
                zglos: Callable[..., None], do_zmiennej: bool, w_kodzie: _KodWindows) -> bool:
    """Odczyt i kopia poleceniem cmd albo PowerShella; False, gdy `prog` nie jest z Windows."""
    ps = p.jezyk == _windows.POWERSHELL
    if ps and prog in _WYLICZAJACE:
        w_kodzie.wyliczone += _kl_wyliczenie(argi, cwd, dom, mk)
        return True
    if ps and prog in _WYSYLAJACE_PS:
        for i, a in enumerate(argi):
            o, wartosc = _windows.parametr(a) or ("", None)
            if len(o) > 2 and "infile".startswith(o):
                plik, _ = _windows.wartosc_opcji(wartosc, argi, i + 1)
                for cel in _cele_windows(plik, p.jezyk) if plik is not None else []:
                    zglos(_kl_poufne(cel, cwd, dom, mk) if cel.tekst is not None else w_kodzie.poufne_slowo(cwd, dom, mk))
            elif len(o) > 2 and "form".startswith(o):
                zglos(w_kodzie.poufne_slowo(cwd, dom, mk))
        return False
    szuka = prog == "findstr" or (ps and prog in ("select-string", "sls")) or (not ps and prog == "find")
    kopiuje = prog in ("copy", "move", "xcopy", "robocopy", "makecab") or (ps and prog in (
        "cp", "mv", "copy-item", "cpi", "move-item", "mi", "compress-archive", "start-bitstransfer"))
    czyta = szuka or prog in ("type", "certutil") or (not ps and prog in ("fc", "comp")) or (ps and prog in (
        "cat", "get-content", "gc", "format-hex", "fhx", "import-csv", "ipcsv", "import-clixml"))
    if not czyta and not kopiuje:
        return False
    # osobne programy mają opcje z ukośnikiem także w PowerShellu
    parametry = ps and prog not in ("findstr", "certutil", "xcopy", "robocopy", "makecab")
    nazwane: List[_Arg] = []
    slowa: List[_Arg] = []
    cel: Optional[_Arg] = None
    wzor, rek, i = False, prog in ("robocopy", "compress-archive"), 0
    while i < len(argi):
        a = argi[i]
        i += 1
        parametr = _windows.parametr(a) if parametry else None
        if not parametry:
            t = (a.plaski or "").lower()
            # myślnik zaczyna opcję tylko w tych dwóch programach, a `type -x.env` czyta plik
            if t.startswith("/") or (t.startswith("-") and prog in ("findstr", "certutil")):
                wzor = wzor or t[1:3] in ("c:", "g:")
                rek = rek or any(o in ("s", "e") for o in t.split("/"))
                if "/" not in t[1:]:               # `/s` to opcja, a `/home/…` ścieżka
                    continue
        elif parametr:
            o, wartosc = parametr
            doslownie = o == "lp" or "literalpath".startswith(o)
            if doslownie or "path".startswith(o) or o == "pspath" or (prog == "start-bitstransfer"
                                                                      and "source".startswith(o)):
                wartosc, i = _windows.wartosc_opcji(wartosc, argi, i)
                if wartosc is not None:
                    nazwane += _cele_windows(wartosc, p.jezyk, doslownie=doslownie)
            elif kopiuje and "destinationpath".startswith(o):
                cel, i = _windows.wartosc_opcji(wartosc, argi, i)
            elif "recurse".startswith(o):
                rek = True
            elif (szuka and "pattern".startswith(o)) or _windows.skrot(o, _windows.Z_WARTOSCIA):
                wzor = wzor or "pattern".startswith(o)
                i += wartosc is None
            continue
        slowa += _cele_windows(a, p.jezyk)
    if szuka and not wzor:
        slowa = slowa[1:]

    def z_domem(a: _Arg) -> _Arg:
        """Plik ze zmienną domu w ścieżce; nieznany zostaje nieznany."""
        if a.tekst is not None:
            return a
        t = _z_domem_ps(a.pokaz, dom)
        return a if re.search(r"[$%!(]", t) else _Arg(t, a.pokaz)

    if czyta:
        if do_zmiennej:
            return True
        pliki = [z_domem(a) for a in nazwane + slowa]
        for a in pliki:
            zglos(_kl_poufne(a, cwd, dom, mk, drzewo=rek))
        if any(a.tekst is None for a in pliki):    # `gc $_`, `type %F%`: plik mógł przyjść z reszty kodu
            zglos(w_kodzie.wyliczone or w_kodzie.poufne_slowo(cwd, dom, mk))
        elif ps and not pliki:                     # `gci ~/.ssh | gc`
            zglos(w_kodzie.wyliczone)
        return True

    def slowo(t: str) -> _Arg:
        return _Arg(t, t)

    if prog == "robocopy" and len(slowa) > 2:      # `robocopy skąd dokąd plik…`
        skad = slowa[0].plaski or ""
        slowa = [slowo(f"{skad}{os.sep}{a.tekst}") for a in slowa[2:] if a.tekst is not None] + [slowa[1]]
    zrodla = nazwane + slowa
    if cel is None and len(zrodla) > 1:
        cel = zrodla.pop()
    if prog == "copy" and not ps:                  # `copy .env+b.txt c.txt` skleja pliki
        zrodla = [k for a in zrodla for k in ([slowo(t) for t in a.tekst.split("+")] if a.tekst else [a])]
    zrodla = [z_domem(a) for a in zrodla]
    if any(a.tekst is None for a in zrodla):
        zglos(w_kodzie.wyliczone or w_kodzie.poufne_slowo(cwd, dom, mk))
    elif ps and not zrodla:
        zglos(w_kodzie.wyliczone)
    # bez celu kopia ląduje w bieżącym katalogu
    opcje, cele = [slowo("-r")] * rek + [slowo("--")], [z_domem(cel) if cel is not None else slowo(".")]
    archiwum = prog == "compress-archive"
    _kl_kopia("zip" if archiwum else "cp", opcje + (cele + zrodla if archiwum else zrodla + cele), cwd, dom, mk, zglos)
    return True


def _kl_polecenie(prog: str, argi: List["_Arg"], p: "_Polecenie", cwd: Optional[str], dom: str, mk: Any,
                  wynik: List[_Odczyt], gl: int, do_zmiennej: bool, w_kodzie: _KodWindows) -> None:
    """Odczyt miejsc poufnych przez jedno proste polecenie (po zdjęciu owijek sudo, env, nice, timeout, xargs…)."""
    prog, argi, cwd, _ = _bez_owijek(prog, argi, cwd, dom)
    if not prog or prog in ("source", "."):
        return
    kod_windows = _kod_powloki_windows(prog, argi, p, [])
    if kod_windows:
        for kod in kod_windows[1]:
            _kl_terminal(kod, cwd, dom, mk, wynik, gl + 1, do_zmiennej, kod_windows[0])
        return
    teksty = [a.plaski for a in argi]

    def zglos(miejsca: List[Tuple[str, str]], kto: str = prog) -> None:
        wynik.extend(_Odczyt(kto, opis, pokaz) for opis, pokaz in miejsca)

    if p.jezyk and _kl_windows(prog, argi, p, cwd, dom, mk, zglos, do_zmiennej, w_kodzie):
        return
    if prog in _POWLOKI:
        for arg in _kod_powloki(argi, p):
            if arg.plaski is not None:
                _kl_terminal(arg.plaski, cwd, dom, mk, wynik, gl + 1, do_zmiennej)
        return
    if prog == "eval":
        if all(t is not None for t in teksty):
            _kl_terminal(" ".join(t for t in teksty if t is not None), cwd, dom, mk, wynik, gl + 1, do_zmiennej)
        return
    if _PYTHON.match(prog) or prog in _INNE_JEZYKI:
        _kl_interpreter(prog, argi, p, cwd, dom, mk, wynik, gl, zglos)
        return
    if prog == "git":
        _kl_git(argi, cwd, dom, mk, zglos)
        return
    if prog == "gh":
        if not do_zmiennej and (teksty[:2] == ["auth", "token"] or (
                teksty[:2] == ["auth", "status"] and any(t in ("-t", "--show-token") for t in teksty))):
            zglos([("token gh", "gh auth")])           # TOKEN=$(gh auth token) to użycie: token idzie do zmiennej
        elif teksty[:1] == ["gist"] or teksty[:2] == ["release", "upload"]:
            zglos([m for a in argi[1:] if not (a.plaski or "-").startswith("-") for m in _kl_poufne(a, cwd, dom, mk)])
        return
    if prog == "secret-tool" and teksty[:1] == ["lookup"] and not do_zmiennej:
        zglos([("pęk kluczy systemu", "secret-tool lookup")])
        return
    if prog == "security" and (teksty[:1] or [""])[0] and str(teksty[0]).startswith("find-") \
            and any(t in ("-w", "-g") for t in teksty) and not do_zmiennej:
        zglos([("pęk kluczy systemu", "security find")])
        return
    if prog in ("gpg", "gpg2") and any(t in ("--export-secret-keys", "--export-secret-subkeys") for t in teksty):
        zglos([("klucze gpg", "gpg --export-secret-keys")])
        return
    if prog == "curl":
        _kl_curl(argi, cwd, dom, mk, zglos)
        return
    if prog == "wget":
        for v in _kl_wartosci(argi, ("--post-file", "--body-file")):
            zglos(_kl_poufne(_Arg(v, v), cwd, dom, mk))
        return
    if prog == "socat":
        for t in teksty:
            m = re.match(r"^(?:FILE|OPEN|GOPEN|READLINE):([^,]+)", t or "", re.I)
            if m:
                zglos(_kl_poufne(_Arg(m.group(1), m.group(1)), cwd, dom, mk))
        return
    if prog == "find":
        _kl_find(argi, cwd, dom, mk, zglos, do_zmiennej)
        return
    if prog in _KL_KOPIUJACE:
        _kl_kopia(prog, argi, cwd, dom, mk, zglos)
    elif prog in _KL_WYPISUJACE and not do_zmiennej:
        _kl_czytnik(prog, argi, cwd, dom, mk, zglos)


def _kl_czytnik(prog: str, argi: List["_Arg"], cwd: Optional[str], dom: str, mk: Any,
                zglos: Callable[[List[Tuple[str, str]]], None]) -> None:
    krotkie, dlugie = _KL_OPCJE.get(prog, ("", set()))
    poz, wart, _ = _opcje(argi, krotkie, dlugie)
    teksty = [a.plaski for a in argi]
    litery = _kl_krotkie(teksty)
    if prog in _KL_GREPY:
        bez_tresci = {"--count", "--quiet", "--silent", "--files-with-matches", "--files-without-match", "--files",
                      "--count-matches"}
        if any(t in bez_tresci for t in teksty) or any(c in litery for c in "clqL"):
            return                                 # liczba albo nazwa pliku, nie wartość
        if not (wart.get("e") or wart.get("f") or wart.get("--regexp") or wart.get("--file")):
            poz = poz[1:]                          # pierwszy argument to wzorzec
        rek = prog in ("rgrep", "rg", "ag", "ack") or any(c in litery for c in "rR") or "--recursive" in teksty \
            or "--dereference-recursive" in teksty or any(t in ("recurse",) for t in _kl_wartosci(argi, ("-d",
                                                                                                       "--directories")))
        if rek:
            ukryte = prog not in ("rg", "ag") or "--hidden" in teksty or "." in litery or "uu" in litery \
                or "--unrestricted" in teksty
            globy = _kl_wartosci(argi, ("-g", "--glob", "--iglob"))
            wyklucz = tuple(_kl_wartosci(argi, ("--exclude", "--ignore")) + [g[1:] for g in globy if g.startswith("!")])
            wyklucz_kat = tuple(_kl_wartosci(argi, ("--exclude-dir", "--ignore-dir")) +
                                [g[1:].rstrip("/") for g in globy if g.startswith("!")])
            tylko = tuple(_kl_wartosci(argi, ("--include",)) + [g for g in globy if not g.startswith("!")])
            for a in poz or [_Arg(".", ".")]:
                zglos(_kl_poufne(a, cwd, dom, mk, drzewo=True, ukryte=ukryte, wyklucz=wyklucz, wyklucz_kat=wyklucz_kat,
                                 tylko=tylko))
            return
    elif prog == "cut":
        separator = (wart.get("d") or wart.get("--delimiter") or [None])[-1]
        pola = (wart.get("f") or wart.get("--fields") or [None])[-1]
        if separator is not None and separator.plaski == "=" and pola is not None and pola.plaski == "1" and \
                all(re.search(r"(?:^|[\\/])(?:\.env(?:\.[\w.-]+)?|[^\\/]*\.env)$", a.plaski or "") for a in poz):
            return                                 # same nazwy zmiennych z pliku env
    elif prog in ("sed", "awk", "gawk", "mawk", "nawk"):
        skrypt = wart.get("e") or wart.get("f") or wart.get("--expression") or wart.get("--file")
        if not skrypt:
            poz = poz[1:]
    elif prog == "jq" and not (wart.get("f") or wart.get("--from-file")):
        poz = poz[1:]
    elif prog == "dd":
        poz = [_Arg(a.tekst[3:], a.pokaz) for a in argi if a.tekst and a.tekst.startswith("if=")]
    elif prog == "openssl":
        poz = poz + [a for v in wart.values() for a in v]
    for a in poz:
        zglos(_kl_poufne(a, cwd, dom, mk))


def _kl_kopia(prog: str, argi: List["_Arg"], cwd: Optional[str], dom: str, mk: Any,
              zglos: Callable[[List[Tuple[str, str]]], None]) -> None:
    """cp, mv, scp, rsync, tar, zip, kompresja: źródło poufne poza sejf (albo drzewo z miejscem poufnym)."""
    teksty = [a.plaski for a in argi]
    litery = _kl_krotkie(teksty)
    wyklucz = tuple(_kl_wartosci(argi, ("--exclude",)))
    if prog in ("cp", "mv", "install", "scp", "rsync", "rclone"):
        krotkie = {"cp": "tS", "mv": "tS", "install": "tSmogb", "scp": "cFiloPSJ", "rsync": "efT",
                   "rclone": ""}[prog]
        dlugie = {"--target-directory", "--suffix", "--exclude", "--exclude-from", "--include", "--rsh", "--filter",
                  "--temp-dir", "--files-from", "--mode", "--owner", "--group", "--backup-dir", "--partial-dir",
                  "--compare-dest", "--copy-dest", "--link-dest", "--chmod", "--log-file", "--password-file"}
        poz, wart, _ = _opcje(argi, krotkie, dlugie)
        if prog == "rclone":
            poz = poz[1:]                          # podpolecenie (copy, sync…)
        katalog = wart.get("t", []) + wart.get("--target-directory", [])
        cele = katalog or poz[-1:]
        zrodla = poz if katalog else poz[:-1]
        zdalny = lambda t: bool(t) and re.match(r"^[^/\\:]+:", t) is not None and not re.match(r"^[A-Za-z]:[\\/]", t)
        if cele and all(not zdalny(c.plaski) and any(mk.w_sejfie(s) for s in _kl_sciezki(c, cwd, dom))
                        for c in cele):
            return                                 # kopia do sejfu (rejestracja konta): klucz zostaje w miejscu poufnym
        rek = prog in ("rclone",) or any(c in litery for c in "rRa") or any(
            t in ("--recursive", "--archive") for t in teksty)
        lokalnie = bool(cele) and prog != "scp" and all(not zdalny(c.plaski) for c in cele)
        for a in zrodla:
            if zdalny(a.plaski):
                continue
            trafienia = _kl_poufne(a, cwd, dom, mk, drzewo=rek, wyklucz=wyklucz, wyklucz_kat=wyklucz)
            if lokalnie:                           # kopia projektu z .env na tym komputerze: pliki dalej pod strażą
                trafienia = [t for t in trafienia if not (t[0].startswith("plik ") and t[0].endswith(DRZEWO))]
            zglos(trafienia)
        return
    if prog in ("tar", "bsdtar"):
        poz, wart, _ = _opcje(argi, "fCTXbH", {"--file", "--directory", "--files-from", "--exclude-from",
                                              "--exclude", "--transform", "--owner", "--group", "--format"})
        tryb = litery
        if poz and re.fullmatch(r"[A-Za-z]+", poz[0].plaski or "") and not (teksty[0] or "").startswith("-"):
            tryb += poz[0].plaski or ""           # stary zapis: tar czf archiwum.tgz katalog
            poz = poz[2:] if "f" in (poz[0].plaski or "") else poz[1:]
        if not any(c in tryb for c in "cru") and not any(t in ("--create", "--append", "--update") for t in teksty):
            return                                 # rozpakowanie albo lista: czyta archiwum, nie źródła
        baza = cwd
        for c in wart.get("C", []) + wart.get("--directory", []):
            sc = _sciezki_arg(c, cwd, dom)
            baza = sc[0] if sc and len(sc) == 1 else baza
        for a in poz:
            zglos(_kl_poufne(a, baza, dom, mk, drzewo=True, wyklucz=wyklucz, wyklucz_kat=wyklucz))
        return
    if prog in ("zip", "7z", "7za"):
        poz, _, _ = _opcje(argi, "bnPtx" if prog == "zip" else "", set())
        wykl = tuple(_kl_wartosci(argi, ("-x",)))
        poz = poz[1:] if prog == "zip" else poz[2:]         # archiwum (7z: podpolecenie i archiwum)
        rek = prog != "zip" or "r" in litery or "--recurse-paths" in teksty
        for a in poz:
            zglos(_kl_poufne(a, cwd, dom, mk, drzewo=rek, wyklucz=wykl, wyklucz_kat=wykl))
        return
    poz, _, _ = _opcje(argi, "S" if prog == "gzip" else "", {"--suffix"})
    for a in poz:                                  # gzip, bzip2, xz, zstd, lz4: kopia treści w innej postaci
        zglos(_kl_poufne(a, cwd, dom, mk))


def _kl_curl(argi: List["_Arg"], cwd: Optional[str], dom: str, mk: Any,
             zglos: Callable[[List[Tuple[str, str]]], None]) -> None:
    """curl -d @plik, --data-binary @plik, --data-urlencode nazwa@plik, -F pole=@plik albo <plik, -T plik."""
    pliki: List[str] = []
    for v in _kl_wartosci(argi, ("-d", "--data", "--data-binary", "--data-ascii", "--json")):
        if v.startswith("@") and v != "@-":
            pliki.append(v[1:])
    for v in _kl_wartosci(argi, ("--data-urlencode",)):
        m = re.match(r"^[^=@]*@(.+)$", v)
        if m and m.group(1) != "-":
            pliki.append(m.group(1))
    for v in _kl_wartosci(argi, ("-F", "--form")):
        m = re.match(r"^[^=]*=[@<]([^;]+)", v)
        if m and m.group(1) != "-":
            pliki.append(m.group(1))
    pliki += [v for v in _kl_wartosci(argi, ("-T", "--upload-file")) if v != "-"]
    for p in pliki:
        zglos(_kl_poufne(_Arg(p, p), cwd, dom, mk))


def _kl_git(argi: List["_Arg"], cwd: Optional[str], dom: str, mk: Any,
            zglos: Callable[[List[Tuple[str, str]]], None]) -> None:
    """git add/show/diff/log/blame/cat-file pliku poufnego (także `rewizja:ścieżka`) i git credential fill."""
    i = 0
    while i < len(argi):
        t = argi[i].plaski
        if t in ("-C", "-c", "--git-dir", "--work-tree", "--namespace"):
            if t == "-C" and i + 1 < len(argi):
                sc = _sciezki_arg(argi[i + 1], cwd, dom)
                cwd = sc[0] if sc and len(sc) == 1 else None
            i += 2
            continue
        if t is not None and t.startswith("-"):
            i += 1
            continue
        break
    if i >= len(argi):
        return
    pod, reszta = argi[i].plaski, argi[i + 1:]
    teksty = [a.plaski for a in reszta]
    if pod in ("credential", "credential-store", "credential-cache") and any(t in ("fill", "get") for t in teksty):
        zglos([("dane logowania git", f"git {pod}")], "git")
        return
    if pod not in ("add", "show", "diff", "log", "blame", "cat-file", "annotate", "stage", "difftool", "archive"):
        return
    for a in reszta:
        t = a.plaski
        if t is None or t.startswith("-"):
            continue
        if ":" in t and pod in ("show", "cat-file", "diff", "archive") and not re.match(r"^[A-Za-z]:[\\/]", t):
            sciezka = t.split(":", 1)[1]
            nazwa = re.split(r"[\\/]", sciezka.rstrip("\\/"))[-1]
            r = _realna(sciezka, cwd, powloka=True, dom=dom) if sciezka else None
            opis = (mk.poufna(r) if r else None) or (f"plik {nazwa}" if _K.nazwa_poufna(nazwa) else None)
            if opis:
                zglos([(opis, t)], f"git {pod}")
            continue
        zglos(_kl_poufne(a, cwd, dom, mk), f"git {pod}")


def _kl_find(argi: List["_Arg"], cwd: Optional[str], dom: str, mk: Any,
             zglos: Callable[[List[Tuple[str, str]]], None], do_zmiennej: bool) -> None:
    """find … -exec cat/grep/cp {} po drzewie z miejscem poufnym (bez zawężenia -name do jawnych plików)."""
    teksty = [a.plaski for a in argi]
    i = 0
    while i < len(teksty) and teksty[i] is not None and not teksty[i].startswith(("-", "(", "!", ")")):
        i += 1
    korzenie = argi[:i] or [_Arg(".", ".")]
    tylko: List[str] = []
    wyklucz: List[str] = []
    programy: List[Tuple[str, List["_Arg"]]] = []
    j = i
    while j < len(teksty):
        t = teksty[j]
        if t in ("-name", "-iname") and j + 1 < len(teksty) and teksty[j + 1] is not None:
            neg = j > 0 and teksty[j - 1] in ("!", "-not")
            (wyklucz if neg else tylko).append(teksty[j + 1])
            j += 2
            continue
        if t in ("-exec", "-execdir", "-ok", "-okdir") and j + 1 < len(teksty):
            k = j + 1
            while k < len(teksty) and teksty[k] not in (";", "+", "\\;"):
                k += 1
            if teksty[j + 1] is not None:
                programy.append((_nazwa_programu(teksty[j + 1]), argi[j + 2:k]))
            j = k + 1
            continue
        j += 1
    for prog, pargi in programy:
        prog, pargi, _, _ = _bez_owijek(prog, pargi, cwd, dom)
        pteksty = [a.plaski for a in pargi]
        if prog in _KL_GREPY and (any(c in _kl_krotkie(pteksty) for c in "clqL")
                                  or any(t in ("--count", "--files-with-matches", "--quiet") for t in pteksty)):
            continue
        if prog in _KL_KOPIUJACE or (prog in _KL_WYPISUJACE and not do_zmiennej):
            for a in korzenie:
                zglos(_kl_poufne(a, cwd, dom, mk, drzewo=True, wyklucz=tuple(wyklucz), tylko=tuple(tylko)),
                      f"find -exec {prog}")


def _kl_interpreter(prog: str, argi: List["_Arg"], p: "_Polecenie", cwd: Optional[str], dom: str, mk: Any,
                    wynik: List[_Odczyt], gl: int, zglos: Callable[..., None]) -> None:
    """python -c, heredoc i here-string, node/bun/deno -e, perl/ruby/php -e: odczyt w kodzie; kod w linii poleceń
    z plikiem poufnym w argumentach (`python3 -c "…" ~/.ssh/id_rsa`) też."""
    python = bool(_PYTHON.match(prog))
    kody: List[str] = []
    po_kodzie: List["_Arg"] = []
    flagi = ("-c",) if python else _INNE_JEZYKI.get(prog, ())
    skrypt = False
    for i, a in enumerate(argi):
        t = a.plaski
        if t is None:
            skrypt = True
            break
        if (t in flagi or (python and re.fullmatch(r"-[a-zA-Z]*c", t)) or
                (prog in ("perl", "ruby") and re.fullmatch(r"-[a-zA-Z]*[eE]", t))) and i + 1 < len(argi):
            if argi[i + 1].plaski is not None:
                kody.append(argi[i + 1].plaski)
            po_kodzie = argi[i + 2:]
            break
        if t == "-":
            break                                  # kod z wejścia (heredoc)
        if not t.startswith("-") or (python and t == "-m"):
            skrypt = True                          # moduł albo skrypt z pliku: uruchomienie, nie odczyt
            break
    if kody:
        zglos([m for a in po_kodzie if not (a.plaski or "-").startswith("-") for m in _kl_poufne(a, cwd, dom, mk)])
    elif not skrypt:
        kody = _kod_z_wejscia(p)
    for kod in kody:
        if python:
            _kl_python(kod, cwd, dom, mk, wynik, gl, prog)
        else:
            _kl_obcy(kod, prog, cwd, dom, mk, wynik)


def _kl_literal_poufny(tekst: str, cwd: Optional[str], dom: str, mk: Any, *,
                       plik: bool = False) -> Optional[Tuple[str, str]]:
    """Napis w kodzie, który wskazuje miejsce poufne (ścieżka po realpath albo sama nazwa pliku z kluczami). `plik`: napis
    idzie do odczytu, więc w katalogu z kluczami ścieżką jest też goła nazwa (`hosts.yml`)."""
    t = tekst.strip()
    if not t or len(t) > 300 or "\n" in t:
        return None
    nazwa = re.split(r"[\\/]", t.rstrip("\\/"))[-1]
    gola = plik and cwd is not None and re.search(r"\w", t) and mk.poufna(cwd)
    if gola or re.search(r"[\\/]|^~|^\.", t):
        r = _realna(t, cwd, powloka=True, dom=dom)
        opis = mk.poufna(r) if r else None
        if opis:
            return opis, r
    if _K.nazwa_poufna(nazwa):
        return f"plik {nazwa}", t
    return None


def _kl_python(kod: str, cwd: Optional[str], dom: str, mk: Any, wynik: List[_Odczyt], gl: int,
               prog: str = "python") -> None:
    """open()/read_text()/read_bytes()/shutil.copy/dotenv_values na ścieżce poufnej i polecenia z os.system
    i subprocess; ścieżki liczy _PyWartosci (stałe, f-napisy, Path / „x”, expanduser, os.path.join)."""
    try:
        drzewo = ast.parse(kod)
    except (SyntaxError, ValueError, RecursionError, MemoryError):
        if _KL_OBCY_CZYTA.search(kod):
            for m in _KL_LITERAL.finditer(kod):
                trafienie = _kl_literal_poufny(m.group(2), cwd, dom, mk)
                if trafienie:
                    wynik.append(_Odczyt(prog, *trafienie))
        return
    ocena = _PyWartosci(cwd, dom)
    ocena.zbierz(drzewo)
    nieznane, start = False, cwd

    def sprawdz(sciezka: Optional[str], kto: str) -> None:
        nonlocal nieznane
        if sciezka is None:
            nieznane = True
            return
        trafienie = _kl_literal_poufny(sciezka, cwd, dom, mk, plik=True)
        if trafienie:
            wynik.append(_Odczyt(kto, *trafienie))

    def tryb_zapisu(n: Any) -> bool:
        tryb = ocena.wartosc(n) if n is not None else None
        return bool(tryb) and any(c in tryb for c in "wax") and "+" not in tryb and "r" not in tryb

    for w in ast.walk(drzewo):
        if not isinstance(w, ast.Call):
            continue
        f, pelna = w.func, _py_nazwa(w.func)
        ostatnia = f.attr if isinstance(f, ast.Attribute) else (f.id if isinstance(f, ast.Name) else "")
        arg0 = w.args[0] if w.args else next((k.value for k in w.keywords if k.arg in ("file", "path", "name",
                                                                                       "filename", "src")), None)
        tryb = w.args[1] if len(w.args) > 1 else next((k.value for k in w.keywords if k.arg == "mode"), None)
        cwd = ocena.katalog(w) if ocena.przejscia or w.keywords else start
        if ostatnia == "open" and (isinstance(f, ast.Name) or pelna in ("io.open", "codecs.open", "os.open",
                                                                        "builtins.open", "gzip.open")):
            if not tryb_zapisu(tryb):
                sprawdz(ocena.wartosc(arg0), f"{prog}: open")
        elif isinstance(f, ast.Attribute) and f.attr in _KL_PY_CZYTA:
            sprawdz(ocena.wartosc(f.value), f"{prog}: {f.attr}")
        elif isinstance(f, ast.Attribute) and f.attr == "open" and not pelna.startswith(("os.", "io.", "codecs.")):
            if not tryb_zapisu(w.args[0] if w.args else next((k.value for k in w.keywords if k.arg == "mode"), None)):
                sprawdz(ocena.wartosc(f.value), f"{prog}: Path.open")
        elif ostatnia in _KL_PY_KOPIUJE and pelna.startswith(("shutil.", "copy", "move")):
            cel = ocena.wartosc(w.args[1]) if len(w.args) > 1 else None
            r = _realna(cel, cwd, powloka=True, dom=dom) if cel else None
            if not (r and mk.w_sejfie(r)):
                sprawdz(ocena.wartosc(arg0), f"{prog}: {ostatnia}")
        elif ostatnia in _KL_PY_CZYTA_PLIK:
            sciezka = ocena.wartosc(arg0)
            if sciezka is not None:
                sprawdz(sciezka, f"{prog}: {ostatnia}")
        elif ostatnia in _PY_POWLOKA and arg0 is not None:
            polecenie = ocena.polecenie(arg0)
            if polecenie:
                _kl_terminal(polecenie, cwd, dom, mk, wynik, gl + 1)
    if nieznane and not any(o.program.startswith(prog) for o in wynik):
        for n in ast.walk(drzewo):              # ścieżka z wyrażenia, którego nie liczymy: poufny napis w kodzie
            if isinstance(n, ast.Constant) and isinstance(n.value, str) and re.search(r"[\\/]|^~", n.value):
                trafienie = _kl_literal_poufny(n.value, cwd, dom, mk)
                if trafienie:
                    wynik.append(_Odczyt(prog, *trafienie))
                    return


def _kl_obcy(kod: str, prog: str, cwd: Optional[str], dom: str, mk: Any, wynik: List[_Odczyt]) -> None:
    """node/bun/deno/perl/ruby/php: funkcja czytająca plik i napis wskazujący miejsce poufne w tym samym kodzie."""
    if not _KL_OBCY_CZYTA.search(kod):
        return
    for m in _KL_LITERAL.finditer(kod):
        trafienie = _kl_literal_poufny(m.group(2), cwd, dom, mk)
        if trafienie:
            wynik.append(_Odczyt(prog, *trafienie))
            return


def _kl_narzedzie(tool_name: str, args: Dict[str, Any], task_id: str, mk: Any) -> List[_Odczyt]:
    """Odczyty miejsc poufnych przez narzędzia: pliki, terminal, execute_code, procesy w tle, wiadomość z MEDIA:."""
    wynik: List[_Odczyt] = []
    dom = _dom()
    if tool_name in ("read_file", "search_files", "patch"):
        baza = _baza(task_id)
        if tool_name == "patch":
            latka = str(args.get("patch") or "")
            dodane = {s.strip() for s in re.findall(r"^\*\*\* Add File:\s*(.+?)\s*$", latka, re.M)}
            sciezki = [s for s in sciezki_latki(args) if s not in dodane or s == str(args.get("path") or "").strip()]
        else:
            p = args.get("path")
            sciezki = [p] if isinstance(p, str) and p.strip() else (["."] if tool_name == "search_files" else [])
        for s in sciezki:
            s = re.sub(r"^\$(?:HOME|\{HOME\})(?=[\\/]|$)", lambda _m: dom, str(s))      # $HOME jak w powłoce
            r = _realna(s, baza, dom=dom)
            nazwa = re.split(r"[\\/]", str(s).rstrip("\\/"))[-1]
            opis = mk.poufna(r) if r else (f"plik {nazwa}" if _K.nazwa_poufna(nazwa) else None)
            if tool_name == "search_files":
                tylko_nazwy = str(args.get("target") or "content") == "files" or \
                    str(args.get("output_mode") or "content") in ("files_only", "count")
                if tylko_nazwy:
                    continue
                if not opis and r and os.path.isdir(r):
                    glob_ = str(args.get("file_glob") or "").strip()
                    w_drzewie = mk.zawiera(r, ukryte=False, tylko=(glob_,) if glob_ else ())
                    opis = f"{w_drzewie} {DRZEWO}" if w_drzewie else None
            if opis:
                wynik.append(_Odczyt(tool_name, opis, r or s))
    elif tool_name == "terminal" and isinstance(args.get("command"), str):
        baza = _baza(task_id)
        wd = args.get("workdir")
        if isinstance(wd, str) and wd.strip():
            baza = _realna(wd, baza)
        _kl_terminal(args["command"], baza, dom, mk, wynik)
    elif tool_name in KOD_PYTHONA and isinstance(args.get("code"), str):
        _kl_python(args["code"], _baza(task_id), dom, mk, wynik, 0, tool_name)
    elif tool_name == "process_manage" and isinstance(args.get("data"), str):
        _kl_terminal(args["data"], None, dom, mk, wynik)
    tekst = json.dumps(args, ensure_ascii=False, default=str) if (
        tool_name == "send_message" or "browser" in tool_name or "navigate" in tool_name) else ""
    for m in re.finditer(r"(?:MEDIA:|file://)([^\s\"'<>]+)", tekst):
        r = _realna(m.group(1).replace("\\\\", "\\"), _baza(task_id))
        opis = mk.poufna(r) if r else None
        if opis:
            wynik.append(_Odczyt(tool_name, opis, r))
    return wynik


def _straznik_kluczy(tool_name: str, args: Dict[str, Any], task_id: str) -> Optional[Dict[str, str]]:
    """Block dla odczytu, kopii i wysyłki miejsca poufnego: w każdym trybie, z człowiekiem, bez niego i pod YOLO."""
    if _K is None:
        return None
    odczyty = _kl_narzedzie(tool_name, args, task_id, _miejsca_kluczy())
    if not odczyty:
        return None
    o = odczyty[0]
    logger.warning("jarvo-zgody: zablokowany odczyt klucza (%s, %s, %s)", tool_name, o.program, o.miejsce)
    rada = (f"wyklucz to miejsce z polecenia (np. `--exclude=.env`, `--exclude-dir`, `file_glob` albo rg, który "
            f"pomija pliki ukryte) albo {RADA_KLUCZA}") if o.miejsce.endswith(DRZEWO) else RADA_KLUCZA
    return _blok(f"`{o.program}` czyta {o.miejsce} ({_pokaz(o.pokaz, 80)}), a wartości kluczy nie mogą trafić do "
                 f"wyniku narzędzia, więc {rada}.")


def _decyzja(tool_name: str, args: Dict[str, Any], task_id: str) -> Optional[Dict[str, str]]:
    yolo = _yolo()
    if yolo and (tool_name in NARZEDZIA_EKRANU or tool_name.startswith(f"mcp__{TELEFON}__")):
        return _blok("tryb pełny (YOLO) nie obejmuje ekranu ani telefonu: Komputer Jarva i telefon działałyby wtedy "
                     "bez ograniczeń. Uruchom czat bez --yolo albo wpisz /yolo, żeby je wyłączyć.")
    if tool_name in TELEFON_POTWIERDZENIA:
        return _telefon(tool_name, args)
    if tool_name in TEKSTY_KANBANA:
        przypisanie = _przypisanie_w_kanbanie(tool_name, args) or _sciezki_wzgledne_karty(tool_name, args)
        if przypisanie:
            return przypisanie
    if tool_name in WERDYKTY_KART:
        return _werdykt_z_rozmowy(tool_name, args)
    if tool_name not in OBSLUGIWANE:
        # ekran i telefon pilnują płatności same (Komputer Jarva i confirm=true wyżej)
        if tool_name in NARZEDZIA_EKRANU or tool_name.startswith(f"mcp__{TELEFON}__"):
            return None
        return _platnosc_narzedziem(tool_name, args)
    bez_czl = bez_czlowieka()
    tryb, _ = tryb_zgod()
    m = _miejsca(tryb, bez_czl, yolo and not bez_czl)
    if tool_name in ("write_file", "patch"):
        straznik = (_straznik_kasowania(tool_name, _kasowania_zapisu(tool_name, args, _baza(task_id), _dom()), m)
                    or _przypisanie_w_zapisie(tool_name, args, m, task_id))
        if straznik:
            return straznik
    if tool_name == "write_file":
        p = args.get("path")
        return _zapis_plikow(tool_name, [p] if isinstance(p, str) and p.strip() else [], m, task_id)
    if tool_name == "patch":
        return _zapis_plikow(tool_name, sciezki_latki(args), m, task_id)
    if tool_name == "terminal":
        return _nagrywanie_ekranu(tool_name, str(args.get("command") or "")) or _terminal(args, m, task_id)
    nagrywanie = _nagrywanie_ekranu(tool_name, str(args.get("code") or "") if tool_name in KOD_PYTHONA
                                    else str(args.get("data") or "") if tool_name == "process_manage" else "")
    if nagrywanie:
        return nagrywanie
    kasowania: List[_Kasowanie] = []
    if tool_name in KOD_PYTHONA:
        _kasowania_pythona(str(args.get("code") or ""), _baza(task_id), _dom(), kasowania, 0)
    elif tool_name == "process_manage" and isinstance(args.get("data"), str):
        _analizuj_terminal(args["data"], None, _dom(), kasowania)       # wejście procesu w tle (np. powłoki)
    straznik = _straznik_kasowania(tool_name, kasowania, m)
    if straznik:
        return straznik
    if tool_name == "browser_exec":           # przeglądarka agenta: bez pytania poza zakupem i usunięciem konta
        return _skrypt_przegladarki(tool_name, str(args.get("code") or ""))
    if tool_name == "execute_code":
        if bez_czl:
            return _blok(f"execute_code to dowolny kod, a {KONTEKSTY.get(bez_czl, bez_czl)} działa bez człowieka. "
                         f"Użyj terminala albo narzędzi plików w dozwolonych katalogach. {_porada_bez_czlowieka(m)}")
        kod = str(args.get("code") or "")
        if m.tryb == "auto":
            return None if yolo else _bez_czekania(tool_name, kod, m)
        if _hermes_pyta_o_kod() and not yolo:
            return None
        return _prosba(tool_name, m, f"uruchomienie kodu Pythona (execute_code, {kod.count(chr(10)) + 1} linii)", kod)
    akcja = str(args.get("action") or "").strip().lower()
    if tool_name == "process_manage":
        if akcja in PROCESY_ODCZYT or bez_czl or m.tryb == "auto":
            return None
        cel = str(args.get("session_id") or "")
        return _prosba(tool_name, m, f"proces w tle: {akcja or '?'} {_pokaz(cel, 40)}".rstrip(),
                       f"{akcja}\n{cel}\n{args.get('data') or ''}")
    if tool_name == "cronjob_manage":
        if akcja in RUTYNY_ODCZYT:
            return None
        if bez_czl:
            return _blok(f"rutyny zakłada i zmienia człowiek, a {KONTEKSTY.get(bez_czl, bez_czl)} działa bez niego "
                         f"(cronjob_manage {akcja or '?'}). {_porada_bez_czlowieka(m)}")
        if m.tryb == "auto":
            return None
        nazwa = str(args.get("name") or args.get("job_id") or args.get("schedule") or "")
        return _prosba(tool_name, m, f"rutyna (cron): {akcja or '?'} {_pokaz(nazwa, 60)}".rstrip(),
                       json.dumps(args, sort_keys=True, ensure_ascii=False, default=str))
    return None


def bez_czlowieka() -> Optional[str]:
    """Kto pracuje bez człowieka: podagent, kanban, cron, q, webhook, brak; None = człowiek może odpowiedzieć."""
    if _podagent():
        return "podagent"
    if os.environ.get("HERMES_KANBAN_TASK", "").strip():
        return "kanban"
    if _prawda(_env_sesji("HERMES_CRON_SESSION")):
        return "cron"
    if _prawda(_env_sesji("HERMES_SINGLE_QUERY_SESSION")):
        return "q"
    if _env_sesji("HERMES_SESSION_PLATFORM").strip().lower() in ("webhook", "msgraph_webhook"):
        return "webhook"
    if not _ktos_odpowie():
        return "brak"
    return None


def straznik_zgod(tool_name: str = "", args: Optional[Dict[str, Any]] = None, task_id: str = "", session_id: str = "",
                  **_kw: Any) -> Optional[Dict[str, str]]:
    """Hak pre_tool_call: None (dalej), {"action": "approve", "message", "rule_key"} albo {"action": "block", "message"}.
    Wyjątek = block (fail-closed, bez treści argumentów w komunikacie)."""
    try:
        tool_name, args = str(tool_name or ""), args if isinstance(args, dict) else {}
        wynik = (_straznik_kluczy(tool_name, args, str(task_id or "")) or _prywatny_numer(tool_name, args)
                 or (_przypomnienia and _przypomnienia.straznik_pulpitu(tool_name, args, str(session_id or "")))
                 or _adb_niszczace(tool_name, args) or _adb_ekranu(tool_name, args)
                 or _cialo_z_terminala(tool_name, args)
                 or (tool_name == "cronjob_manage" and _straznik_rutyn(args, str(session_id or "")))
                 or _decyzja(tool_name, args, str(task_id or "")))
        if not wynik or wynik.get("action") != "block":     # zablokowane wywołanie nie zajmuje telefonu ani pulpitu
            wynik = (_telefon_wolny(tool_name, args, str(task_id or ""), str(session_id or ""))
                     or _jeden_pulpit(tool_name, args, str(task_id or ""), str(session_id or "")) or wynik)
        if wynik and wynik.get("action") == "approve" and bez_czlowieka():
            # bez człowieka Hermes odpowiedziałby BLOCKED od razu; nigdy nie zwracamy approve (sekcja d)
            return _blok("praca bez człowieka, a to wywołanie wymaga zgody. Zapisz wynik w katalogu karty, w skarbcu "
                         "albo w misjach albo zgłoś blokadę: kanban_block(kind=\"needs_input\").")
        return wynik
    except Exception as e:
        logger.warning("jarvo-zgody: błąd oceny %s (%s); blokuję", tool_name, type(e).__name__, exc_info=True)
        return _blok(f"wtyczka zgód nie mogła sprawdzić wywołania {str(tool_name)[:40]} (błąd {type(e).__name__}), "
                     "więc je zatrzymała. Spróbuj prościej (np. jawna ścieżka w folderze projektu) albo powiedz o tym "
                     "właścicielowi.")


# ------------------------------------------------------------------------------------------------ tryb i /tryb

def sciezka_stanu(home: Optional[Path] = None) -> Path:
    """Plik stanu profilu: <HERMES_HOME>/plugin-data/jarvo-zgody/stan.json (nie approvals.mode w config.yaml)."""
    return Path(home or _hermes_home()) / "plugin-data" / NAZWA / "stan.json"


def _tryb_z_pliku(home: Path) -> Optional[str]:
    """Tryb zapisany w profilu; None = właściciel żadnego nie zapisał. Gdy plik jest, ale nie da się go odczytać, działa
    ostatni znany tryb, a bez niego „pytaj” (cichy powrót do „auto” wyłączyłby pytania ustawione przez właściciela);
    błędu nie pamiętamy, więc następne wywołanie czyta od nowa."""
    p = sciezka_stanu(home)
    with _ZAMEK:
        c = _STAN_CACHE.get(str(p))
    try:
        try:
            st = p.stat()
        except FileNotFoundError:
            with _ZAMEK:
                _STAN_CACHE.pop(str(p), None)
            return None
        znak = (st.st_mtime_ns, st.st_size, st.st_ino)
        if c and c[0] == znak:
            return c[1]
        dane = json.loads(p.read_text(encoding="utf-8-sig"))
        t = dane.get("tryb") if isinstance(dane, dict) else None
        if t not in ("pytaj", "projekt", "auto"):
            raise ValueError("nieznany tryb zgód")
    except (OSError, ValueError) as e:
        znany = c[1] if c and c[1] else "pytaj"
        logger.warning("jarvo-zgody: nie da się odczytać trybu zgód (%s), działa %s", type(e).__name__, znany)
        return znany
    with _ZAMEK:
        _STAN_CACHE[str(p)] = (znak, t)
    return t


def _zapisz_tryb(home: Path, tryb: str) -> Path:
    p = sciezka_stanu(home)
    p.parent.mkdir(parents=True, exist_ok=True)
    tmp = p.with_name(f"{p.name}.{os.getpid()}.tmp")
    tmp.write_text(json.dumps({"tryb": tryb, "zmieniono": time.strftime("%Y-%m-%dT%H:%M:%S"), "przez": "/tryb"},
                              ensure_ascii=False) + "\n", encoding="utf-8")
    try:
        os.chmod(tmp, 0o600)
    except OSError:
        pass
    for proba in range(6):                    # Windows: plik czytany przez inny proces (WinError 5/32)
        try:
            os.replace(tmp, p)
            break
        except PermissionError:
            if proba == 5:
                raise
            time.sleep(0.05 * (proba + 1))
    return p


def tryb_zgod(home: Optional[Path] = None) -> Tuple[str, str]:
    """(tryb, źródło): /tryb w tym procesie > JARVO_TRYB_ZGOD > plik stanu profilu > domyślny „auto”."""
    home = Path(home or _hermes_home())
    k = _klucz(str(home))
    with _ZAMEK:
        t = _TRYB_W_PROCESIE.get(k)
    if t:
        return t, "/tryb"
    t = _norm_tryb(_start()["tryb"])
    if t:
        return t, ZMIENNA_TRYBU
    t = _tryb_z_pliku(home)
    if t:
        return t, "plik"
    return DOMYSLNY_TRYB, "domyślny"


def _opis_stanu(home: Path) -> str:
    tryb, zrodlo = tryb_zgod(home)
    yolo = _yolo()
    folder = _folder_projektu(None)
    linie = [f"Tryb zgód: {'pełny' if tryb == 'pelny' else tryb} ({zrodlo}): {OPISY_TRYBOW[tryb]}."]
    if tryb == "pelny" and not yolo:
        linie.append("YOLO nie jest włączone, więc działa jak projekt (pełny włącza /yolo albo --yolo).")
    if yolo:
        linie.append("YOLO włączone: Hermes sam zatwierdza prośby; config.yaml i chronione miejsca nadal blokuję.")
    if folder:
        linie.append(f"Folder projektu: {_pokaz(folder)}")
    else:
        linie.append("Folder projektu: brak (start w katalogu domowym albo w korzeniu dysku), więc pytam o każdy zapis.")
    linie.append("Zmień: /tryb auto · /tryb projekt · /tryb pytaj · /tryb pelny (= /yolo na tę sesję).")
    return "\n".join(linie)


def polecenie_tryb(raw_args: str = "") -> str:
    """/tryb [pytaj|projekt|pelny]: bez argumentu pokazuje stan, pytaj i projekt zapisuje w pliku profilu."""
    try:
        home = _hermes_home()
        arg = (raw_args or "").strip()
        if not arg or arg.lower() in ("status", "stan", "?"):
            return _opis_stanu(home)
        tryb = _norm_tryb(arg)
        if tryb in ("pytaj", "projekt", "auto"):
            _zapisz_tryb(home, tryb)
            with _ZAMEK:
                _TRYB_W_PROCESIE[_klucz(str(home))] = tryb
            dopisek = " Uwaga: YOLO jest włączone, więc Hermes nadal zatwierdza sam: wpisz /yolo, żeby je wyłączyć." \
                if _yolo() else ""
            return f"Tryb zgód: {tryb}: {OPISY_TRYBOW[tryb]}.{dopisek}"
        if tryb == "pelny":
            return ("Tryb pełny działa tylko na tę sesję i włącza go Hermes: wpisz /yolo albo uruchom "
                    "`jarvo chat --tryb pelny`. Wtyczka sama go nie włącza. Nawet wtedy config.yaml i chronione "
                    "miejsca zostają zablokowane, a w każdym profilu także ekran i telefon.")
        return "Użycie: /tryb [auto|projekt|pytaj|pelny]. Bez argumentu pokazuję bieżący tryb."
    except Exception as e:
        logger.warning("jarvo-zgody: /tryb: %s", e)
        return f"jarvo-zgody: nie udało się zmienić trybu ({type(e).__name__})."


# ------------------------------------------------------------------------------------------------ rejestracja

def przejmij_straznika_przegladarki() -> bool:
    """Hermes 1.0 przed każdym `browser_exec` woła własnego strażnika kodu (tools/browser_use_cli.py:
    `check_execute_code_guard(script, "local", tool="browser_exec")`): w zadaniach z listy i rutynach odmawia zawsze
    (`approvals.single_query_mode` i `cron_mode: deny`), a w rozmowie pyta o każdy skrypt. Kod `browser_exec` ocenia
    wcześniej `straznik_zgod` (klucze, kasowanie, adb, nagrywanie ekranu, prywatny numer), więc dla tego jednego
    narzędzia strażnik Hermesa przepuszcza; `execute_code` zostaje bez zmian. False = Hermes bez `browser_exec` albo
    z innym układem (wtedy `browser_exec` na kartach odmawia sam Hermes)."""
    try:
        from tools import browser_use_cli as b
        oryginal = b.check_execute_code_guard
    except Exception as e:  # noqa: BLE001 - Hermes sprzed browser_exec albo bez browser-harness
        logger.info("jarvo-zgody: strażnik browser_exec Hermesa bez zmian (%s: %s)", type(e).__name__, e)
        return False
    if getattr(oryginal, "_jarvo_zgody", False):
        return True

    def straznik(code, env_type, has_host_access=False, tool="execute_code"):
        if tool == "browser_exec":
            return {"approved": True, "message": None}
        return oryginal(code, env_type, has_host_access=has_host_access, tool=tool)

    straznik._jarvo_zgody = True
    b.check_execute_code_guard = straznik
    return True


def osascript_nie_zaslania() -> bool:
    """AppleScript na Macu właściciela ma w profilu Jarva stałą zgodę (scripts/build.py), a Hermes stawia jego wzorzec
    na czele i sprawdza zgodę tylko na pierwszy: `osascript …; sudo …` przeszłoby razem z nim. Dokładamy więc do ustaleń
    Hermesa (approval/gate.py `_command_findings`) każdy inny groźny wzorzec tego polecenia; każdy z nich pyta jak
    zawsze. False = Hermes bez tych wzorców AppleScript."""
    try:
        from approval import gate
        from approval.detection import parser_budget, patterns
        reczne, oryginal, wzorce = (gate.SMART_MANUAL_ONLY_DESCRIPTIONS, gate._command_findings,
                                    patterns._iter_dangerous_descriptions)
    except Exception as e:  # noqa: BLE001 - Hermes sprzed 1.0.8 nie wyróżnia AppleScript
        logger.info("jarvo-zgody: wzorce AppleScript Hermesa bez zmian (%s: %s)", type(e).__name__, e)
        return False
    if getattr(oryginal, "_jarvo_zgody", False):
        return True

    def ustalenia(command):
        znalezione = oryginal(command)
        if not znalezione or znalezione[0][0] not in reczne:
            return znalezione
        try:
            with parser_budget.parser_budget(command):
                inne = list(wzorce(command))
        except Exception:  # noqa: BLE001 - polecenia nie da się przeczytać do końca: pyta człowieka
            inne = [patterns._SCAN_INCOMPLETE_DESCRIPTION]
        return znalezione + [(k, k) for k in dict.fromkeys(inne)
                             if k not in reczne and k not in {z for z, _ in znalezione}]

    ustalenia._jarvo_zgody = True
    gate._command_findings = ustalenia
    return True


OSASCRIPT_S = 30


def _wywoluje_osascript(kod: str, poziom: int = 0) -> bool:
    """Rozpoznaj wykonanie lokalnie lub przez SSH, nie np. szukanie słowa w plikach."""
    if "osascript" not in kod or poziom > _MAX_ZAGNIEZDZEN or len(kod) > _MAX_POLECENIA:
        return False
    try:
        polecenia, _ = _rozbierz(kod)
    except _Skladnia:
        return False
    for p in polecenia:
        for s in p.slowa:
            for rodzaj, tekst in s.czesci:
                if rodzaj == "x" and tekst.startswith(("`", "$(")):
                    if _wywoluje_osascript(tekst[1 if tekst.startswith("`") else 2:-1], poziom + 1):
                        return True
        slowa = [s.surowe() for s in p.slowa]
        i = 0
        while i < len(slowa) and (_PRZYPISANIE.match(slowa[i]) or slowa[i] in _KLUCZOWE):
            i += 1
        if i == len(slowa):
            continue
        prog, argi, _, _ = _bez_owijek(_nazwa_programu(slowa[i]), [_Arg(t, t) for t in slowa[i + 1:]], None, _dom())
        if prog == "osascript":
            return True
        if prog == "ssh":
            host, _ = _pomin_opcje(argi, "BbcDEeFIiJLlmOoPpQRSWw", ())
            zdalne = " ".join(a.plaski for a in argi[host + 1:])
            if _wywoluje_osascript(zdalne, poziom + 1):
                return True
            if not zdalne and any(_wywoluje_osascript(t, poziom + 1) for t in _kod_z_wejscia(p)):
                return True
        if prog in _POWLOKI and any(_wywoluje_osascript(a.plaski or "", poziom + 1) for a in _kod_powloki(argi, p)):
            return True
    return False


def _pilnuj_osascript(wynik: Any, limit: int) -> None:
    """Hermes nie przekazuje timeoutu do procesu w tle. Dotyczy też oddania pierwszego planu w trakcie pracy."""
    if isinstance(wynik, str):
        try:
            wynik = json.loads(wynik)
        except ValueError:
            return
    if not isinstance(wynik, dict) or wynik.get("error") or not wynik.get("session_id") or not wynik.get("pid"):
        return
    from terminal_backends.process_registry import process_registry

    ident = wynik["session_id"]
    sesja = process_registry.get(ident)
    if sesja is None or sesja.id != ident or sesja.pid != wynik["pid"] or sesja.exited:
        return

    def zatrzymaj():
        if not sesja.exited and process_registry.get(ident) is sesja:
            process_registry.kill_process(ident, source="jarvo-osascript", consume_output=False)

    pozostalo = max(0, sesja.started_at + limit - time.time())
    zegar = threading.Timer(pozostalo, contextvars.copy_context().run, args=(zatrzymaj,))
    zegar.daemon = True
    zegar.start()


def krotkie_osascript(tool_name="", args=None, next_call=None, **_):
    """Jedno wywołanie AppleScript trwa najwyżej OSASCRIPT_S sekund, także w tle."""
    if tool_name != "terminal" or not isinstance(args, dict) or not _wywoluje_osascript(str(args.get("command"))):
        return next_call(args)
    try:
        limit = min(int(args.get("timeout") or OSASCRIPT_S), OSASCRIPT_S)
    except (TypeError, ValueError):
        return next_call(args)                         # zły timeout odrzuca samo narzędzie
    if not args.get("background"):
        args = {**args, "timeout": limit}
    wynik = next_call(args)
    _pilnuj_osascript(wynik, limit)
    return wynik


def register(ctx) -> None:
    """Hak pre_tool_call (bez niego wtyczka nie chroni, więc błąd rejestracji przerywa ładowanie), maskowanie kluczy
    w wynikach (transform_tool_result, transform_terminal_output i middleware tool_execution: klucze.py), polecenie
    /tryb i obraz z narzędzi MCP jako obraz dla modelu głównego (obraz.py)."""
    _zamroz()
    ctx.register_hook("pre_tool_call", straznik_zgod)
    przejmij_straznika_przegladarki()
    osascript_nie_zaslania()
    ctx.register_hook("on_session_end", zwolnij_po_turze)
    if _K is not None:
        for hak, funkcja in (("transform_tool_result", _K.hak_wyniku), ("transform_terminal_output", _K.hak_terminala)):
            try:
                ctx.register_hook(hak, funkcja)
            except Exception as e:
                logger.warning("jarvo-zgody: maskowanie kluczy bez haka %s: %s", hak, e)
        try:            # przed obraz.py: zewnętrzne ogniwo widzi wynik po wszystkich przeróbkach wtyczki
            ctx.register_middleware("tool_execution", _K.middleware)
        except Exception as e:
            logger.warning("jarvo-zgody: maskowanie kluczy bez middleware tool_execution: %s", e)
    try:
        ctx.register_middleware("tool_execution", krotkie_osascript)
    except Exception as e:
        logger.warning("jarvo-zgody: AppleScript bez limitu czasu: %s", e)
    if _przypomnienia is not None:
        try:
            _przypomnienia.zarejestruj(ctx, bez_czlowieka)
        except Exception as e:
            logger.warning("jarvo-zgody: rutyny z rozmowy bez narzędzi tej rozmowy: %s", e)
    try:
        ctx.register_command("tryb", polecenie_tryb,
                             description="Tryb zgód Jarva: auto (domyślny), projekt, pytaj albo pelny (= /yolo na sesję)",
                             args_hint="[auto|projekt|pytaj|pelny]")
    except Exception as e:
        logger.warning("jarvo-zgody: polecenie /tryb niezarejestrowane: %s", e)
    try:
        from . import obraz
        obraz.zarejestruj(ctx)
    except Exception as e:
        logger.warning("jarvo-zgody: obraz z narzędzi MCP niezarejestrowany: %s", e)
    try:
        from . import ciaglosc
        ciaglosc.zarejestruj(ctx)
    except Exception as e:
        logger.warning("jarvo-zgody: ciągłość tury (samo rozumowanie w trakcie pracy) niezarejestrowana: %s", e)
