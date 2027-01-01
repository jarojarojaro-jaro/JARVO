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
poprzedniego biegu, a brak programu = brak wiersza. Wynik w pamięci przez CZAS_S (źródła opcjonalne OPCJE_S), więc
wiele kart daje najwyżej jedno zapytanie na CZAS_S. `?swieze=1` (koniec tury) skraca ten czas do SWIEZE_S, a
`?swieze=2` (stuknięcie w limit, powrót do karty, „Odśwież” w Użyciu) pyta samego dostawcę: omp trzyma raport ok.
5 min, więc najpierw `omp usage invalidate`, najwyżej raz na NA_ZYWO_S. Tak samo zwykłe pytanie o konto, na którym
zostało najwyżej 20% albo minęła odnowa okna: tam reset ma być widać po minucie, a nie po pięciu.

Konto, którego dostawca chwilowo nie oddał, zostaje z ostatnimi liczbami (do ZNANE_S, z godziną odczytu `stan_z`),
także gdy to omp po nieudanym pytaniu oddał swój poprzedni raport (`fetchedAt` sprzed pytania).
Konto wylogowane, zamienione na inne albo na klucz API znika od razu (`accountsWithoutUsage` raportu omp mówi, czy
konto dalej jest zalogowane). Zużycie niższe przed odnową okna to reset użyty przed terminem (`zapisz_resety`).

Trasa: `GET /limity[?swieze=1|2]` (tylko z karty panelu: `Sec-Fetch-Site` same-origin/none) → {dostawcy: [konto floty
albo omp z oknami], konta: [każde konto], czas}; konto = {id, nazwa, plan, okna: [{id, procent, reset}], konto?,
model?, stan_z?, reset_uzyty?: {kiedy, okolo}} (`konto`: nazwa konta albo adres skrócony do dwóch znaków przed @;
`model`: gdy dostawca nie podaje liczb).
`dostawcy` zostaje dla paska rozmowy jak dotąd, `konta` pokazuje Ustawienia › Użycie. Testy: tests/test_limity_planow.py.
"""

import asyncio
import hashlib
import json
import os
import re
import shutil
import subprocess
import tempfile
import threading
import time
import urllib.error
import urllib.request
from contextlib import contextmanager
from pathlib import Path
from typing import Callable

try:
    import fcntl
except ImportError:                 # Windows: sesje omp działają tylko na POSIX, wystarcza blokada w procesie
    fcntl = None

CZAS_S = 45.0                       # świeżość odpowiedzi: widoczna karta pyta co minutę
OPCJE_S = 300.0                     # świeżość źródeł opcjonalnych (Grok, agy: osobne programy)
SWIEZE_S = 5.0                      # świeżość, gdy karta prosi o aktualny stan (`?swieze=1`)
NA_ZYWO_S = 30.0                    # najkrótsza przerwa między pytaniami samego dostawcy (`?swieze=2`)
ZNANE_S = 900.0                     # tyle żyje ostatni znany stan konta, którego dostawca chwilowo nie oddał
RAPORT_OMP_S = 360.0                # omp pyta dostawcę najrzadziej co 5 min: starszy raport to ślad po nieudanym pytaniu
PILNE_PROCENT = 80.0                # od tylu procent okna zwykłe pytanie omija pamięć omp
PILNE_PRZERWA_S = 300.0             # po nieudanym takim pytaniu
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


def _okna_konta(raport: dict) -> list[tuple[str, dict, float | None]]:
    """Okna 5 h i tygodnia całego konta (bez okien jednego modelu, `scope.tier`): [(id, amount, odnowa w sekundach)]."""
    okna: dict[str, tuple[str, dict, float | None]] = {}
    for lim in raport.get("limits") or []:
        okno = (lim.get("window") or {}) if isinstance(lim, dict) else {}
        if okno.get("id") in OKNA and not (lim.get("scope") or {}).get("tier") and _procent(lim.get("amount") or {}) is not None:
            reset = okno.get("resetsAt")
            okna.setdefault(okno["id"], (okno["id"], lim["amount"], reset / 1000 if isinstance(reset, (int, float)) and reset > 0 else None))
    return [okna[i] for i in OKNA if i in okna]


def z_raportow(dane: dict, wszystkie: bool = False, teraz: float = 0.0) -> list[dict]:
    """Raporty `omp usage --json` → dostawcy z oknami 5 h i tygodnia; dostawca bez żadnego z nich odpada, a przy
    `wszystkie` zostaje kontem bez okien (Ustawienia › Użycie). Okno, którego odnowa minęła przed `teraz`, odpada: to
    liczba z raportu sprzed odnowy."""
    dostawcy = []
    for raport in (dane or {}).get("reports") or []:
        if not isinstance(raport, dict):
            continue
        okna = [{"id": oid, "procent": _procent(ile), "reset": reset} for oid, ile, reset in _okna_konta(raport)
                if reset is None or reset > teraz]
        if not okna and not wszystkie:
            continue
        pid = str(raport.get("provider") or "")
        meta = raport.get("metadata") or {}
        plan = meta.get("subscriptionPlan")
        dostawcy.append(_konto({"id": pid, "nazwa": NAZWY.get(pid, pid), "plan": plan if isinstance(plan, str) else None,
                                "okna": okna}, konto=bez_adresu(meta.get("email"))))
    return dostawcy


# ----------------------------------------------------------------------------------- reset limitu przed terminem
# Konto może mieć zapisany reset, którego właściciel używa, kiedy chce. Każdy odczyt `omp usage --json` (panel i sesje
# omp, jeden plik) jest porównywany z poprzednim: zużycie niższe przed odnową okna = wykorzystany reset. Pierwszy
# odczyt nadrabia 7 dni z godzinowej historii omp. Nieużyte okno bywa bez godziny odnowy.
RESET_SPADEK = 5.0                  # punkty procentowe; mniejszy spadek to zaokrąglenie po stronie dostawcy
RESET_LUZ_S = 60.0                  # odnowa bywa zaokrąglona: spadek tuż przed nią jest zwykłą odnową
RESET_TEN_SAM_S = 3600.0            # dwa spadki tak blisko siebie to jeden reset widziany dwa razy
RESET_DOKLADNY_S = 300.0            # przy rzadszych odczytach chwilę resetu wyznacza początek nowego okna 5 h
RESET_PAMIEC_S = 30 * 86400.0
OKNO_S = {"5h": 5 * 3600.0, "7d": 7 * 86400.0}
HISTORIA_PONOW_S = 3600.0           # nieudany odczyt historii omp: następna próba
_ZAMEK_RESETOW = threading.Lock()


def plik_resetow(dane: Path) -> Path:
    return Path(dane) / "jarvo" / "state" / "limity-resety.json"


def skrot_konta(adres: object) -> str:
    """Konto do porównań i do pliku: skrót zamiast adresu właściciela."""
    a = str(adres or "").strip().lower()
    return hashlib.sha256(a.encode("utf-8")).hexdigest()[:12] if a else ""


def konto_omp(dane: object, limity: object = ()) -> str:
    """Skrót konta z metadanych raportu, wpisu historii albo `accountsWithoutUsage`; dostawca bez adresu e-mail ma
    identyfikator konta (czasem tylko przy oknie). "" = nie wiadomo, czyje to liczby."""
    d = dane if isinstance(dane, dict) else {}
    if d.get("email"):
        return skrot_konta(d["email"])
    zakresy = [x.get("scope") or {} for x in limity or () if isinstance(x, dict)]
    return next((skrot_konta(z[p]) for p in ("accountId", "projectId", "orgId") for z in (d, *zakresy) if z.get(p)), "")


def _konto_raportu(r: dict) -> str:
    return konto_omp(r.get("metadata"), r.get("limits"))


def _konta_w_omp(raporty: dict) -> dict[str, list[str]] | None:
    """Zalogowane konta każdego dostawcy, z liczbami i bez; None = starszy omp, który nie wymienia tych bez liczb."""
    bez = raporty.get("accountsWithoutUsage")
    if not isinstance(bez, list):
        return None
    konta: dict[str, set[str]] = {}
    for r in raporty.get("reports") or []:
        if isinstance(r, dict):
            konta.setdefault(str(r.get("provider") or ""), set()).add(_konto_raportu(r))
    for k in bez:
        if isinstance(k, dict) and k.get("type") != "api_key":
            konta.setdefault(str(k.get("provider") or ""), set()).add(konto_omp(k))
    return {d: sorted(k) for d, k in konta.items()}


def _okno_do_porownania(oid: str, amount: dict, reset: float | None) -> tuple[str, float, float] | None:
    procent = _procent(amount)
    if oid not in OKNA or procent is None or (not reset and procent):
        return None
    return oid, procent, reset or 0.0


def _odczyty_z_raportow(dane: dict) -> list[dict]:
    odczyty = []
    for r in dane.get("reports") or []:
        if not isinstance(r, dict) or not isinstance(r.get("fetchedAt"), (int, float)):
            continue
        if konto := _konto_raportu(r):            # bez tożsamości spadek zużycia może być zmianą konta
            odczyty.append({"t": r["fetchedAt"] / 1000, "dostawca": str(r.get("provider") or ""), "konto": konto,
                            "okna": [o for x in _okna_konta(r) if (o := _okno_do_porownania(*x))]})
    return odczyty


def _odczyty_z_historii(dane: dict) -> list[dict]:
    odczyty: dict[tuple, dict] = {}
    for w in dane.get("entries") or []:
        if not isinstance(w, dict) or not isinstance(w.get("recordedAt"), (int, float)):
            continue
        dostawca = str(w.get("provider") or "")
        reset, konto = w.get("resetsAt"), konto_omp(w)
        oid = str(w.get("limitId") or "").removeprefix(f"{dostawca}:")
        # W historii Codex primary może oznaczać tydzień, a secondary nawet godzinę.
        if dostawca == "openai-codex" and oid in ("primary", "secondary"):
            oid = {"7 days": "7d", "5 hours": "5h"}.get(str(w.get("windowLabel") or "").lower(), "")
        o = _okno_do_porownania(oid, w, reset / 1000 if isinstance(reset, (int, float)) else None)
        if o and konto:
            t = w["recordedAt"] / 1000
            odczyty.setdefault((t, dostawca, konto), {"t": t, "dostawca": dostawca, "konto": konto, "okna": []})["okna"].append(o)
    return sorted(odczyty.values(), key=lambda x: x["t"])


def _porownaj_odczyt(ostatnie: dict, resety: list[dict], o: dict) -> None:
    od, spadki = 0.0, []
    ostatni = max((r for r in resety if (r["dostawca"], r["konto"]) == (o["dostawca"], o["konto"])),
                  key=lambda r: r["kiedy"], default=None)
    for oid, procent, reset in o["okna"]:
        klucz = f"{o['dostawca']}/{o['konto']}/{oid}"
        p = ostatnie.get(klucz)
        if p is not None:
            if o["t"] <= p["t"]:
                continue
            if o["t"] < p["reset"] - RESET_LUZ_S and p["procent"] - procent >= RESET_SPADEK:
                od = max(od, p["t"])
                spadki.append({"id": oid, "przed": round(p["procent"]), "po": round(procent), "do": reset or None})
        # Po resecie bez terminu nowe okno potwierdza dopiero późniejszy raport.
        # Spóźniona odpowiedź ze starego okresu nie może skrócić ważności resetu.
        if ostatni and reset > o["t"] > ostatni["kiedy"]:
            for s in ostatni["okna"]:
                if s["id"] == oid and not s.get("do"):
                    s["do"] = reset
                    ostatni["do"] = _koniec_resetu(ostatni)
        ostatnie[klucz] = {"t": o["t"], "procent": procent, "reset": reset}
    if not spadki or (ostatni is not None and o["t"] - ostatni["kiedy"] < RESET_TEN_SAM_S):
        return
    kiedy, okolo = o["t"], o["t"] - od > RESET_DOKLADNY_S
    if okolo:                       # początek okna 5 h jest zaokrąglony w dół: może wypaść chwilę przed poprzednim odczytem
        poczatek = next((reset - OKNO_S[oid] for oid, _p, reset in o["okna"] if oid == "5h" and reset), None)
        if poczatek is not None and od - 600 < poczatek <= o["t"]:
            kiedy = max(poczatek, od)
    r = {"dostawca": o["dostawca"], "konto": o["konto"], "kiedy": kiedy, "okolo": okolo, "okna": spadki}
    resety.append({**r, "do": _koniec_resetu(r)})


def _koniec_resetu(r: dict) -> float:
    """Koniec okien zaczętych resetem; okno, które jeszcze nie ruszyło, liczone jest od resetu."""
    return max(s.get("do") or r["kiedy"] + OKNO_S[s["id"]] for s in r["okna"])


def _stan_resetow(plik: Path) -> dict | None:
    try:
        d = json.loads(plik.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None
    return d if isinstance(d, dict) and isinstance(d.get("ostatnie"), dict) and isinstance(d.get("resety"), list) else None


@contextmanager
def _zamek_resetow(plik: Path):
    plik.parent.mkdir(parents=True, exist_ok=True)
    with _ZAMEK_RESETOW, open(plik.with_suffix(".lock"), "a") as f:
        if fcntl is not None:
            fcntl.flock(f, fcntl.LOCK_EX)
        yield


def _podmien(plik: Path, tresc: str) -> None:
    fd, tmp = tempfile.mkstemp(prefix=".limity-resety.", suffix=".tmp", dir=plik.parent)
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as f:
            f.write(tresc)
        for i in range(10):
            try:
                os.replace(tmp, plik)
                break
            except PermissionError:               # Windows: ktoś właśnie czyta ten plik
                if os.name != "nt" or i == 9:
                    raise
                time.sleep(0.05)
    except BaseException:
        Path(tmp).unlink(missing_ok=True)
        raise


def zapisz_resety(plik: Path, raporty: dict, historia: Callable[[], dict | None]) -> list[dict]:
    """Nowy odczyt `omp usage --json` do pliku; wynik: resety zalogowanych kont. `historia` jest potrzebna raz (potrafi
    trwać kilkadziesiąt sekund, więc poza blokadą), a po nieudanym odczycie co HISTORIA_PONOW_S: `pierwsze` to odczyty
    limitów z chwili, od której porównujemy na bieżąco. Błąd zapisu nie zabiera odczytu limitów."""
    nowe, konta, teraz = _odczyty_z_raportow(raporty), _konta_w_omp(raporty), time.time()
    stan = _stan_resetow(plik)
    if stan is None and not nowe:
        return []
    zalegla = stan.get("historia") if stan else None
    if not zalegla and not (stan or {}).get("historia_codex"):
        zalegla = {"po": 0.0, "pierwsze": nowe}
    h = historia() if zalegla and teraz >= zalegla["po"] else None
    dawne = _odczyty_z_historii(h) if h is not None else None
    try:
        with _zamek_resetow(plik):
            stan = _stan_resetow(plik) or {"ostatnie": {}, "resety": [], "historia": zalegla}
            przed = json.dumps(stan, ensure_ascii=False)
            if not stan.get("historia_codex") and not stan.get("historia"):
                stan["historia"] = zalegla
            ostatnie, resety = stan["ostatnie"], stan["resety"]
            for o in nowe:
                _porownaj_odczyt(ostatnie, resety, o)
            if konta is not None:
                stan["konta"] = konta
            if stan.get("historia") and dawne is not None:
                z_historii: list[dict] = []
                razem: dict = {}
                for o in sorted(dawne + stan["historia"]["pierwsze"], key=lambda x: x["t"]):
                    _porownaj_odczyt(razem, z_historii, o)
                resety += [r for r in z_historii if not any(
                    (x["dostawca"], x["konto"]) == (r["dostawca"], r["konto"]) and abs(x["kiedy"] - r["kiedy"]) < RESET_TEN_SAM_S
                    for x in resety)]
                stan["historia"] = None
                stan["historia_codex"] = True
            elif stan.get("historia") and teraz >= stan["historia"]["po"]:
                stan["historia"]["po"] = teraz + HISTORIA_PONOW_S
            stan["resety"] = [r for r in resety if teraz - r["kiedy"] < RESET_PAMIEC_S]
            stan["ostatnie"] = {k: p for k, p in ostatnie.items() if teraz - p["t"] < RESET_PAMIEC_S}
            if (tresc := json.dumps(stan, ensure_ascii=False)) != przed or not plik.exists():
                _podmien(plik, tresc)
    except OSError:
        pass
    return _resety_zalogowanych(stan)


def _resety_zalogowanych(stan: dict | None) -> list[dict]:
    """Reset konta wylogowanego albo zamienionego na inne nie dotyczy już nikogo."""
    if not stan:
        return []
    konta = stan.get("konta")
    return [r for r in stan["resety"] if konta is None or r["konto"] in konta.get(r["dostawca"], ())]


def wczytaj_resety(plik: Path) -> list[dict]:
    return _resety_zalogowanych(_stan_resetow(plik))


def biezace_resety(plik: Path, teraz: float) -> list[tuple[str, int, dict]]:
    """Trwające resety do linii modelu i `jarvo stan flota`: [(dostawca, ile kont ma u niego omp, reset)]."""
    stan = _stan_resetow(plik)
    resety = _resety_zalogowanych(stan)
    return [(d, len((stan.get("konta") or {}).get(d) or [""]), r) for d in sorted({r["dostawca"] for r in resety})
            if (r := aktualny_reset(resety, d, teraz))]


def aktualny_reset(resety: list[dict], dostawca: str, teraz: float, konto: str | None = None) -> dict | None:
    """Ostatni reset konta, dopóki trwa okno, które zaczął; `konto` None = dowolne konto dostawcy."""
    pasuje = [r for r in resety if r["dostawca"] == dostawca and teraz < r["do"] and konto in (None, r["konto"])]
    return max(pasuje, key=lambda r: r["kiedy"], default=None)


def opis_resetu(r: dict) -> str:
    """„reset wykorzystany 24.12, ok. 02:10” do linii modelu sesji omp i `jarvo stan flota`."""
    return time.strftime(f"reset wykorzystany %d.%m, {'ok. ' if r['okolo'] else ''}%H:%M", time.localtime(r["kiedy"]))


# ----------------------------------------------------------------------------------------------- konta floty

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
    import inspect

    from agent.account_usage import fetch_account_usage
    if "on_error" not in inspect.signature(fetch_account_usage).parameters:      # starszy Hermes: błąd wygląda jak brak konta
        return fetch_account_usage(dostawca_id)
    bledy: list[BaseException] = []
    stan = fetch_account_usage(dostawca_id, on_error=bledy.append)
    if stan is None and bledy:
        raise bledy[0]
    return stan


def z_hermesa(dostawca_id: str, konto: Callable = _konto_hermesa, bledy: list | None = None) -> list[dict]:
    """Konto, do którego właściciel zalogował mózg w panelu (np. ChatGPT kodem urządzenia, `openai-codex`): okna 5 h
    i tygodnia z odpowiedzi dostawcy. 30.11 u pierwszej osoby spoza nas pasek był pusty, bo znał tylko Command Code
    i konta z omp. Dostawca bez limitów w Hermesie albo błąd = pusta lista; `bledy` dostaje błąd odczytu konta, które
    jest zalogowane."""
    try:
        stan = konto(dostawca_id)
    except ImportError:                       # bez Hermesa nie ma jego kont
        return []
    except Exception as exc:                  # noqa: BLE001 - źródło pomocnicze
        if bledy is not None:
            bledy.append(exc)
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
    na innym dostawcy (z oknami albo z błędem odczytu)."""
    dostawca_id = str(dostawca(profil)[0] or "")
    bledy: list[Exception] = []
    chatgpt = z_hermesa("openai-codex", konto, bledy) if dostawca_id != "openai-codex" else []
    if bledy:
        chatgpt = [{**_bez_liczb("openai-codex")[0], "blad_odczytu": "API"}]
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


def _z_ostatnio_znanymi(znane: dict, konta: list[tuple], nie_oddane: Callable[[tuple], bool], teraz: float) -> list[dict]:
    """Konta tego odczytu, a za nimi te, których dostawca teraz nie oddał (`nie_oddane(klucz)`), z ostatnim stanem
    sprzed najwyżej ZNANE_S. Okno, którego odnowa już minęła, nie wraca: jego liczba byłaby nieprawdą. `konta`:
    [(klucz konta, wiersz)]; `znane` {klucz: (kiedy, wiersz)} zmienia się w miejscu."""
    swieze = {k: (w.get("stan_z") or teraz, w) for k, w in konta if w.get("okna")}
    wynik = list(konta)
    for klucz, (kiedy, stary) in list(znane.items()):
        if klucz in swieze:
            continue
        if teraz - kiedy >= ZNANE_S or not nie_oddane(klucz):
            del znane[klucz]
            continue
        okna = [o for o in stary["okna"] if o.get("reset") is None or o["reset"] > teraz]
        if not okna:
            continue
        i = next((i for i, (k, _w) in enumerate(wynik) if k == klucz), None)
        blad = {} if i is None else {p: wynik[i][1][p] for p in ("blad", "blad_odczytu") if p in wynik[i][1]}
        wiersz = (klucz, {**stary, "okna": okna, "stan_z": kiedy, **blad})
        if i is None:
            wynik.append(wiersz)
        else:
            wynik[i] = wiersz
    znane.update(swieze)
    return [w for _k, w in wynik]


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
    """Ostatnia odpowiedź źródeł w pamięci; jedno odpytanie naraz (równoległe karty czekają na ten sam wynik).
    `dane`: korzeń danych (plik rozpoznanych resetów), None = bez rozpoznawania."""

    def __init__(self, program: Callable[[], str | None] = program_omp, czas_s: float = CZAS_S,
                 flota: Callable[[], list[dict]] | None = None, opcjonalne: tuple | list | None = None,
                 czekaj_s: float = OPCJA_CZEKAJ_S, dane: Path | None = None):
        self.program, self.czas_s, self.flota, self.czekaj_s = program, czas_s, flota, czekaj_s
        self.dane = dane
        self.opcjonalne = [WTle(f) for f in (OPCJONALNE if opcjonalne is None else opcjonalne)]
        self._lock = threading.Lock()
        self._wynik: dict | None = None
        self._zmiana = self._odczyt = None
        self._kiedy = self._opcje = 0.0
        self._zywo: dict[str, float] = {}         # dostawca ("" = wszyscy) → kiedy pytanie ominęło pamięć omp
        self._pilne: dict[str, float] = {}        # dostawca, którego konto trzeba pytać na żywo → od kiedy wolno
        self._znane_floty: dict = {}
        self._znane_omp: dict = {}

    def _omp_usage(self, *argumenty: str) -> bytes | None:
        """Wyjście `omp usage …` zakończonego kodem 0; brak programu, błąd albo przekroczony czas = None."""
        omp = self.program()
        if not omp:
            return None
        try:
            p = subprocess.run([omp, "usage", *argumenty], capture_output=True, timeout=LIMIT_S, check=False,
                               stdin=subprocess.DEVNULL, creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
        except (OSError, subprocess.SubprocessError):
            return None
        return p.stdout if p.returncode == 0 else None

    def _omp_json(self, *argumenty: str) -> dict | None:
        try:
            d = json.loads(self._omp_usage(*argumenty) or b"")
        except ValueError:
            return None
        return d if isinstance(d, dict) else None

    def _omp(self) -> list[dict]:
        if not self.program():
            self._znane_omp.clear()
            return []
        dane = self._omp_json("--json")
        teraz = time.time()
        if dane is None:                          # cały odczyt się nie udał: każde konto z ostatnim stanem
            return _z_ostatnio_znanymi(self._znane_omp, [], lambda _k: True, teraz)
        raporty = [r for r in dane.get("reports") or [] if isinstance(r, dict)]
        konta = z_raportow({"reports": raporty}, wszystkie=True, teraz=teraz)
        klucze = [(k["id"], _konto_raportu(r)) for k, r in zip(konta, raporty)]
        self._wiek_raportow(raporty, konta, teraz)
        if self.dane is not None:
            resety = zapisz_resety(plik_resetow(self.dane), dane,
                                   lambda: self._omp_json("--history", "--json", "--days", "7"))
            for konto, (dostawca, kto) in zip(konta, klucze):
                if r := aktualny_reset(resety, dostawca, teraz, kto):
                    konto["reset_uzyty"] = {"kiedy": r["kiedy"], "okolo": r["okolo"]}
        # omp wymienia zalogowane konta, których dostawca nie oddał; konta spoza raportu i tej listy już nie ma
        obecne = {k for k, konto in zip(klucze, konta) if not konto["okna"]}
        zalogowane = _konta_w_omp(dane)
        if zalogowane is not None:                # bez tożsamości konta nie wiadomo, czy to dalej to samo
            obecne = {k for k in obecne | {(d, kto) for d, lista in zalogowane.items() for kto in lista} if k[1]}
        else:                                     # starszy omp bez tej listy: ustępuje tylko innemu kontu tego dostawcy
            inne = {k["id"] for k in konta if k["okna"]}
            obecne |= {k for k in self._znane_omp if k[0] not in inne}
        return _z_ostatnio_znanymi(self._znane_omp, list(zip(klucze, konta)), obecne.__contains__, teraz)

    def _wiek_raportow(self, raporty: list[dict], konta: list[dict], teraz: float) -> None:
        """omp po nieudanym pytaniu oddaje swój poprzedni raport i kod 0: taki stan ma godzinę, a po ZNANE_S nie jest
        już stanem konta. Zbiera też dostawców, których następne zwykłe pytanie ma ominąć pamięć omp."""
        pilne = {}
        for r, konto in zip(raporty, konta):
            odczyt = r["fetchedAt"] / 1000 if isinstance(r.get("fetchedAt"), (int, float)) else teraz
            pytane = max(self._zywo.get("", 0.0), self._zywo.get(konto["id"], 0.0))
            nieudane = odczyt < pytane - 5
            if konto["okna"] and (nieudane or teraz - odczyt >= RAPORT_OMP_S):
                konto.update({"stan_z": odczyt} if teraz - odczyt < ZNANE_S else {"okna": []})
            # Zaplanuj odczyt na pierwsze odświeżenie po odnowie. W przeciwnym
            # razie dopiero wygasły raport z pamięci uruchomiłby kolejne pytanie.
            for _, ile, reset in _okna_konta(r):
                od = 0.0 if (_procent(ile) or 0) >= PILNE_PROCENT else reset
                if od is not None:
                    if nieudane:
                        od = max(od, pytane + PILNE_PRZERWA_S)
                    pilne[konto["id"]] = min(pilne.get(konto["id"], od), od)
        self._pilne = pilne

    def _konta_floty(self) -> list[dict]:
        if not self.flota:
            return []
        try:
            flota = self.flota()
        except Exception:                         # noqa: BLE001 - źródło pomocnicze: błąd = ostatni znany stan
            return _z_ostatnio_znanymi(self._znane_floty, [], lambda _k: True, time.time())
        # dostawca dalej podpięty, ale bez liczb = odczyt się nie udał; zmiana dostawcy albo klucza zabiera stary stan
        obecne = {k["id"] for k in flota if not k.get("okna")}
        return _z_ostatnio_znanymi(self._znane_floty, [(k["id"], k) for k in flota], obecne.__contains__, time.time())

    def po_zapisie(self) -> None:
        # Zapis nie czeka na sieć. Odczyt rozpoczęty przed zmianą nie zapełni pamięci dla nowego konta.
        self._zmiana = object()

    def _zapytaj(self) -> tuple[list[dict], list[dict], dict, dict]:
        """Dostawcy paska oraz wszystkie konta widoczne w Ustawieniach."""
        flota = self._konta_floty()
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
                    if "stan_z" not in d or "stan_z" not in flota[i]:
                        konta[i].pop("stan_z", None)    # te same liczby potwierdził świeży odczyt drugiej drogi
                    continue
                konta[i] = {**flota[i], "nazwa": f'{flota[i]["nazwa"]} (Hermes)'}
                konta.append({**d, "nazwa": f'{d["nazwa"]} (omp)'})
        # Ten sam dostawca może mieć dwa różne konta, także gdy oba zwracają limity.
        zrodla = {"hermes": flota, "omp": omp}
        plany = {s: {d["id"]: d["plan"] for d in lista if d.get("plan")} for s, lista in zrodla.items()}
        paski = {s: [d for d in lista if d.get("okna")] for s, lista in zrodla.items()}
        return dostawcy, konta, plany, paski

    def pobierz(self, swieze: bool = False, na_zywo: bool = False) -> dict:
        """`dostawcy`: konta floty i omp z oknami (pasek rozmowy, jak dotąd); `konta`: one i konta bez liczb, potem
        źródła opcjonalne. `na_zywo`: omp pyta dostawcę od nowa zamiast podać swój raport sprzed kilku minut."""
        with self._lock:
            teraz = time.time()
            na_zywo = na_zywo and teraz - self._zywo.get("", 0.0) >= NA_ZYWO_S
            prog = min(self.czas_s, SWIEZE_S) if swieze else self.czas_s
            if self._odczyt is self._zmiana and (na_zywo or self._wynik is None or teraz - self._kiedy >= prog):
                self._odpytaj(swieze or na_zywo, na_zywo)
            while self._odczyt is not self._zmiana:      # konto albo klucz zmienione przed odczytem lub w jego trakcie
                self._odpytaj(True, True)
            return self._wynik

    def _odpytaj(self, swieze: bool, na_zywo: bool) -> None:
        teraz, zmiana = time.time(), self._zmiana
        if self._odczyt is not zmiana:                   # ostatnie znane stany należą do poprzedniego konta
            self._znane_floty.clear()
            self._znane_omp.clear()
        do = time.monotonic() + self.czekaj_s
        if swieze or teraz - self._opcje >= OPCJE_S:     # biegną równolegle, odpowiedź czeka najwyżej `czekaj_s`
            self._opcje = teraz
            for z in self.opcjonalne:
                z.uruchom(swieze)
        if na_zywo:
            self._zywo = {"": teraz}
            self._omp_usage("invalidate")
        else:
            for d, od in self._pilne.items():
                if teraz >= max(od, max(self._zywo.get("", 0.0), self._zywo.get(d, 0.0)) + NA_ZYWO_S):
                    self._zywo[d] = teraz
                    self._omp_usage("invalidate", "--provider", d)
        dostawcy, konta, plany, paski = self._zapytaj()
        konta.extend(d for z in self.opcjonalne for d in z.wynik(do))
        self._wynik = {"dostawcy": dostawcy, "konta": konta, "plany": plany, "paski": paski, "czas": teraz}
        self._odczyt, self._kiedy = zmiana, time.time()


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
        swieze = request.query_params.get("swieze")
        return await asyncio.to_thread(limity.pobierz, swieze in ("1", "2"), swieze == "2")
