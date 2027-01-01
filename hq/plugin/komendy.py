"""Komendy po `/` w panelu Jarvo (docs/HQ.md „Komendy”): `/model`, `/effort`, `/fast`, `/new`, `/stop`, `/usage`,
`/context`, `/status`, `/compact` (omp), `/help`, oraz stopka rozmowy (`GET /rozmowy/{id}/licznik` i `…/opcje`) i wybór
modelu na ekranie startu (`GET /opcje?agent=`: ta sama lista przed założeniem rozmowy).

Brama Hermesa (API server: `/v1/runs`, `/api/sessions`) nie wykonuje komend: `input` przebiegu idzie prosto do
`AIAgent.run_conversation`, a obsługa `/…` żyje tylko w GatewayRunnerze kanałów (np. Discord). Dlatego panel
nigdy nie wysyła `/komendy` agentowi jako tekstu (trasa wiadomości odpowiada 409 `komenda`) i wykonuje je sam, tymi
samymi drogami co Hermes:

- **`/model`** (Hermes): lista i bieżący model z `GET /api/model/options` profilu (ten sam wybór co strona Modele); wybór dotyczy sesji członka w tej rozmowie (`rozmowy.ustaw_model_czlonka`), a przebieg
  wysyła go w ciele `/v1/runs` jako `model` + `provider` (brama: per-request selection). `--global` zapisuje model
  w config.yaml profilu funkcją dashboardu Hermesa (`_write_profile_model`, jak `PUT /api/profiles/{name}/model`)
  i zdejmuje wybór rozmowy. omp: lista z `omp models --json`, wybór w `<skrzynka>/model.json` (omp_sesje), tura
  skrzynki dostaje `--model`.
- **`/new`** (alias `/reset`, Hermes): zatrzymuje pracę agenta w rozmowie i zaczyna nową sesję członka (rotacja
  w rodowodzie: oś pokazuje dalej starą, agent zaczyna bez historii). Sesja omp jest stała we wpisie sesje.json.
- **`/stop`**: zatrzymuje pracę w rozmowie (jak Esc Esc). **`/usage`**: tokeny przebiegów rozmowy (Hermes, `usage`
  ze stanu przebiegu) albo sesji omp (plik sesji). **`/status`**: agent, zaplecze, sesja, model, zużycie.
  **`/context`** (alias `/ctx`): to, co pokazuje licznik pod kompozytorem, jako tekst.
- **`/compact`** (alias `/compress`) w sesji omp: komenda RPC skrzynki (`omp_sesje.komenda` + `wynik_komendy`), także
  w trakcie tury; wynik w rozmowie od razu, a gdy kompresja trwa dłużej niż `KOMENDA_CZEKAJ_S`, drugi wpis z wynikiem
  po jej końcu. Komendy, które skrzynka zgłasza w `omp_sesje.komendy_omp`, też działają tą drogą. Dla Hermesa
  `/compress` jest niedostępne: brama API nie ma kompresji na żądanie (nie wykonuje komend: `input` idzie do modelu,
  `PATCH /api/sessions/{id}` zmienia tylko pola sesji), a ręczna kompresja żyje tylko w GatewayRunnerze kanałów
  (`gateway/slash_commands_session.py` `_run_manual_compression`: tymczasowy AIAgent z poświadczeniami profilu, blokada
  kompresji, rotacja sesji, zrzut agenta z pamięci bramy). Dashboard nie może tego zrobić bez poświadczeń profilu
  i wyścigu z bramą; trzeba trasy w bramie (np. `POST /api/sessions/{id}/compress` na tym samym rdzeniu).
- **`/help`** (alias `/commands`): komendy tej rozmowy. Pozostałe komendy z rejestru Hermesa
  (`hermes_cli.commands.COMMAND_REGISTRY`, bez `cli_only`) lista pokazuje jako niedostępne w panelu z powodem.
- **`/effort`** (alias `/thinking`, `/reasoning`) i **`/fast`**: wysiłek myślenia i tryb szybki dla tej rozmowy, jak
  `/model`. Hermes: `meta` rozmowy (`przebiegi.opcje_czlonka`), przebieg wysyła je w `model_options.reasoning_effort`
  i `model_options.fast` ciała `/v1/runs` (poziomy `przebiegi.WYSILKI_HERMESA`; tryb szybki tylko dla modeli, które
  Hermes ma za szybkie: `model_supports_fast_mode`). omp: `<skrzynka>/model.json` (`myslenie`, `fast`), skrzynka
  stosuje je w procesie RPC (`set_thinking_level`, `set_fast_mode`) przed turą; poziomy z katalogu `omp models --json`
  (`thinking` modelu i `off`).
- **Licznik** (`Wykonawca.licznik`): model, wysiłek, tryb szybki, kontekst (tokeny i % okna), tokeny wejścia
  i wyjścia, cache, koszt. omp: `omp_sesje.licznik` (skrzynka odświeża go w trakcie tury; bez niej plik sesji czytany
  przyrostowo), okno bez skrzynki z katalogu modeli omp (`katalog_omp`, w tle), `koszt_dzis` = koszt odpowiedzi
  z dzisiaj (koszt sesji to równoważnik cen API). Hermes: liczniki i koszt z wierszy `sessions` rodowodu członka
  (`czytnik.zuzycie`, Hermes pisze je w trakcie tury; dolnym progiem jest suma `usage` przebiegów rozmowy), kontekst
  szacowany z rozmiaru aktywnych wierszy najnowszej sesji (znaki / 4, `szacunek`), okno z metadanych modelu Hermesa
  (`okno_modelu`). `Wykonawca.opcje` (stopka): modele do wyboru, poziomy wysiłku, tryb szybki. Wybór nie czeka na
  odświeżanie: lista, którą panel ma, idzie od razu, a `niepelne` (omp) albo `odswiezana` (Hermes) mówi karcie, że
  nowsza przyjdzie za chwilę. Listy dostawców omp z models.yml odświeża odswiezanie_omp.py.

Wynik w rozmowie to wpis systemowy `{typ: "komenda", polecenie, agent, ok, wynik, wynik_en, wybor}` (scalanie nie
daje go do bloku kontekstu agenta), poza rozmową (ekran startu) tylko odpowiedź trasy. Trasy: `GET /komendy`
(katalog dla rozmowy), `POST /komendy` `{tekst, klucz, watek?, agent?}`; ten sam `klucz` w rozmowie = ten sam wpis
bez drugiego wykonania. Testy: tests/test_komendy.py.
"""

from __future__ import annotations

import asyncio
import dataclasses
import functools
import hashlib
import json
import os
import re
import subprocess
import threading
import time
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any, Callable, Iterable, Mapping

from fastapi import Request
from pydantic import Field

KOMENDA_RE = re.compile(r"/([A-Za-z][A-Za-z0-9_-]{0,31})(?:@[\w.-]+)?(?:\s+(.*))?", re.S)
TEKST_MAKS = 2000
MODELE_NA_DOSTAWCE = 16         # lista `/model` w rozmowie (tekst)
MODELE_W_OKNIE = 400             # okno MODEL: cała lista dostawcy (sekcje zwinięte, szukajka po wszystkich)
KATALOG_ODSWIEZ_S = 6 * 3600.0  # katalogi dostawców profilu odświeżane w tle przy otwarciu okna MODEL
DOSTAWCY_MAKS = 8
KANDYDACI_MAKS = 12
DO_ZATRZYMANIA = ("wysylanie", "przyjety", "pracuje", "czeka_na_ture", "czeka_na_zgode", "zatrzymywanie")
KOMENDA_CZEKAJ_S = 2.0           # tyle trasa czeka na wynik komendy skrzynki omp (wpis „trwa” widać od razu), potem
                                 # wynik przychodzi drugim wpisem (25.11: przy 20 s kliknięcie nic nie pokazywało)
KOMENDA_MAKS_S = 900.0           # dłużej komenda skrzynki nie może trwać (potem wpis „nie skończyła się”)
OKNO_PAMIEC_S = 600.0            # okno kontekstu modelu pamiętane 10 min (metadane Hermesa mogą pytać sieci)
KATALOG_OMP_S = 3600.0           # katalog modeli omp (okna, poziomy myślenia): po zmianie konfiguracji albo co godzinę
KATALOG_OMP_PONOW_S = 30.0       # po nieudanym odczycie katalogu omp następna próba
KATALOG_OMP_CZEKAJ_S = 2.5       # tyle najwyżej okno wyboru czeka na pierwszy katalog omp, potem pokazuje, że się wczytuje
OPCJE_SWIEZE_S = 30.0            # lista modeli Hermesa z pamięci bez pytania bramy; starsza idzie od razu i odświeża się w tle
OPCJE_ILE = 64                   # tyle list w pamięci (agent i model rozmowy)
PODGRZEJ_S = 300.0               # tyle po starcie panelu czekamy na bramę z listą na ekran startu
PODGRZEJ_CO_S = 3.0
OPCJE_ZMIANA_S = 1.0             # po zmianie logowania albo config.yaml profilu tyle najwyżej czekamy na nową listę
GOTOWE_KOMENDY = 200             # tyle odpowiedzi pamięta `POST /komendy` dla powtórzonych żądań (także cichych)
KATALOG_OMP_WYBOR_S = 300.0      # otwarcie okna wyboru modelu odświeża katalog starszy niż 5 min (model dodany na
                                 # serwerze lokalnym nie zmienia plików konfiguracji)
LICZNIK_ZERO = {"model": "", "kontekst": 0, "okno": 0, "procent": 0.0, "wejscie": 0, "wyjscie": 0, "cache_odczyt": 0,
                "cache_zapis": 0, "koszt": 0.0, "koszt_dzis": 0.0, "czas": 0.0}
# dostawcy modeli w wybieraku stopki (23.11 właściciel: „modele mają być podzielone na subskrypcje”): slug →
# (nazwa, rodzaj: subskrypcja = w cenie abonamentu, klucz = płatne za tokeny); nieznany slug: nazwa z bramy,
# rodzaj po końcówce `-api`
DOSTAWCY_OPIS = {
    "anthropic": ("Claude", "subskrypcja"), "anthropic-api": ("Anthropic API", "klucz"),
    "anthropic-klucz": ("Anthropic API (klucz z panelu)", "klucz"), "google": ("Gemini API", "klucz"),
    "commandcode": ("Command Code", "subskrypcja"), "openai-codex": ("ChatGPT", "subskrypcja"),
    "google-antigravity": ("Antigravity", "subskrypcja"), "google-gemini-cli": ("Gemini CLI", "subskrypcja"),
    "openrouter": ("OpenRouter", "klucz"), "openai": ("OpenAI API", "klucz"), "openai-api": ("OpenAI API", "klucz"),
    "deepseek": ("DeepSeek API", "klucz"), "xai": ("xAI API", "klucz"), "gemini": ("Gemini API", "klucz"),
    "nous": ("Nous Portal", "subskrypcja"), "xai-oauth": ("xAI Grok", "subskrypcja"),
    "qwen-oauth": ("Qwen", "subskrypcja"), "minimax-oauth": ("MiniMax", "subskrypcja"),
    "agy-acp": ("Antigravity (agy)", "zewnetrzny"), "omp-acp": ("omp", "zewnetrzny"),
    "copilot-acp": ("GitHub Copilot", "zewnetrzny"),
}
LOKALNY = "local-ai"             # dostawca Local AI w providers: profili (jarvo/local_ai.KLUCZ, lokalne.DOSTAWCA)
LOKALNI_DOSTAWCY = frozenset({LOKALNY, "ollama", "lmstudio", "llamacpp", "vllm"})
ZEWNETRZNE_ACP = frozenset({"agy-acp", "omp-acp", "copilot-acp"})
# główni dostawcy pokazywani wyszarzeni z dopiskiem „zaloguj się”, gdy nie mają logowania/klucza
NIEZALOGOWANI_GLOWNI = ("openai-codex", "anthropic", "openrouter", "gemini", "deepseek")
_LOKALNY_URL_RE = re.compile(r"^https?://(?:127\.0\.0\.1|localhost|\[::1\])(?::\d+)?(?:/|$)", re.I)
_DATOWANY = re.compile(r"-\d{8}$")


def czy_zewnetrzny(slug: str, wiersz: Mapping | None = None) -> bool:
    """Dostawca będący zewnętrznym agentem (ACP / external_process: agy-acp, omp-acp, copilot-acp):
    pracuje własnymi narzędziami, bez narzędzi floty Jarva."""
    s = str(slug or "").strip().lower()
    if not s:
        return False
    if s in ZEWNETRZNE_ACP or s.endswith("-acp"):
        return True
    if isinstance(wiersz, Mapping):
        if str(wiersz.get("auth_type") or "").strip().lower() == "external_process":
            return True
        if str(wiersz.get("api_url") or "").strip().lower().startswith("acp://"):
            return True
    return False


def _bazowy_slug(slug: str) -> str:
    return str(slug or "").strip().lower().removeprefix("custom:")


def nazwa_dostawcy(slug: str, zapas: str = "") -> str:
    s = _bazowy_slug(slug)
    if s in DOSTAWCY_OPIS:
        return DOSTAWCY_OPIS[s][0]
    if s == LOKALNY or s.startswith(f"{LOKALNY}@"):
        return "Local AI"
    return str(zapas or slug or "Dostawca")


def komunikat_braku_logowania(slug: str, sposob: str = "oauth") -> tuple[str, str]:
    """Jedno zdanie PL/EN, gdy tura albo wybór modelu trafia na dostawcę bez logowania/klucza/serwera. Serwer na tym
    komputerze nie ma logowania, więc dla lokalnych dostawców zawsze zdanie o serwerze, który nie odpowiada."""
    nazwa = nazwa_dostawcy(slug)
    s = _bazowy_slug(slug)
    if sposob == "lokalny" or s in LOKALNI_DOSTAWCY or s.startswith(f"{LOKALNY}@"):
        return (f"Serwer modelu {nazwa} na tym komputerze nie odpowiada: uruchom go ponownie w Ustawienia › Model "
                "albo wybierz inny model.",
                f"The {nazwa} model server on this computer is not responding: restart it in Settings › Model or "
                "pick another model.")
    if sposob == "klucz":
        return (f"{nazwa} nie ma klucza API: dodaj klucz w Ustawienia › Model albo wybierz inny model.",
                f"{nazwa} has no API key: add a key in Settings › Model or pick another model.")
    return (f"{nazwa} nie jest zalogowany: zaloguj się w Ustawienia › Model albo wybierz inny model.",
            f"{nazwa} is not signed in: sign in under Settings › Model or pick another model.")
# zapasowa lista modeli dla dostawców ze statycznym katalogiem w Hermesie, gdy brama i import Hermesa są niedostępne
_KATALOG_DOMYSLNY: dict[str, tuple[str, ...]] = {
    "openai-codex": ("gpt-6-sol", "gpt-6-luna", "gpt-5.6-sol", "gpt-5.6-terra", "gpt-5.6-luna",
                     "gpt-5.5", "gpt-5.4-mini", "gpt-5.4"),
}


def katalog_dostawcy_hermesa(slug: str) -> list[str]:
    """Kuratorowana lista modeli dostawcy z rejestru Hermesa (np. openai-codex: DEFAULT_CODEX_MODELS); bez Hermesa
    w procesie zapas z `_KATALOG_DOMYSLNY`."""
    s = (slug or "").strip().lower()
    if not s:
        return []
    try:
        from hermes_cli.models_catalog_static import _PROVIDER_MODELS  # noqa: PLC0415
        lista = _PROVIDER_MODELS.get(s)
        if lista:
            return [str(m) for m in lista if isinstance(m, str) and m]
    except Exception:
        pass
    if s == "openai-codex":
        try:
            from hermes_cli.codex_models import DEFAULT_CODEX_MODELS  # noqa: PLC0415
            if DEFAULT_CODEX_MODELS:
                return [str(m) for m in DEFAULT_CODEX_MODELS if isinstance(m, str) and m]
        except Exception:
            pass
    return list(_KATALOG_DOMYSLNY.get(s) or ())


def parsuj(tekst: str) -> tuple[str, str] | None:
    """(nazwa małymi literami, argumenty) albo None, gdy tekst nie jest komendą. `/etc/hosts …` i `//…` to zwykły
    tekst (po nazwie musi być spacja albo koniec), `/model@bot` jak w czacie bota."""
    m = KOMENDA_RE.fullmatch((tekst or "").strip())
    if not m:
        return None
    return m.group(1).lower(), (m.group(2) or "").strip()


# ----------------------------------------------------------------------------------------------- katalog

@dataclass(frozen=True)
class Def:
    nazwa: str
    opis: str
    opis_en: str
    argumenty: str = ""
    aliasy: tuple[str, ...] = ()
    zaplecza: tuple[str, ...] = ("hermes", "omp")     # gdzie panel ją wykonuje
    powody: Mapping[str, tuple[str, str]] = field(default_factory=dict)   # zaplecze → (pl, en): czemu nie


PANEL: tuple[Def, ...] = (
    Def("model", "Pokaż model albo zmień go w tej rozmowie", "Show the model or switch it in this conversation",
        "[model] [--provider nazwa] [--global]"),
    Def("new", "Nowa sesja agenta: zaczyna bez wcześniejszej historii", "New agent session: starts without the earlier history",
        aliasy=("reset",), zaplecza=("hermes",),
        powody={"omp": ("Sesja omp jest stała we wpisie sesje.json; nową zaczyna się w terminalu omp.",
                        "The omp session is fixed in its sesje.json entry; start a new one in the omp terminal.")}),
    Def("stop", "Zatrzymaj trwającą pracę w tej rozmowie", "Stop the work running in this conversation"),
    Def("usage", "Zużycie tokenów w tej rozmowie", "Token usage in this conversation"),
    Def("status", "Sesja, model i zużycie agenta", "Agent session, model and usage"),
    Def("context", "Kontekst: model, tokeny i % okna, cache, koszt", "Context: model, tokens and % of the window, cache, cost",
        aliasy=("ctx",)),
    Def("compact", "Skompresuj kontekst sesji (opcjonalnie: na czym się skupić)",
        "Compact the session context (optionally: what to focus on)", "[instrukcje]", aliasy=("compress",),
        zaplecza=("omp",),
        powody={"hermes": ("Brama Hermesa nie ma kompresji na żądanie dla sesji z panelu (tylko automatyczną przy progu "
                           "kontekstu); ręczne /compress działa w terminalu (`hermes`). Czysta sesja: /new.",
                           "The Hermes gateway has no on-demand compression for panel sessions (only the automatic one "
                           "at the context threshold); a manual /compress works in the terminal (`hermes`). For a "
                           "clean session: /new.")}),
    Def("effort", "Wysiłek myślenia modelu w tej rozmowie", "Model thinking effort in this conversation", "[poziom]",
        aliasy=("thinking", "reasoning")),
    Def("fast", "Tryb szybki modelu (wyższy priorytet u dostawcy)", "Model fast mode (higher priority at the provider)",
        "[on|off]"),
    Def("tryb", "Tryb rozmowy z Jarvem: lekki, pelny albo auto",
        "Jarvo conversation mode: lekki (light), pelny (full) or auto", "[lekki|pelny|auto]", aliasy=("mode",),
        zaplecza=("hermes",),
        powody={"omp": ("Tryb lekki dotyczy tylko rozmowy z Jarvem.",
                        "Light mode applies only to conversations with Jarvo.")}),
    Def("silnik", "Silnik następnych tur sesji omp: omp, grok albo agy",
        "Engine of the omp session's next turns: omp, grok or agy", "[omp|grok|agy]", zaplecza=("omp",),
        powody={"hermes": ("Silnik tury wybiera się tylko w rozmowach sesji omp.",
                           "The turn engine is chosen only in omp session conversations.")}),
    Def("help", "Komendy dostępne w tej rozmowie", "Commands available in this conversation", aliasy=("commands",)),
)
_PANEL = {n: d for d in PANEL for n in (d.nazwa, *d.aliasy)}
INNE_HERMES = ("Tej komendy Hermesa panel nie wykonuje (brama nie ma dla niej API). Użyj jej w terminalu (`hermes`).",
               "The panel does not run this Hermes command (the gateway has no API for it). Use it in the terminal "
               "(`hermes`).")


def rejestr_hermesa() -> list[dict]:
    """Komendy kanałów z rejestru Hermesa (bez `cli_only`): {nazwa, aliasy, opis_en, argumenty}. Bez Hermesa
    w procesie (testy) pusta lista."""
    try:
        from hermes_cli.commands import COMMAND_REGISTRY  # noqa: PLC0415
    except Exception:
        return []
    out = []
    for c in COMMAND_REGISTRY:
        if getattr(c, "cli_only", False):
            continue
        out.append({"nazwa": c.name, "aliasy": list(c.aliases or ()), "opis_en": c.description or "",
                    "argumenty": c.args_hint or ""})
    return out


def katalog(zaplecze: str, rejestr: Iterable[Mapping] | None = None, omp: Iterable[Mapping] = ()) -> list[dict]:
    """Komendy rozmowy: najpierw te, które panel wykonuje (w sesji omp także te, które zgłasza skrzynka:
    `omp_sesje.komendy_omp`), potem niedostępne (z powodem), potem reszta rejestru Hermesa (tylko w rozmowie
    z agentem Hermesa)."""
    dzialaja, nie = [], []
    for d in PANEL:
        powod = d.powody.get(zaplecze) or ("", "")
        wpis = {"nazwa": d.nazwa, "aliasy": list(d.aliasy), "opis": d.opis, "opis_en": d.opis_en, "panel": True,
                "argumenty": d.argumenty, "dziala": zaplecze in d.zaplecza, "powod": powod[0], "powod_en": powod[1]}
        (dzialaja if wpis["dziala"] else nie).append(wpis)
    if zaplecze == "omp":
        for c in omp:
            if c.get("nazwa") and c["nazwa"] not in _PANEL:
                dzialaja.append({"nazwa": c["nazwa"], "aliasy": [], "opis": c.get("opis") or "", "opis_en": c.get("opis") or "",
                                 "panel": False, "argumenty": "", "dziala": True, "powod": "", "powod_en": ""})
    if zaplecze == "hermes":
        znane = set(_PANEL)
        for c in rejestr_hermesa() if rejestr is None else rejestr:
            if c["nazwa"] in znane:
                continue
            znane.add(c["nazwa"])
            nie.append({"nazwa": c["nazwa"], "aliasy": list(c.get("aliasy") or []), "opis": c.get("opis_en") or "",
                        "opis_en": c.get("opis_en") or "", "argumenty": c.get("argumenty") or "", "dziala": False,
                        "panel": False, "powod": INNE_HERMES[0], "powod_en": INNE_HERMES[1]})
    return dzialaja + nie


# ----------------------------------------------------------------------------------------------- wynik

class Wynik:
    """Odpowiedź komendy w dwóch językach (Markdown linia po linii) i przyciski wyboru modelu."""

    def __init__(self, ok: bool = True, **dodatki):
        self.ok, self.pl, self.en, self.wybor = ok, [], [], []
        self.dodatki = dodatki       # `trwa` (komenda skrzynki omp jeszcze pracuje), `kompresja` {przed, po, procent}

    def linia(self, pl: str, en: str | None = None) -> "Wynik":
        self.pl.append(pl)
        self.en.append(pl if en is None else en)
        return self

    def dane(self) -> dict:
        return {"ok": self.ok, "wynik": "\n".join(self.pl).strip(), "wynik_en": "\n".join(self.en).strip(),
                "wybor": self.wybor, **self.dodatki}


def blad(pl: str, en: str) -> Wynik:
    return Wynik(ok=False).linia(pl, en)


def _kod(s: str) -> str:
    return "`" + str(s).replace("`", "'") + "`"


def _liczba(n: float) -> str:
    return f"{int(n):,}".replace(",", " ")


# ----------------------------------------------------------------------------------------------- argumenty /model

@dataclass
class ArgModelu:
    cel: str = ""
    dostawca: str = ""
    globalnie: bool = False
    odswiez: bool = False
    bledy: list[str] = field(default_factory=list)


def argumenty_modelu(args: str) -> ArgModelu:
    """`[model] [--provider nazwa] [--global|--session] [--refresh]` jak `/model` w Hermesie; `--once`
    i `--reasoning` panel nie obsługuje (błąd zamiast cichego pominięcia)."""
    a, slowa = ArgModelu(), (args or "").split()
    i = 0
    while i < len(slowa):
        s = slowa[i]
        if s in ("--provider", "-p") and i + 1 < len(slowa):
            a.dostawca, i = slowa[i + 1], i + 2
            continue
        if s.startswith("--provider="):
            a.dostawca = s.split("=", 1)[1]
        elif s == "--global":
            a.globalnie = True
        elif s == "--session":
            a.globalnie = False
        elif s == "--refresh":
            a.odswiez = True
        elif s.startswith("-"):
            a.bledy.append(s)
        elif a.cel:
            a.bledy.append(s)
        else:
            a.cel = s
        i += 1
    return a


def _modele_wiersza(w: Mapping) -> list[str]:
    out = []
    for m in w.get("models") or []:
        mid = m.get("id") if isinstance(m, dict) else m
        if isinstance(mid, str) and mid:
            out.append(mid)
    return out


def dostawcy_bramy(opcje: Mapping) -> list[dict]:
    """Wiersze `/api/model/options` z modelami i działającym logowaniem albo kluczem: {slug, nazwa, modele, razem,
    biezacy, zewnetrzny, api_url, auth_type}. Pomija wylogowanych, szkielety bez modeli i dwa wiersze, które Hermes
    pokazuje bez poświadczeń (1.12 u kolegi z samym ChatGPT lista miała też „Mixture of Agents” i Command Code):
    wirtualny `moa` (domyślny preset Hermesa, nie wybór właściciela; zostaje, gdy jest bieżący) i blok
    `providers.<slug>.models` z configu bez adresu (jarvo/flota.py dopisuje tam modele z obrazem commandcode; dostawca
    z kluczem przychodzi osobnym wierszem)."""
    out = []
    for w in opcje.get("providers") or []:
        if not isinstance(w, dict) or not w.get("slug") or w.get("authenticated") is False:
            continue
        modele = _modele_wiersza(w)
        if not modele and w.get("source") == "canonical":
            continue
        if not w.get("is_current") and (str(w["slug"]).lower() == "moa"
                                         or (w.get("source") == "user-config" and not w.get("api_url"))):
            continue
        slug = str(w["slug"])
        out.append({"slug": slug, "nazwa": str(w.get("name") or slug), "modele": modele,
                    "razem": int(w.get("total_models") or len(modele)), "biezacy": bool(w.get("is_current")),
                    "zewnetrzny": czy_zewnetrzny(slug, w), "api_url": str(w.get("api_url") or ""),
                    "auth_type": str(w.get("auth_type") or "")})
    return out


def niezalogowani_bramy(opcje: Mapping, dzialajace: Iterable[str] = ()) -> list[dict]:
    """Dostawcy z `/api/model/options`, którzy NIE są zalogowani (`authenticated=False` albo pusty szkielet
    canonical): tylko bieżący (np. ręcznie ustawiony w config.yaml) i główni z `NIEZALOGOWANI_GLOWNI`, żeby nie
    zalewać okna MODEL 30 nieużywanymi dostawcami. Stoją wyszarzeni z dopiskiem „zaloguj się”."""
    aktywne = {str(s or "").strip().lower() for s in dzialajace}
    widziani: set[str] = set()
    out: list[dict] = []
    for w in opcje.get("providers") or []:
        if not isinstance(w, dict) or not w.get("slug"):
            continue
        slug = str(w["slug"])
        sl = slug.lower()
        if sl in aktywne or sl in widziani or sl == "moa":
            continue
        niezal = w.get("authenticated") is False or (not _modele_wiersza(w) and w.get("source") == "canonical")
        if not niezal:
            continue
        istotny = bool(w.get("is_current")) or w.get("source") == "configured-current" or sl in NIEZALOGOWANI_GLOWNI
        if not istotny:
            continue
        widziani.add(sl)
        auth_type = str(w.get("auth_type") or "").strip().lower()
        sposob = "klucz" if auth_type == "api_key" else "oauth"
        out.append({"slug": slug, "nazwa": str(w.get("name") or slug), "sposob": sposob,
                    "zewnetrzny": czy_zewnetrzny(slug, w), "biezacy": bool(w.get("is_current"))})
    return out


def znajdz_model(dostawcy: list[dict], cel: str, dostawca: str = "") -> tuple[dict | None, list[dict]]:
    """(wybór {model, provider, nazwa}, kandydaci). Dokładna nazwa (bez wielkości liter) przed fragmentem; przy kilku
    dostawcach z tą samą nazwą wygrywa bieżący; `dostawca/model` też działa. Dostawca bez pełnej listy (np. własny
    endpoint) przyjmuje nazwę spoza listy, gdy podano `--provider`."""
    c = cel.strip().lower()
    wiersze = [d for d in dostawcy if not dostawca or d["slug"].lower() == dostawca.lower()]
    if not dostawca and "/" in c:
        przed, _, po = c.partition("/")
        z_dost = [d for d in dostawcy if d["slug"].lower() == przed]
        if z_dost and any(m.lower() == po for m in z_dost[0]["modele"]):
            wiersze, c = z_dost, po
    wybor = lambda d, m: {"model": m, "provider": d["slug"], "nazwa": d["nazwa"]}  # noqa: E731
    dokladne = [(d, m) for d in wiersze for m in d["modele"] if m.lower() == c]
    if dokladne:
        dokladne.sort(key=lambda x: not x[0]["biezacy"])
        return wybor(*dokladne[0]), []
    if dostawca and wiersze and (not wiersze[0]["modele"] or wiersze[0]["razem"] > len(wiersze[0]["modele"])):
        return wybor(wiersze[0], cel.strip()), []
    fragment = [(d, m) for d in wiersze for m in d["modele"] if c in m.lower()]
    if len(fragment) == 1:
        return wybor(*fragment[0]), []
    return None, [wybor(d, m) for d, m in fragment[:KANDYDACI_MAKS]]


def _plik_models_yml() -> Path:
    return Path(os.environ.get("PI_CODING_AGENT_DIR") or Path.home() / ".omp" / "agent") / "models.yml"


def _odcisk_pliku(p: Path | None) -> tuple:
    if p is None:
        return ("", None, None, None)
    try:
        s = p.stat()
        return (str(p), s.st_ino, s.st_mtime_ns, s.st_size)
    except OSError:
        return (str(p), None, None, None)


def _odcisk_konfigu_omp(w=None) -> tuple:
    """Sam `stat` plików konfiguracji modeli omp (`models.yml`, `sesje.json` i pliki kluczy wpisu)."""
    pliki = [_odcisk_pliku(_plik_models_yml())]
    if w is not None:
        pliki.append(_odcisk_pliku(getattr(w, "konfig", None)))
        for nazwa, p in sorted((getattr(w, "sekrety", None) or {}).items()):
            pliki.append((nazwa, _odcisk_pliku(p)))
    return tuple(pliki)


def dostawcy_odkrywani_omp(plik: Path | None = None) -> list[str]:
    """Dostawcy z `models.yml` omp z `discovery` (lista modeli z serwera, np. local-ai: llama-swap przez tunel); omp
    odświeża ich listę tylko przez `omp models refresh <dostawca>`."""
    plik = plik or _plik_models_yml()
    try:
        try:
            import hermes_yaml as yaml  # noqa: PLC0415  (Hermes 1.0: ruamel; PyYAML-a w jego środowisku nie ma)
        except ImportError:
            import yaml  # noqa: PLC0415
        dane = yaml.safe_load(plik.read_text(encoding="utf-8")) or {}
    except Exception:
        return []
    dostawcy = dane.get("providers") if isinstance(dane, dict) else None
    return [str(n) for n, d in (dostawcy or {}).items() if isinstance(d, dict) and d.get("discovery")]


ODSWIEZ_OMP_S = 30.0       # `omp models refresh <dostawca>` najwyżej raz na 30 s na dostawcę i klucze sesji
_ODSWIEZONE_OMP: dict[tuple, float] = {}
_ODSWIEZ_OMP_ZAMKI: dict[str, threading.Lock] = {}
_ODSWIEZ_OMP_ZAMEK = threading.Lock()


def odswiez_dostawcow_omp(program: str | None, env: Mapping[str, str] | None = None) -> None:
    """Jedno wspólne odświeżenie list modeli dostawców z `discovery` (serwery lokalne): katalog panelu, katalogi sesji
    z kluczami i `/model` wołały `omp models refresh` każdy osobno, także równolegle na tej samej bazie models.db
    (12.12 audyt). Równoległe wywołania z tymi samymi kluczami czekają na trwające odświeżenie zamiast startować
    drugie; kolejne najwcześniej po ODSWIEZ_OMP_S."""
    # skrót kluczy zamiast samych wartości (sekrety nie leżą w pamięci modułu), zamek na dostawcę: dwa zestawy kluczy
    # nie piszą naraz do models.db
    klucze = hashlib.sha256(json.dumps(sorted((env or {}).items())).encode("utf-8")).hexdigest()[:16]
    for dostawca in dostawcy_odkrywani_omp():   # serwery lokalne z listą z /v1/models: omp trzyma ją w models.db
        k = (dostawca, klucze)
        with _ODSWIEZ_OMP_ZAMEK:
            zamek = _ODSWIEZ_OMP_ZAMKI.setdefault(dostawca, threading.Lock())
        with zamek:
            if time.monotonic() - _ODSWIEZONE_OMP.get(k, -ODSWIEZ_OMP_S) < ODSWIEZ_OMP_S:
                continue
            try:
                subprocess.run([program or "omp", "models", "refresh", dostawca], capture_output=True, text=True,
                               timeout=30, env={**os.environ, **env} if env else None)
            except (OSError, subprocess.SubprocessError):
                pass
            _ODSWIEZONE_OMP[k] = time.monotonic()


def modele_omp(program: str | None, env: Mapping[str, str] | None = None) -> list[dict]:
    """`omp models --json`: [{model: selektor dostawca/id, provider, nazwa, okno (contextWindow), myslenie (poziomy
    thinking)}] (czat; bez sieci poza katalogiem omp). `env`: klucze sesji (`panel.sekrety`), bo omp listuje tylko
    modele dostawców z kluczem."""
    r = subprocess.run([program or "omp", "models", "--json"], capture_output=True, text=True, timeout=60,
                       encoding="utf-8", errors="replace", env={**os.environ, **env} if env else None)
    if r.returncode != 0:                      # wyjście procesu z kluczami sesji nie idzie do odpowiedzi
        raise RuntimeError(f"omp models: kod {r.returncode}")
    d = json.loads(r.stdout or "{}")
    out = []
    for m in d.get("models") or []:
        if isinstance(m, dict) and m.get("id") and m.get("provider") and (m.get("kind") or "chat") == "chat":
            out.append({"model": str(m.get("selector") or f"{m['provider']}/{m['id']}"), "provider": str(m["provider"]),
                        "nazwa": str(m.get("name") or m["id"]), "okno": int(m.get("contextWindow") or 0),
                        "myslenie": [str(x) for x in m.get("thinking") or [] if isinstance(x, str)]})
    return out


def _model_z_argumentow(arg: Iterable[str]) -> str:
    arg = list(arg)
    for i, a in enumerate(arg):
        if a == "--model" and i + 1 < len(arg):
            return arg[i + 1]
        if a.startswith("--model="):
            return a.split("=", 1)[1]
    return ""


# ----------------------------------------------------------------------------------------------- wykonanie

@dataclass
class Kontekst:
    sil: Any
    watek: dict | None
    agent: str
    nazwa: str
    zaplecze: str = "hermes"
    wpis_omp: Any = None
    klucz: str = ""                                  # klucz wpisu komendy (komenda skrzynki omp dostaje ten sam)
    po_czasie: Callable[["Wynik"], None] | None = None    # drugi wpis z wynikiem, gdy komenda skończy się później


def adres_dostawcy(profil: str, provider: str) -> str:
    """`base_url` dostawcy z `providers:` w config.yaml profilu. 12.12: bez niego Hermes nie pytał serwera lokalnego
    o okno i panel pokazywał 131 072 (domyślne Hermesa) dla qwen4-sc117 z oknem 450 560."""
    try:
        from hermes_cli.config import load_config  # noqa: PLC0415
        from hermes_cli.web_server_profiles import _config_profile_scope  # noqa: PLC0415
        with _config_profile_scope(profil):
            wpis = (load_config().get("providers") or {}).get(provider.removeprefix("custom:")) or {}
        return str(wpis.get("base_url") or "") if isinstance(wpis, dict) else ""
    except Exception:
        return ""


def okno_modelu(profil: str, wybrany: Mapping | None = None) -> dict:
    """{model, provider, okno}: model członka (wybór panelu albo z config.yaml profilu) i jego okno kontekstu
    w tokenach z metadanych Hermesa (ta sama funkcja co `GET /api/model/info` dashboardu; nadpisanie
    `model.context_length` z config.yaml dla modelu profilu). Bez Hermesa w procesie: puste i 0."""
    try:
        from hermes_cli.web_routers.models import get_model_info  # noqa: PLC0415
        info = get_model_info(profile=profil) or {}
    except Exception:
        info = {}
    model, provider = str(info.get("model") or ""), str(info.get("provider") or "")
    okno = int(info.get("effective_context_length") or 0)
    # wybór panelu bez nazwy modelu („auto”) to model profilu: z pustą nazwą Hermes dawał domyślne 256 000, a przy
    # 237 tys. kontekstu panel pisał fałszywe „Streszcza historię” (21.12, rozmowa Jarva na oknie 1 mln)
    if wybrany and str(wybrany.get("model") or "") and (
            str(wybrany.get("model") or ""), str(wybrany.get("provider") or "")) != (model, provider):
        model, provider = str(wybrany.get("model") or ""), str(wybrany.get("provider") or "")
        try:
            from agent.model_metadata import get_model_context_length  # noqa: PLC0415
            okno = int(get_model_context_length(model=model, base_url=adres_dostawcy(profil, provider),
                                                provider=provider, config_context_length=None) or 0)
        except Exception:
            okno = 0
    try:
        from hermes_cli.models import model_supports_fast_mode  # noqa: PLC0415
        fast = bool(model and model_supports_fast_mode(model))
    except Exception:
        fast = False
    return {"model": model, "provider": provider, "okno": okno, "fast_dostepny": fast}


def opcje_modeli_hermesa(profil: str) -> dict:
    """`/api/model/options` profilu bez bramy: ten sam rdzeń Hermesa w procesie panelu (dashboard: GET
    /api/model/options?profile=, `build_model_options_payload` w zakresie profilu, config.yaml i poświadczenia
    czytane przez API Hermesa). Zapas, gdy brama nie odpowiada; bez Hermesa w procesie wyjątek."""
    from hermes_cli.inventory import build_model_options_payload, load_picker_context  # noqa: PLC0415
    from hermes_cli.web_server_profiles import _config_profile_scope  # noqa: PLC0415
    with _config_profile_scope(profil):
        return build_model_options_payload(load_picker_context(), include_unconfigured=True)


_SCIEZKA_LOKALNA_RE = re.compile(r"^(?:[A-Za-z]:[\\/]|[~.]?[\\/]|\\\\)|\\")


def nazwa_lokalna(model: str) -> str:
    """Nazwa modelu lokalnego w oknie MODEL: model MLX przychodzi jako ścieżka katalogu
    (`…/models/hf/barozp--Nanbeige4.3-3B-Uncensored-MLX-4bit`), w oknie zostaje nazwa katalogu bez właściciela repo.
    Nazwy z „/” u innych dostawców lokalnych (np. `qwen/qwen3-4b`, `hf.co/org/model:tag`) zostają bez zmian."""
    s = str(model or "").strip().rstrip("/\\")
    if not s:
        return ""
    if _SCIEZKA_LOKALNA_RE.search(s):
        czesci = [c for c in re.split(r"[\\/]", s) if c]
        s = czesci[-1] if czesci else s
        if "--" in s and not s.lower().endswith(".gguf"):
            po = s.split("--", 1)[1]
            if po:
                s = po
    return s[:-5] if s.lower().endswith(".gguf") and len(s) > 5 else s


def sprawdz_dostawce_hermesa(profil: str, slug: str, wiersz: Mapping | None = None, *, lokalne=None) -> dict | None:
    """Czy dostawca `slug` w profilu `profil` naprawdę działa (OAuth z ważnym tokenem przez `hermes_cli.auth`,
    klucz API przez `get_auth_status` / `secret_scope`, serwer lokalny odpowiadający). Zwraca `{dziala, sposob,
    zewnetrzny}` (same wartości logiczne i nazwy, nigdy tokenów ani kluczy), albo `None`, gdy poza procesem
    Hermesa nie da się tego sprawdzić (testy bez Hermesa)."""
    s = str(slug or "").strip().lower()
    if not s or s == "moa":
        return None
    s_baz = _bazowy_slug(s)
    zewn = czy_zewnetrzny(s, wiersz)
    api_url = str((wiersz or {}).get("api_url") or "").strip()
    lokalny_url = bool(api_url and _LOKALNY_URL_RE.match(api_url))
    if s_baz in LOKALNI_DOSTAWCY or lokalny_url:
        if lokalne is None:
            return None
        try:
            serwery = lokalne.serwery()
            ust = lokalne.ustawienie()
        except Exception:
            return None
        cel = api_url.rstrip("/") or (str(ust.get("adres") or "").rstrip("/") if ust.get("wlaczony") else "")
        zywe = {str(x.get("adres") or "").rstrip("/") for x in serwery if x.get("adres")}
        if cel and cel in zywe:
            return {"dziala": True, "sposob": "lokalny", "zewnetrzny": False}
        if not cel:
            return {"dziala": bool(zywe), "sposob": "lokalny", "zewnetrzny": False}
        # adresu nie ma wśród wykrytych (inny port, inny zapis adresu, serwer wstał po ostatnim skanie): próba /models
        try:
            lokalne.sprawdz_adres(cel, 1.5)
            return {"dziala": True, "sposob": "lokalny", "zewnetrzny": False}
        except Exception:
            return {"dziala": False, "sposob": "lokalny", "zewnetrzny": False}
    try:
        from hermes_cli import auth as hermes_auth  # noqa: PLC0415
        from hermes_cli.web_server_profiles import _config_profile_scope  # noqa: PLC0415
    except ImportError:
        return None
    try:
        with _config_profile_scope(profil):
            reg = hermes_auth.PROVIDER_REGISTRY.get(s)
            typ = str(getattr(reg, "auth_type", "") or (wiersz or {}).get("auth_type") or "").strip().lower()
            oauth = s in getattr(hermes_auth, "OAUTH_PROVIDER_FLOWS", {}) or typ.startswith("oauth")
            if oauth:
                st = hermes_auth.get_auth_status(s) or {}
                ok = bool(st.get("logged_in"))
                return {"dziala": ok, "sposob": "oauth", "zewnetrzny": False}
            if zewn or typ == "external_process":
                st = hermes_auth.get_auth_status(s) or {}
                ok = bool(st.get("configured") or st.get("logged_in"))
                return {"dziala": ok, "sposob": "zewnetrzny", "zewnetrzny": True}
            if reg is not None and typ == "api_key":
                st = hermes_auth.get_auth_status(s) or {}
                ok = bool(st.get("configured") or st.get("logged_in"))
                if not ok and s == "anthropic":
                    try:
                        from hermes_cli.inventory import _anthropic_oauth_credentials_present  # noqa: PLC0415
                        ok = bool(_anthropic_oauth_credentials_present())
                    except Exception:
                        pass
                return {"dziala": ok, "sposob": "klucz", "zewnetrzny": False}
            try:
                from providers import get_provider_profile  # noqa: PLC0415
                pp = get_provider_profile(s)
            except Exception:
                pp = None
            if pp is not None:
                ptyp = str(getattr(pp, "auth_type", "") or "").strip().lower()
                if ptyp == "external_process":
                    st = hermes_auth.get_auth_status(s) or {}
                    return {"dziala": bool(st.get("configured") or st.get("logged_in")),
                            "sposob": "zewnetrzny", "zewnetrzny": True}
                zmienne = tuple(v for v in (getattr(pp, "env_vars", ()) or ()) if not str(v).endswith("_URL"))
                if zmienne:
                    from agent.secret_scope import get_secret_str  # noqa: PLC0415
                    ok = any(bool(get_secret_str(str(v), "").strip()) for v in zmienne)
                    return {"dziala": ok, "sposob": "klucz", "zewnetrzny": False}
    except Exception:
        return None
    return None


class Wykonawca:
    """Wykonanie komend na pętli silnika (`sil.wykonaj`); blokujące rzeczy (omp, pliki, config.yaml) w wątkach."""

    def __init__(self, *, m, odswiezanie=None, zapis_globalny: Callable[[Path, str, str], None] | None = None,
                 lista_omp: Callable[[], list[dict]] | None = None, rejestr: Callable[[], list[dict]] | None = None,
                 okno: Callable[[str, Mapping | None], dict] | None = None, czekaj_s: float = KOMENDA_CZEKAJ_S,
                 maks_s: float = KOMENDA_MAKS_S, odstep_s: float = 0.5,
                 opcje_profilu: Callable[[str], dict] | None = None, lokalne=None,
                 sprawdz_dostawce: Callable[[str, str, Mapping | None], dict | None] | None = None):
        self.m = m
        self.zapis_globalny = zapis_globalny or zapisz_model_profilu
        self.lista_omp = lista_omp or (lambda env=None: modele_omp(m.omp_sesje.program_omp(), env))
        self.rejestr = rejestr or rejestr_hermesa
        self.okno = okno or okno_modelu
        self.opcje_profilu = opcje_profilu or opcje_modeli_hermesa
        self.lokalne = lokalne                       # lokalne.Lokalne: serwery na tym komputerze; None = bez sekcji
        self.odswiezanie = odswiezanie               # odswiezanie_omp.Odswiezanie: listy dostawców z models.yml omp
        self._sprawdz_dostawce_fn = sprawdz_dostawce
        self.czekaj_s, self.maks_s, self.odstep_s = czekaj_s, maks_s, odstep_s
        self._okna: dict[tuple, tuple[float, dict, tuple]] = {}
        # katalog modeli omp (okno, myślenie, nazwa, dostawca) w pamięci: "" = katalog panelu, klucz sesji = katalog
        # z kluczami jej `panel.sekrety` (omp listuje tylko dostawców z kluczem): {kat, at, trwa}
        self._omp_katalogi: dict[str, dict] = {}
        self._zamek_katalogu = threading.Lock()
        # model, wysiłek i tryb szybki to jeden zapis (model.json skrzynki, meta rozmowy): dwa wybory naraz nie mogą
        # czytać tej samej starej treści, bo drugi zapis zgubiłby pierwszy
        self._zamek_wyboru = threading.Lock()
        self._opcje: dict[tuple, dict] = {}          # (agent, model, dostawca) → {dane, at, odcisk}: ostatnia pełna lista
        self._opcje_trwa: dict[tuple, asyncio.Task] = {}
        # (sesja omp, komenda) → klucze w toku: druga taka sama nie idzie do skrzynki
        self._omp_trwa: dict[tuple, set[str]] = {}
        # 9.12 (Hacker bez deepseek-v4.1-flash w oknie MODEL): zwykłe otwarcie okna czyta katalogi dostawców tylko z
        # pamięci profilu, a pusta pamięć daje krótką listę zapasową dostawcy; raz na KATALOG_ODSWIEZ_S na profil brama
        # odświeża katalogi w tle (`?refresh=1`), więc następne otwarcie ma pełną listę
        self._odswiezone: dict[str, float] = {}
        self._odswiezanie: set[asyncio.Task] = set()

    def _env_sesji(self, w) -> dict[str, str]:
        return self.m.omp_sesje.env_sekretow(w) if w is not None and getattr(w, "sekrety", None) else {}

    def _odswiez_katalogi_w_tle(self, k) -> None:
        teraz = time.monotonic()
        if teraz - self._odswiezone.get(k.agent, -KATALOG_ODSWIEZ_S) < KATALOG_ODSWIEZ_S:
            return
        self._odswiezone[k.agent] = teraz

        async def odswiez() -> None:
            try:
                await k.sil.brama.opcje_modeli(k.agent, odswiez=True)
            except Exception:
                self._odswiezone.pop(k.agent, None)
        t = asyncio.create_task(odswiez())
        self._odswiezanie.add(t)
        t.add_done_callback(self._odswiezanie.discard)

    def _stan_katalogu(self, w) -> dict:
        kl = w.klucz if w is not None and getattr(w, "sekrety", None) else ""
        return self._omp_katalogi.setdefault(kl, {"kat": {}, "at": 0.0, "trwa": None, "konfig": None, "blad": False})

    def katalog_omp(self, w=None, *, najstarszy_s: float = KATALOG_OMP_S) -> dict[str, dict]:
        """Katalog modeli omp z pamięci (okno kontekstu, poziomy myślenia, lista do wyboru); `omp models --json`
        uruchamiane jest w tle po zmianie konfiguracji modeli albo gdy katalog jest starszy niż `najstarszy_s`
        (stopka: godzina, okno wyboru modelu: 5 min)."""
        return self._migawka_omp(w, najstarszy_s)[0]

    def _migawka_omp(self, w, najstarszy_s: float) -> tuple[dict[str, dict], threading.Thread | None]:
        """(katalog, trwający odczyt albo None) z jednej chwili: „pełna lista” ma dotyczyć tych samych modeli."""
        konfig = _odcisk_konfigu_omp(w) + (self.odswiezanie.odcisk() if self.odswiezanie is not None else ())
        with self._zamek_katalogu:
            s = self._stan_katalogu(w)
            wiek = time.monotonic() - s["at"]
            if not s["trwa"] and (not s["at"] or konfig != s["konfig"] or wiek > (KATALOG_OMP_PONOW_S if s["blad"] else najstarszy_s)):
                s["trwa"] = threading.Thread(target=self._czytaj_katalog_omp, args=(s, w, konfig), name="omp-katalog", daemon=True)
                s["trwa"].start()
            return s["kat"], s["trwa"]

    def _czytaj_katalog_omp(self, s: dict, w, konfig: tuple) -> None:
        kat = {}
        try:
            env = self._env_sesji(w)
            lista = self.lista_omp(env) if env else self.lista_omp()
            kat = {x["model"]: x for x in lista if x.get("model")}
        except (OSError, ValueError, RuntimeError, subprocess.SubprocessError):
            pass
        finally:
            with self._zamek_katalogu:
                s["kat"], s["blad"] = kat or s["kat"], not kat
                s["at"], s["konfig"], s["trwa"] = time.monotonic(), konfig, None

    def zapomnij_katalog(self, sesja: str) -> None:
        """Klucz dopisany sesji (klucze_omp.py): jej katalog i katalog panelu czytane od nowa przy następnym pytaniu."""
        with self._zamek_katalogu:
            for kl in (sesja, ""):               # nowy wpis: odczyt zaczęty ze starym kluczem nie nadpisze nowego
                stary = self._omp_katalogi.pop(kl, None)
                if stary is not None and stary["kat"]:
                    self._omp_katalogi[kl] = {**stary, "at": 0.0, "trwa": None, "blad": False}

    def bez_klucza(self, w) -> set[str]:
        """Dostawcy z models.yml, których `apiKey` to zmienna, której sesja nie ma (ani w `panel.sekrety`, ani
        w środowisku panelu): ich modeli rozmowa nie pokazuje (omp wysłałby samą nazwę zmiennej jako klucz)."""
        ko = getattr(self.m, "klucze_omp", None)
        if ko is None:
            return set()
        mam = set(getattr(w, "sekrety", None) or {})
        return {d for d, z in ko.zmienne_dostawcow(ko.katalog_omp() / "models.yml").items()
                if z not in mam and not os.environ.get(z)}

    def model_omp(self, model: str, w=None) -> dict:
        """Wpis katalogu dla `dostawca/id` (albo samego id); {} = nie wiadomo."""
        return self._w_katalogu(self.katalog_omp(w), model)

    @staticmethod
    def _w_katalogu(kat: dict[str, dict], model: str) -> dict:
        if model in kat:
            return kat[model]
        id_ = model.split("/", 1)[-1]
        return next((v for k_, v in kat.items() if k_.split("/", 1)[-1] == id_), {})

    async def wykonaj(self, k: Kontekst, nazwa: str, args: str) -> Wynik:
        d = _PANEL.get(nazwa)
        if d is None:
            if k.zaplecze == "omp" and nazwa in {c["nazwa"] for c in await self._komendy_omp(k)}:
                return await self._omp_komenda(k, nazwa, args)
            znane = {c["nazwa"]: c for c in await asyncio.to_thread(self.rejestr)} if k.zaplecze == "hermes" else {}
            znane.update({a: c for c in list(znane.values()) for a in c.get("aliasy") or []})
            if nazwa in znane:
                return blad(f"{_kod('/' + nazwa)}: {INNE_HERMES[0]}", f"{_kod('/' + nazwa)}: {INNE_HERMES[1]}")
            return blad(f"Nie znam komendy {_kod('/' + nazwa)}. Lista: {_kod('/help')}. Tekst zaczynający się od „//” "
                        "idzie do agenta jak zwykła wiadomość.",
                        f"Unknown command {_kod('/' + nazwa)}. List: {_kod('/help')}. Text starting with “//” goes to "
                        "the agent as a normal message.")
        if k.zaplecze not in d.zaplecza:
            pl, en = d.powody.get(k.zaplecze) or INNE_HERMES
            return blad(f"{_kod('/' + d.nazwa)}: {pl}", f"{_kod('/' + d.nazwa)}: {en}")
        return await getattr(self, f"_{d.nazwa}")(k, args)

    async def _komendy_omp(self, k: Kontekst) -> list[dict]:
        """Komendy, które skrzynka sesji omp umie wykonać (`omp_sesje.komendy_omp`); niedostępna skrzynka: []."""
        if k.zaplecze != "omp" or k.wpis_omp is None or getattr(k.wpis_omp, "blad", ""):
            return []
        try:
            return [c for c in await asyncio.to_thread(self.m.omp_sesje.komendy_omp, k.wpis_omp) if c.get("nazwa")]
        except Exception:
            return []

    # ------------------------------------------------------------------- komendy skrzynki omp (/compact)
    async def _compact(self, k: Kontekst, args: str) -> Wynik:
        return await self._omp_komenda(k, "compact", args)

    async def _omp_komenda(self, k: Kontekst, nazwa: str, args: str) -> Wynik:
        """Komenda RPC skrzynki sesji omp (także w trakcie tury): zapis do skrzynki, potem wynik. Czeka najwyżej
        `czekaj_s`; dłuższa (kompresja potrafi trwać minuty) zwraca `trwa`, a wynik podmienia ten wpis (`po_czasie`)."""
        omp, w = self.m.omp_sesje, k.wpis_omp
        if w is None or getattr(w, "blad", ""):
            return blad("Sesja omp tej rozmowy jest niedostępna.", "This conversation's omp session is unavailable.")
        trwa = (getattr(w, "klucz", "") or id(w), nazwa)
        if trwa in self._omp_trwa:            # druga ta sama komenda w trakcie pierwszej (25.11: dwa /compact naraz)
            return Wynik().linia(f"{_kod('/' + nazwa)} już trwa w sesji omp {k.nazwa}; wynik pojawi się tutaj.",
                                 f"{_kod('/' + nazwa)} is already running in {k.nazwa}'s omp session; the result will "
                                 "appear here.")
        klucz = k.klucz or os.urandom(8).hex()
        self._omp_trwa[trwa] = {klucz}        # przed zapisem w skrzynce: w jego trakcie rusza druga komenda
        try:
            await asyncio.to_thread(omp.komenda, w, nazwa, args, klucz)
        except Exception as exc:
            self._zwolnij_omp(trwa, klucz)
            return blad(f"Skrzynka sesji nie przyjęła {_kod('/' + nazwa)} ({str(exc)[:120] or type(exc).__name__}).",
                        f"The session inbox did not accept {_kod('/' + nazwa)} ({str(exc)[:120] or type(exc).__name__}).")
        st = await self._czekaj_na_komende(w, klucz, self.czekaj_s)
        if st is not None:
            self._zwolnij_omp(trwa, klucz)
            return self._wynik_omp(nazwa, st)
        if k.po_czasie is None:               # bez rozmowy (ekran startu) nikt nie dopisze wyniku
            self._zwolnij_omp(trwa, klucz)
            return Wynik().linia(f"{_kod('/' + nazwa)} trwa w sesji omp {k.nazwa}; wynik zobaczysz w jej rozmowie.",
                                 f"{_kod('/' + nazwa)} is running in {k.nazwa}'s omp session; the result will show in "
                                 "its conversation.")
        k.sil.rejestr.zadanie(self._dokoncz_omp(k, nazwa, klucz, trwa))
        # ten sam wpis w rozmowie przejdzie z „trwa” w wynik (`po_czasie` podmienia jego dane): jedna pozycja na komendę
        return Wynik(trwa=True).linia(f"{_kod('/' + nazwa)} trwa w sesji omp {k.nazwa}.",
                                      f"{_kod('/' + nazwa)} is running in {k.nazwa}'s omp session.")

    def _zwolnij_omp(self, trwa: tuple, klucz: str) -> None:
        klucze = self._omp_trwa.get(trwa, set())
        klucze.discard(klucz)
        if not klucze:
            self._omp_trwa.pop(trwa, None)

    def dokoncz_po_starcie(self, k: Kontekst, nazwa: str) -> None:
        """Komenda skrzynki, której wynik miał dopisać poprzedni proces panelu: skrzynka pracowała dalej, więc wynik
        jest w jej pliku albo zaraz będzie. Komendę, którą ten proces już prowadzi, dokończy ta sama praca."""
        trwa = (getattr(k.wpis_omp, "klucz", "") or id(k.wpis_omp), nazwa)
        if k.klucz not in self._omp_trwa.get(trwa, ()):
            self._omp_trwa.setdefault(trwa, set()).add(k.klucz)
            k.sil.rejestr.zadanie(self._dokoncz_omp(k, nazwa, k.klucz, trwa, po_starcie=True))

    async def _czekaj_na_komende(self, w, klucz: str, ile_s: float, *, po_starcie: bool = False) -> dict | None:
        koniec = time.monotonic() + ile_s
        while True:
            try:
                st = await asyncio.to_thread(self.m.omp_sesje.wynik_komendy, w, klucz)
            except (OSError, ValueError):
                st = None                      # chwilowa odmowa odczytu to nie wynik ani brak komendy
            if st and (st.get("stan") in ("gotowe", "blad") or (po_starcie and st.get("stan") == "brak")):
                return st
            if time.monotonic() >= koniec:
                return None
            await asyncio.sleep(self.odstep_s)

    async def _dokoncz_omp(self, k: Kontekst, nazwa: str, klucz: str, trwa: tuple, po_starcie: bool = False) -> None:
        try:
            st = await self._czekaj_na_komende(k.wpis_omp, klucz, self.maks_s, po_starcie=po_starcie)
            if st and st.get("stan") == "brak":
                k.po_czasie(blad(f"{_kod('/' + nazwa)}: przerwał ją restart, skrzynka nie ma już tej komendy. Wyślij ją jeszcze raz.",
                                 f"{_kod('/' + nazwa)}: interrupted by a restart, the inbox no longer has it. Send it again."))
                return
        finally:
            self._zwolnij_omp(trwa, klucz)
        wynik = self._wynik_omp(nazwa, st) if st is not None else blad(
            f"{_kod('/' + nazwa)} nie skończyła się w {int(self.maks_s // 60)} min. Stan sesji: {_kod('/context')}.",
            f"{_kod('/' + nazwa)} did not finish within {int(self.maks_s // 60)} min. Session state: {_kod('/context')}.")
        k.po_czasie(wynik)

    def _wynik_omp(self, nazwa: str, st: Mapping) -> Wynik:
        utajnij = self.m.ochrona.utajnij
        if st.get("stan") == "blad":
            b = utajnij(str(st.get("blad") or "nieznany błąd"))[:300]
            return blad(f"{_kod('/' + nazwa)} się nie udała: {b}", f"{_kod('/' + nazwa)} failed: {b}")
        tekst = utajnij(str(st.get("wynik") or "")).strip()[:2000]
        if nazwa == "compact":
            liczby = st.get("kompresja") if isinstance(st.get("kompresja"), dict) else {}
            en = (f"Context compacted: {_liczba(liczby['przed'])} → {_liczba(liczby['po'])} tokens."
                  if {"przed", "po"} <= liczby.keys() else "Context compacted.")
            return Wynik(**({"kompresja": dict(liczby)} if liczby else {})).linia(tekst or "Kontekst skompresowany.", en)
        return Wynik().linia(f"{_kod('/' + nazwa)}: {tekst or 'gotowe'}", f"{_kod('/' + nazwa)}: {tekst or 'done'}")

    # ------------------------------------------------------------------- licznik, /context
    async def licznik(self, k: Kontekst) -> dict:
        """Licznik rozmowy (pasek pod kompozytorem, `/context`): kształt `LICZNIK_ZERO` + `zaplecze`, `szacunek`.
        Nigdy wyjątek: czego nie wiadomo, to zero."""
        if k.zaplecze == "omp":
            d: Mapping = {}
            if k.wpis_omp is not None and not getattr(k.wpis_omp, "blad", ""):
                try:
                    d = await asyncio.to_thread(self.m.omp_sesje.licznik, k.wpis_omp) or {}
                except Exception:
                    d = {}
            out = {x: d.get(x) or v for x, v in LICZNIK_ZERO.items()}
            # 29.11: wybór z panelu działa od następnej tury, a plik sesji mówi o ostatniej odpowiedzi (Kernel stał
            # na „Opus 4.5” po wyborze 5.5); stopka pokazuje model, na którym pójdzie następna tura
            if k.wpis_omp is not None and not getattr(k.wpis_omp, "blad", ""):
                wybor = await asyncio.to_thread(self.m.omp_sesje.model_skrzynki, k.wpis_omp)
                if wybor and wybor != out["model"]:
                    out.update(model=wybor, okno=0)
                if not d.get("myslenie") or d.get("fast") is None:   # sesja bez pierwszej tury: wybór panelu już widać
                    o = await asyncio.to_thread(self.m.omp_sesje.opcje_skrzynki, k.wpis_omp)
                    d = {**d, "myslenie": d.get("myslenie") or o["myslenie"],
                         "fast": o["fast"] if d.get("fast") is None else d["fast"]}
            if not out["okno"] and out["model"]:     # bez skrzynki RPC okno zna tylko katalog modeli omp
                out["okno"] = int(self.model_omp(str(out["model"]), k.wpis_omp).get("okno") or 0)
                out["procent"] = round(100.0 * int(out["kontekst"]) / out["okno"], 1) if out["okno"] else 0.0
            return {**out, "wysilek": str(d.get("myslenie") or ""), "poziomy": self._poziomy(k, out["model"]),
                    "fast": d.get("fast") if isinstance(d.get("fast"), bool) else None,
                    "fast_dostepny": True, "zaplecze": "omp", "szacunek": False,
                    "dostawca": str(out["model"] or "").split("/", 1)[0] if "/" in str(out["model"] or "") else "",
                    "kompresja": d.get("kompresja") if isinstance(d.get("kompresja"), dict) else None}
        wid = k.watek["id"] if k.watek else None
        wybrany = k.sil.db.model_czlonka(wid, k.agent) if wid else None
        # odcisk config.yaml: domyślny model zmieniony w Ustawieniach albo przez `--global` widać od razu, nie po 10 min
        klucz_okna = (k.agent, (wybrany or {}).get("model"), (wybrany or {}).get("provider"))
        konfig = _odcisk_pliku(self._profil(k) / "config.yaml") if self._profil(k) else ()
        teraz = time.monotonic()
        jest = self._okna.get(klucz_okna)
        if jest is None or teraz - jest[0] > OKNO_PAMIEC_S or jest[2] != konfig:
            try:
                jest = (teraz, await asyncio.to_thread(self.okno, k.agent, wybrany), konfig)
            except Exception:
                jest = (teraz, {"model": (wybrany or {}).get("model") or "", "okno": 0}, konfig)
            self._okna[klucz_okna] = jest
        m = jest[1]
        tryb_info = None
        if wid and k.agent == "jarvo" and hasattr(k.sil, "tryb_watku"):
            try:
                tryb_info = await asyncio.to_thread(k.sil.tryb_watku, wid, k.agent)
            except Exception:
                tryb_info = None
        # tryb lekki prowadzi rozmowę w sesjach profilu lekkiego: jego treść liczy kontekst, a zużycie i koszt
        # sumują oba rodowody (pełny i lekki), żeby zmiana trybu nie cofała licznika ani nie gubiła kosztu
        lekki = isinstance(tryb_info, dict) and tryb_info.get("tryb") == "lekki"
        z, u = (await asyncio.to_thread(self._zuzycie_hermes, k, lekki)) if wid else (dict(LICZNIK_ZERO), {})
        # prawdziwe tokeny wejścia ostatniego wywołania modelu (instrukcje, narzędzia, obrazy i historia), a szacunek
        # z treści sesji tylko, gdy wywołania jeszcze nie ma (21.12: szacunek pokazywał 356 tys. przy 695 tys.)
        prawdziwy = int(z.get("prompt") or 0)
        kontekst = prawdziwy or (int(z.get("znaki") or 0) + 3) // 4
        okno = int(m.get("okno") or 0)
        uruchomione = tryb_info.get("okno_uruchomione") if isinstance(tryb_info, dict) else None
        if isinstance(uruchomione, int) and not isinstance(uruchomione, bool) and uruchomione > 0:
            okno = uruchomione                      # okno, z którym działa serwer modelu lokalnego
        # state.db liczy wszystko, co Hermes rozliczył w sesji (także w trakcie tury), `usage` przebiegów tylko
        # skończone tury panelu: większa z dwóch liczb, żeby licznik nie cofał się, gdy któreś źródło milczy
        o = self.m.przebiegi.opcje_czlonka(k.sil.db, wid, k.agent) if wid else {"wysilek": "", "fast": None, "tryb": ""}
        return {**LICZNIK_ZERO, "zaplecze": "hermes", "szacunek": not prawdziwy, "model": str(m.get("model") or ""),
                "kontekst": kontekst, "okno": okno, "procent": round(100.0 * kontekst / okno, 1) if okno else 0.0,
                **{x: max(int(z.get(x) or 0), int(u.get(x) or 0)) for x in ("wejscie", "wyjscie", "cache_odczyt", "cache_zapis")},
                "koszt": float(z.get("koszt") or 0), "czas": time.time(), "wysilek": o["wysilek"], "fast": o["fast"],
                "fast_dostepny": bool(m.get("fast_dostepny")), "dostawca": str(m.get("provider") or ""),
                "tryb": tryb_info, "poziomy": self._poziomy(k, str(m.get("model") or ""))}

    def _zuzycie_hermes(self, k: Kontekst, lekki: bool = False) -> tuple[dict, dict]:
        """Zużycie ze `state.db` i z `usage` przebiegów: rozmiar kontekstu (`znaki`) z aktywnego profilu,
        a liczniki tokenów i koszt jako suma obu rodowodów (pełny i `jarvo-lekki`), gdy agent to `jarvo`."""
        wid = k.watek["id"]
        profil_lekki = self.m.przebiegi.PROFIL_LEKKI
        aktywny = profil_lekki if lekki else k.agent
        rodowod = [s["sesja_id"] for s in k.sil.db.sesje_watku(wid, agent=aktywny, rola="rozmowa")]
        z = dict(k.sil.czytnik.zuzycie(aktywny, rodowod))
        prompt = getattr(k.sil.czytnik, "prompt_z_logu", None)
        z["prompt"] = int(prompt(aktywny, rodowod[-1]) or 0) if prompt and rodowod else 0
        if k.agent == "jarvo":
            drugi = k.agent if lekki else profil_lekki
            rodowod_drugi = [s["sesja_id"] for s in k.sil.db.sesje_watku(wid, agent=drugi, rola="rozmowa")]
            if rodowod_drugi:
                z2 = k.sil.czytnik.zuzycie(drugi, rodowod_drugi)
                for pole in ("wejscie", "wyjscie", "cache_odczyt", "cache_zapis"):
                    z[pole] = int(z.get(pole) or 0) + int(z2.get(pole) or 0)
                z["koszt"] = round(float(z.get("koszt") or 0) + float(z2.get("koszt") or 0), 10)
        return z, self._uzycie_hermes(k)["rozmowa"]

    async def _context(self, k: Kontekst, args: str) -> Wynik:
        if not k.watek:
            return blad("Kontekst liczę dla rozmowy: otwórz rozmowę.", "Context is counted per conversation: open one.")
        d = await self.licznik(k)
        ok_ = "≈ " if d["szacunek"] else ""
        okno = f" z {_liczba(d['okno'])} ({d['procent']:.0f}%)" if d["okno"] else ""
        okno_en = f" of {_liczba(d['okno'])} ({d['procent']:.0f}%)" if d["okno"] else ""
        koszt = f" · koszt ${d['koszt']:.2f}" if d["koszt"] else ""
        w = Wynik().linia(f"**{k.nazwa}** · {_kod(d['model'] or '?')}", f"**{k.nazwa}** · {_kod(d['model'] or '?')}")
        w.linia(f"- Kontekst: {ok_}{_liczba(d['kontekst'])} tokenów{okno}",
                f"- Context: {ok_}{_liczba(d['kontekst'])} tokens{okno_en}")
        w.linia(f"- Wejście {_liczba(d['wejscie'])} · wyjście {_liczba(d['wyjscie'])} · cache {_liczba(d['cache_odczyt'])} "
                f"odczyt, {_liczba(d['cache_zapis'])} zapis{koszt}",
                f"- Input {_liczba(d['wejscie'])} · output {_liczba(d['wyjscie'])} · cache {_liczba(d['cache_odczyt'])} "
                f"read, {_liczba(d['cache_zapis'])} write{koszt.replace('koszt', 'cost')}")
        if d["szacunek"]:
            w.linia("Kontekst Hermesa to szacunek z treści sesji (bez promptu systemowego i narzędzi).",
                    "The Hermes context is an estimate from the session content (without the system prompt and tools).")
        return w

    # ------------------------------------------------------------------- /effort, /fast, opcje stopki
    def _poziomy(self, k: Kontekst, model: str) -> list[str] | None:
        """None: pierwszy katalog jeszcze nie przyszedł. Suwak nie oferuje w tym czasie zgadywanych poziomów."""
        if k.zaplecze == "omp":
            kat, trwa = self._migawka_omp(k.wpis_omp, KATALOG_OMP_S)
            if not kat and trwa is not None:
                return None
            m = [x for x in self._w_katalogu(kat, model).get("myslenie") or [] if x in self.m.omp_sesje.MYSLENIE]
            return ["off"] + [x for x in m if x != "off"] if m else list(self.m.omp_sesje.MYSLENIE)
        return list(self.m.przebiegi.WYSILKI_HERMESA)

    def _ustaw_opcje(self, k: Kontekst, **zmiany) -> str:
        with self._zamek_wyboru:
            if k.zaplecze == "omp":
                self.m.omp_sesje.ustaw_opcje_skrzynki(k.wpis_omp, **{"myslenie" if x == "wysilek" else x: v
                                                                     for x, v in zmiany.items()})
                return "od następnej tury skrzynki (terminal zostaje przy swoim)"
            self.m.przebiegi.ustaw_opcje_czlonka(k.sil.db, k.watek["id"], k.agent, **zmiany)
        return "od następnej wiadomości"

    def _ustaw_model_omp(self, w, model: str | None) -> None:
        with self._zamek_wyboru:
            self.m.omp_sesje.ustaw_model_skrzynki(w, model)

    def _bez_opcji(self, k: Kontekst) -> Wynik | None:
        if not k.watek:
            return blad("To ustawia się w rozmowie: otwórz rozmowę.", "This is set inside a conversation: open one.")
        if k.zaplecze == "omp" and (k.wpis_omp is None or getattr(k.wpis_omp, "blad", "")):
            return blad("Sesja omp tej rozmowy jest niedostępna.", "This conversation's omp session is unavailable.")
        return None

    async def _effort(self, k: Kontekst, args: str) -> Wynik:
        if (b := self._bez_opcji(k)) is not None:
            return b
        d = await self.licznik(k)
        poziomy = d["poziomy"]
        if poziomy is None:
            await self._pierwszy_katalog_omp(k.wpis_omp)
            poziomy = self._poziomy(k, d["model"])
            if poziomy is None:
                return blad("Katalog modelu jeszcze się wczytuje. Spróbuj za chwilę.",
                            "The model catalog is still loading. Try again shortly.")
        a = args.strip().lower()
        lista = ", ".join(_kod(p) for p in poziomy)
        if not a:
            return Wynik().linia(
                f"Wysiłek myślenia ({k.nazwa}): **{d['wysilek'] or 'domyślny'}**. Poziomy: {lista}; "
                f"{_kod('/effort domyslny')} wraca do ustawienia agenta.",
                f"Thinking effort ({k.nazwa}): **{d['wysilek'] or 'default'}**. Levels: {lista}; "
                f"{_kod('/effort default')} returns to the agent's setting.")
        if a in ("domyslny", "domyślny", "default", "reset"):
            nowy = ""
        elif a in poziomy:
            nowy = a
        else:
            return blad(f"Nie ma poziomu {_kod(a)} dla {_kod(d['model'] or k.nazwa)}. Poziomy: {lista}.",
                        f"No level {_kod(a)} for {_kod(d['model'] or k.nazwa)}. Levels: {lista}.")
        gdy = await asyncio.to_thread(self._ustaw_opcje, k, wysilek=nowy)
        return Wynik().linia(f"Wysiłek myślenia: **{nowy or 'domyślny'}**, działa {gdy}.",
                             f"Thinking effort: **{nowy or 'default'}**, applies from the next turn.")

    async def _fast(self, k: Kontekst, args: str) -> Wynik:
        if (b := self._bez_opcji(k)) is not None:
            return b
        d = await self.licznik(k)
        a = args.strip().lower()
        if a in ("status", "?"):
            stan = "włączony" if d["fast"] else "wyłączony"
            return Wynik().linia(f"Tryb szybki: **{stan}**.", f"Fast mode: **{'on' if d['fast'] else 'off'}**.")
        if a in ("", "toggle", "przelacz", "przełącz"):
            nowy: bool | None = not bool(d["fast"])
        elif a in ("on", "wl", "wł", "tak", "fast", "1"):
            nowy = True
        elif a in ("off", "wyl", "wył", "nie", "normal", "0"):
            nowy = False
        elif a in ("domyslny", "domyślny", "default", "reset"):
            nowy = None
        else:
            return blad(f"Składnia: {_kod('/fast [on|off|domyslny]')}.", f"Syntax: {_kod('/fast [on|off|default]')}.")
        if nowy and not d["fast_dostepny"]:
            return blad(f"Model {_kod(d['model'] or '?')} nie ma trybu szybkiego w Hermesie (Anthropic Opus, modele "
                        "OpenAI i xAI u bezpośredniego dostawcy).",
                        f"Model {_kod(d['model'] or '?')} has no fast mode in Hermes (Anthropic Opus, OpenAI and xAI "
                        "models at the direct provider).")
        gdy = await asyncio.to_thread(self._ustaw_opcje, k, fast=nowy)
        stan = "domyślny" if nowy is None else "włączony" if nowy else "wyłączony"
        return Wynik().linia(f"Tryb szybki: **{stan}**, działa {gdy}.",
                             f"Fast mode: **{'default' if nowy is None else 'on' if nowy else 'off'}**, applies from the next turn.")

    async def _tryb(self, k: Kontekst, args: str) -> Wynik:
        """`/tryb [lekki|pelny|auto]`: wybór trybu lekkiego lub pełnego dla rozmowy z Jarvem."""
        if (b := self._bez_opcji(k)) is not None:
            return b
        if k.agent != "jarvo":
            return blad("Tryb lekki dotyczy tylko rozmowy z Jarvem (specjaliści zawsze pracują w trybie pełnym).",
                        "Light mode applies only to conversations with Jarvo (specialists always run in full mode).")
        wid = k.watek["id"]
        a = args.strip().lower()
        pobierz = (lambda: k.sil.tryb_watku(wid, k.agent)) if hasattr(k.sil, "tryb_watku") else (lambda: {})
        if a in ("", "status", "?"):
            inf = await asyncio.to_thread(pobierz)
            if inf.get("powod_kod") == "lokalny_okno":
                return blad(inf["powod"], inf["powod_en"])
            pl = str(inf.get("powod") or "Pełny Jarvo")
            en = str(inf.get("powod_en") or "Full Jarvo")
            return Wynik().linia(f"{pl}. Zmień: {_kod('/tryb lekki')}, {_kod('/tryb pelny')} albo {_kod('/tryb auto')}.",
                                 f"{en}. Change: {_kod('/tryb lekki')}, {_kod('/tryb pelny')} or {_kod('/tryb auto')}.")
        if a in ("lekki", "light"):
            nowy = "lekki"
        elif a in ("pelny", "pełny", "full"):
            nowy = "pelny"
        elif a in ("auto", "domyslny", "domyślny", "default", "reset"):
            nowy = ""
        else:
            return blad(f"Składnia: {_kod('/tryb [lekki|pelny|auto]')}.",
                        f"Syntax: {_kod('/tryb [lekki|pelny|auto]')}.")
        if nowy:
            przed = await asyncio.to_thread(pobierz)
            if przed.get("powod_kod") == "lokalny_okno":
                return blad(przed["powod"], przed["powod_en"])
        await asyncio.to_thread(self._ustaw_opcje, k, tryb=nowy)
        inf = await asyncio.to_thread(pobierz)
        if nowy and inf.get("lokalny") is False:
            return Wynik().linia(
                f"Zapisane: {'tryb lekki' if nowy == 'lekki' else 'pełny Jarvo'} zadziała przy modelu lokalnym. "
                "Model w chmurze zawsze pracuje jako pełny Jarvo.",
                f"Saved: {'light mode' if nowy == 'lekki' else 'full Jarvo'} applies to a local model. "
                "A cloud model always runs as full Jarvo.")
        if nowy == "lekki":
            w = Wynik().linia(
                "Tryb lekki włączony od następnej wiadomości: krótka instrukcja, bez narzędzi floty. "
                "Mały model widzi tylko tekst rozmowy (bez wyników narzędzi z trybu pełnego).",
                "Light mode enabled from the next message: short prompt, no fleet tools. "
                "The local model only sees conversation text (without tool outputs from full mode).")
            return w
        if nowy == "pelny":
            return Wynik().linia("Pełny Jarvo włączony od następnej wiadomości.",
                                 "Full Jarvo enabled from the next message.")
        pl = str(inf.get("powod") or "Pełny Jarvo")
        en = str(inf.get("powod_en") or "Full Jarvo")
        return Wynik().linia(f"Tryb automatyczny: teraz **{pl}**.",
                             f"Automatic mode: currently **{en}**.")

    def _sprawdz_dostawce(self, profil: str, slug: str, wiersz: Mapping | None = None) -> dict | None:
        if self._sprawdz_dostawce_fn is not None:
            return self._sprawdz_dostawce_fn(profil, slug, wiersz)
        return sprawdz_dostawce_hermesa(profil, slug, wiersz, lokalne=self.lokalne)

    def _odfiltruj_dostawcow(self, profil: str, dostawcy: list[dict]) -> tuple[list[dict], list[dict]]:
        """Rozdziela dostawców z bramy na naprawdę działających (OAuth z ważnym tokenem, klucz API, żywy serwer
        lokalny) i niedziałających (np. wygasły/pusty wpis w auth.json albo wyłączony lokalny serwer)."""
        dzialaja, niezal = [], []
        for dost in dostawcy:
            st = self._sprawdz_dostawce(profil, dost["slug"], dost)
            if st is not None and not st.get("dziala"):
                niezal.append({"slug": dost["slug"], "nazwa": dost["nazwa"],
                               "sposob": str(st.get("sposob") or "oauth"),
                               "zewnetrzny": bool(st.get("zewnetrzny") or dost.get("zewnetrzny")),
                               "biezacy": bool(dost.get("biezacy"))})
            else:
                if st is not None and st.get("zewnetrzny"):
                    dost = {**dost, "zewnetrzny": True}
                dzialaja.append(dost)
        return dzialaja, niezal

    @staticmethod
    def _profil(k: Kontekst) -> Path | None:
        dom = getattr(k.sil, "home", None)
        return Path(dom) / "profiles" / k.agent if dom else None

    def _odcisk_logowan(self, k: Kontekst) -> tuple:
        """Sam `stat` plików, po których zmianie lista dostawców profilu jest inna (treści nikt tu nie czyta)."""
        profil = self._profil(k)
        return () if profil is None else tuple(_odcisk_pliku(p / n) for p in (profil, Path(k.sil.home))
                                               for n in ("config.yaml", "auth.json", ".env"))

    async def opcje(self, k: Kontekst) -> dict:
        """Lista do stopki i ekranu startu (`_zbuduj_opcje`). Dla Hermesa ostatnia pełna lista idzie od razu,
        a starsza niż OPCJE_SWIEZE_S odświeża się w tle (`odswiezana`: karta zapyta jeszcze raz). Gdy brama nie
        odpowiada, zostaje poprzednia lista. Bieżący wysiłek i tryb szybki są zawsze z teraz."""
        d = await self.licznik(k)
        if k.zaplecze == "omp":
            return await self._zbuduj_opcje(k, d)
        klucz = (k.agent, d["model"], d["dostawca"])
        odcisk = self._odcisk_logowan(k)
        jest = self._opcje.get(klucz)
        zmiana = jest is None or jest["odcisk"] != odcisk
        swieza = not zmiana and time.monotonic() - jest["at"] < OPCJE_SWIEZE_S
        if not swieza:
            t = self._opcje_trwa.get(klucz)
            if t is None:
                t = self._opcje_trwa[klucz] = asyncio.create_task(self._odswiez_opcje(k, d, klucz, odcisk))
                t.add_done_callback(lambda x: (self._opcje_trwa.pop(klucz, None), x.cancelled() or x.exception()))
            if jest is None and (dane := self._z_listy_agenta(k, d, odcisk)) is not None:
                jest, zmiana = {"dane": dane}, False
            if jest is None:
                dane = await asyncio.shield(t)
                nowe = self._opcje.get(klucz)        # odczyt zaczęty przed zmianą logowania: karta dopyta o nowszy
                # Katalog może przygotowywać ekran startu lub inna rozmowa na tym samym modelu.
                jest = {"dane": dane}
                swieza = nowe is None or nowe["odcisk"] == odcisk
            elif zmiana:
                await asyncio.wait({t}, timeout=OPCJE_ZMIANA_S)
                # W czasie oczekiwania inne rozmowy mogły wyprzeć tę listę z pamięci.
                nowe = self._opcje.get(klucz, jest)
                swieza = nowe is not jest and nowe["odcisk"] == odcisk
                jest = nowe
        teraz = {x: d[x] for x in ("wysilek", "fast", "fast_dostepny")}
        return {**jest["dane"], **teraz, "agent_nazwa": k.nazwa, **({} if swieza else {"odswiezana": True})}

    async def _odswiez_opcje(self, k: Kontekst, d: dict, klucz: tuple, odcisk: tuple) -> dict:
        dane = await self._zbuduj_opcje(k, d)
        if not dane["niepelne"]:
            self._opcje.pop(klucz, None)
            self._opcje[klucz] = {"dane": dane, "at": time.monotonic(), "odcisk": odcisk}
            while len(self._opcje) > OPCJE_ILE:
                del self._opcje[next(iter(self._opcje))]
        return dane

    def _z_listy_agenta(self, k: Kontekst, d: dict, odcisk: tuple) -> dict | None:
        """Pierwsze otwarcie rozmowy na innym modelu: ci sami dostawcy agenta z zaznaczonym jej modelem. None, gdy
        tego modelu na liście nie ma."""
        dane = next((w["dane"] for (agent, *_), w in reversed(self._opcje.items())
                     if agent == k.agent and w["odcisk"] == odcisk), None)
        slug = _bazowy_slug(d["dostawca"] or "")
        if dane is None:
            return None
        modele = [{**m, "biezacy": m["model"] == d["model"] and (not slug or _bazowy_slug(m["provider"]) == slug)}
                  for m in dane["modele"]]
        if not any(m["biezacy"] for m in modele):
            return None
        return {**dane, "model": d["model"], "dostawca": d["dostawca"], "modele": modele,
                "grupy": [{x: v for x, v in g.items() if x != "biezacy"} for g in dane["grupy"]],
                "poziomy": self._poziomy(k, d["model"])}

    def podgrzej(self, silnik: Callable[[], Any], agent: str = "jarvo") -> None:
        """Po starcie panelu (wątek): lista modeli koordynatora i po kolei katalogi omp jego sesji, zanim właściciel
        otworzy pierwszą rozmowę. Brama wstaje dłużej niż panel, więc jej lista jest ponawiana do PODGRZEJ_S."""
        koniec = time.monotonic() + 60
        while (sil := silnik()) is None or not sil.dziala():
            if time.monotonic() > koniec:
                return
            time.sleep(0.5)
        def koordynator() -> bool:
            try:
                o = asyncio.run_coroutine_threadsafe(self.opcje(Kontekst(sil, None, agent, agent)), sil.loop).result(60)
            except Exception:                        # noqa: BLE001 - brama jeszcze wstaje
                return False
            return not o["niepelne"]
        koniec = time.monotonic() + PODGRZEJ_S
        gotowa = koordynator()
        omp = getattr(sil.rejestr, "omp", None)
        for w in (omp.wpisy(sil.home).values() if omp is not None else ()):
            trwa = None if getattr(w, "blad", "") else self._migawka_omp(w, KATALOG_OMP_S)[1]
            if trwa is not None:
                do = time.monotonic() + 90
                while trwa.is_alive() and (pozostalo := do - time.monotonic()) > 0:
                    if gotowa or time.monotonic() >= koniec:
                        trwa.join(pozostalo)
                        break
                    trwa.join(min(PODGRZEJ_CO_S, pozostalo))
                    if not sil.dziala():
                        return
                    gotowa = koordynator()
        while not gotowa and sil.dziala() and time.monotonic() < koniec:
            time.sleep(PODGRZEJ_CO_S)
            gotowa = koordynator()

    async def _pierwszy_katalog_omp(self, w) -> tuple[dict[str, dict], threading.Thread | None]:
        kat, trwa = self._migawka_omp(w, KATALOG_OMP_WYBOR_S)
        if not kat and trwa is not None:
            await asyncio.to_thread(trwa.join, KATALOG_OMP_CZEKAJ_S)
            return self._migawka_omp(w, KATALOG_OMP_WYBOR_S)
        return kat, trwa

    async def _zbuduj_opcje(self, k: Kontekst, d: dict) -> dict:
        """Modele do wyboru (Hermes: tylko działający dostawcy bramy, omp: cały katalog omp), poziomy wysiłku, bieżący
        wysiłek i tryb szybki. Model niesie `grupa` (slug dostawcy), a `grupy` opisują dostawców jako subskrypcje,
        klucze API, lokalne albo zewnętrzne (ACP); niezalogowani dostawcy stoją w `grupy` z `zalogowany: False` bez
        klikalnych modeli. omp: `niepelne` = lista właśnie się odświeża, `wycofany` przy modelu rozmowy, którego
        dostawca już nie ma, `blad_konta` przy dostawcy, który odmówił."""
        modele: list[dict] = []
        nazwy: dict[str, str] = {}
        zewnetrzni: set[str] = set()
        niezalogowani: list[dict] = []
        niepelne = brak_modelu = False
        if k.zaplecze == "omp":
            w = k.wpis_omp
            odswieza = self.odswiezanie is not None and await asyncio.to_thread(self.odswiezanie.zlec)
            kat, trwa = await self._pierwszy_katalog_omp(w)
            niepelne = odswieza or trwa is not None
            brak_modelu = not niepelne and d["model"] not in kat and any(
                x.get("provider") == d["dostawca"] for x in kat.values())
            ukryte = await asyncio.to_thread(self.bez_klucza, w)
            for x in kat.values():
                id_ = x["model"].split("/", 1)[-1]
                if _DATOWANY.search(id_) and f"{x['provider']}/{_DATOWANY.sub('', id_)}" in kat:
                    continue                          # „claude-haiku-4-5-20251001” obok „claude-haiku-4-5”: dubel
                if x.get("provider") in ukryte and x["model"] != d["model"]:
                    continue                          # dostawca z kluczem innej sesji (models.yml jest wspólny)
                modele.append({"model": x["model"], "provider": "", "grupa": x.get("provider") or "",
                               "nazwa": x.get("nazwa") or x["model"], "okno": int(x.get("okno") or 0),
                               "myslenie": bool(x.get("myslenie")), "biezacy": x["model"] == d["model"]})
            if d["model"] and not any(x["biezacy"] for x in modele):
                m = self.model_omp(d["model"], w)
                modele.insert(0, {"model": d["model"], "provider": "", "grupa": d["model"].split("/", 1)[0],
                                  "nazwa": m.get("nazwa") or d["model"].split("/", 1)[-1], "okno": int(m.get("okno") or 0),
                                  "myslenie": bool(m.get("myslenie")), "biezacy": True})
        opisy: dict[str, tuple[str, str]] = {}
        aktywny_slug = _bazowy_slug(d.get("dostawca") or "")
        if k.zaplecze != "omp":
            opcje = await self._opcje_hermesa(k, dostawca=aktywny_slug)
            niepelne = opcje is None
            surowi = dostawcy_bramy(opcje or {})
            dostawcy, odrzuceni = await asyncio.to_thread(self._odfiltruj_dostawcow, k.agent, surowi)
            for dost in dostawcy[:DOSTAWCY_MAKS]:
                nazwy[dost["slug"]] = dost["nazwa"]
                if dost.get("zewnetrzny") or czy_zewnetrzny(dost["slug"]):
                    zewnetrzni.add(dost["slug"])
                wycinek = list(dost["modele"][:MODELE_W_OKNIE])
                if d["model"] and d["model"] in dost["modele"] and d["model"] not in wycinek:
                    wycinek.insert(0, d["model"])
                ten_dost = not aktywny_slug or _bazowy_slug(dost["slug"]) == aktywny_slug
                lok = _bazowy_slug(dost["slug"]) in LOKALNI_DOSTAWCY
                modele += [{"model": mm, "provider": dost["slug"], "grupa": dost["slug"],
                            "nazwa": nazwa_lokalna(mm) if lok else mm,
                            "okno": 0, "myslenie": False, "biezacy": mm == d["model"] and ten_dost}
                           for mm in wycinek]
            if self.lokalne is not None:
                modele += await asyncio.to_thread(self._modele_lokalne, modele, opisy)
            dzialajace_slugi = {_bazowy_slug(dost["slug"]) for dost in dostawcy}
            niezalogowani = list(odrzuceni)
            widz_niezal = {_bazowy_slug(x["slug"]) for x in niezalogowani}
            for n in niezalogowani_bramy(opcje or {}, dzialajace_slugi | widz_niezal):
                niezalogowani.append(n)
                widz_niezal.add(_bazowy_slug(n["slug"]))
            # 8.12: zapas dla bieżącego dostawcy TYLKO wtedy, gdy NIE jest wylogowany (np. brama chwilowo nie
            # odpowiada albo świeże logowanie przed restartem bramy). Wylogowany bieżący dostawca (brak tokenu
            # OAuth/klucza) NIE dostaje klikalnych modeli, stoi wyszarzony z „zaloguj się”.
            if d["model"] and not any(x["biezacy"] for x in modele):
                slug = str(d.get("dostawca") or "")
                sl = _bazowy_slug(slug)
                st_biez = ({"dziala": False} if sl in widz_niezal
                           else await asyncio.to_thread(self._sprawdz_dostawce, k.agent, slug) if slug else None)
                if st_biez is not None and not st_biez.get("dziala"):
                    if slug and sl not in widz_niezal:
                        niezalogowani.insert(0, {"slug": sl or slug, "nazwa": nazwa_dostawcy(slug),
                                                 "sposob": str(st_biez.get("sposob") or "oauth"),
                                                 "zewnetrzny": bool(st_biez.get("zewnetrzny") or czy_zewnetrzny(slug)),
                                                 "biezacy": True})
                        widz_niezal.add(sl)
                else:
                    jest_w_liscie = next((x for x in modele if x["model"] == d["model"]
                                          and (not sl or _bazowy_slug(x["provider"]) == sl)), None)
                    if jest_w_liscie is not None:
                        jest_w_liscie["biezacy"] = True
                    else:
                        if czy_zewnetrzny(slug):
                            zewnetrzni.add(slug)
                        znane = {x["model"] for x in modele if x["grupa"] == (slug or "?")
                                 or (sl and _bazowy_slug(x["provider"]) == sl)}
                        # model lokalny, którego serwer już nie ma (np. stary GGUF po instalacji MLX): tura pójdzie na
                        # model z serwera (przebiegi.py `_wyslij`), więc w oknie MODEL go nie ma
                        if not (sl in LOKALNI_DOSTAWCY and znane):
                            katalog_d = [m for m in katalog_dostawcy_hermesa(sl or slug) if m not in znane]
                            kand = list(dict.fromkeys([d["model"], *katalog_d]))[:MODELE_NA_DOSTAWCE]
                            lok_f = sl in LOKALNI_DOSTAWCY or not sl
                            dodane = [{"model": mm, "provider": sl or slug, "grupa": (sl or slug) or "?",
                                       "nazwa": nazwa_lokalna(mm) if lok_f else mm,
                                       "okno": int(d.get("okno") or 0) if mm == d["model"] else 0,
                                       "myslenie": False, "biezacy": mm == d["model"]}
                                      for mm in kand if mm not in znane]
                            modele = dodane + modele
        grupy = []
        grupy_widz: set[str] = set()
        for slug in dict.fromkeys(x["grupa"] for x in modele):
            sl_g = _bazowy_slug(slug)
            nazwa, rodzaj = opisy.get(slug) or DOSTAWCY_OPIS.get(sl_g, (nazwy.get(slug) or slug, ""))
            if not rodzaj:
                rodzaj = ("lokalny" if sl_g in LOKALNI_DOSTAWCY or sl_g.startswith(f"{LOKALNY}@")
                          else "zewnetrzny" if slug in zewnetrzni or czy_zewnetrzny(slug)
                          else "wlasny" if slug.lower().partition(":")[0] == "custom"
                          else "klucz" if sl_g.endswith("-api") else "subskrypcja")
            wpis: dict[str, Any] = {"slug": slug, "nazwa": nazwa, "rodzaj": rodzaj}
            if slug in zewnetrzni or czy_zewnetrzny(slug):
                wpis["zewnetrzny"] = True
            grupy.append(wpis)
            grupy_widz.add(sl_g)
        for n in niezalogowani:
            slug = n["slug"]
            sl_n = _bazowy_slug(slug)
            if sl_n in grupy_widz:
                continue
            nazwa, rodzaj = DOSTAWCY_OPIS.get(sl_n, (n.get("nazwa") or slug, ""))
            if not rodzaj:
                rodzaj = ("lokalny" if sl_n in LOKALNI_DOSTAWCY else "zewnetrzny" if n.get("zewnetrzny")
                          else "wlasny" if slug.lower().partition(":")[0] == "custom"
                          else "klucz" if n.get("sposob") == "klucz" else "subskrypcja")
            wpis = {"slug": slug, "nazwa": nazwa, "rodzaj": rodzaj, "zalogowany": False,
                    "powod": "serwer" if n.get("sposob") == "lokalny" else "zaloguj"}
            if n.get("zewnetrzny") or czy_zewnetrzny(slug):
                wpis["zewnetrzny"] = True
            # okno MODEL pokazuje niezalogowanego tylko, gdy rozmowa na nim stoi (nie domyślny is_current z configu)
            if (sl_n == aktywny_slug) if aktywny_slug else bool(n.get("biezacy")):
                wpis["biezacy"] = True
            grupy.append(wpis)
            grupy_widz.add(sl_n)
        if k.zaplecze == "omp" and self.odswiezanie is not None:
            self.odswiezanie.oznacz(modele, grupy, brak_modelu)
        sesja = {"klucz": k.wpis_omp.klucz, "nazwa": k.nazwa, "zmienne": sorted(k.wpis_omp.sekrety or {})} \
            if k.zaplecze == "omp" and k.wpis_omp is not None and not getattr(k.wpis_omp, "blad", "") else None
        return {"zaplecze": k.zaplecze, "model": d["model"], "dostawca": d["dostawca"], "modele": modele, "grupy": grupy,
                "wysilek": d["wysilek"],
                "poziomy": self._poziomy(k, d["model"]), "fast": d["fast"], "fast_dostepny": d["fast_dostepny"],
                "sesja": sesja, "niepelne": niepelne, "agent": k.agent, "agent_nazwa": k.nazwa,
                "agent_floty": k.zaplecze == "hermes"}

    async def _opcje_hermesa(self, k: Kontekst, *, odswiez: bool = False, dostawca: str = "") -> dict | None:
        """`/api/model/options` profilu z bramy; gdy brama nie odpowiada albo jej odpowiedź nie zawiera bieżącego
        dostawcy (np. tuż po zalogowaniu ChatGPT albo po podpięciu lokalnego modelu bez restartu bramy), pyta
        Hermesa w procesie panelu (`opcje_modeli_hermesa`, świeży odczyt config.yaml i auth.json z dysku)."""
        z_bramy: dict | None = None
        try:
            z_bramy = await k.sil.brama.opcje_modeli(k.agent, odswiez=odswiez)
        except self.m.brama.BladBramy:
            z_bramy = None
        if not odswiez:
            self._odswiez_katalogi_w_tle(k)
        wiersze_b = dostawcy_bramy(z_bramy or {}) if z_bramy is not None else []
        ma_dost = bool(wiersze_b) and (not dostawca or any(d["slug"].lower() == dostawca.lower() for d in wiersze_b))
        if z_bramy is not None and ma_dost:
            return z_bramy
        try:
            z_dysku = await asyncio.to_thread(self.opcje_profilu, k.agent)
        except Exception:
            z_dysku = None
        if z_dysku is not None:
            wiersze_d = dostawcy_bramy(z_dysku)
            if wiersze_d and (not wiersze_b or (dostawca and any(d["slug"].lower() == dostawca.lower() for d in wiersze_d))):
                return z_dysku
        return z_bramy if z_bramy is not None else z_dysku

    def _modele_lokalne(self, modele: list[dict], opisy: dict[str, tuple[str, str]]) -> list[dict]:
        """Sekcja „Na tym komputerze” (lokalne.py): serwery wykryte na standardowych portach 127.0.0.1. Serwer już
        podpięty jako Local AI (ten sam adres, modele w wierszu Hermesa `local-ai`) nadaje nazwę tamtej sekcji;
        niepodpięty dostaje własną z adresem `podlacz` (panel podpina go przed `/model`, POST /app/lokalne)."""
        try:
            serwery = self.lokalne.serwery()
            ust = self.lokalne.ustawienie()
        except Exception:
            return []
        podpiety = str(ust.get("adres") or "").rstrip("/") if ust.get("wlaczony") else ""
        ma_wiersz = any(x["grupa"] == LOKALNY for x in modele)
        out: list[dict] = []
        sprawdz_podl = getattr(self.lokalne, "sprawdz_podlaczony", None)
        if podpiety and ma_wiersz and callable(sprawdz_podl):
            # 12.12: Kernel dodał model do serwera, a lista Hermesa (pamięć podręczna do 1 h) go nie miała, więc
            # właściciel nie mógł go wybrać; podpięty serwer pytamy wprost (1,5 s) i dokładamy brakujące modele
            znane = {x["model"] for x in modele if x["grupa"] == LOKALNY}
            z_serwera = sprawdz_podl()
            # 19.12 Kernel: Hermes zna okno tylko modelu załadowanego; llama-swap podaje je dla wszystkich
            for x in modele:
                if x["grupa"] == LOKALNY and not x.get("okno"):
                    x["okno"] = int((z_serwera.get(x["model"]) or {}).get("context_length") or 0)
            out += [{"model": mm, "provider": LOKALNY, "grupa": LOKALNY, "nazwa": nazwa_lokalna(mm),
                     "okno": int((meta or {}).get("context_length") or 0), "myslenie": False, "biezacy": False}
                    for mm, meta in z_serwera.items() if mm not in znane]
        for s in serwery:
            nazwa = (f"Na tym komputerze · {s['nazwa']}", "lokalny")
            if ma_wiersz and s["adres"].rstrip("/") == podpiety:
                opisy[LOKALNY] = nazwa
                continue
            grupa = f"{LOKALNY}@{s['port']}"
            opisy[grupa] = nazwa
            out += [{"model": mm, "provider": LOKALNY, "grupa": grupa, "nazwa": nazwa_lokalna(mm),
                     "okno": int((s.get("okna") or {}).get(mm) or 0), "myslenie": False, "biezacy": False,
                     "podlacz": s["adres"]} for mm in s["modele"][:MODELE_NA_DOSTAWCE]]
        return out

    # ------------------------------------------------------------------- /help
    async def _silnik(self, k: Kontekst, args: str) -> Wynik:
        """Silnik następnych tur skrzynki (omp_sesje.ustaw_silnik): po stronie panelu, bez procesu omp."""
        omp, w = self.m.omp_sesje, k.wpis_omp
        if w is None or getattr(w, "blad", ""):
            return blad("Sesja omp tej rozmowy jest niedostępna.", "This conversation's omp session is unavailable.")
        znane = ", ".join(_kod(s) for s in omp.SILNIKI)
        a = args.strip().lower()
        if not a:
            s = await asyncio.to_thread(omp.silnik_skrzynki, w)
            return Wynik().linia(f"Następna tura pójdzie na silniku **{s['silnik']}**. Dostępne: {znane}.",
                                 f"The next turn will run on the **{s['silnik']}** engine. Available: {znane}.")
        try:
            await asyncio.to_thread(omp.ustaw_silnik, w, a)
        except ValueError:
            return blad(f"Nie ma silnika {_kod(a)}. Dostępne: {znane}.", f"No engine {_kod(a)}. Available: {znane}.")
        return Wynik().linia(f"Silnik: **{a}**, działa od następnej tury skrzynki.",
                             f"Engine: **{a}**, applies from the mailbox's next turn.")

    async def _help(self, k: Kontekst, args: str) -> Wynik:
        w = Wynik()
        zap = "omp" if k.zaplecze == "omp" else "Hermes"
        w.linia(f"**Komendy w tej rozmowie** ({k.nazwa} · {zap})", f"**Commands in this conversation** ({k.nazwa} · {zap})")
        for c in katalog(k.zaplecze, [], await self._komendy_omp(k)):
            nazwa = " ".join(x for x in (f"/{c['nazwa']}", c["argumenty"]) if x)
            if c["dziala"]:
                w.linia(f"- {_kod(nazwa)}: {c['opis']}", f"- {_kod(nazwa)}: {c['opis_en']}")
            else:
                w.linia(f"- ~~/{c['nazwa']}~~: {c['powod']}", f"- ~~/{c['nazwa']}~~: {c['powod_en']}")
        if k.zaplecze == "hermes":
            w.linia("", "")
            w.linia("Pozostałe komendy Hermesa działają w terminalu (`hermes`); panel pokaże je w menu jako "
                    "niedostępne. Tekst od „//” idzie do agenta jak zwykła wiadomość.",
                    "Other Hermes commands work in the terminal (`hermes`); the panel menu shows them as "
                    "unavailable. Text starting with “//” goes to the agent as a normal message.")
        return w

    # ------------------------------------------------------------------- /model
    async def _model(self, k: Kontekst, args: str) -> Wynik:
        a = argumenty_modelu(args)
        if a.bledy:
            return blad(f"Tej opcji panel nie obsługuje: {_kod(' '.join(a.bledy))}. Składnia: "
                        f"{_kod('/model [model] [--provider nazwa] [--global]')}.",
                        f"The panel does not support this option: {_kod(' '.join(a.bledy))}. Syntax: "
                        f"{_kod('/model [model] [--provider name] [--global]')}.")
        if k.zaplecze == "omp":
            return await self._model_omp(k, a)
        opcje = await self._opcje_hermesa(k, odswiez=a.odswiez, dostawca=a.dostawca)
        surowi = dostawcy_bramy(opcje or {}) if opcje is not None else []
        dostawcy, odrzuceni = await asyncio.to_thread(self._odfiltruj_dostawcow, k.agent, surowi)
        niezal_mapa = {x["slug"].lower(): x for x in odrzuceni}
        for n in niezalogowani_bramy(opcje or {}, {x["slug"].lower() for x in dostawcy} | set(niezal_mapa)):
            niezal_mapa[n["slug"].lower()] = n
        if a.dostawca:
            sl_a = a.dostawca.strip().lower()
            st_a = niezal_mapa.get(sl_a)
            if st_a is None and not any(x["slug"].lower() == sl_a for x in dostawcy):
                sp = await asyncio.to_thread(self._sprawdz_dostawce, k.agent, a.dostawca)
                if sp is not None and not sp.get("dziala"):
                    st_a = {"slug": a.dostawca, "sposob": str(sp.get("sposob") or "oauth")}
            if st_a is not None:
                return blad(*komunikat_braku_logowania(st_a["slug"], st_a.get("sposob") or "oauth"))
        # gdy właśnie podpięto lokalny serwer, a brama nie wstała jeszcze na nowo, `/model <id> --provider local-ai`
        # zna modele z wykrytych serwerów lokalne.py
        if self.lokalne is not None and not any(d["slug"] == LOKALNY for d in dostawcy):
            try:
                serwery = await asyncio.to_thread(self.lokalne.serwery)
            except Exception:
                serwery = []
            lok_modele = list(dict.fromkeys(m for s in serwery for m in s.get("modele") or []))
            if lok_modele:
                dostawcy.append({"slug": LOKALNY, "nazwa": "Local AI", "modele": lok_modele,
                                 "razem": len(lok_modele), "biezacy": False})
        # zapas dla bieżącego dostawcy (np. openai-codex po logowaniu przed restartem bramy)
        if opcje is None and not dostawcy:
            d_licz = await self.licznik(k)
            slug_ak = str(a.dostawca or d_licz.get("dostawca") or "").strip()
            kat = katalog_dostawcy_hermesa(slug_ak)
            if d_licz.get("model") and d_licz["model"] not in kat and slug_ak == str(d_licz.get("dostawca") or ""):
                kat = [d_licz["model"], *kat]
            if slug_ak and kat:
                nazwa_d = (DOSTAWCY_OPIS.get(slug_ak.lower()) or (slug_ak, ""))[0]
                dostawcy = [{"slug": slug_ak, "nazwa": nazwa_d, "modele": kat, "razem": len(kat), "biezacy": True}]
                opcje = {"model": d_licz.get("model") or "", "provider": slug_ak, "providers": []}
        if opcje is None:
            return blad("Brama Hermesa nie podała listy modeli, a Hermes w panelu też jej nie zna. Spróbuj za chwilę.",
                        "The Hermes gateway did not return the model list and the panel's Hermes has none either. "
                        "Try again shortly.")
        domyslny = {"model": str(opcje.get("model") or ""), "provider": str(opcje.get("provider") or "")}
        wid = k.watek["id"] if k.watek else None
        wybrany = k.sil.db.model_czlonka(wid, k.agent) if wid else None
        nazwy = {d["slug"]: d["nazwa"] for d in dostawcy}
        opis = lambda x: f"**{x['model'] or '?'}** ({nazwy.get(x['provider'], x['provider'] or '?')})"  # noqa: E731
        if not a.cel:
            w = Wynik()
            if wybrany:
                w.linia(f"Model tej rozmowy: {opis(wybrany)}, wybrany w panelu. Domyślny agenta: {opis(domyslny)}.",
                        f"Model of this conversation: {opis(wybrany)}, picked in the panel. Agent default: "
                        f"{opis(domyslny)}.")
            else:
                w.linia(f"Model: {opis(domyslny)}, domyślny agenta {k.nazwa}.",
                        f"Model: {opis(domyslny)}, {k.nazwa}'s default.")
            w.linia("", "")
            biezacy = wybrany or domyslny
            for d in dostawcy[:DOSTAWCY_MAKS]:
                modele = d["modele"][:MODELE_NA_DOSTAWCE]
                reszta = max(0, d["razem"] - len(modele))
                w.linia(f"**{d['nazwa']}** {_kod('--provider ' + d['slug'])}"
                        + (f", jeszcze {reszta}" if reszta else ""),
                        f"**{d['nazwa']}** {_kod('--provider ' + d['slug'])}" + (f", {reszta} more" if reszta else ""))
                for mm in modele:
                    w.wybor.append({"model": mm, "provider": d["slug"], "nazwa": d["nazwa"],
                                    "biezacy": mm == biezacy["model"] and d["slug"] == biezacy["provider"]})
            if not dostawcy:
                w.linia("Brama nie zna żadnego zalogowanego dostawcy: Ustawienia › Model.",
                        "The gateway knows no signed-in provider: Settings › Model.")
            w.linia("", "")
            w.linia(f"{_kod('/model <nazwa>')} zmienia model tej rozmowy, {_kod('--provider <dostawca>')} wybiera "
                    f"dostawcę, {_kod('--global')} zapisuje na stałe dla agenta.",
                    f"{_kod('/model <name>')} switches this conversation's model, {_kod('--provider <provider>')} picks "
                    f"the provider, {_kod('--global')} saves it permanently for the agent.")
            return w
        cel, kandydaci = znajdz_model(dostawcy, a.cel, a.dostawca)
        if cel is None:
            if kandydaci:
                w = blad(f"„{a.cel}” pasuje do kilku modeli, wybierz jeden:", f"“{a.cel}” matches several models, pick one:")
                w.wybor = kandydaci
                return w
            return blad(f"Nie znalazłem modelu „{a.cel}”{' u ' + a.dostawca if a.dostawca else ''} u dostawców agenta "
                        f"{k.nazwa}. Lista: {_kod('/model')}.",
                        f"No model “{a.cel}”{' at ' + a.dostawca if a.dostawca else ''} among {k.nazwa}'s providers. "
                        f"List: {_kod('/model')}.")
        if a.globalnie:
            try:
                await asyncio.to_thread(self.zapis_globalny, Path(k.sil.home) / "profiles" / k.agent, cel["provider"],
                                        cel["model"])
            except Exception as exc:  # walidacja Hermesa (nieznany model, brak klucza) albo zapis config.yaml
                return blad(f"Nie zapisałem modelu na stałe: {str(exc)[:200] or type(exc).__name__}.",
                            f"Could not save the model permanently: {str(exc)[:200] or type(exc).__name__}.")
            if wid:
                k.sil.db.ustaw_model_czlonka(wid, k.agent, None)
            return Wynik().linia(f"Domyślny model agenta {k.nazwa}: {opis(cel)}. Działa od następnej wiadomości "
                                 "we wszystkich rozmowach z nim.",
                                 f"{k.nazwa}'s default model: {opis(cel)}. Applies from the next message in all "
                                 "conversations with the agent.")
        if not wid:
            return blad("Model rozmowy zmienia się w rozmowie: napisz pierwszą wiadomość albo dodaj "
                        f"{_kod('--global')}, żeby zmienić domyślny model agenta.",
                        "A conversation's model is switched inside the conversation: send the first message or add "
                        f"{_kod('--global')} to change the agent's default model.")
        domyslny_wybor = cel["model"] == domyslny["model"] and cel["provider"] == domyslny["provider"]
        k.sil.db.ustaw_model_czlonka(wid, k.agent, None if domyslny_wybor else cel)
        na_stale = _kod("/model {} --provider {} --global".format(cel["model"], cel["provider"]))
        return Wynik().linia(
            f"Model tej rozmowy: {opis(cel)}{' (domyślny agenta)' if domyslny_wybor else ''}. Działa od następnej "
            f"wiadomości. Na stałe: {na_stale}.",
            f"Model of this conversation: {opis(cel)}{' (agent default)' if domyslny_wybor else ''}. Applies from the "
            f"next message. Permanently: {na_stale}.")

    async def _modele_do_wyboru(self, w, pasuje: Callable[[list[dict]], Any]) -> list[dict]:
        """Lista dla `/model`: z pamięci (klik w oknie wyboru działa od razu), a gdy `pasuje` nic w niej nie znajdzie,
        prosto z omp i na końcu po odświeżeniu serwerów z `discovery`."""
        modele = list(self.katalog_omp(w).values())
        if modele and pasuje(modele):
            return modele
        env = await asyncio.to_thread(self._env_sesji, w)
        lista = functools.partial(self.lista_omp, env) if env else self.lista_omp
        modele = await asyncio.to_thread(lista)
        if not pasuje(modele) and await asyncio.to_thread(dostawcy_odkrywani_omp):
            await asyncio.to_thread(odswiez_dostawcow_omp, self.m.omp_sesje.program_omp(), env)
            modele = await asyncio.to_thread(lista)
        return modele

    async def _model_omp(self, k: Kontekst, a: ArgModelu) -> Wynik:
        omp, w = self.m.omp_sesje, k.wpis_omp
        if w is None or w.blad:
            return blad("Sesja omp tej rozmowy jest niedostępna.", "This conversation's omp session is unavailable.")
        if a.globalnie:
            return blad("Model na stałe dla sesji omp ustawia się w `omp_arg` jej wpisu w sesje.json.",
                        "An omp session's permanent model is set in `omp_arg` of its sesje.json entry.")
        wybrany = await asyncio.to_thread(omp.model_skrzynki, w)
        sesja = await asyncio.to_thread(omp.podsumowanie_sesji, w)
        ostatni = f"{sesja['dostawca']}/{sesja['model']}" if sesja["model"] else ""
        biezacy = wybrany or _model_z_argumentow(w.omp_arg) or ostatni
        c, u_kogo = a.cel.lower(), a.dostawca.lower()

        def pasujace_do(lista: list[dict]) -> list[dict]:
            lista = [x for x in lista if not u_kogo or x["provider"].lower() == u_kogo]
            return ([x for x in lista if c in (x["model"].lower(), x["model"].split("/", 1)[-1].lower())]
                    or [x for x in lista if c in x["model"].lower() or c in x["nazwa"].lower()])
        try:
            modele = await self._modele_do_wyboru(w, pasujace_do)
        except Exception as exc:
            return blad(f"omp nie podał listy modeli ({str(exc)[:120] or type(exc).__name__}).",
                        f"omp did not return the model list ({str(exc)[:120] or type(exc).__name__}).")
        if not a.cel:
            modele = pasujace_do(modele)             # bez nazwy: wszystkie modele dostawcy z `--provider`
            r = Wynik()
            r.linia(f"Model sesji omp: **{biezacy or 'domyślny omp'}**"
                    + (", wybrany w panelu." if wybrany else ".")
                    + (f" Ostatnia odpowiedź: {_kod(ostatni)}." if ostatni and ostatni != biezacy else ""),
                    f"omp session model: **{biezacy or 'omp default'}**" + (", picked in the panel." if wybrany else ".")
                    + (f" Last reply: {_kod(ostatni)}." if ostatni and ostatni != biezacy else ""))
            grupy: dict[str, list[dict]] = {}
            for x in modele:
                grupy.setdefault(x["provider"], []).append(x)
            for dost, lista in list(grupy.items())[:DOSTAWCY_MAKS]:
                reszta = max(0, len(lista) - MODELE_NA_DOSTAWCE)
                r.linia(f"**{dost}**" + (f", jeszcze {reszta}" if reszta else ""), f"**{dost}**" + (f", {reszta} more" if reszta else ""))
                r.wybor += [{"model": x["model"], "provider": "", "nazwa": x["nazwa"], "biezacy": x["model"] == biezacy}
                            for x in lista[:MODELE_NA_DOSTAWCE]]
            r.linia("", "")
            r.linia(f"{_kod('/model <wzorzec>')} zmienia model kolejnych tur tej sesji ({_kod('dostawca/model')} albo "
                    "fragment nazwy).",
                    f"{_kod('/model <pattern>')} switches the model of the session's next turns ({_kod('provider/model')} "
                    "or part of the name).")
            return r
        pasujace = pasujace_do(modele)
        if len(pasujace) != 1:
            if pasujace:
                r = blad(f"„{a.cel}” pasuje do kilku modeli, wybierz jeden:", f"“{a.cel}” matches several models, pick one:")
                r.wybor = [{"model": x["model"], "provider": "", "nazwa": x["nazwa"]} for x in pasujace[:KANDYDACI_MAKS]]
                return r
            return blad(f"omp nie zna modelu „{a.cel}”. Lista: {_kod('/model')}.",
                        f"omp does not know the model “{a.cel}”. List: {_kod('/model')}.")
        cel = pasujace[0]["model"]
        await asyncio.to_thread(self._ustaw_model_omp, w, None if cel == _model_z_argumentow(w.omp_arg) else cel)
        return Wynik().linia(f"Model sesji omp: **{cel}**. Działa od następnej tury skrzynki (terminal zostaje przy "
                             "swoim).",
                             f"omp session model: **{cel}**. Applies from the mailbox's next turn (the terminal keeps "
                             "its own).")

    # ------------------------------------------------------------------- /stop
    def _aktywne(self, k: Kontekst, *, agent: str | None = None) -> list[dict]:
        if not k.watek:
            return []
        return [p for p in k.sil.db.przebiegi_watku(k.watek["id"], aktywne=True)
                if p["stan"] in DO_ZATRZYMANIA and (agent is None or p["agent"] == agent)]

    async def _zatrzymaj(self, k: Kontekst, lista: list[dict]) -> int:
        n = 0
        for p in lista:
            try:
                await k.sil.rejestr.stop(p["id"])
                n += 1
            except self.m.przebiegi.Blad:
                pass                                   # skończyła się w międzyczasie
        return n

    async def _stop(self, k: Kontekst, args: str) -> Wynik:
        if not k.watek:
            return blad("Tu nic nie pracuje: zatrzymać można pracę w otwartej rozmowie.",
                        "Nothing runs here: work can be stopped in an open conversation.")
        n = await self._zatrzymaj(k, self._aktywne(k))
        if not n:
            return Wynik().linia("Nic teraz nie pracuje w tej rozmowie.", "Nothing is running in this conversation.")
        return Wynik().linia(f"Zatrzymuję pracę ({n}). Wiadomości w kolejce czekają na „Wyślij teraz”.",
                             f"Stopping work ({n}). Queued messages wait for “Send now”.")

    # ------------------------------------------------------------------- /new
    async def _new(self, k: Kontekst, args: str) -> Wynik:
        if not k.watek:
            return blad("Nowa rozmowa zaczyna się od pierwszej wiadomości: tu sesji jeszcze nie ma.",
                        "A new conversation starts with the first message: there is no session here yet.")
        n = await self._zatrzymaj(k, [p for p in self._aktywne(k, agent=k.agent) if (p.get("rola") or "rozmowa") == "rozmowa"])
        try:
            sid = await k.sil.rejestr.nowa_sesja(k.watek["id"], k.agent)
        except self.m.brama.BladBramy as e:
            return blad(f"Brama Hermesa nie założyła nowej sesji ({e.kod}). Spróbuj za chwilę.",
                        f"The Hermes gateway did not create a new session ({e.kod}). Try again shortly.")
        if sid is None:
            return Wynik().linia(f"{k.nazwa} nie ma jeszcze sesji w tej rozmowie, następna wiadomość i tak zacznie "
                                 "czystą.", f"{k.nazwa} has no session in this conversation yet, the next message starts "
                                 "a clean one anyway.")
        return Wynik().linia(
            ("Zatrzymałem trwającą pracę. " if n else "") + f"Nowa sesja: {k.nazwa} zaczyna od następnej wiadomości bez "
            "wcześniejszej historii (oś rozmowy zostaje).",
            ("Stopped the running work. " if n else "") + f"New session: {k.nazwa} starts from the next message without "
            "the earlier history (the timeline stays).")

    # ------------------------------------------------------------------- /usage, /status
    def _uzycie_hermes(self, k: Kontekst) -> dict:
        czl = k.sil.db.czlonek(k.watek["id"], k.agent) or {}
        tip = czl.get("sesja_tip") or czl.get("sesja_id")
        suma = {"tury": 0, "wejscie": 0, "wyjscie": 0, "razem": 0, "cache_odczyt": 0, "cache_zapis": 0}
        sesja = dict(suma)
        for p in k.sil.db.uzycie_watku(k.watek["id"], k.agent):
            u = p["uzycie"]
            if not isinstance(u, dict) or not u:
                continue
            for cel in ((suma, sesja) if tip and p.get("sesja_id") == tip else (suma,)):
                cel["tury"] += 1
                cel["wejscie"] += int(u.get("input_tokens") or 0)
                cel["wyjscie"] += int(u.get("output_tokens") or 0)
                cel["razem"] += int(u.get("total_tokens") or 0) or int(u.get("input_tokens") or 0) + int(u.get("output_tokens") or 0)
                cel["cache_odczyt"] += int(u.get("cache_read_tokens") or 0)
                cel["cache_zapis"] += int(u.get("cache_write_tokens") or 0)
        return {"rozmowa": suma, "sesja": sesja, "tip": tip}

    async def _usage(self, k: Kontekst, args: str) -> Wynik:
        if not k.watek:
            return blad("Zużycie liczę dla rozmowy: otwórz rozmowę.", "Usage is counted per conversation: open one.")
        if k.zaplecze == "omp":
            s = await asyncio.to_thread(self.m.omp_sesje.podsumowanie_sesji, k.wpis_omp)
            return Wynik().linia(
                f"**Sesja omp {k.nazwa}**: {s['odpowiedzi']} odpowiedzi · wejście {_liczba(s['wejscie'])} · wyjście "
                f"{_liczba(s['wyjscie'])} · cache {_liczba(s['cache_odczyt'])} odczyt / {_liczba(s['cache_zapis'])} zapis"
                f" · koszt ${s['koszt']:.2f}. Kontekst ostatniej odpowiedzi: {_liczba(s['kontekst'])} tokenów.",
                f"**omp session {k.nazwa}**: {s['odpowiedzi']} replies · input {_liczba(s['wejscie'])} · output "
                f"{_liczba(s['wyjscie'])} · cache {_liczba(s['cache_odczyt'])} read / {_liczba(s['cache_zapis'])} write"
                f" · cost ${s['koszt']:.2f}. Context of the last reply: {_liczba(s['kontekst'])} tokens.")
        u = await asyncio.to_thread(self._uzycie_hermes, k)
        r, s = u["rozmowa"], u["sesja"]
        w = Wynik().linia(
            f"**{k.nazwa} w tej rozmowie**: {r['tury']} tur · wejście {_liczba(r['wejscie'])} · wyjście "
            f"{_liczba(r['wyjscie'])} · razem {_liczba(r['razem'])} tokenów.",
            f"**{k.nazwa} in this conversation**: {r['tury']} turns · input {_liczba(r['wejscie'])} · output "
            f"{_liczba(r['wyjscie'])} · total {_liczba(r['razem'])} tokens.")
        if s["tury"] != r["tury"]:
            w.linia(f"Bieżąca sesja: {s['tury']} tur · razem {_liczba(s['razem'])} tokenów.",
                    f"Current session: {s['tury']} turns · total {_liczba(s['razem'])} tokens.")
        w.linia("Limity konta dostawcy pokazuje `/usage` w terminalu (`hermes`).",
                "Provider account limits: `/usage` in the terminal (`hermes`).")
        return w

    async def _status(self, k: Kontekst, args: str) -> Wynik:
        zap = "omp" if k.zaplecze == "omp" else "Hermes"
        w = Wynik().linia(f"**{k.nazwa}** · {zap}", f"**{k.nazwa}** · {zap}")
        if k.zaplecze == "omp":
            s = await asyncio.to_thread(self.m.omp_sesje.podsumowanie_sesji, k.wpis_omp)
            wybrany = await asyncio.to_thread(self.m.omp_sesje.model_skrzynki, k.wpis_omp)
            model = wybrany or _model_z_argumentow(k.wpis_omp.omp_arg) or (f"{s['dostawca']}/{s['model']}" if s["model"] else "?")
            w.linia(f"- Sesja: {_kod(k.wpis_omp.sesja)}", f"- Session: {_kod(k.wpis_omp.sesja)}")
            w.linia(f"- Model: {_kod(model)}", f"- Model: {_kod(model)}")
            w.linia(f"- Odpowiedzi: {s['odpowiedzi']} · kontekst {_liczba(s['kontekst'])} tokenów",
                    f"- Replies: {s['odpowiedzi']} · context {_liczba(s['kontekst'])} tokens")
        else:
            wybrany = k.sil.db.model_czlonka(k.watek["id"], k.agent) if k.watek else None
            if wybrany:
                model = f"{wybrany['model']} ({wybrany['provider']}) · panel"
            else:
                o = await self._opcje_hermesa(k)
                model = f"{o.get('model') or '?'} ({o.get('provider') or '?'})" if o else ""
            if model:
                w.linia(f"- Model: {_kod(model)}", f"- Model: {_kod(model)}")
            else:
                w.linia("- Model: nie wiadomo, brama nie odpowiada", "- Model: unknown, the gateway is not responding")
            if k.watek:
                u = await asyncio.to_thread(self._uzycie_hermes, k)
                w.linia(f"- Sesja: {_kod(u['tip'] or 'brak')}", f"- Session: {_kod(u['tip'] or 'none')}")
                w.linia(f"- Tury w rozmowie: {u['rozmowa']['tury']} · razem {_liczba(u['rozmowa']['razem'])} tokenów",
                        f"- Turns in the conversation: {u['rozmowa']['tury']} · total {_liczba(u['rozmowa']['razem'])} tokens")
        if k.watek:
            n = len(self._aktywne(k))
            w.linia(f"- Praca w toku: {n}" if n else "- Nic teraz nie pracuje", f"- Work running: {n}" if n else "- Nothing running")
        return w


def zapisz_model_profilu(profil: Path, provider: str, model: str) -> None:
    """`/model … --global`: config.yaml profilu agenta przez funkcję dashboardu Hermesa (walidacja wyboru jak
    `PUT /api/profiles/{name}/model` i strona Modele)."""
    from hermes_cli.web_routers.profiles import _write_profile_model  # noqa: PLC0415

    if not (profil / "config.yaml").is_file() and not profil.is_dir():
        raise ValueError("nie ma takiego profilu")
    _write_profile_model(profil, provider, model)


# ----------------------------------------------------------------------------------------------- trasy

def dolacz(router, *, m, trasy, silnik: Callable[[], Any], agenci, hub, log: Callable[[str], None] | None = None,
           wykonawca: Wykonawca | None = None) -> list[str]:
    """`GET /komendy`, `POST /komendy` na routerze wtyczki (ochrona zapisu z `ochrona.Trasa`). `trasy`: moduł
    trasy_rozmow (BladTrasy, blad, czytaj_cialo, _Model, ODCZYT_ZRODLA, SILNIK)."""
    log = log or (lambda _m: None)
    ochrona = m.ochrona
    wyk = wykonawca or Wykonawca(m=m)
    sciezki: list[str] = []
    Blad = trasy.BladTrasy

    def trasa(metoda: str, sciezka: str, **kw):
        sciezki.append(f"{metoda} {sciezka}")
        return router.api_route(sciezka, methods=[metoda], **kw)

    def obsluga(fn):
        @functools.wraps(fn)
        async def owiniete(*a, **kw):
            try:
                return await fn(*a, **kw)
            except trasy.BladTrasy as e:
                return trasy.blad(e.status, e.kod, e.komunikat, e.komunikat_en, **e.dane)
            except m.przebiegi.Blad as e:
                return trasy.blad(e.status, e.kod, e.komunikat, e.komunikat_en, **e.dane)
            except m.silnik.SilnikNiedostepny:
                return trasy.blad(503, "silnik", *trasy.SILNIK)
        return owiniete

    def s():
        sil = silnik()
        if sil is None or not sil.dziala():
            raise Blad(503, "silnik", *trasy.SILNIK)
        return sil

    def kontekst(sil, wid: str | None, agent: str | None, args: str = "") -> tuple[Kontekst, str]:
        """Rozmowa → agent i zaplecze (rozmówca omp: wpis skrzynki; rozmówca Hermesa: jego profil; zwykła rozmowa:
        wybrany adresat, `@uchwyt` na początku argumentów albo koordynator). Zwraca też argumenty bez `@uchwytu`."""
        nazwy = agenci.nazwy_wyswietlane()
        w = None
        if wid:
            if not ochrona.WATEK_RE.fullmatch(wid):
                raise Blad(404, "brak", "Nie ma takiej rozmowy.", "No such conversation.")
            w = sil.db.watek(wid)
            if w is None:
                raise Blad(404, "brak", "Nie ma takiej rozmowy.", "No such conversation.")
        r = sil.db.rozmowca(w["rozmowca"]) if w and w.get("rozmowca") else None
        if r and r["zaplecze"] == "omp":
            wpis = sil.rejestr.omp.wpisy(sil.home).get(r["cel"]) if sil.rejestr.omp is not None else None
            return Kontekst(sil, w, r["klucz"], r.get("nazwa") or r["klucz"], "omp", wpis), args
        if r:
            cel = r["cel"]
        else:
            cel = (agent if agent and agenci.agent(agent) else None) or (w or {}).get("koordynator") or "jarvo"
            slowa = args.split(None, 1)
            if slowa and slowa[0].startswith("@"):
                mapa = m.wzmianki.mapa_aliasow(agenci.lista())
                znany = mapa.get(m.wzmianki.zloz(slowa[0][1:]))
                if znany is None:
                    raise Blad(422, "nieznany_agent", "Nie ma takiego agenta.", "No such agent.")
                cel, args = znany, (slowa[1] if len(slowa) > 1 else "")
        if agenci.agent(cel) is None:
            raise Blad(409, "nieznany_agent", "Agent tej rozmowy nie jest już dostępny.",
                       "This conversation's agent is no longer available.")
        return Kontekst(sil, w, cel, nazwy.get(cel, cel), "hermes"), args

    class KomendaBody(trasy._Model):
        tekst: str = Field(..., min_length=2, max_length=TEKST_MAKS)
        klucz: str = Field(..., pattern=trasy.KLUCZ_WZOR)
        watek: str | None = None
        agent: str | None = Field(None, max_length=64)
        # wybór w stopce (model, wysiłek, tryb szybki): bez wpisu w rozmowie, stan pokazuje sama stopka (23.11 właściciel:
        # „to usuwamy z interfejsu, że się pokazuje zmiana effortu”); odmowa wraca w odpowiedzi trasy
        cicho: bool = False

    w_locie: dict[tuple, asyncio.Future] = {}          # (wątek, klucz) → wykonanie komendy w toku
    gotowe: dict[tuple, dict] = {}                     # (wątek, klucz) → odpowiedź, także komend bez wpisu w rozmowie
    sprawdzone: set[str] = set()                       # rozmowy, w których ten proces szukał komend sprzed restartu

    def powtorka(jest: Mapping) -> dict:
        d = jest["dane"]
        return {"wynik": {**{x: d.get(x) for x in ("ok", "wynik", "wynik_en", "wybor")}, "polecenie": d.get("polecenie"),
                          "agent": d.get("agent"), **({"trwa": True} if d.get("trwa") else {})}, "wpis": jest}

    def dopisz_wynik(k: Kontekst, wspolne: Mapping, wynik: Wynik) -> None:
        """Wynik komendy, która skończyła się po odpowiedzi trasy (kompresja omp): ten sam wpis rozmowy przechodzi
        z „trwa” w wynik, więc komenda to jedna pozycja (28.11: „trwa” i wynik stały jako dwie karty)."""
        wid, db = k.watek["id"], k.sil.db
        dane = {**wspolne, "agent": k.agent, **wynik.dane(), "koniec_at": time.time()}
        jest = db.wpis_po_kluczu(wid, k.klucz)
        w = db.zmien_dane_wpisu(jest["id"], dane) if jest else \
            db.dodaj_wpis(wid, rodzaj="system", tekst=str(wspolne["polecenie"]), dane=dane, klucz=k.klucz)
        hub.nadaj("watek.wpis", {"watek_id": wid, "wpis": w}, watek_id=wid)
        log(f"jarvo-hq: komenda /{wspolne['komenda']} {k.agent} ({k.zaplecze}) skończona → {'ok' if wynik.ok else 'odmowa'}")

    async def dokoncz_sprzed_restartu(k: Kontekst) -> None:
        """Wpisy, które po restarcie panelu zostały na „trwa” (na pętli silnika, raz na rozmowę i proces)."""
        if not k.watek or k.zaplecze != "omp" or k.wpis_omp is None or getattr(k.wpis_omp, "blad", ""):
            return
        wid = k.watek["id"]
        if wid in sprawdzone:
            return
        wpisy = await asyncio.to_thread(k.sil.db.trwajace_komendy, wid)
        if wid in sprawdzone:                  # równoległy odczyt skończył się wcześniej
            return
        for wpis in wpisy:
            d = wpis["dane"]
            wspolne = {x: d.get(x) for x in ("typ", "komenda", "polecenie")}
            k2 = dataclasses.replace(k, klucz=wpis["klucz"])
            k2.po_czasie = functools.partial(dopisz_wynik, k2, wspolne)
            wyk.dokoncz_po_starcie(k2, str(d.get("komenda") or ""))
        sprawdzone.add(wid)

    def tylko_panel(request: Request) -> None:
        skad = (request.headers.get("sec-fetch-site") or "").strip().lower()
        if skad and skad not in trasy.ODCZYT_ZRODLA:
            raise Blad(403, "csrf", "Odmowa odczytu: żądanie nie przyszło z panelu Jarvo.",
                       "Read refused: the request did not come from the Jarvo dashboard.")

    @trasa("GET", "/komendy")
    @obsluga
    async def lista_komend(request: Request, watek: str = "", agent: str = ""):
        tylko_panel(request)
        sil = s()
        k, _ = await asyncio.to_thread(kontekst, sil, watek or None, agent or None)
        lista = await asyncio.to_thread(katalog, k.zaplecze, None, await wyk._komendy_omp(k))
        return {"zaplecze": k.zaplecze, "agent": k.agent, "nazwa": k.nazwa, "komendy": lista}

    @trasa("GET", "/rozmowy/{wid}/licznik")
    @obsluga
    async def licznik(wid: str, request: Request):
        """Licznik pod kompozytorem: model, kontekst i % okna, tokeny, cache, koszt (panel pyta co 2 s w trakcie pracy
        otwartej rozmowy, rzadziej bez niej)."""
        tylko_panel(request)
        sil = s()
        k, _ = await asyncio.to_thread(kontekst, sil, wid, None)
        if k.zaplecze == "omp" and wid not in sprawdzone:
            await sil.wykonaj(dokoncz_sprzed_restartu(k))
        return {"licznik": await wyk.licznik(k)}

    @trasa("GET", "/rozmowy/{wid}/opcje")
    @obsluga
    async def opcje_rozmowy(wid: str, request: Request):
        """Stopka po kliknięciu: modele do wyboru, poziomy wysiłku, bieżący wysiłek i tryb szybki."""
        tylko_panel(request)
        sil = s()
        k, _ = await asyncio.to_thread(kontekst, sil, wid, None)
        # na pętli silnika: klient bramy (httpx) należy do niej; z pętli panelu po restarcie bramy padał na
        # „Event bound to a different event loop” (29.11: wybór modelu Jarva dawał 500)
        return {"opcje": await sil.wykonaj(wyk.opcje(k))}

    @trasa("GET", "/opcje")
    @obsluga
    async def opcje_startu(request: Request, agent: str = "", tylko: str = "", lokalny: str = ""):
        """Wybór modelu na ekranie startu, przed założeniem rozmowy (ta sama lista co stopka rozmowy, dla agenta, który
        poprowadzi rozmowę); wybór idzie z `POST /rozmowy` jako `model` (trasy_rozmow.model_startu). `tylko=model`:
        sam domyślny model na pigułkę, bez czekania na listę."""
        tylko_panel(request)
        sil = s()
        k, _ = await asyncio.to_thread(kontekst, sil, None, agent or None)
        if tylko == "tryb":
            if k.agent != "jarvo" or not lokalny or not wyk.lokalne:
                return {"tryb": None}
            return {"tryb": await asyncio.to_thread(wyk.lokalne.tryb_dla, lokalny, LOKALNY)}
        if tylko == "model":
            d = await sil.wykonaj(wyk.licznik(k))
            return {"opcje": {pole: d[pole] for pole in ("model", "dostawca", "wysilek", "poziomy")}}
        return {"opcje": await sil.wykonaj(wyk.opcje(k))}

    @trasa("POST", "/komendy")
    @obsluga
    async def komenda(request: Request):
        body = await trasy.czytaj_cialo(request, KomendaBody)
        p = parsuj(body.tekst)
        if p is None:
            raise Blad(422, "nie_komenda", "To nie jest komenda (komenda zaczyna się od „/”).",
                       "This is not a command (a command starts with “/”).")
        sil = s()
        if body.watek:
            jest = await asyncio.to_thread(sil.db.wpis_po_kluczu, body.watek, body.klucz) \
                if ochrona.WATEK_RE.fullmatch(body.watek) else None
            if jest is not None and not (jest.get("dane") or {}).get("trwa"):
                return powtorka(jest)
        nazwa, args = p
        k, args = await asyncio.to_thread(kontekst, sil, body.watek, body.agent, args)
        if k.watek and k.watek.get("usuniety_at"):
            raise Blad(409, "w_koszu", "Ta rozmowa jest w koszu: przywróć ją, żeby pisać dalej.",
                       "This conversation is in the trash: restore it to keep writing.")
        polecenie = " ".join(body.tekst.split())[:200]
        k.klucz = body.klucz
        wspolne = {"typ": "komenda", "komenda": getattr(_PANEL.get(nazwa), "nazwa", nazwa), "polecenie": polecenie}
        k.po_czasie = functools.partial(dopisz_wynik, k, wspolne) if k.watek else None

        async def _r():
            await dokoncz_sprzed_restartu(k)       # karta może wysłać polecenie przed pierwszym odczytem licznika
            if k.watek:                            # pierwsza komenda mogła się skończyć między sprawdzeniem wyżej a tym
                jest = await asyncio.to_thread(sil.db.wpis_po_kluczu, k.watek["id"], body.klucz)
                if jest is not None:
                    return powtorka(jest)
            try:
                wynik = await wyk.wykonaj(k, nazwa, args)
            except m.brama.BladBramy as e:
                wynik = blad(f"Brama Hermesa nie odpowiedziała ({e.kod}).", f"The Hermes gateway did not answer ({e.kod}).")
            dane = {**wspolne, "agent": k.agent, **wynik.dane()}
            log(f"jarvo-hq: komenda /{nazwa} {k.agent} ({k.zaplecze}) → {'ok' if wynik.ok else 'odmowa'}")
            cicha = body.cicho and getattr(_PANEL.get(nazwa), "nazwa", "") in ("model", "effort", "fast")
            if not k.watek or cicha:
                return {"wynik": {**wynik.dane(), "polecenie": polecenie, "agent": k.agent}, "wpis": None}
            wid = k.watek["id"]
            w = sil.db.dodaj_wpis(wid, rodzaj="system", tekst=polecenie, dane=dane, klucz=body.klucz)
            if not w.get("powtorzony"):
                hub.nadaj("watek.wpis", {"watek_id": wid, "wpis": w}, watek_id=wid)
            return {"wynik": {**wynik.dane(), "polecenie": polecenie, "agent": k.agent}, "wpis": w}

        async def _raz():
            # ten sam klucz w trakcie wykonania (ponowione żądanie, gdy komenda skrzynki czeka do 2 s) albo zaraz po
            # nim: to samo wykonanie, bez drugiej komendy
            klucz = (k.watek["id"] if k.watek else "", body.klucz)
            if klucz in gotowe:
                return gotowe[klucz]
            f = w_locie.get(klucz)
            if f is None:
                def koniec(x: asyncio.Future) -> None:
                    w_locie.pop(klucz, None)
                    if not x.cancelled() and x.exception() is None:
                        gotowe[klucz] = x.result()
                        if len(gotowe) > GOTOWE_KOMENDY:
                            del gotowe[next(iter(gotowe))]
                f = w_locie[klucz] = asyncio.ensure_future(_r())
                f.add_done_callback(koniec)
            return await asyncio.shield(f)

        return await sil.wykonaj(_raz())

    return sciezki
