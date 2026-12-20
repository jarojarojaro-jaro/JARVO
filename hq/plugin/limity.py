"""Limity planów modeli (Claude, Command Code…): pasek panelu i Ustawienia › Użycie (docs/HQ.md „Limity planów”).

Źródła, każde konto raz:
- **flota**: konto dostawcy, na którym pracuje Jarvo (`model.provider` w config.yaml profilu jarvo). Konto zalogowane
  w panelu (np. ChatGPT, `openai-codex`): `fetch_account_usage` Hermesa (okna Session i Weekly). Command Code
  (`commandcode`, `commandcode-anthropic`): klucz `COMMANDCODE_API_KEY` ze środowiska albo `.env` profilu (wartość
  zostaje w procesie), `GET /alpha/billing/credits` (okna 5 h i tygodnia: used, cap, resetAt) i
  `/alpha/billing/subscriptions` (planId, np. individual-goat → GOAT). Dostawca bez liczb (np. klucz OpenRouter)
  zostaje kontem bez okien. Gdy flota pracuje na innym dostawcy, ChatGPT zalogowany w Hermesie dochodzi osobno;
- **omp**: `omp usage --json` (konta zalogowane w omp na tym komputerze, np. subskrypcja Claude; omp sam trzyma
  poświadczenia). Okna wspólne całego konta: `window.id` 5h i 7d, bez okien jednego modelu (`scope.tier`); konto
  bez tych okien (np. same kredyty) zostaje kontem bez okien. Gdy flota nie ma liczb, osobne okna tego dostawcy
  z omp widać tylko w Ustawieniach, z podpisem źródła;
- **Grok Build** (opcjonalny, `grok` z PATH albo `~/.grok/bin`): `grok models` (nie zużywa limitu) mówi, czy jest
  logowanie, i podaje domyślny model; `grok usage --json` podaje limit planu tylko przy usłudze w tle Groka. Bez niej
  liczby daje ekran `/usage` interaktywnego Groka (EkranGroka: pseudoterminal, tylko POSIX, w tle, wynik w pamięci
  10 min); bez liczb konto zostaje bez okien („zalogowany, model X”). Pliki stanu Groka limitu nie mają;
- **Gemini przez agy** (opcjonalny, `agy-konta` z PATH albo `~/.local/bin`): wyjście `agy-konta stan`, grupa „Gemini
  Models” każdego konta; agy podaje, ile limitu ZOSTAŁO, więc procent zużycia to 100 minus ta liczba. Konto, które
  nie odpowiada, odpada. Plików kont ten moduł nie czyta.
Źródła opcjonalne biegną w wątku tła (WTle): odpowiedź czeka na nie najwyżej OPCJA_CZEKAJ_S, wolniejsze dają wynik
poprzedniego biegu, a brak programu = brak wiersza. Błąd źródła = brak jego kont. Wynik w pamięci przez CZAS_S, więc
karta odpytuje często, a dostawcy dostają najwyżej jedno zapytanie na CZAS_S; `?swieze=1` (właściciel otworzył
wysuwkę limitu, wrócił do karty albo kliknął „Odśwież” w Użyciu) skraca ten czas do SWIEZE_S.

Trasa: `GET /limity[?swieze=1]` (tylko z karty panelu: `Sec-Fetch-Site` same-origin/none) → {dostawcy: [konto floty
albo omp z oknami], konta: [każde konto], czas}; konto = {id, nazwa, plan, okna: [{id, procent, reset}], konto?,
model?} (`konto`: nazwa konta albo adres skrócony do dwóch znaków przed @; `model`: gdy dostawca nie podaje liczb).
`dostawcy` zostaje dla paska rozmowy jak dotąd, `konta` pokazuje Ustawienia › Użycie. Testy: tests/test_limity_planow.py.
"""

import asyncio
import json
import os
import re
import shutil
import subprocess
import threading
import time
import urllib.error
import urllib.request
from pathlib import Path
from typing import Callable

# Wynik źródeł żyje w spoczynku 5 min; koniec tury, wysuwka limitu i przycisk „Odśwież” pytają z `?swieze=1` (5 s).
CZAS_S = 300.0                      # świeżość odpowiedzi źródeł w spoczynku (5 min)
SWIEZE_S = 5.0                      # świeżość, gdy karta prosi o aktualny stan (`?swieze=1`)
LIMIT_S = 45.0                      # najdłuższe czekanie na `omp usage`
PROGRAM_S = 60.0                    # najdłuższy bieg programu źródła opcjonalnego (w wątku tła)
OPCJA_CZEKAJ_S = 3.0                # tyle najwyżej odpowiedź czeka na źródła opcjonalne
OKNA = ("5h", "7d")                 # okna konta w kolejności pokazywania
NAZWY = {"anthropic": "Claude", "commandcode": "Command Code", "openai-codex": "ChatGPT", "google-antigravity": "Antigravity",
         "openrouter": "OpenRouter", "openai": "OpenAI", "deepseek": "DeepSeek", "xai": "Grok", "gemini": "Gemini",
         "nous": "Nous Portal"}
ODCZYT_ZRODLA = frozenset({"same-origin", "none"})
CC_API = "https://api.commandcode.ai"
CC_DOSTAWCY = ("commandcode", "commandcode-anthropic")
CC_OKNA = (("fiveHour", "5h"), ("weekly", "7d"))
SIEC_S = 20.0


def program_omp() -> str | None:
    """omp z JARVO_OMP, z PATH albo z ~/.local/bin (usługa dashboardu ma krótszy PATH niż terminal)."""
    zapas = Path.home() / ".local" / "bin" / "omp"
    return os.environ.get("JARVO_OMP") or shutil.which("omp") or (str(zapas) if zapas.is_file() else None)


def bez_adresu(tekst: object) -> str | None:
    """Nazwa konta do pokazania: adres e-mail skrócony do dwóch znaków przed @ („mi…@gmail.com”)."""
    t = str(tekst or "").strip()
    if "@" in t:
        nazwa, _, domena = t.partition("@")
        return f"{nazwa[:2]}…@{domena}"
    return t[:40] or None


def _konto(d: dict, **dodatki) -> dict:
    """Konto w kształcie odpowiedzi; `konto` i `model` tylko, gdy są."""
    return {**d, **{k: v for k, v in dodatki.items() if v}}


def _procent(amount: dict) -> float | None:
    frakcja = amount.get("usedFraction")
    if isinstance(frakcja, (int, float)):
        return round(max(0.0, min(1.0, float(frakcja))) * 100, 1)
    uzyte, limit = amount.get("used"), amount.get("limit")
    if isinstance(uzyte, (int, float)) and isinstance(limit, (int, float)) and limit > 0:
        return round(max(0.0, min(1.0, uzyte / limit)) * 100, 1)
    return None


def z_raportow(dane: dict, wszystkie: bool = False) -> list[dict]:
    """Raporty `omp usage --json` → dostawcy z oknami 5 h i tygodnia; dostawca bez żadnego z nich odpada, a przy
    `wszystkie` zostaje kontem bez okien (Ustawienia › Użycie)."""
    dostawcy = []
    for raport in (dane or {}).get("reports") or []:
        if not isinstance(raport, dict):
            continue
        okna = {}
        for lim in raport.get("limits") or []:
            okno = (lim.get("window") or {}) if isinstance(lim, dict) else {}
            zakres = lim.get("scope") or {}
            if okno.get("id") not in OKNA or zakres.get("tier") or okno["id"] in okna:
                continue
            procent = _procent(lim.get("amount") or {})
            if procent is None:
                continue
            reset = okno.get("resetsAt")
            okna[okno["id"]] = {"id": okno["id"], "procent": procent,
                                "reset": reset / 1000 if isinstance(reset, (int, float)) else None}
        if not okna and not wszystkie:
            continue
        pid = str(raport.get("provider") or "")
        meta = raport.get("metadata") or {}
        plan = meta.get("subscriptionPlan")
        dostawcy.append(_konto({"id": pid, "nazwa": NAZWY.get(pid, pid), "plan": plan if isinstance(plan, str) else None,
                                "okna": [okna[i] for i in OKNA if i in okna]}, konto=bez_adresu(meta.get("email"))))
    return dostawcy


def wartosc_zmiennej(profil: Path, nazwa: str) -> str | None:
    """Profil po zapisie w panelu jest nowszy niż środowisko odziedziczone przy starcie procesu."""
    try:
        linie = (Path(profil) / ".env").read_text(encoding="utf-8", errors="replace").splitlines()
    except FileNotFoundError:
        linie = ()
    except OSError:
        return None
    for linia in linie:
        m = re.match(rf"\s*(?:export\s+)?{re.escape(nazwa)}\s*=\s*(.*)$", linia)
        if m and m.group(1).strip().strip("'\"").strip():
            return m.group(1).strip().strip("'\"").strip()
    return os.environ.get(nazwa, "").strip() or None


def _cc_get(sciezka: str, klucz: str) -> dict:
    req = urllib.request.Request(CC_API + sciezka, headers={"Authorization": f"Bearer {klucz}", "Accept": "application/json",
                                                            "User-Agent": "jarvo-hq/limity"})
    with urllib.request.urlopen(req, timeout=SIEC_S) as odp:
        return json.load(odp)


def z_commandcode(kredyty: dict, subskrypcja: dict | None) -> dict | None:
    """Command Code podaje nazwę planu niezależnie od limitów."""
    okna = []
    for klucz, oid in CC_OKNA:
        o = ((kredyty or {}).get("windowLimits") or {}).get(klucz) or {}
        procent = _procent({"used": o.get("used"), "limit": o.get("cap")})
        if procent is not None:
            reset = o.get("resetAt")
            okna.append({"id": oid, "procent": procent, "reset": reset / 1000 if isinstance(reset, (int, float)) else None})
    plan = str(((subskrypcja or {}).get("data") or {}).get("planId") or "")
    if not okna and not plan:
        return None
    return {"id": "commandcode", "nazwa": NAZWY["commandcode"], "plan": plan.rsplit("-", 1)[-1].upper() or None, "okna": okna}


HERMES_OKNA = {"session": "5h", "weekly": "7d"}        # etykiety okien w agent/account_usage.py Hermesa


def _konto_hermesa(dostawca_id: str):
    """Limity konta dostawcy z Hermesa (agent/account_usage.py: poświadczenia z logowania w panelu zostają u niego)."""
    from agent.account_usage import fetch_account_usage
    return fetch_account_usage(dostawca_id)


def z_hermesa(dostawca_id: str, konto: Callable = _konto_hermesa) -> list[dict]:
    """Konto, do którego właściciel zalogował mózg w panelu (np. ChatGPT kodem urządzenia, `openai-codex`): okna 5 h
    i tygodnia z odpowiedzi dostawcy. 30.11 u pierwszej osoby spoza nas pasek był pusty, bo znał tylko Command Code
    i konta z omp. Dostawca bez limitów w Hermesie albo błąd = pusta lista."""
    try:
        stan = konto(dostawca_id)
    except Exception:                         # noqa: BLE001 - źródło pomocnicze: błąd = brak jego kont
        return []
    okna = []
    for o in getattr(stan, "windows", None) or ():
        oid, procent = HERMES_OKNA.get(str(getattr(o, "label", "")).lower()), getattr(o, "used_percent", None)
        if oid and isinstance(procent, (int, float)):
            reset = getattr(o, "reset_at", None)
            okna.append({"id": oid, "procent": round(max(0.0, min(100.0, float(procent))), 1),
                         "reset": reset.timestamp() if hasattr(reset, "timestamp") else None})
    if not okna:
        return []
    okna.sort(key=lambda o: OKNA.index(o["id"]))
    return [{"id": dostawca_id, "nazwa": NAZWY.get(dostawca_id, dostawca_id), "plan": getattr(stan, "plan", None) or None,
             "okna": okna}]


def _bez_liczb(dostawca_id: str) -> list[dict]:
    """Konto podłączone, ale dostawca nie podaje zużycia (Ustawienia › Użycie mówi to zdaniem)."""
    return [{"id": dostawca_id, "nazwa": NAZWY.get(dostawca_id, dostawca_id), "plan": None, "okna": []}]


def z_floty(profil: Path, dostawca: Callable[[Path], tuple], konto: Callable = _konto_hermesa) -> list[dict]:
    """Konto dostawcy, na którym pracuje Jarvo: Command Code z jego API, inne (np. ChatGPT) z Hermesa; dostawca bez
    liczb = konto bez okien, Command Code bez klucza = nic. ChatGPT zalogowany w Hermesie dochodzi, gdy flota pracuje
    na innym dostawcy (tylko z oknami)."""
    dostawca_id = str(dostawca(profil)[0] or "")
    chatgpt = z_hermesa("openai-codex", konto) if dostawca_id != "openai-codex" else []
    if dostawca_id not in CC_DOSTAWCY:
        return ((z_hermesa(dostawca_id, konto) or _bez_liczb(dostawca_id)) if dostawca_id else []) + chatgpt
    klucz = wartosc_zmiennej(profil, "COMMANDCODE_API_KEY")
    if not klucz:
        return chatgpt
    problem = None
    try:
        kredyty = _cc_get("/alpha/billing/credits", klucz)
    except urllib.error.HTTPError as exc:
        problem = "HTTP " + str(exc.code)
        kredyty = {}
    except (OSError, ValueError):
        problem = "API"
        kredyty = {}
    try:
        subskrypcja = _cc_get("/alpha/billing/subscriptions", klucz)
    except (OSError, ValueError):
        subskrypcja = None
    cc = z_commandcode(kredyty, subskrypcja) or _bez_liczb("commandcode")[0]
    if problem:
        cc["blad_odczytu"] = problem
    return [cc] + chatgpt


# ----------------------------------------------------------------------------------------------- źródła opcjonalne

def _wyjscie(argv: list[str], env: dict | None = None) -> str | None:
    """Wyjście programu zakończonego kodem 0; brak programu, błąd albo ponad PROGRAM_S = None."""
    try:
        p = subprocess.run(argv, capture_output=True, timeout=PROGRAM_S, check=False, stdin=subprocess.DEVNULL, env=env,
                           creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
    except (OSError, subprocess.SubprocessError):
        return None
    return p.stdout.decode("utf-8", "replace") if p.returncode == 0 else None


def program_groka() -> str | None:
    zapas = Path.home() / ".grok" / "bin" / "grok"
    return shutil.which("grok") or (str(zapas) if zapas.is_file() else None)


def grok_model(tekst: str) -> str | None:
    """`grok models`: „You are logged in with grok.com.” i „Default model: grok-4.7” → model ("" bez linii modelu);
    bez logowania None."""
    if not re.search(r"(?im)^\s*you are logged in\b", tekst or ""):
        return None
    m = re.search(r"(?im)^\s*default model:\s*(\S+)", tekst)
    return m.group(1) if m else ""


def _okno_grok(etykieta: str) -> str | None:
    e = etykieta.lower()
    if re.search(r"week|7\s*d|tydz", e):
        return "7d"
    return "5h" if re.search(r"5\s*h|five|hour|session", e) else None


def _czas_resetu(v: object) -> float | None:
    if isinstance(v, (int, float)) and v > 0:
        return v / 1000 if v > 1e11 else float(v)
    if isinstance(v, str) and v.strip():
        from datetime import datetime
        try:
            return datetime.fromisoformat(v.strip().replace("Z", "+00:00")).timestamp()
        except ValueError:
            return None
    return None


def grok_okna(dane: object) -> tuple[str | None, list[dict]]:
    """`grok usage --json` → (plan, okna 5 h i tygodnia). Kształt nieopisany w dokumentacji Groka, więc czytany
    ostrożnie: obiekt z procentem (usedPercent, percentUsed, usedFraction albo used i limit) i etykietą okna."""
    okna: dict[str, dict] = {}
    plan: list[str] = []

    def idz(o: object, sciezka: str) -> None:
        if isinstance(o, list):
            for x in o:
                idz(x, sciezka)
            return
        if not isinstance(o, dict):
            return
        for k in ("plan", "planName", "subscriptionPlan", "tier"):
            if isinstance(o.get(k), str) and o[k].strip() and not plan:
                plan.append(o[k].strip()[:40])
        etykieta = " ".join([sciezka] + [str(o.get(k) or "") for k in ("id", "label", "name", "window", "period")])
        procent = next((float(o[k]) for k in ("usedPercent", "used_percent", "percentUsed", "percent_used")
                        if isinstance(o.get(k), (int, float))), None)
        if procent is None:
            procent = _procent(o)
        oid = _okno_grok(etykieta)
        if procent is not None and oid and oid not in okna:
            reset = next((o[k] for k in ("resetsAt", "resetAt", "resets_at", "reset_at") if o.get(k)), None)
            okna[oid] = {"id": oid, "procent": round(max(0.0, min(100.0, procent)), 1), "reset": _czas_resetu(reset)}
        for k, v in o.items():
            if isinstance(v, (dict, list)):
                idz(v, f"{sciezka} {k}")

    idz(dane, "")
    return (plan[0] if plan else None), [okna[i] for i in OKNA if i in okna]


# ---- ekran `/usage` interaktywnego Groka (1.12 właściciel: „Grok podaje zużycie normalnie”; `grok usage --json`
# bez usługi w tle Groka kończy się błędem, a ekran /usage w TUI pokazuje limit planu, np. „Weekly limit (SuperGrok
# Lite) █░░░ 2% Resets: December 3, 13:03”). Bieg trwa ok. 15 s i nie zużywa tokenów.
EKRAN_S = 25.0                      # najdłuższe czekanie na procent i odnowienie po starcie Groka
EKRAN_PAMIEC_S = 600.0              # wynik ekranu żyje 10 min
EKRAN_WYMUS_S = 60.0                # `?swieze=1` (np. „Odśwież” w Użyciu) wymusza bieg najwyżej raz na 60 s
ANSI = re.compile(r"\x1b\[[0-9;?<>=]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\x1b[()][0-9A-Za-z]|\x1b[=>78DEHM]")
GROK_OKNA = ((re.compile(r"\bW\w{0,2}e?\w{0,2}k\w{0,2}y\b|\bweekly\b", re.I), "7d"),
             (re.compile(r"\b5\s*-?\s*h(?:our|r)?s?\b|\bDa?i?ly\b", re.I), "5h"))
MIESIACE = ("january", "february", "march", "april", "may", "june", "july", "august", "september", "october",
            "november", "december")
GROK_RESET = re.compile(r"R\w{0,3}s\w{0,3}t?s?\s*:?\s*([A-Za-z]{2,10})\.?\s+(\d{1,2}),?\s+(\d{1,2}):(\d{2})")


def bez_ansi(dane: bytes | str) -> str:
    """Tekst ekranu bez kodów terminala, białe znaki złączone w spacje."""
    tekst = dane.decode("utf-8", "replace") if isinstance(dane, bytes) else dane
    return " ".join(ANSI.sub(" ", tekst).split())


def _miesiac(slowo: str) -> int | None:
    """Nazwa miesiąca także ze zgubioną literą („Decmber”, „Dcember”): pierwsze trzy litery albo najbliższa nazwa."""
    import difflib
    s = slowo.lower()
    trafione = [i for i, m in enumerate(MIESIACE) if m.startswith(s[:3])] or \
        [MIESIACE.index(m) for m in difflib.get_close_matches(s, MIESIACE, n=1, cutoff=0.6)]
    return trafione[0] + 1 if trafione else None


def _reset_grok(m: re.Match, teraz: float) -> float | None:
    """„December 3, 13:03” (czas lokalny, bez roku) → najbliższa chwila nie wcześniejsza niż godzinę temu."""
    miesiac = _miesiac(m.group(1))
    if miesiac is None:
        return None
    rok = time.localtime(teraz).tm_year
    for r in (rok, rok + 1):
        try:
            t = time.mktime((r, miesiac, int(m.group(2)), int(m.group(3)), int(m.group(4)), 0, 0, 0, -1))
        except (OverflowError, ValueError):
            continue
        if t >= teraz - 3600:
            return t
    return None


def grok_ekran(tekst: str, teraz: float) -> tuple[str | None, list[dict]]:
    """Ekran `/usage` (bez kodów terminala) → (plan, okna). Okno: nazwa (Weekly → 7d, 5-hour albo Daily → 5h, także
    ze zgubioną literą; inne okna odpadają), plan z nawiasu po nazwie, pierwszy procent zużycia i „Resets:” do
    następnego okna. Okno bez procentu odpada."""
    trafienia = sorted((m.start(), m.end(), oid) for wzor, oid in GROK_OKNA for m in wzor.finditer(tekst))
    plan, okna = None, {}
    for i, (_p, koniec, oid) in enumerate(trafienia):
        odcinek = tekst[koniec:trafienia[i + 1][0] if i + 1 < len(trafienia) else len(tekst)]
        if oid in okna:
            continue
        r = GROK_RESET.search(odcinek)
        p = re.search(r"(\d{1,3}(?:[.,]\d+)?)\s*%", odcinek[:r.start()] if r else odcinek)
        if not p:
            continue
        n = re.match(r"\s*\w{0,8}\s*\(([^()]{2,40})\)", odcinek)
        plan = plan or (n.group(1).strip() if n else None)
        okna[oid] = {"id": oid, "procent": round(max(0.0, min(100.0, float(p.group(1).replace(",", ".")))), 1),
                     "reset": _reset_grok(r, teraz) if r else None}
    return plan, [okna[i] for i in OKNA if i in okna]


def katalog_groka() -> Path:
    """Katalog roboczy interaktywnego Groka: pamięć podręczna Jarva (nie repo i nie katalog domowy)."""
    if os.environ.get("JARVO_DATA_DIR"):
        baza = Path(os.environ["JARVO_DATA_DIR"])
    elif os.environ.get("HERMES_HOME"):
        h = Path(os.environ["HERMES_HOME"])
        baza = (h.parent.parent if h.parent.name == "profiles" else h) / "jarvo"
    else:
        baza = Path.home() / ".cache" / "jarvo"
    k = baza / "cache" / "grok-usage"
    k.mkdir(parents=True, exist_ok=True)
    return k


def _zakoncz(proces: subprocess.Popen, fd: int) -> None:
    """Grok i jego dzieci (własna grupa procesów): Ctrl+C w terminalu, SIGTERM grupy, po 2 s SIGKILL grupy; zawsze
    `wait` (bez zombie) i zamknięcie pseudoterminala."""
    import signal
    try:
        os.write(fd, b"\x03\x03")
    except OSError:
        pass
    for sygnal in (signal.SIGTERM, signal.SIGKILL):
        try:
            os.killpg(proces.pid, sygnal)
        except OSError:
            pass
        try:
            proces.wait(2.0)
            break
        except subprocess.TimeoutExpired:
            continue
    try:
        os.killpg(proces.pid, signal.SIGKILL)     # dzieci, które zostały w grupie po wyjściu Groka
    except OSError:
        pass
    try:
        os.close(fd)
    except OSError:
        pass


def ekran_groka(argv: list[str], env: dict | None = None, *, czas_s: float = EKRAN_S, gotowy_s: float = 3.0,
                katalog: Path | None = None, zegar: Callable[[], float] = time.time) -> tuple[str | None, list[dict]] | None:
    """Interaktywny Grok w pseudoterminalu (120x40, własna sesja i grupa procesów; Popen, bez fork z wątku Pythona):
    gdy ekran ucichnie (albo po 10 s) wpisuje `/usage` i Enter, czyta ekran, aż ma procent z odnowieniem (najwyżej
    `czas_s` od startu), potem zamyka Groka i jego grupę procesów także przy błędzie. Bez pty (Windows) = None,
    program, którego nie ma = (None, [])."""
    try:
        import fcntl
        import pty
        import select
        import struct
        import termios
    except ImportError:
        return None
    katalog = katalog or katalog_groka()
    env = {**(env if env is not None else os.environ), "TERM": "xterm-256color", "COLUMNS": "120", "LINES": "40"}
    fd, terminal = pty.openpty()
    try:
        fcntl.ioctl(terminal, termios.TIOCSWINSZ, struct.pack("HHHH", 40, 120, 0, 0))
        proces = subprocess.Popen(argv, stdin=terminal, stdout=terminal, stderr=terminal, cwd=katalog, env=env,
                                  start_new_session=True, close_fds=True)
    except OSError:
        os.close(fd)
        return None, []
    finally:
        os.close(terminal)
    start, ostatnio, bufor, wyslane, wynik = time.monotonic(), time.monotonic(), b"", 0.0, (None, [])
    try:
        while time.monotonic() - start < czas_s:
            gotowe, _, _ = select.select([fd], [], [], 0.2)
            if gotowe:
                try:
                    kawalek = os.read(fd, 65536)
                except OSError:
                    break
                if not kawalek:
                    break
                bufor += kawalek
                ostatnio = time.monotonic()
            teraz = time.monotonic()
            if not wyslane and teraz - start >= gotowy_s and (teraz - ostatnio >= 1.5 or teraz - start >= 10):
                bufor, wyslane = b"", teraz
                try:
                    os.write(fd, b"/usage")
                    time.sleep(0.3)
                    os.write(fd, b"\r")
                except OSError:                    # Grok już się zamknął
                    break
            elif wyslane and gotowe:
                wynik = grok_ekran(bez_ansi(bufor), zegar())
                if any(o["reset"] for o in wynik[1]):
                    break
        if wyslane:
            wynik = grok_ekran(bez_ansi(bufor), zegar())
    finally:
        _zakoncz(proces, fd)
    return wynik


def ekran_groka_w_sesji(argv: list[str], env: dict | None = None, *, katalog: Path | None = None,
                        czytaj: Callable = ekran_groka) -> tuple[str | None, list[dict]] | None:
    """Ekran `/usage` w jednej stałej sesji Groka na instalację: pierwszy bieg `--session-id <uuid>`, następne
    `--resume <uuid>` (identyfikator w `grok-usage-sesja` obok katalogu roboczego), bo każdy bieg bez tego zostawiał
    nową sesję w `~/.grok/sessions`. Sesja, której nie da się wznowić, dostaje nowy identyfikator przy następnym biegu."""
    import uuid
    katalog = katalog or katalog_groka()
    plik = katalog.parent / "grok-usage-sesja"
    try:
        sid = plik.read_text(encoding="utf-8").strip()
    except OSError:
        sid = ""
    znana = bool(re.fullmatch(r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}", sid))
    sid = sid if znana else str(uuid.uuid4())
    wynik = czytaj([*argv, "--no-memory", "--resume" if znana else "--session-id", sid], env, katalog=katalog)
    if wynik and wynik[1]:
        plik.write_text(sid, encoding="utf-8")
    elif znana:
        plik.unlink(missing_ok=True)
    return wynik


class EkranGroka:
    """Wynik ekranu `/usage` w pamięci: bieg w osobnym wątku (nikt na niego nie czeka; pierwszy raz konto jest bez
    liczb, następna odpowiedź ma liczby), najwyżej jeden naraz, nowy po EKRAN_PAMIEC_S albo na `swieze` po
    EKRAN_WYMUS_S. Nieudany bieg też liczy się do odstępu (bez ciągłych prób), ostatni dobry wynik zostaje."""

    def __init__(self, czytaj: Callable = ekran_groka_w_sesji, pamiec_s: float = EKRAN_PAMIEC_S,
                 wymus_s: float = EKRAN_WYMUS_S, zegar: Callable[[], float] = time.monotonic):
        self.czytaj, self.pamiec_s, self.wymus_s, self.zegar = czytaj, pamiec_s, wymus_s, zegar
        self._lock = threading.Lock()
        self._watek: threading.Thread | None = None
        self._kiedy: float | None = None
        self.wynik: tuple[str | None, list[dict]] | None = None

    def _bieg(self, argv: list[str], env: dict) -> None:
        try:
            w = self.czytaj(argv, env)
        except Exception:                     # noqa: BLE001 - źródło pomocnicze: błąd = stary wynik zostaje
            w = None
        if w and w[1]:
            self.wynik = w

    def daj(self, argv: list[str], env: dict, swieze: bool = False) -> tuple[str | None, list[dict]] | None:
        with self._lock:
            wiek = float("inf") if self._kiedy is None else self.zegar() - self._kiedy
            wolny = self._watek is None or not self._watek.is_alive()
            if wolny and (wiek >= self.pamiec_s or (swieze and wiek >= self.wymus_s)):
                self._kiedy = self.zegar()
                self._watek = threading.Thread(target=self._bieg, args=(argv, env), name="jarvo-grok-usage", daemon=True)
                self._watek.start()
            return self.wynik


EKRAN_GROKA = EkranGroka()


def z_groka(program: Callable[[], str | None] = program_groka, wyjscie: Callable = _wyjscie,
            ekran: EkranGroka | None = None, swieze: bool = False) -> list[dict]:
    """Grok Build: konto z `grok models` (logowanie, model), okna z `grok usage --json`, a bez nich z ekranu
    `/usage` (EkranGroka, w tle); bez liczb konto bez okien z modelem."""
    grok = program()
    if not grok:
        return []
    env = dict(os.environ)
    if not env.get("GROK_HOME") and (Path.home() / ".grok").is_dir():
        env["GROK_HOME"] = str(Path.home() / ".grok")
    model = grok_model(wyjscie([grok, "models"], env) or "")
    if model is None:
        return []
    plan, okna = None, []
    tekst = wyjscie([grok, "usage", "--json"], env)
    if tekst:
        try:
            plan, okna = grok_okna(json.loads(tekst))
        except ValueError:
            pass
    if not okna:
        plan, okna = (ekran or EKRAN_GROKA).daj([grok], env, swieze) or (plan, okna)
    return [_konto({"id": "grok", "nazwa": "Grok", "plan": plan, "okna": okna}, model=None if okna else model)]


def program_agy_kont() -> str | None:
    zapas = Path.home() / ".local" / "bin" / "agy-konta"
    return shutil.which("agy-konta") or (str(zapas) if zapas.is_file() else None)


def _reset_agy(dzien: int, miesiac: int, godz: int, minuta: int, teraz: float) -> float | None:
    """„29.11 01:05” (czas lokalny, bez roku) → chwila najbliższa teraz; poza [teraz - 1 dzień, teraz + 8 dni] = None
    (agy pisze 01.01 01:00, gdy grupa nie ma okna)."""
    rok = time.localtime(teraz).tm_year
    najblizsza = None
    for r in (rok - 1, rok, rok + 1):
        try:
            t = time.mktime((r, miesiac, dzien, godz, minuta, 0, 0, 0, -1))
        except (OverflowError, ValueError):
            continue
        if najblizsza is None or abs(t - teraz) < abs(najblizsza - teraz):
            najblizsza = t
    return najblizsza if najblizsza is not None and teraz - 86400 <= najblizsza <= teraz + 8 * 86400 else None


AGY_OKNO = re.compile(r"\b(5h|tydzien)\s+(\d{1,3})%(?:\s*\(reset\s+(\d{1,2})\.(\d{1,2})\s+(\d{1,2}):(\d{2})\))?")


def z_agy_tekstu(tekst: str, teraz: float) -> list[dict]:
    """Wyjście `agy-konta stan` → konto Gemini na każde konto agy: odpowiadające (linia „<konto>:” bez dopisku)
    z oknami grupy „Gemini Models”, a to z dopiskiem „nie odpowiada (powód)” bez okien i z polem `blad` (9.12 konto
    z błędem Google znikało z panelu bez słowa). Liczba agy to limit, który ZOSTAŁ: zużycie = 100 - liczba."""
    konta, biezace = [], None
    for linia in (tekst or "").splitlines():
        if linia[:1] and not linia[:1].isspace():
            m = re.match(r"^([^\s:][^:]*):\s*$", linia)
            biezace = m.group(1).strip() if m else None
            m = re.match(r"^([^\s:][^:]*):\s*nie odpowiada(?:\s*\((.*)\))?\s*$", linia)
            if m:                    # konto jest na liście agy, ale nie działa: zostaje w panelu z powodem
                konta.append({"id": "agy", "nazwa": "Gemini", "plan": None, "okna": [], "konto": bez_adresu(m.group(1).strip()),
                              "blad": (m.group(2) or "").strip()[:120] or "konto nie odpowiada"})
            continue
        m = re.match(r"^\s+([^:]+):\s*(.*)$", linia)
        if biezace is None or not m or "gemini" not in m.group(1).lower():
            continue
        okna = {}
        for nazwa, zostalo, d, mies, g, mi in AGY_OKNO.findall(m.group(2)):
            oid = "5h" if nazwa == "5h" else "7d"
            okna.setdefault(oid, {"id": oid, "procent": float(max(0, min(100, 100 - int(zostalo)))),
                                  "reset": _reset_agy(int(d), int(mies), int(g), int(mi), teraz) if d else None})
        if okna:
            konta.append({"id": "agy", "nazwa": "Gemini", "plan": None, "okna": [okna[i] for i in OKNA if i in okna],
                          "konto": bez_adresu(biezace)})
    return konta


def z_agy(program: Callable[[], str | None] = program_agy_kont, wyjscie: Callable = _wyjscie,
          zegar: Callable[[], float] = time.time, swieze: bool = False) -> list[dict]:
    """Gemini przez agy: konta z `agy-konta stan` (polecenie samo pyta agy, najwyżej raz na swój czas ważności, więc
    `swieze` nic tu nie zmienia)."""
    agy = program()
    return z_agy_tekstu(wyjscie([agy, "stan"]) or "", zegar()) if agy else []


class WTle:
    """Źródło opcjonalne (program obok Jarva): bieg w wątku tła z limitem PROGRAM_S. `uruchom` zaczyna bieg, gdy
    żaden nie trwa (`swieze` idzie do źródła jako `swieze=True`); `wynik(do)` czeka najwyżej do chwili `do`
    (time.monotonic) i oddaje wynik ostatniego skończonego biegu (pierwszy raz: nic), więc wolny program nie trzyma
    odpowiedzi, a jego wynik przyjdzie z następną."""

    def __init__(self, fn: Callable[[], list[dict]]):
        self.fn = fn
        self._lock = threading.Lock()
        self._watek: threading.Thread | None = None
        self._wynik: list[dict] = []

    def _bieg(self, swieze: bool) -> None:
        try:
            self._wynik = list((self.fn(swieze=True) if swieze else self.fn()) or [])
        except Exception:                     # noqa: BLE001 - źródło pomocnicze: błąd = brak jego kont
            self._wynik = []

    def uruchom(self, swieze: bool = False) -> None:
        with self._lock:
            if self._watek is None or not self._watek.is_alive():
                self._watek = threading.Thread(target=self._bieg, args=(swieze,), name="jarvo-limity", daemon=True)
                self._watek.start()

    def wynik(self, do: float) -> list[dict]:
        w = self._watek
        if w is not None:
            w.join(max(0.0, do - time.monotonic()))
        return list(self._wynik)


OPCJONALNE = (z_groka, z_agy)


def _te_same_okna(a: list[dict], b: list[dict]) -> bool:
    """Czy dwa odczyty limitów to to samo konto: te same okna, zużycie do 1 punktu i odnowa do 2 minut (źródła
    pytają dostawcę w różnych chwilach)."""
    if not a or {o["id"] for o in a} != {o["id"] for o in b}:
        return False
    drugie = {o["id"]: o for o in b}
    for o in a:
        p, r = drugie[o["id"]], o.get("reset")
        if abs(float(o.get("procent") or 0) - float(p.get("procent") or 0)) > 1.0:
            return False
        if (r is None) != (p.get("reset") is None) or (r is not None and abs(r - p["reset"]) > 120):
            return False
    return True


class Limity:
    """Ostatnia odpowiedź źródeł w pamięci; jedno odpytanie naraz (równoległe karty czekają na ten sam wynik)."""

    def __init__(self, program: Callable[[], str | None] = program_omp, czas_s: float = CZAS_S,
                 flota: Callable[[], list[dict]] | None = None, opcjonalne: tuple | list | None = None,
                 czekaj_s: float = OPCJA_CZEKAJ_S):
        self.program, self.czas_s, self.flota, self.czekaj_s = program, czas_s, flota, czekaj_s
        self.opcjonalne = [WTle(f) for f in (OPCJONALNE if opcjonalne is None else opcjonalne)]
        self._lock = threading.Lock()
        self._wynik: dict | None = None
        self._zmiana = self._odczyt = None
        self._kiedy = 0.0

    def _omp(self) -> list[dict]:
        omp = self.program()
        if not omp:
            return []
        try:
            p = subprocess.run([omp, "usage", "--json"], capture_output=True, timeout=LIMIT_S, check=False,
                               stdin=subprocess.DEVNULL, creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
            return z_raportow(json.loads(p.stdout or b"{}"), wszystkie=True) if p.returncode == 0 else []
        except (OSError, subprocess.SubprocessError, ValueError):
            return []

    def po_zapisie(self) -> None:
        # Zapis nie czeka na sieć. Odczyt rozpoczęty przed zmianą nie zapełni pamięci dla nowego konta.
        self._zmiana = object()

    def _zapytaj(self) -> tuple[list[dict], list[dict], dict, dict]:
        """Dostawcy paska oraz wszystkie konta widoczne w Ustawieniach."""
        try:
            flota = self.flota() if self.flota else []
        except Exception:                     # noqa: BLE001 - źródło pomocnicze: błąd = brak jego kont
            flota = []
        ids = {d["id"] for d in flota}
        konta = list(flota)
        dostawcy = [d for d in flota if d.get("okna")]
        omp = self._omp()
        for d in omp:
            if d["id"] not in ids:
                konta.append(d)
                if d.get("okna"):
                    dostawcy.append(d)
            elif d.get("okna"):
                i = next(i for i, konto in enumerate(flota) if konto["id"] == d["id"])
                if _te_same_okna(flota[i].get("okna") or [], d["okna"]):
                    # jedna subskrypcja widziana z dwóch stron: jeden wiersz, z planem i kontem z tego, kto je zna
                    konta[i] = {**d, **{k: v for k, v in flota[i].items() if v is not None}}
                    continue
                konta[i] = {**flota[i], "nazwa": f'{flota[i]["nazwa"]} (Hermes)'}
                konta.append({**d, "nazwa": f'{d["nazwa"]} (omp)'})
        # Ten sam dostawca może mieć dwa różne konta, także gdy oba zwracają limity.
        zrodla = {"hermes": flota, "omp": omp}
        plany = {s: {d["id"]: d["plan"] for d in lista if d.get("plan")} for s, lista in zrodla.items()}
        paski = {s: [d for d in lista if d.get("okna")] for s, lista in zrodla.items()}
        return dostawcy, konta, plany, paski

    def pobierz(self, swieze: bool = False) -> dict:
        """`dostawcy`: konta floty i omp z oknami (pasek rozmowy, jak dotąd); `konta`: one i konta bez liczb, potem
        źródła opcjonalne (biegną od początku odpytania równolegle, czekanie najwyżej `czekaj_s`)."""
        with self._lock:
            teraz = time.time()
            zmiana = self._zmiana
            if self._wynik is None or self._odczyt is not zmiana or teraz - self._kiedy >= (min(self.czas_s, SWIEZE_S) if swieze else self.czas_s):
                do = time.monotonic() + self.czekaj_s
                for z in self.opcjonalne:
                    z.uruchom(swieze)
                dostawcy, konta, plany, paski = self._zapytaj()
                konta.extend(d for z in self.opcjonalne for d in z.wynik(do))
                self._wynik = {"dostawcy": dostawcy, "konta": konta, "plany": plany, "paski": paski, "czas": teraz}
                self._odczyt = zmiana
                self._kiedy = teraz
            return self._wynik


def dolacz(router, *, limity: Limity, log: Callable[[str], None] | None = None) -> None:
    """Trasa `GET /limity` na routerze wtyczki."""
    from fastapi import Request
    from fastapi.responses import JSONResponse

    log = log or (lambda _m: None)

    @router.get("/limity")
    async def limity_planow(request: Request):
        skad = (request.headers.get("sec-fetch-site") or "").strip().lower()
        if skad and skad not in ODCZYT_ZRODLA:
            log(f"jarvo-hq: odczyt odrzucony GET /limity (sec-fetch-site={skad[:20]})")
            return JSONResponse({"blad": {"kod": "csrf", "komunikat": "Odmowa odczytu: żądanie nie przyszło z panelu Jarvo.",
                                          "komunikat_en": "Read refused: the request did not come from the Jarvo dashboard."}},
                                status_code=403)
        return await asyncio.to_thread(limity.pobierz, request.query_params.get("swieze") == "1")
