# Jarvo

**Twój prywatny zespół agentów AI na własnym komputerze.** Piszesz do jednego asystenta, a pracę wykonują specjaliści:
od stron, filmów, researchu, reklam i aplikacji. Jarvo rozdziela zadania, pilnuje terminów, pamięta ustalenia i oddaje
gotowy wynik.

*Jarvo is a private team of AI agents that runs on your own computer (Windows, macOS, Linux). The interface and docs are
in Polish; the app also speaks English.*

- Działa natywnie, bez Dockera, WSL i uprawnień administratora
- Dane, pamięć i pliki zostają u Ciebie; model wybierasz sam, także lokalny
- Płatność, publikacja i wysyłka tylko po Twojej zgodzie

## Instalacja

Windows 10/11 (PowerShell):

```powershell
irm https://raw.githubusercontent.com/jarojarojaro-jaro/JARVO/main/jarvo/bootstrap/install.ps1 | iex
```

macOS 15+ (Apple Silicon) i Linux (x64, arm64), potrzebny systemowy `git`:

```bash
curl -fsSL https://raw.githubusercontent.com/jarojarojaro-jaro/JARVO/main/jarvo/bootstrap/install.sh | bash
```

Krótsze adresy tych samych instalatorów: `curl -fsSL https://jarvo.pl/install.sh | bash` i
`irm https://jarvo.pl/install.ps1 | iex`.

Instalator pobiera przypięte wersje programów i sprawdza ich sumy SHA-256. Lekka instalacja zajmuje ok. 3,3 GB. Inny dysk:
przed poleceniem `$env:JARVO_ROOT = 'D:\Jarvo'` albo `JARVO_ROOT=/sciezka`. Szczegóły: [docs/INSTALER.md](docs/INSTALER.md).

## Pierwsze kroki

| Polecenie | Co robi |
|---|---|
| `jarvo panel` | otwiera aplikację w przeglądarce |
| `jarvo` | rozmowa w terminalu |
| `jarvo status`, `jarvo doctor` | co działa i co wymaga naprawy |
| `jarvo update` | aktualizacja z zachowaniem danych i powrotem, gdyby coś poszło źle |
| `jarvo up`, `jarvo down` | włącz, wyłącz |
| `jarvo uninstall` | odinstalowanie |

W aplikacji łączysz model, mówisz Jarvowi, kim jesteś, i piszesz zlecenie zwykłym zdaniem. `@web` albo `@wideo` na początku
wiadomości kieruje ją wprost do specjalisty. Panel otworzysz też z telefonu w sieci Tailscale (`jarvo panel siec on`).

## Zespół

| Agent | Od czego jest |
|---|---|
| `jarvo` | szef zespołu: przyjmuje zlecenia, planuje, rozdziela, odbiera wyniki; szybkie sprawy i dokumenty robi sam |
| `jarvo-web` | strony i landingi, SEO, audyty, marka z adresu strony |
| `jarvo-wideo` | filmy z tematu, montaż, napisy, lektor, klipy z długich nagrań |
| `jarvo-studio` | grafiki, obrazy, teksty i kampanie |
| `jarvo-sherlock` | research z wielu źródeł, sprawdzanie faktów, raporty z cytatami |
| `jarvo-mobile` | aplikacje na telefon od pomysłu do sklepu |
| `jarvo-ads` | reklamy Meta i Google: kampanie, testy, raporty; publikujesz Ty |
| `jarvo-lowca` | szuka firm, które mogą kupić, z powodem „dlaczego teraz”; niczego nie wysyła |

## Jak to działa

```
Ty (aplikacja, terminal)
 └─ Jarvo ── zadanie z celem i warunkami odbioru ──> specjalista pracuje w swoim katalogu
                                                      └─ sprawdza wynik i zamyka zadanie
 └─ raport z wynikiem wraca do rozmowy; pamięć zapisuje ustalenia w notatkach Markdown (widok Mózg)
```

- **Silnik agentów:** [Hermes Agent](https://github.com/NousResearch/hermes-agent) 1.0.8 od Nous Research, bez forka
- **Reszta Jarva w Ruście:** polecenie `jarvo`, serwer aplikacji `jarvo-panel`, przeglądarka agentów `jarvo-komputer`,
  strażnik zgód, pamięć i skrypty agentów ([rust/README.md](rust/README.md))
- **Zgody:** tryby pytaj, projekt i pełny; masowe kasowanie jest zablokowane w każdym ([zgody/README.md](zgody/README.md))

## Mapa repo

| Ścieżka | Co tam jest |
|---|---|
| [`fleet.yaml`](fleet.yaml) | agenci, modele i rozmówcy panelu |
| [`profiles/`](profiles) | każdy agent: zasady (`SOUL.md`), ustawienia, skille |
| [`shared/`](shared) | wspólne zasady, skille i zakazy bezpieczeństwa |
| [`rust/`](rust) | programy Jarva |
| [`hq/`](hq) | aplikacja w przeglądarce |
| [`wiedza/`](wiedza) | pamięć: format notatek i narzędzia |
| [`vendor/`](vendor) | przypięte wersje programów, modeli i skilli z sumami |
| [`evals/`](evals), [`tests/`](tests) | sprawdziany agentów i testy |
| [`docs/`](docs) | dokumentacja |

## Dokumentacja

| Dokument | O czym |
|---|---|
| [RUNBOOK.md](docs/RUNBOOK.md) | codzienna obsługa krok po kroku |
| [INSTALER.md](docs/INSTALER.md), [NATYWNIE.md](docs/NATYWNIE.md) | instalacja, aktualizacja i architektura na trzech systemach |
| [HQ.md](docs/HQ.md) | aplikacja: rozmowy, zadania, ustawienia, bezpieczeństwo |
| [FLEET.md](docs/FLEET.md), [PROFILE-SPEC.md](docs/PROFILE-SPEC.md) | agenci i jak powstaje nowy |
| [BOSS.md](docs/BOSS.md) | jak Jarvo prowadzi misje i pilnuje terminów |
| [WIEDZA.md](docs/WIEDZA.md) | pamięć zespołu |
| [KOMPUTER.md](docs/KOMPUTER.md), [PULPIT.md](docs/PULPIT.md) | przeglądarka i ekran agentów |
| [TOOLBOX.md](docs/TOOLBOX.md) | narzędzia agentów |
| [KLIPY.md](docs/KLIPY.md), [EDYTOR-PLAN.md](docs/EDYTOR-PLAN.md) | klipy z nagrań i edytor filmów |
| [MOBILE.md](docs/MOBILE.md), [ADS.md](docs/ADS.md), [LEADY.md](docs/LEADY.md) | specjaliści od aplikacji, reklam i leadów |
| [RSI.md](docs/RSI.md), [ROZWOJ-FLOTY.md](docs/ROZWOJ-FLOTY.md), [PLAN.md](docs/PLAN.md) | rozwój zespołu, plan i decyzje |
| [JARVO-CALOSC.md](docs/JARVO-CALOSC.md) | całość w jednym pliku |
| [SOURCES.md](docs/SOURCES.md) | źródła, autorzy i licencje |

## Praca nad kodem

```bash
make dev-deps    # zależności testów
make validate    # spójność repo: agenci, skille, sekrety, dokumentacja
make test        # testy
```

Nie forkujemy Hermesa, a repo jest źródłem prawdy: na zainstalowanym komputerze niczego nie edytuje się ręcznie.
