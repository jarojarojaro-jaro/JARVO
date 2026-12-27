# RUNBOOK: codzienna obsługa Jarva (instalacja natywna)

Instrukcja instalacji i codziennej obsługi floty Jarvo w układzie natywnym (Linux, macOS, Windows).
Szczegóły instalatora i manifestu narzędzi są w [INSTALER.md](INSTALER.md) i [BOSS.md](BOSS.md).

## 0. Co przygotować przed startem

| Co | Po co | Uwagi |
|---|---|---|
| Komputer Linux, macOS albo Windows | instalacja natywna | `jarvo/bootstrap/install.sh` albo `install.ps1` |
| Konto ChatGPT (Codex) albo klucz API | modele floty | domyślnie `openai-codex` (`gpt-6-luna`); alternatywy (`openrouter`, `commandcode`, `commandcode-anthropic`) przez kartę **Mózg** w panelu |
| Klucz Pexels / Pixabay (opcjonalnie) | ujęcia stock dla Wideografa | `PEXELS_API_KEY` / `PIXABAY_API_KEY` w ustawieniach panelu |
| [Tailscale](https://tailscale.com) (opcjonalnie) | prywatny dostęp z telefonu | panel w sieci Tailscale z logowaniem kluczem jednorazowym ([HQ.md](HQ.md)) |

## 1. Instalacja

- **Linux / macOS:**
  `curl -fsSL https://raw.githubusercontent.com/jarojarojaro-jaro/JARVO/stabilna/jarvo/bootstrap/install.sh | bash`
- **Windows (PowerShell):**
  `irm https://raw.githubusercontent.com/jarojarojaro-jaro/JARVO/stabilna/jarvo/bootstrap/install.ps1 | iex`

Instalator (`rust/jarvo-logika-instalacji/src/instalator.rs`) pobiera przypięte narzędzia z `vendor/natywne.lock.json`, stawia Hermesa,
buduje profile i wtyczki, rejestruje autostart (`systemd --user` / LaunchAgent / Harmonogram zadań)
i uruchamia nadzorcę (`rust/jarvo-logika-instalacji/src/nadzorca.rs`).

## 2. Pierwsze uruchomienie i weryfikacja

```bash
jarvo status
jarvo doctor
jarvo panel
```

W panelu HQ:
1. Sprawdź gotowość i zaloguj się u dostawcy modeli (albo wklej klucz API w karcie **Mózg**).
2. Wyślij krótkie pytanie do Jarva (`@jarvo`) i sprawdź odpowiedź.

## 3. Codzienna obsługa

| Polecenie | Co robi |
|---|---|
| `jarvo up` / `jarvo down` | uruchamia / zatrzymuje usługi nadzorcy |
| `jarvo status` | stan usług, wersji, profili i Komputera |
| `jarvo logs` | logi usług z rotacją |
| `jarvo doctor` | pełna kontrola instalacji, narzędzi, zgód i skarbca wiedzy |
| `jarvo update` | pobiera nową wersję z GitHuba obok starej, sprawdza `jarvo doctor`, przy błędzie wraca do poprzedniej |
| `jarvo serwis --restart <usługa>` | restart wybranej usługi (np. `aktualizacje`) |
| `jarvo komputer on\|off\|status\|pauza\|wznow\|dziennik` | zarządzanie Komputerem Jarva ([KOMPUTER.md](KOMPUTER.md)) |
| `jarvo wiedza ...` | operacje na skarbcu wiedzy (`lint`, `zasiej`, `kompiluj`) |
| `jarvo rutyny ...` | lista i kontrola rutyn floty |
| `jarvo uninstall [--all]` | zatrzymanie, cofnięcie zmian hosta (`zmiany-hosta.jsonl`) i usunięcie programu (`--all` także danych) |

Aktualizację można też zlecić przyciskiem w panelu HQ (Ustawienia › Aktualizacja); wykonuje ją usługa
`aktualizacje` nadzorcy (`jarvo update --pomocnik`).

### Testy bez śladu

Test nie może zostawić niczego w historii, pamięci ani notatkach. Wybór drogi:

| Co testujesz | Jak |
|---|---|
| polecenie, skrypt, model, nowa wersja, cały Jarvo | **piaskownica**: `jarvo skrypt piaskownica -- <polecenie>` albo `--serwis 19119` (panel na `http://127.0.0.1:19119/jarvo`) |
| agent na prawdziwym telefonie, Komputerze albo w panelu | **rozmowa próbna**: `POST /rozmowy {"proba": true, …}` albo w panelu ⋯ › Rozmowa próbna; na końcu `DELETE /rozmowy/<id>?praca=zatrzymaj` |
| pytanie do modelu | `jarvo-model -m <model> "…"`: domyślnie nic nie zapisuje (`--zapisz` zostawia sesję) |

Dowód: `jarvo skrypt przyrost zapisz przed.json` przed testem i `jarvo skrypt przyrost porownaj przed.json` po nim.
`ZERO PRZYROSTU` i kod 0 znaczą, że nic nie zostało; kod 3 znaczy, że coś przybyło, a lista nazywa każdą pozycję.

- **Piaskownica** (Linux, pakiet `bubblewrap`) robi kopię danych w ok. 10 s bez historii rozmów, modeli, plików roboczych, rutyn
  i kart (`--historia` dokłada sesje i rozmowy). Dysk jest tylko do odczytu, więc wyniki zapisuj w `/tmp` albo w katalogu
  z `--zapis`. Sieć wychodzi tylko do dostawców modeli (`--host` dokłada serwer): Telegram, poczta, publikacja,
  telefony i żywy Jarvo są nieosiągalne. Kopia znika po końcu, po Ctrl+C i po `kill`; po `kill -9` kasuje ją następne
  uruchomienie.
- **`--czysto KATALOG`** daje zamiast kopii Twoich danych świeżą flotę z kodu Jarva: bez notatek, kluczy i katalogu domowego
  (budowa raz na wersję, kilka minut). Usługę z tego komputera, np. most do modelu, wpuszcza `--port PORT`.
- Kluczy piaskownica nie kopiuje, tylko podpina żywe pliki do odczytu. Jedyny zapis poza kopią to odnowiony token
  logowania w magazynie Hermesa: bez niego żywy Jarvo straciłby konto.

## 4. Kopie zapasowe

Dane użytkownika i floty leżą w `<dane>` (Linux: `~/.local/share/jarvo/dane`, macOS: `~/.jarvo/dane`,
Windows: `%LOCALAPPDATA%\Jarvo\dane`, albo pod `JARVO_ROOT`).

- Bazy SQLite (np. `rozmowy.db`, `kanban.db`, `os-floty.db`) kopiuj przez `sqlite3 <baza> ".backup <kopia>"`,
  nie przez zwykłe `cp` (tryb WAL).
- Skarbiec wiedzy (`<dane>/jarvo/knowledge`) to zwykłe pliki Markdown.

## 5. Rozwiązywanie problemów

1. Uruchom `jarvo doctor` — wskazuje brakujące narzędzia, błędne uprawnienia albo nieaktualne wtyczki.
2. Sprawdź `jarvo logs`.
   Brama w ponowieniu, brama poza nadzorcą albo zadanie „pracuje” bez wykonawcy (te same błędy pokazuje `jarvo status`):
   `jarvo serwis --restart brama`; nadzorca zatrzyma obcą bramę i wystartuje swoją, a ona odda zadania do kolejki.
3. Jeśli przycisk aktualizacji w panelu zgłasza brak pomocnika: `jarvo serwis --restart aktualizacje`
   (gdy nadzorca stoi: `jarvo up`).
4. Wyniki agentów w przeglądarce: panel HQ udostępnia serwer podglądu lokalnie, a link tworzy
   `jarvo skrypt jarvo_link`.
