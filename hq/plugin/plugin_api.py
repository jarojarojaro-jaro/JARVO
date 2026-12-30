"""Jarvo HQ: trasy backendu pluginu dashboardu Hermesa (montowane pod /api/plugins/jarvo-hq/).

Działa w procesie dashboardu (za jego uwierzytelnianiem). Czyta stan z hq_core (tylko odczyt),
a rozmowy z agentami przekazuje do API gatewaya (`/p/<profil>/api/sessions/...`) z kluczem profilu
czytanym po stronie serwera, więc przeglądarka nigdy nie widzi kluczy.
"""

from __future__ import annotations

import asyncio
import importlib.util
import io
import json
import math
import os
import re
import sys
import shutil
import sqlite3
import threading
import time
from collections.abc import Mapping
from pathlib import Path
from typing import Any

import httpx
from fastapi import APIRouter, HTTPException, Request
from fastapi.responses import FileResponse, JSONResponse, Response, StreamingResponse

_HERE = Path(__file__).resolve().parent


def _load(name: str, file: str):
    # plik obok, pod unikalną nazwą (dashboard ładuje pluginy po ścieżce, bez pakietu)
    spec = importlib.util.spec_from_file_location(name, _HERE / file)
    mod = importlib.util.module_from_spec(spec)
    sys.modules[name] = mod
    spec.loader.exec_module(mod)
    return mod


# przenośne pomocniki (podprocesy w wątkach, blokada, ACL) i ścieżki danych (alias /opt/data) przed hq_core,
# który z nich korzysta; reszta modułów bierze te same z sys.modules
przenosne = _load("jarvo_hq_przenosne", "przenosne.py")
sciezki = _load("jarvo_hq_sciezki", "sciezki.py")
core = _load("jarvo_hq_core", "hq_core.py")
# ochrona zapisu (CSRF): każda trasa POST tego routera dostaje ochrona.wymagaj_zapisu (ochrona.Trasa);
# ten sam plik jedzie do wtyczki jarvo-wiedza (scripts/build.py)
ochrona = _load("jarvo_hq_ochrona", "ochrona.py")
router = APIRouter(route_class=ochrona.Trasa)


def _start_key_sharing() -> None:
    """Wspólne klucze floty na żywo: klucz dostawcy dodany w dashboardzie (profil „default”) trafia
    do wszystkich agentów bez restartu. Szczegóły i zasady: share_keys.py obok."""
    path = _HERE / "share_keys.py"
    if not path.exists() or os.environ.get("JARVO_SHARE_KEYS", "1") == "0":
        return
    import threading

    spec = importlib.util.spec_from_file_location("jarvo_share_keys", path)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    threading.Thread(target=mod.watch, args=(core.HOME,), name="jarvo-share-keys", daemon=True).start()


try:
    _start_key_sharing()
except Exception as _exc:  # plugin działa dalej, klucze zsynchronizuje najbliższe wdrożenie
    print(f"jarvo-hq: wspólne klucze nieaktywne: {_exc}", file=sys.stderr)

HOME = core.HOME
FLEET_FILE = _HERE / "fleet.json"
SESSIONS_FILE = core.JARVO_DIR / "state" / "hq-sessions.json"
API_BASE = _load("jarvo_hq_brama", "brama.py").adres_api(HOME)
ROOTS = core.Roots()
_cache: dict[str, tuple[float, object]] = {}


def _cached(key: str, ttl: float, fn):
    hit = _cache.get(key)
    now = time.monotonic()
    if hit and now - hit[0] < ttl:
        return hit[1]
    val = fn()
    _cache[key] = (now, val)
    return val


def _fleet() -> list[dict]:
    return _cached("fleet", 30, lambda: core.load_fleet(FLEET_FILE))


def _agent(name: str) -> dict:
    a = next((a for a in _fleet() if a["name"] == name), None)
    if not a:
        raise HTTPException(404, f"Nie ma agenta {name!r} we flocie")
    return a


def _plik_odpowiedz(p: Path, download: bool, lekka: Path | None = None) -> FileResponse:
    kind = core.KIND_BY_EXT.get(p.suffix.lower(), "other")
    headers = {
        "X-Content-Type-Options": "nosniff",
        # treści od agentów (HTML, SVG, PDF) oglądamy w izolacji od sesji dashboardu
        "Content-Security-Policy": "sandbox; default-src 'none'; img-src 'self' data:; style-src 'unsafe-inline'; media-src 'self'",
        "Cache-Control": "private, max-age=30",
    }
    media = None
    if kind in ("text", "html"):
        media = "text/plain; charset=utf-8"          # HTML jako tekst: podgląd kodu, bez wykonywania
    nazwa = p.with_suffix(".mp4").name if lekka else p.name
    return FileResponse(lekka or p, media_type=media, headers=headers,
                        filename=nazwa if download else None,
                        content_disposition_type="attachment" if download else "inline")


# bilet na jeden plik (bilety.py): film, dźwięk i pobranie idą prosto do przeglądarki, kawałkami, bez klucza sesji
bilety = _load("jarvo_hq_bilety", "bilety.py")
BILETY = bilety.Bilety()


async def _plik_z_biletu(numer: str, download: bool) -> Response:
    """Plik z biletu, sprawdzany przy każdym odczycie: dalej w katalogach floty i dalej ten sam po rozwiązaniu
    dowiązań, a lżejsza wersja tylko, gdy film się od jej zrobienia nie zmienił."""
    wydany = BILETY.plik(numer)

    def sprawdz() -> tuple[Path, Path | None] | None:
        p = core.safe_path(wydany[0], ROOTS) if wydany else None
        if p is None or str(p) != wydany[0]:
            return None
        return p, wydany[1] if wydany[1] and LEKKIE.gotowa(p) == wydany[1] else None

    plik = await asyncio.to_thread(sprawdz)
    if plik is None:
        return trasy_rozmow.blad(404, "bilet", "Link do pliku wygasł. Otwórz plik jeszcze raz.",
                                 "This file link expired. Open the file again.")
    return _plik_odpowiedz(plik[0], download, plik[1])


BILETY.odpowiedz = _plik_z_biletu


@router.get("/file")
async def file(path: str = "", download: bool = False, bilet: str = ""):
    if bilet:                      # zwykle odpowiada już bilety.Wpust; tu tylko z sesją, gdy nie dał się podpiąć
        return await _plik_z_biletu(bilet, download)
    p = core.safe_path(path, ROOTS)
    if p is None:
        raise HTTPException(404, "Plik poza katalogami floty albo nie istnieje")
    return _plik_odpowiedz(p, download)


@router.post("/file/bilet")
async def file_bilet(request: Request):
    """{path, oryginal?} → {bilet}: adres `/file?bilet=…` na ten plik. Film dostaje lżejszą wersję, gdy jest gotowa;
    bez niej (albo z `oryginal`) idzie plik z dysku, a lżejsza powstaje w tle na następny raz."""
    body = await request.json()

    def wybierz() -> tuple[Path, Path | None] | None:
        p = core.safe_path(str(body.get("path") or ""), ROOTS)
        if p is None or body.get("oryginal") or ed.media_kind(p) != "video":
            return p and (p, None)
        lekka = LEKKIE.gotowa(p)
        if lekka is None:
            LEKKIE.zlec(str(p))
        return p, lekka

    plik = await asyncio.to_thread(wybierz)
    if plik is None:
        return trasy_rozmow.blad(404, "brak_pliku", "Plik poza katalogami floty albo nie istnieje",
                                 "The file is outside the fleet folders or does not exist")
    return {"bilet": BILETY.wydaj(str(plik[0]), plik[1])}


@router.get("/file/wersje")
async def file_wersje(path: str):
    """Rozmiar oryginału i lżejszej wersji filmu (None, gdy jej nie ma) do menu „Pobierz oryginał”."""
    def zmierz() -> dict | None:
        p = core.safe_path(path, ROOTS)
        if p is None:
            return None
        lekka = LEKKIE.gotowa(p)
        return {"oryginal": p.stat().st_size, "lekka": lekka.stat().st_size if lekka else None}

    try:
        wynik = await asyncio.to_thread(zmierz)
    except OSError:                # zniknął między sprawdzeniem a pomiarem
        wynik = None
    if wynik is None:
        raise HTTPException(404, "Plik poza katalogami floty albo nie istnieje")
    return wynik


# ------------------------------------------------------------------ edytor filmów
# Montaż robi przeglądarka (podgląd, oś czasu), a tu tylko: opis plików, zapis projektu obok filmu
# i eksport jednym przebiegiem ffmpeg w tle (jedno zadanie naraz, postęp z `-progress`).
ed = _load("jarvo_hq_edytor", "edytor.py")
anim = _load("jarvo_hq_animacja", "animacja.py")
_edit = sys.modules.setdefault("jarvo_hq_edit_state", type(sys)("jarvo_hq_edit_state"))
if not hasattr(_edit, "jobs"):
    _edit.jobs = {}


def _media_path(raw: str) -> Path | None:
    p = core.safe_path(raw, ROOTS)
    return p if p is not None and ed.media_kind(p) else None


# lżejsze wersje oddanych filmów (lekka.py); `_oddane_filmy` woła silnik po odpowiedzi agenta i oś floty po karcie
LEKKIE = _load("jarvo_hq_lekka", "lekka.py").Lekkie(
    core.JARVO_DIR / "state" / "filmy", film=_media_path, ed=ed, popen=przenosne.popen, log=lambda linia: _log_hq(linia))


def _oddane_filmy(wpis: Mapping) -> None:
    """Skończona praca na osi floty: filmy z wyniku i z załączników karty kanbana."""
    LEKKIE.z_odpowiedzi(wpis["wynik_pelny"])
    if not str(wpis["id"]).startswith("k:"):
        return
    conn = core._connect_ro(HOME / "kanban.db")
    if conn is None:
        return
    try:
        for r in conn.execute("SELECT stored_path FROM task_attachments WHERE task_id = ?", (wpis["id"][2:],)):
            LEKKIE.z_odpowiedzi(f"MEDIA:{r['stored_path']}")
    except sqlite3.Error:          # tablica zajęta: film dostanie lżejszą wersję przy otwarciu
        pass
    finally:
        conn.close()


_probe_cache: dict[tuple, dict] = {}


def _probe(p: Path) -> dict:
    """ffprobe raz na wersję pliku (ścieżka, mtime, rozmiar): edytor przy otwarciu i przeładowaniu bada do 60 mediów."""
    st = p.stat()
    key = (str(p), st.st_mtime_ns, st.st_size)
    if key not in _probe_cache:
        if len(_probe_cache) > 512:
            _probe_cache.clear()
        _probe_cache[key] = ed.probe(p)
    return _probe_cache[key]


_tlo_cache: dict[tuple, float | None] = {}


async def _tlo(src: Path, a: float = 0.0, d: float = ed.SZUM_MAX) -> float | None:
    """Tło nagrania (dB) pod czysty głos: pomiar raz na wersję pliku i zakres (edytor.szum_cmd)."""
    st = src.stat()
    key = (str(src), st.st_mtime_ns, st.st_size, round(a), round(d))
    if key not in _tlo_cache:
        if len(_tlo_cache) > 256:
            _tlo_cache.clear()
        code, log = await _proc(*ed.szum_cmd(src, ed.tools()["ffmpeg"] or "ffmpeg", a, d), timeout=300)
        _tlo_cache[key] = ed.szum_z_logu(log) if code == 0 else None
    return _tlo_cache[key]


def _media_entry(p: Path) -> dict:
    info = _probe(p)
    return {"path": p.as_posix(), "name": p.name, "kind": ed.media_kind(p), "size": p.stat().st_size,
            "mtime": p.stat().st_mtime, **{k: info.get(k) for k in ("duration", "w", "h", "fps", "audio", "vcodec", "hdr")}}


def _otworz_projekt(pp: Path) -> tuple[dict | None, float]:
    """Treść i czas z tego samego pliku, nawet jeśli w trakcie odczytu ktoś zastąpił go innym."""
    try:
        with pp.open(encoding="utf-8") as f:
            projekt = json.load(f)
            if not isinstance(projekt, dict):
                raise ValueError
            return projekt, os.fstat(f.fileno()).st_mtime
    except FileNotFoundError:
        return None, 0.0
    except (OSError, ValueError) as exc:
        raise HTTPException(503, "Nie udało się odczytać projektu. Plik pozostał bez zmian. / "
                                 "Could not read the project. The file was left unchanged.") from exc


@router.get("/edit/info")
async def edit_info(path: str):
    """Film do edycji: jego parametry, zapisany projekt (jeśli jest) i media z tego samego katalogu."""
    p = _media_path(path)
    if p is None or ed.media_kind(p) != "video":
        raise HTTPException(404, "Film poza katalogami floty albo nie istnieje")
    t = ed.tools()
    if not t["ffprobe"]:
        raise HTTPException(503, "Brak ffprobe: edytor potrzebuje ffmpeg")

    def gather():
        # pliki robocze kontroli (qa-*.jpg, arkusze, zrzuty telefonu) to nie materiał filmu: lista ich nie pokazuje
        sib = []
        for x in p.parent.iterdir():
            if x.name.startswith(".") or not ed.media_kind(x) or ed.plik_roboczy(x):
                continue
            try:
                if x.is_file():
                    sib.append((-x.stat().st_mtime, x))
            except OSError:             # sąsiad zniknął w trakcie (render obok): wypada z listy
                continue
        media = []
        for _czas, x in sorted(sib)[:60]:
            try:
                media.append(_media_entry(x))
            except OSError:
                continue
        proj, mtime = _otworz_projekt(ed.project_path(p))
        subs = sorted((x.as_posix() for x in p.parent.glob("*.srt") if x.is_file()), key=lambda x: x.lower())[:30]
        # zmiany Wideografa bez fragmentów przed i po: te przychodzą dla jednej zmiany z GET /edit/zmiana
        return {"file": _media_entry(p), "media": media, "project": proj, "ffmpeg": bool(t["ffmpeg"]),
                "stt": bool(t["stt"]), "earshot": _wideo_skrypt("projekt.py") is not None and _earshot_dostepny(),
                "subs": subs, "project_mtime": mtime,
                "zmiany": [ed.zmiana_na_liste(z) for z in ed.zmiany_wczytaj(p)]}

    return await asyncio.to_thread(gather)


@router.get("/edit/maska")
async def edit_maska(path: str):
    """Sylwetki osoby do typografii „za osobą” (Wideograf: maska.py): indeks klatek i katalog. Edytor sam porównuje
    klucz osi (maskaKlucz) z bieżącym projektem, więc po zmianie klipów nie użyje nieaktualnych sylwetek."""
    p = _media_path(path)
    if p is None or ed.media_kind(p) != "video":
        raise HTTPException(404, "Film poza katalogami floty")

    def read():
        try:
            idx = json.loads((ed.maska_dir(p) / "indeks.json").read_text(encoding="utf-8"))
        except (OSError, ValueError):
            return {}
        if not isinstance(idx, dict):
            return {}
        return {"dir": str(ed.maska_dir(p)), "klucz": str(idx.get("klucz") or ""), "fps": idx.get("fps"),
                "klatki": [k for k in idx.get("klatki") or [] if isinstance(k, int)][:100000]}

    return await asyncio.to_thread(read)


@router.get("/edit/media")
async def edit_media(path: str):
    """Opis jednego pliku (np. muzyka wysłana z dysku przez czat)."""
    p = _media_path(path)
    if p is None:
        raise HTTPException(404, "Plik poza katalogami floty albo to nie wideo, obraz ani dźwięk")
    return await asyncio.to_thread(_media_entry, p)


# ------------------------------------------------------------------ edytor: menu Audio
# Biblioteka CC0 obok wtyczki (hqbuild kopiuje hq/web/dzwieki), w repo hq/web/dzwieki. Każde dodanie zapisuje plik
# obok filmu (dzwieki/, lektor/), więc eksport i Wideograf (projekt.py) widzą zwykłe pliki z katalogów floty.
DZWIEKI = next((d for d in (_HERE / "dzwieki", _HERE.parent / "web" / "dzwieki") if (d / "katalog.json").is_file()), None)
NAGRANIE_MAX = 60 * 2**20


def _film(raw: str) -> Path:
    p = _media_path(raw)
    if p is None or ed.media_kind(p) != "video":
        raise HTTPException(404, "Film poza katalogami floty")
    return _do_zapisu(p)


def _wideo_skrypt(name: str) -> Path | None:
    """Skrypt Wideografa (lektor: film.py): z zainstalowanego profilu, a w repo z profiles/jarvo-wideo."""
    for d in (core.HOME / "profiles" / "jarvo-wideo" / "scripts", _HERE.parents[1] / "profiles" / "jarvo-wideo" / "scripts"):
        if (d / name).is_file():
            return d / name
    return None


def _earshot_dostepny() -> bool:
    """Czy w tej instalacji jest opcjonalny dodatek earshot (jak narzedzia.py i projekt.py)."""
    domyslny = (Path(os.environ["JARVO_ROOT"]).expanduser() / "program" / "narzedzia-floty"
                if os.environ.get("JARVO_ROOT") else Path.home() / ".cache" / "jarvo-narzedzia")
    root = Path(os.environ.get("JARVO_NARZEDZIA") or domyslny)
    py = root / "venv-earshot" / ("Scripts/python.exe" if os.name == "nt" else "bin/python")
    return py.is_file() and (root / "earshot" / "earshot" / "forge" / "sfx.py").is_file()


@router.get("/edit/dzwieki")
async def edit_dzwieki():
    """Katalog biblioteki dźwięków: kategorie, efekty i podkłady (CC0)."""
    return await asyncio.to_thread(ed.dzwieki_katalog, DZWIEKI)


@router.get("/edit/dzwiek-plik")
async def edit_dzwiek_plik(id: str):
    """Plik z biblioteki do odsłuchu przed dodaniem."""
    hit = ed.dzwiek_plik(DZWIEKI, id)
    if not hit:
        raise HTTPException(404, "Nie ma takiego dźwięku w bibliotece")
    return FileResponse(hit[1], media_type="audio/mpeg", headers={"Cache-Control": "private, max-age=86400"})


@router.post("/edit/dzwiek")
async def edit_dzwiek(request: Request):
    """Dźwięk z biblioteki → kopia w <katalog filmu>/dzwieki/ → opis pliku do dodania na oś."""
    body = await request.json()
    film = _film(str(body.get("path") or ""))
    try:
        dest = await asyncio.to_thread(ed.dzwiek_do_filmu, DZWIEKI, str(body.get("id") or ""), film)
    except ed.ProjectError as exc:
        raise HTTPException(404, str(exc))
    return await asyncio.to_thread(_media_entry, dest)


@router.get("/edit/muzyka")
async def edit_muzyka():
    """Muzyka ze skarbca (knowledge/wideo/muzyka i knowledge/brands/<marka>/muzyka): ta sama, którą bierze film.py."""
    def zbierz():
        kn = core.JARVO_DIR / "knowledge"
        dirs = [("", kn / "wideo" / "muzyka")] + [(b.name, b / "muzyka") for b in sorted((kn / "brands").glob("*")) if b.is_dir()]
        out = []
        for marka, d in dirs:
            if not d.is_dir():
                continue
            for f in sorted(d.rglob("*"))[:200]:
                if f.is_file() and ed.media_kind(f) == "audio" and core.safe_path(str(f), ROOTS):
                    out.append({**_media_entry(f), "marka": marka})
                if len(out) >= 60:
                    return out
        return out
    return {"muzyka": await asyncio.to_thread(zbierz)}


@router.post("/edit/wyodrebnij")
async def edit_wyodrebnij(request: Request):
    """Dźwięk innego filmu (albo klipu z osi) jako osobny plik audio w <katalog filmu>/dzwieki/."""
    body = await request.json()
    film = _film(str(body.get("path") or ""))
    src = _media_path(str(body.get("src") or ""))
    if src is None or ed.media_kind(src) != "video":
        raise HTTPException(404, "Źródło poza katalogami floty albo to nie film")
    info = await asyncio.to_thread(_probe, src)
    if not info.get("audio"):
        raise HTTPException(400, "Ten film nie ma dźwięku")
    t = ed.tools()
    if not t["ffmpeg"]:
        raise HTTPException(503, "Brak ffmpeg")
    dest = ed.wyodrebnij_cel(film, src)
    if not dest.is_file() or dest.stat().st_mtime < src.stat().st_mtime:
        dest.parent.mkdir(parents=True, exist_ok=True)
        tmp = dest.with_name(f".{dest.stem}.part{dest.suffix}")
        try:
            code, err = await _proc(*ed.wyodrebnij_cmd(src, tmp, info.get("acodec"), t["ffmpeg"]), timeout=900)
            if code != 0:
                raise HTTPException(500, (err.strip().splitlines() or ["ffmpeg: błąd"])[-1][:300])
            tmp.replace(dest)
        finally:
            tmp.unlink(missing_ok=True)
    return await asyncio.to_thread(_media_entry, dest)


# ------------------------------------------------------------------ edytor: strona koloru
# Tor koloru jest jeden (edytor.kolor_*): klatkę po grade, scopes i przybliżenie podglądu liczy panel tym samym
# łańcuchem co eksport (kolor_lancuch, kolor_scopes_vf, kolor_lut). Pomiar, Auto, dopasowanie ujęć i nauka looku to
# kolor.py Wideografa wołany Pythonem narzędzi z numpy (`JARVO_TOOLS_PYTHON`);
# bez niego Auto idzie starą drogą (kolor_z_pomiaru), a pomiar, dopasowanie i nauka są wyłączone z powodem.
KOLOR_AUTO_POLA = ("ekspozycja", "balans", "srodek", "swiatla", "cienie", "gestosc")   # Auto liczy je od nowa
KOLOR_BOK = (64, 1920)                     # dłuższy bok klatki z serwera: miniatura looku … pełny podgląd
KOLOR_PAMIEC = 48 * 2**20                  # bajtów klatek i scopes w pamięci podręcznej (po kluczu grade'u, pliku i chwili)
KOLOR_UJEC_MAX = 24                        # ujęć w jednym „Dopasuj ujęcia”
_kolor_klatki: dict[str, bytes] = {}       # klucz → JPEG/PNG, kolejność wstawienia = najstarsze pierwsze
_kolor_pomiary: dict[str, dict] = {}
_kolor_numpy: dict[str, bool] = {}
_kolor_lekkie = asyncio.Semaphore(1)      # jeden ffmpeg klatek i scopes naraz; razem z ciężkim najwyżej dwa (4 rdzenie)
_kolor_ciezkie = asyncio.Semaphore(1)     # kolor.py (pomiar z twarzami, auto, dopasowanie, nauka): jeden naraz
# Klatka filmu zdekodowana raz na (plik, chwila): miniatury looków, podgląd i scopes liczą się z niej (surowe gbrp16le
# w katalogu tymczasowym), więc ruch suwaka i 9 miniatur nie dekodują filmu od nowa. Film HDR idzie z pliku źródła.
KOLOR_ZRODLO_BOK = 1280                    # dłuższy bok zdekodowanej klatki
KOLOR_ZRODEL = 6                           # tyle klatek źródła naraz (6 × ok. 5,5 MB)
_kolor_zrodla: dict[str, tuple[Path, int, int]] = {}   # klucz → (plik surowy, szerokość, wysokość), najstarsze pierwsze


def _kolor_looki_wideografa() -> None:
    """Edytor panelu (eksport, klatki strony koloru) szuka looków po nazwie w JARVO_LOOKI, obok siebie i w układzie
    repo; w instalacji wtyczka leży poza repo, więc dopisujemy bibliotekę Wideografa (looki obok kolor.py profilu)."""
    skrypt = _wideo_skrypt("kolor.py")
    obecne = [p for p in os.environ.get("JARVO_LOOKI", "").split(os.pathsep) if p]
    if skrypt is not None and (skrypt.parent / "looki").is_dir():
        os.environ["JARVO_LOOKI"] = os.pathsep.join(dict.fromkeys([*obecne, str(skrypt.parent / "looki")]))


_kolor_looki_wideografa()

# Zadanie kolor.py w Pythonie narzędzi: pomiar przed i po grade na tych samych klatkach (i sąsiednie ujęcie po jego
# grade) albo dopasowanie ujęć z zakresem każdego klipu (polecenie `kolor.py dopasuj` mierzy ujęcia w całości).
_KOLOR_ZADANIE = r'''
import json, sys
from pathlib import Path
sys.path.insert(0, sys.argv[1])
import kolor as k
zad = json.loads(Path(sys.argv[2]).read_text(encoding="utf-8"))

def zmierz(u):
    _, fr, tw, uw = k._klatki_i_twarze(Path(u["src"]), u.get("od"), u.get("do"), k.KLATEK)
    return fr, tw, uw

def po(fr, tw, g):
    return k.pomiar(k._po(fr, k.ed.kolor_norm(g)), tw)

wynik = {"progi": k.PROGI}
if zad["rodzaj"] == "pomiar":
    fr, tw, uw = zmierz(zad["klip"])
    wynik.update(przed=k.pomiar(fr, tw), po=po(fr, tw, zad["klip"].get("grade")), skora_uwaga=uw)
    if zad.get("sasiad"):
        fs, tws, _ = zmierz(zad["sasiad"])
        wynik["sasiad"] = po(fs, tws, zad["sasiad"].get("grade"))
else:
    fr, tw, _ = zmierz(zad["wzor"])
    wynik["wzor"] = wzor = po(fr, tw, zad["wzor"].get("grade"))
    wynik["ujecia"] = []
    for u in zad["ujecia"]:
        fu, tu, _ = zmierz(u)
        wynik["ujecia"].append({"id": u["id"], **k.dopasuj(wzor, fu, tu, k.ed.kolor_norm(u.get("grade")), zad["sila"])})
Path(sys.argv[3]).write_text(json.dumps(wynik, ensure_ascii=False), encoding="utf-8")
'''


def _kolor_looki_wlasne() -> Path:
    """Biblioteka looków użytkownika: ta sama, do której `kolor.py naucz` Wideografa zapisuje bez -o (wideo_lib.cache_dir)."""
    return Path(os.environ.get("JARVO_WIDEO_CACHE") or core.JARVO_DIR / "cache" / "wideo") / "looki"


def _kolor_grade(raw) -> dict | None:
    """Grade z przeglądarki (edytor.kolor_norm); look podany pełną ścieżką liczy się tylko z bibliotek looków."""
    g = ed.kolor_norm(raw)
    lk = (g or {}).get("look")
    if isinstance(lk, dict) and Path(lk["nazwa"]).is_absolute():
        p = ed.kolor_look_plik(lk["nazwa"])
        dozwolone = {d.resolve() for d in (*ed.kolor_looki_katalogi(), _kolor_looki_wlasne()) if d.is_dir()}
        if p is None or p.resolve().parent not in dozwolone:
            g = {k: v for k, v in g.items() if k != "look"} or None
    return g


def _kolor_looki() -> list[dict]:
    """Przepisy looków (bez numpy, z plików .json): biblioteka Wideografa i looki użytkownika. `nazwa` to wartość
    pola look grade'u: nazwa z biblioteki albo pełna ścieżka, gdy look leży tylko w bibliotece użytkownika."""
    out, byly = [], set()
    wlasne = _kolor_looki_wlasne()
    for d in (*ed.kolor_looki_katalogi(), wlasne):
        for p in sorted(d.glob("*.json")) if d.is_dir() else ():
            if p.resolve() in byly:
                continue
            byly.add(p.resolve())
            try:
                rec = json.loads(p.read_text(encoding="utf-8"))
            except (OSError, ValueError):
                continue
            if not isinstance(rec, dict) or not isinstance(rec.get("grade"), dict):
                continue
            nazwa = p.stem if ed.kolor_look_plik(p.stem) == p else p.as_posix()
            out.append({"nazwa": nazwa, "etykieta": p.stem, "do_czego": str(rec.get("do_czego") or ""),
                        **ed.kolor_look_domyslne(nazwa), "wlasny": d == wlasne})
    return out


async def _kolor_narzedzia() -> tuple[str, Path] | str:
    """(Python narzędzi z numpy, kolor.py) albo krótki powód, czemu pomiar koloru jest wyłączony."""
    skrypt = _wideo_skrypt("kolor.py")
    if skrypt is None:
        return "brak kolor.py (profil Wideografa nie jest zainstalowany)"
    py = os.environ.get("JARVO_TOOLS_PYTHON") or sys.executable
    if py not in _kolor_numpy:
        try:
            code, _ = await _proc(py, "-c", "import numpy", timeout=60)
        except (OSError, RuntimeError):
            code = 1
        _kolor_numpy[py] = code == 0
    return (py, skrypt) if _kolor_numpy[py] else "Python narzędzi bez numpy"


def _kolor_klip(raw, z_gradem: bool = True) -> dict:
    """Klip z przeglądarki ({src, in, out, grade}) → zadanie kolor.py; plik tylko z katalogów floty."""
    src = _media_path(str((raw or {}).get("src") or ""))
    if src is None or ed.media_kind(src) not in ("video", "image"):
        raise HTTPException(404, "Klip poza katalogami floty albo to nie obraz")
    a = ed._num(raw.get("in"), 0, ed.MAX_DURATION, 0)
    out = {"src": str(src), "od": a, "do": ed._num(raw.get("out"), a, ed.MAX_DURATION, a + 3)}
    if z_gradem:
        out["grade"] = _kolor_grade(raw.get("grade"))
    return out


async def _kolor_zadanie(zad: dict, timeout: float) -> dict:
    """Zadanie _KOLOR_ZADANIE w Pythonie narzędzi; 503 z powodem, gdy go nie ma."""
    import uuid

    narz = await _kolor_narzedzia()
    if isinstance(narz, str):
        raise HTTPException(503, f"Pomiar koloru niedostępny: {narz}")
    py, skrypt = narz
    d = core.JARVO_DIR / "state" / "edytor"
    d.mkdir(parents=True, exist_ok=True)
    wej, wyj = d / f"kolor-{uuid.uuid4().hex[:12]}.json", d / f"kolor-{uuid.uuid4().hex[:12]}.wynik.json"
    try:
        wej.write_text(json.dumps(zad, ensure_ascii=False), encoding="utf-8")
        async with _kolor_ciezkie:
            try:
                code, err = await _proc(py, "-c", _KOLOR_ZADANIE, str(skrypt.parent), str(wej), str(wyj), timeout=timeout)
            except RuntimeError as exc:
                raise HTTPException(504, f"Kolor: {exc}")
        if code != 0 or not wyj.is_file():
            raise HTTPException(502, (err.strip().splitlines() or ["kolor.py: błąd"])[-1][:300])
        return json.loads(wyj.read_text(encoding="utf-8"))
    finally:
        wej.unlink(missing_ok=True)
        wyj.unlink(missing_ok=True)


def _kolor_pamiec(klucz: str, dane: bytes | None = None) -> bytes | None:
    """Pamięć podręczna klatek i scopes (najdawniej użyte wypadają po KOLOR_PAMIEC bajtów)."""
    if dane is None:
        hit = _kolor_klatki.pop(klucz, None)
        if hit is not None:
            _kolor_klatki[klucz] = hit
        return hit
    _kolor_klatki[klucz] = dane
    while sum(len(x) for x in _kolor_klatki.values()) > KOLOR_PAMIEC and len(_kolor_klatki) > 1:
        _kolor_klatki.pop(next(iter(_kolor_klatki)))
    return dane


async def _kolor_zrodlo(glowa: list[str], src: Path, st, chwila: float, w: int, h: int) -> tuple[Path, int, int] | None:
    """Klatka filmu w chwili `chwila` zdekodowana raz i trzymana jako surowe gbrp16le (dłuższy bok najwyżej
    KOLOR_ZRODLO_BOK): (plik, szerokość, wysokość) albo None, gdy dekodowanie się nie udało (klatka idzie wtedy z filmu).
    Wołać pod _kolor_lekkie: dwie prośby o tę samą klatkę nie dekodują jej dwa razy."""
    import tempfile
    import uuid
    klucz = json.dumps([str(src), st.st_mtime_ns, st.st_size, round(chwila, 3)])
    hit = _kolor_zrodla.pop(klucz, None)
    if hit is not None and hit[0].is_file():
        _kolor_zrodla[klucz] = hit
        return hit
    bok = min(max(w, h), KOLOR_ZRODLO_BOK)
    zw, zh = ed._even(w * bok / max(w, h)), ed._even(h * bok / max(w, h))
    if not _kolor_zrodla:                      # pierwsza klatka procesu: klatki po zabitym panelu (starsze niż 6 h) znikają
        for stary in Path(tempfile.gettempdir()).glob("jarvo-kolor-*.raw"):
            try:
                if time.time() - stary.stat().st_mtime > 6 * 3600:
                    stary.unlink()
            except OSError:
                pass
    plik = Path(tempfile.gettempdir()) / f"jarvo-kolor-{os.getpid()}-{uuid.uuid4().hex[:12]}.raw"
    try:
        code, _, _ = await _uruchom(*glowa, "-ss", f"{chwila:.3f}", "-i", str(src), "-frames:v", "1", "-an", "-vf",
                                    f"scale={zw}:{zh}:flags=area,format=gbrp16le", "-f", "rawvideo", "-y", str(plik), timeout=120)
        if code != 0 or plik.stat().st_size != zw * zh * 6:
            raise OSError("niepełna klatka")
    except (OSError, RuntimeError):
        plik.unlink(missing_ok=True)
        return None
    _kolor_zrodla[klucz] = (plik, zw, zh)
    while len(_kolor_zrodla) > KOLOR_ZRODEL:
        _kolor_zrodla.pop(next(iter(_kolor_zrodla)))[0].unlink(missing_ok=True)
    return plik, zw, zh


async def _kolor_obraz(body: dict, scopes: bool) -> bytes:
    """Klatka klipu w chwili `t` (s źródła) po grade jako JPEG (dłuższy bok `bok`) albo scopes jako PNG 1280×720;
    ten sam łańcuch co eksport i kolor.py (skalowanie, wejście HDR, tablica 3D, wykończenie)."""
    src = _media_path(str(body.get("src") or ""))
    if src is None or ed.media_kind(src) not in ("video", "image"):
        raise HTTPException(404, "Klip poza katalogami floty albo to nie obraz")
    t = ed.tools()
    if not t["ffmpeg"]:
        raise HTTPException(503, "Brak ffmpeg")
    info = await asyncio.to_thread(_probe, src)
    chwila = ed._num(body.get("t"), 0, max(0.0, (info.get("duration") or 0) - 0.05), 0)
    grade = _kolor_grade(body.get("grade"))
    w, h = int(info.get("w") or 0), int(info.get("h") or 0)
    if not w or not h:
        raise HTTPException(400, "Plik bez obrazu")
    bok = min(int(ed._num(body.get("bok"), *KOLOR_BOK, 720)), max(w, h))
    sw, sh = ed._even(w * bok / max(w, h)), ed._even(h * bok / max(w, h))
    st = src.stat()
    klucz = json.dumps([scopes, str(src), st.st_mtime_ns, st.st_size, round(chwila, 3), sw, grade,
                        await asyncio.to_thread(ed.kolor_klucz, grade)], sort_keys=True)
    if (hit := _kolor_pamiec(klucz)) is not None:
        return hit
    sdr = info.get("sdr") or ""
    if scopes:
        vf = await asyncio.to_thread(ed.kolor_scopes_vf, grade, sdr)
        wyj = ["-filter_complex", vf, "-f", "image2pipe", "-vcodec", "png", "-"]
    else:
        lanc = await asyncio.to_thread(ed.kolor_lancuch, grade, sdr, min(sw, sh))
        vf = ",".join(x for x in (f"scale={sw}:{sh}:flags=area", lanc, "format=yuvj444p") if x)
        wyj = ["-vf", vf, "-f", "image2pipe", "-vcodec", "mjpeg", "-q:v", "3", "-"]
    glowa = [t["ffmpeg"], "-nostdin", "-hide_banner", "-loglevel", "error", "-threads", "2", "-filter_threads", "2"]
    wideo = ed.media_kind(src) == "video"
    async with _kolor_lekkie:
        try:
            zr = None
            if wideo and max(sw, sh) <= KOLOR_ZRODLO_BOK and not ed.kolor_wejscie(grade, sdr):
                zr = await _kolor_zrodlo(glowa, src, st, chwila, w, h)
            if zr:
                wej = ["-f", "rawvideo", "-pixel_format", "gbrp16le", "-video_size", f"{zr[1]}x{zr[2]}", "-i", str(zr[0])]
            else:
                wej = [*(["-ss", f"{chwila:.3f}"] if wideo else []), "-i", str(src)]
            code, out, err = await _uruchom(*glowa, *wej, "-frames:v", "1", "-an", *wyj, timeout=120)
        except RuntimeError as exc:
            raise HTTPException(504, f"Klatka: {exc}")
    if code != 0 or not out:
        raise HTTPException(500, "Nie udało się policzyć klatki: " + (err.strip().splitlines() or ["ffmpeg"])[-1][:200])
    return _kolor_pamiec(klucz, out)


def kolor_przyblizenie(raw) -> dict | None:
    """Przybliżenie grade'u dla filtra SVG podglądu przy odtwarzaniu (tablicy 3D nie da się oddać filtrem): krzywa
    każdego kanału z osi szarości tablicy (9 punktów, jak feFuncX type=table) i nasycenie s macierzy feColorMatrix
    (saturate) dopasowane najmniejszymi kwadratami do całej tablicy 9³; None = grade nie zmienia koloru punktu."""
    n = 9
    lut = ed.kolor_lut(raw, n)
    if lut is None:
        return None
    os_ = [lut[i + n * i + n * n * i] for i in range(n)]
    kr = [[round(p[q], 4) for p in os_] for q in range(3)]

    def krzywa(tab, v):
        x = v * (n - 1)
        i = min(n - 2, int(x))
        return tab[i] + (tab[i + 1] - tab[i]) * (x - i)
    licz = mian = 0.0
    for b in range(n):
        for g in range(n):
            for r in range(n):
                c = [krzywa(kr[q], v / (n - 1)) for q, v in enumerate((r, g, b))]
                y = 0.213 * c[0] + 0.715 * c[1] + 0.072 * c[2]
                cel = lut[r + n * g + n * n * b]
                licz += sum((cel[q] - y) * (c[q] - y) for q in range(3))
                mian += sum((c[q] - y) ** 2 for q in range(3))
    s = min(2.5, max(0.0, licz / mian)) if mian > 1e-9 else 1.0
    return {"r": kr[0], "g": kr[1], "b": kr[2], "s": round(s, 4)}


@router.get("/edit/kolor-looki")
async def edit_kolor_looki():
    """Looki do strony koloru (nazwa, do czego, siła i wykończenie z przepisu) i czy działa pomiar (kolor.py z numpy)."""
    looki = await asyncio.to_thread(_kolor_looki)
    narz = await _kolor_narzedzia()
    return {"looki": looki, "pomiar": not isinstance(narz, str), "powod": narz if isinstance(narz, str) else None}


@router.post("/edit/kolor-klatka")
async def edit_kolor_klatka(request: Request):
    """{src, t, grade, bok}: klatka klipu po grade (JPEG) do „przed i po” i miniatur looków."""
    return Response(content=await _kolor_obraz(await request.json(), False), media_type="image/jpeg",
                    headers={"Cache-Control": "no-store"})


@router.post("/edit/kolor-scopes")
async def edit_kolor_scopes(request: Request):
    """{src, t, grade}: PNG 1280×720 (klatka, waveform, parade RGB, wektoroskop) z edytor.kolor_scopes_vf."""
    return Response(content=await _kolor_obraz(await request.json(), True), media_type="image/png",
                    headers={"Cache-Control": "no-store"})


@router.post("/edit/kolor-przyblizenie")
async def edit_kolor_przyblizenie(request: Request):
    """{grade}: krzywe kanałów i nasycenie dla filtra SVG podglądu przy odtwarzaniu (kolor_przyblizenie)."""
    body = await request.json()
    return {"przyblizenie": await asyncio.to_thread(kolor_przyblizenie, _kolor_grade(body.get("grade")))}


@router.post("/edit/kolor-pomiar")
async def edit_kolor_pomiar(request: Request):
    """{src, in, out, grade, sasiad?}: liczby klatek klipu przed i po grade (kolor.pomiar: twarz, skóra, przepalenia,
    czernie) z progami kolor.PROGI; `sasiad` = poprzednie ujęcie po jego grade (skok między ujęciami)."""
    body = await request.json()
    zad = {"rodzaj": "pomiar", "klip": _kolor_klip(body)}
    if isinstance(body.get("sasiad"), dict):
        zad["sasiad"] = _kolor_klip(body["sasiad"])
    klucz = json.dumps([zad, *(Path(u["src"]).stat().st_mtime_ns for u in (zad["klip"], zad.get("sasiad")) if u)], sort_keys=True)
    if klucz not in _kolor_pomiary:
        if len(_kolor_pomiary) > 128:
            _kolor_pomiary.clear()
        _kolor_pomiary[klucz] = await _kolor_zadanie(zad, timeout=300)
    return _kolor_pomiary[klucz]


@router.post("/edit/kolor-auto")
async def edit_kolor_auto(request: Request):
    """„Auto” koloru klipu: `kolor.py auto` (ekspozycja, balans, kontrast, gęstość; krok zostaje tylko z lepszą liczbą)
    na grade klipu bez pól, które Auto liczy od nowa; look, krzywe i wykończenie zostają. Bez Pythona z numpy stara
    droga: signalstats na ~12 klatkach → suwaki jasności, kontrastu i nasycenia (edytor.kolor_z_pomiaru)."""
    import uuid

    body = await request.json()
    klip = _kolor_klip(body)
    t = ed.tools()
    if not t["ffmpeg"]:
        raise HTTPException(503, "Brak ffmpeg")
    narz = await _kolor_narzedzia()
    if isinstance(narz, str):
        src = Path(klip["src"])
        code, log = await _proc(*ed.kolor_pomiar_cmd(src, klip["od"], klip["do"], t["ffmpeg"], sdr=_probe(src).get("sdr", "")),
                                timeout=180)
        wynik = ed.kolor_z_pomiaru(log) if code == 0 else None
        if not wynik:
            raise HTTPException(500, "Nie udało się zmierzyć klatek klipu")
        baza = {k: v for k, v in (klip["grade"] or {}).items() if k not in ed.KOLOR_SUWAKI or k == "temperature"}
        return {**wynik, "color": ed.kolor_norm({**baza, **(wynik["color"] or {})}), "droga": "signalstats", "powod": narz}
    py, skrypt = narz
    baza = {k: v for k, v in (klip["grade"] or {}).items() if k not in KOLOR_AUTO_POLA}
    wyj = core.JARVO_DIR / "state" / "edytor" / f"kolor-auto-{uuid.uuid4().hex[:12]}.json"
    wyj.parent.mkdir(parents=True, exist_ok=True)
    try:
        async with _kolor_ciezkie:
            try:
                code, err = await _proc(py, str(skrypt), "auto", klip["src"], "--od", f"{klip['od']:.3f}", "--do", f"{klip['do']:.3f}",
                                        "--grade", json.dumps(baza, ensure_ascii=False), "-o", str(wyj), timeout=300)
            except RuntimeError as exc:
                raise HTTPException(504, f"Auto: {exc}")
        if code != 0 or not wyj.is_file():
            raise HTTPException(502, (err.strip().splitlines() or ["kolor.py auto: błąd"])[-1][:300])
        wynik = json.loads(wyj.read_text(encoding="utf-8"))
    finally:
        wyj.unlink(missing_ok=True)
    return {"color": ed.kolor_norm(wynik.get("grade")), "przed": wynik.get("przed"), "po": wynik.get("po"),
            "kroki": wynik.get("kroki") or [], "skora_uwaga": wynik.get("skora_uwaga"), "droga": "kolor.py"}


@router.post("/edit/kolor-dopasuj")
async def edit_kolor_dopasuj(request: Request):
    """{wzor: klip, ujecia: [{id, src, in, out, grade}], sila}: ujęcia do zaznaczonego (kolor.dopasuj: ekspozycja,
    balans, kontrast, gęstość, każda zmiana zostaje tylko, gdy zbliża liczbę do wzorca); grade ujęcia jest bazą."""
    body = await request.json()
    uj = body.get("ujecia") if isinstance(body.get("ujecia"), list) else []
    if not uj or len(uj) > KOLOR_UJEC_MAX:
        raise HTTPException(400, f"Od 1 do {KOLOR_UJEC_MAX} ujęć do dopasowania")
    zad = {"rodzaj": "dopasuj", "wzor": _kolor_klip(body.get("wzor")), "sila": ed._num(body.get("sila"), 0.1, 1, 0.7),
           "ujecia": [{"id": str(u.get("id") or ""), **_kolor_klip(u)} for u in uj if isinstance(u, dict)]}
    wynik = await _kolor_zadanie(zad, timeout=120 + 60 * len(zad["ujecia"]))
    return {"wzor": wynik.get("wzor"), "progi": wynik.get("progi"),
            "ujecia": [{"id": u["id"], "grade": ed.kolor_norm(u.get("grade")), "kroki": u.get("kroki") or [],
                        "przed": u.get("przed"), "po": u.get("po")} for u in wynik.get("ujecia") or []]}


@router.post("/edit/kolor-naucz")
async def edit_kolor_naucz(request: Request):
    """{path, src, in, out, nazwa}: look nauczony z filmu z katalogu edytowanego filmu (`kolor.py naucz`: statystyki
    jasności i barwy cieni, środka i świateł) → biblioteka looków użytkownika; wynik to wpis looku i nowa lista."""
    body = await request.json()
    film = _film(str(body.get("path") or ""))
    klip = _kolor_klip(body, z_gradem=False)
    if Path(klip["src"]).parent != film.parent:
        raise HTTPException(400, "Wzorzec musi leżeć w katalogu filmu")
    import unicodedata
    surowa = str(body.get("nazwa") or Path(klip["src"]).stem).lower().replace("ł", "l")
    surowa = unicodedata.normalize("NFKD", surowa).encode("ascii", "ignore").decode()
    nazwa = re.sub(r"[^a-z0-9]+", "-", surowa).strip("-")[:40].strip("-")
    if not nazwa:
        raise HTTPException(400, "Podaj nazwę looku (litery i cyfry)")
    narz = await _kolor_narzedzia()
    if isinstance(narz, str):
        raise HTTPException(503, f"Nauka looku niedostępna: {narz}")
    py, skrypt = narz
    kat = _kolor_looki_wlasne()
    kat.mkdir(parents=True, exist_ok=True)
    async with _kolor_ciezkie:
        try:
            code, err = await _proc(py, str(skrypt), "naucz", klip["src"], "--nazwa", nazwa, "--od", f"{klip['od']:.3f}",
                                    "--do", f"{klip['do']:.3f}", "-o", str(kat), timeout=300)
        except RuntimeError as exc:
            raise HTTPException(504, f"Nauka looku: {exc}")
    if code != 0 or not (kat / f"{nazwa}.json").is_file():
        raise HTTPException(502, (err.strip().splitlines() or ["kolor.py naucz: błąd"])[-1][:300])
    looki = await asyncio.to_thread(_kolor_looki)
    plik = (kat / f"{nazwa}.json").resolve()
    look = next((x for x in looki if (p := ed.kolor_look_plik(x["nazwa"])) is not None and p.resolve() == plik), None)
    return {"look": look, "looki": looki}


def _glos_body(body: dict) -> tuple[Path, float, float]:
    src = _media_path(str(body.get("src") or ""))
    if src is None or ed.media_kind(src) not in ("video", "audio"):
        raise HTTPException(404, "Plik poza katalogami floty albo bez dźwięku")
    if not ed.tools()["ffmpeg"]:
        raise HTTPException(503, "Brak ffmpeg")
    a = ed._num(body.get("in"), 0, ed.MAX_DURATION, 0)
    return src, a, ed._num(body.get("out"), a, ed.MAX_DURATION, a + 3)


@router.post("/edit/glos-tlo")
async def edit_glos_tlo(request: Request):
    """Tło nagrania klipu (dB) i poziom czystego głosu dobrany do niego („Auto”, edytor.glos_auto)."""
    src, a, b = _glos_body(await request.json())
    tlo = await _tlo(src, max(0.0, a - 30), b - max(0.0, a - 30) + 30)
    return {"tlo": tlo, "poziom": ed.glos_auto(tlo)}


@router.post("/edit/glos-probka")
async def edit_glos_probka(request: Request):
    """Odsłuch czystego głosu przed eksportem: 8 s klipu od wskazanej chwili źródła po łańcuchu poziomu (MP3)."""
    import uuid

    body = await request.json()
    src, a, b = _glos_body(body)
    poziom = ed.glos_norm(body.get("voice"))
    if not poziom:
        raise HTTPException(400, "Nieznany poziom czystego głosu")
    od = min(max(a, ed._num(body.get("od"), 0, ed.MAX_DURATION, a)), max(a, b - 1))
    tlo = await _tlo(src, max(0.0, a - 30), b - max(0.0, a - 30) + 30)
    tmp = core.JARVO_DIR / "state" / "edytor" / f"glos-{uuid.uuid4().hex[:12]}.mp3"
    tmp.parent.mkdir(parents=True, exist_ok=True)
    try:
        code, log = await _proc(*ed.glos_probka_cmd(src, od, min(8.0, b - od), poziom, tlo, tmp, ed.tools()["ffmpeg"]), timeout=120)
        if code != 0 or not tmp.is_file():
            raise HTTPException(500, "Nie udało się przygotować odsłuchu: " + log.strip()[-200:])
        data = tmp.read_bytes()
    finally:
        tmp.unlink(missing_ok=True)
    return Response(content=data, media_type="audio/mpeg", headers={"Cache-Control": "no-store",
                                                                    "X-Jarvo-Tlo": "" if tlo is None else str(tlo)})


@router.post("/edit/lektor")
async def edit_lektor(request: Request):
    """Tekst na mowę: ten sam lektor co u Wideografa (film.py lektor: lokalny Matcha/Paradee albo Edge TTS, cache)
    → <katalog filmu>/lektor/."""
    body = await request.json()
    film = _film(str(body.get("path") or ""))
    tekst = " ".join(str(body.get("text") or "").split())
    if not tekst:
        raise HTTPException(400, "Wpisz tekst lektora")
    if len(tekst) > ed.LEKTOR_MAX:
        raise HTTPException(400, f"Tekst dłuższy niż {ed.LEKTOR_MAX} znaków")
    glos = str(body.get("glos") or ed.GLOSY[0])
    if glos not in ed.GLOSY:
        raise HTTPException(400, "Nieznany głos")
    tempo = ed.tempo_tts(body.get("tempo"))
    skrypt = _wideo_skrypt("film.py")
    if skrypt is None:
        raise HTTPException(503, "Brak skryptu lektora (profil Wideografa nie jest zainstalowany)")
    dest = ed.lektor_cel(film, tekst, glos, tempo)
    if not dest.is_file():
        dest.parent.mkdir(parents=True, exist_ok=True)
        try:
            # lokalny lektor czeka jeszcze na Parakeeta (czasy słów; przy pierwszym użyciu pobiera model)
            code, err = await _proc(sys.executable, str(skrypt), "lektor", tekst, "-o", str(dest), "--glos", glos,
                                    "--tempo", tempo, timeout=900 if glos in ed.GLOSY_LOKALNE else 300)
        except RuntimeError as exc:
            raise HTTPException(504, f"Lektor: {exc}")
        if code != 0 or not dest.is_file():
            raise HTTPException(502, (err.strip().splitlines() or ["Lektor nie odpowiedział"])[-1][:300])
    return await asyncio.to_thread(_media_entry, dest)


@router.post("/edit/efekt")
async def edit_efekt(request: Request):
    """Efekt liczony kodem na CPU (earshot, projekt.py efekt --tylko-plik) → <katalog filmu>/dzwieki/; z opisem pliku
    wraca szczyt efektu (s od początku), żeby edytor położył go we wskaźniku."""
    body = await request.json()
    film = _film(str(body.get("path") or ""))
    skrypt = _wideo_skrypt("projekt.py")
    if skrypt is None:
        raise HTTPException(503, "Brak projekt.py (profil Wideografa nie jest zainstalowany)")
    if not _earshot_dostepny():
        raise HTTPException(503, "Dodatek earshot nie jest zainstalowany w tej instalacji (zainstaluj: narzedzia.py instaluj earshot)")
    rodzaj = str(body.get("rodzaj") or "")
    if not re.fullmatch(r"[a-z][a-z-]{0,30}", rodzaj):      # nazwa z EFEKTY_KODEM, nigdy opcja projekt.py
        raise HTTPException(400, "Nieznany rodzaj efektu")
    try:
        ziarno = int(body.get("ziarno") or 1) % 1_000_000
        dl = float(body.get("dlugosc") or 0)
    except (TypeError, ValueError):
        raise HTTPException(400, "Ziarno to liczba całkowita, długość efektu liczba sekund") from None
    args = [str(skrypt), "efekt", str(film), rodzaj, "--tylko-plik", "--json", "--ziarno", str(ziarno)]
    if dl > 0:
        args += ["--dlugosc", f"{dl:g}"]
    try:
        code, out, err = await _uruchom(sys.executable, *args, timeout=600)   # pierwszy efekt kompiluje pętle numba
    except RuntimeError as exc:
        raise HTTPException(504, f"Efekt: {exc}")
    if code != 0:
        msg = (err.strip().splitlines() or ["Efekt się nie wygenerował"])[-1][:300]
        raise HTTPException(503 if "earshot niedostępny" in msg else 502, msg)
    e = json.loads(out.decode("utf-8", "replace").strip().splitlines()[-1])
    return {**await asyncio.to_thread(_media_entry, Path(e["plik"])), "szczyt": e["szczyt"]}


_klucz_cache: dict[tuple, dict] = {}
_rola_cache: dict[tuple, dict] = {}


def _wersja(p: Path, *dodatki) -> tuple:
    st = p.stat()
    return (str(p), st.st_mtime_ns, st.st_size, *dodatki)


@router.get("/edit/klucz")
async def edit_klucz(path: str):
    """Poziom dźwięku pliku w paśmie klucza ściszania co 50 ms (edytor.klucz_cmd): podgląd liczy z niego ściszanie
    muzyki pod mową tym samym kompresorem co eksport (43-dzwiek.js sciszanieKrzywa). Raz na wersję pliku."""
    p = _media_path(path)
    if p is None or ed.media_kind(p) not in ("video", "audio"):
        raise HTTPException(404, "Plik poza katalogami floty albo to nie film ani dźwięk")
    key = _wersja(p)
    if key not in _klucz_cache:
        t = ed.tools()
        if not t["ffmpeg"]:
            raise HTTPException(503, "Brak ffmpeg")
        try:
            code, out, _err = await _uruchom(*ed.klucz_cmd(p, t["ffmpeg"]), timeout=900)
        except RuntimeError as exc:
            raise HTTPException(504, f"Poziom dźwięku: {exc}") from None
        if code != 0:            # plik bez dźwięku (w podglądzie nic nie ścisza, jak w eksporcie) albo błąd ffmpeg:
            return {"krok": ed.KLUCZ_KROK, "db": []}      # bez pamięci, następne pytanie liczy od nowa
        if len(_klucz_cache) > 64:
            _klucz_cache.clear()
        _klucz_cache[key] = {"krok": ed.KLUCZ_KROK, "db": ed.klucz_z_wyjscia(out.decode("utf-8", "replace"))}
    return _klucz_cache[key]


@router.get("/edit/rola")
async def edit_rola(path: str, od: float = 0.0):
    """Mowa czy muzyka w długim pliku bez podpowiedzi w nazwie: Silero VAD (jarvo-stt --mowa, bez rozpoznawania
    słów) na ROLA_VAD_S s od chwili `od`; edytor zapisuje wynik w polu `rola` elementu. Bez jarvo-stt rola = None."""
    p = _media_path(path)
    if p is None or ed.media_kind(p) not in ("video", "audio"):
        raise HTTPException(404, "Plik poza katalogami floty albo to nie film ani dźwięk")
    t = ed.tools()
    if not t["stt"]:
        return {"rola": None}
    key = _wersja(p, round(max(0.0, od), 1))
    if key not in _rola_cache:
        try:
            code, out, _err = await _uruchom(*ed.vad_cmd(p, max(0.0, od), t["stt"]), timeout=300)
            wynik = json.loads(out.decode("utf-8", "replace").strip().splitlines()[-1]) if code == 0 else None
        except (RuntimeError, OSError, ValueError, IndexError):
            wynik = None
        if not isinstance(wynik, dict):
            return {"rola": None}
        if len(_rola_cache) > 256:
            _rola_cache.clear()
        _rola_cache[key] = {"rola": ed.rola_z_vad(wynik), "czesc": wynik.get("czesc")}
    return _rola_cache[key]


@router.post("/edit/nagranie")
async def edit_nagranie(request: Request):
    """Nagranie z mikrofonu (MediaRecorder: webm/opus albo mp4) → AAC w <katalog filmu>/lektor/nagranie-<czas>.m4a."""
    from urllib.parse import unquote

    film = _film(unquote(request.headers.get("X-Film-Path", "")))
    t = ed.tools()
    if not t["ffmpeg"]:
        raise HTTPException(503, "Brak ffmpeg")
    dest = ed.nagranie_cel(film, time.time())
    dest.parent.mkdir(parents=True, exist_ok=True)
    raw = dest.with_name(f".{dest.stem}.surowe")
    size = 0
    try:
        with raw.open("wb") as f:
            async for chunk in request.stream():
                size += len(chunk)
                if size > NAGRANIE_MAX:
                    raise HTTPException(413, f"Nagranie większe niż {NAGRANIE_MAX // 2**20} MB")
                f.write(chunk)
        if not size:
            raise HTTPException(400, "Puste nagranie")
        code, err = await _proc(*ed.nagranie_cmd(raw, dest, t["ffmpeg"]), timeout=300)
        if code != 0 or not dest.is_file():
            dest.unlink(missing_ok=True)
            raise HTTPException(400, "Nie udało się odczytać nagrania: " + (err.strip().splitlines() or [""])[-1][:200])
    finally:
        raw.unlink(missing_ok=True)
    return await asyncio.to_thread(_media_entry, dest)


@router.post("/edit/save")
async def edit_save(request: Request):
    body = await request.json()
    return await asyncio.to_thread(_zapisz_projekt, body)


def _zapisz_projekt(body: dict) -> dict:
    p = _film(str(body.get("path") or ""))
    proj = body.get("project")
    raw = json.dumps(proj, ensure_ascii=False, indent=1)
    if not isinstance(proj, dict) or len(raw) > 2_000_000:
        raise HTTPException(400, "Projekt musi być obiektem JSON do 2 MB / The project must be a JSON object up to 2 MB")
    target = ed.project_path(p)
    base = body.get("base")
    # ta sama blokada co decyzja o zmianie agenta (recenzja_decyzja): między sprawdzeniem wersji a zapisem projekt się
    # nie zmieni; zmieniony w międzyczasie przez kogoś innego (Wideograf: projekt.py) nie jest nadpisywany po cichu
    with ed.zamek_zmian(p):
        obecny, mtime = _otworz_projekt(target)
        if obecny != proj:
            if base is not None and not body.get("force") and mtime != float(base):
                raise HTTPException(409, "Projekt zmienił się poza edytorem / The project changed outside the editor")
            ed.zapisz_atomowo(target, raw)
            mtime = target.stat().st_mtime
    return {"ok": True, "path": target.as_posix(), "ts": time.time(), "mtime": mtime}


_wiedza_lock = threading.Lock()


def _regula_skarbca(tresc: str, zrodlo: str) -> tuple[str, int] | None:
    """Reguła z recenzji jako orzeczenie Wideografa w skarbcu (docs/WIEDZA.md §1 p. 8: formularz w HQ): ma je w prompcie
    każdej sesji, więc działa we wszystkich filmach; ta sama reguła drugi raz = licznik (wiedza.dodaj_orzeczenie_raz).
    Biblioteka skarbca jak w zakładce Wiedza (moduł `jarvo_wiedza_lib`, wtyczka jarvo-wiedza obok); brak = None."""
    with _wiedza_lock:          # dwie decyzje naraz nie widzą modułu w połowie ładowania
        lib = sys.modules.get("jarvo_wiedza_lib")
        if lib is None:
            plik = next((x for x in (_HERE.parents[1] / "jarvo-wiedza" / "wiedza.py", _HERE.parents[1] / "wiedza" / "wiedza.py")
                         if x.is_file()), None)
            if plik is None:
                return None
            spec = importlib.util.spec_from_file_location("jarvo_wiedza_lib", plik)
            lib = importlib.util.module_from_spec(spec)
            sys.modules["jarvo_wiedza_lib"] = lib
            try:
                spec.loader.exec_module(lib)
            except Exception as exc:    # moduł w połowie nie zostaje; decyzja i reguła przy filmie zostają (OSError)
                sys.modules.pop("jarvo_wiedza_lib", None)
                raise OSError(f"biblioteka skarbca: {exc}") from exc
    sk = lib.Skarbiec(os.environ.get("JARVO_KNOWLEDGE_DIR") or core.JARVO_DIR / "knowledge",
                      os.environ.get("JARVO_STATE_DIR") or core.JARVO_DIR / "state")
    return lib.dodaj_orzeczenie_raz(sk, "jarvo-wideo", tresc, zrodlo)


@router.post("/edit/zmiana")
async def edit_zmiana(request: Request):
    """Recenzja zmiany Wideografa (edytor.recenzja_decyzja): zostaw, popraw z notatką albo odrzuć (cofa ją w projekcie);
    reguła z odrzucenia i poprawki idzie też do orzeczeń Wideografa w skarbcu."""
    body = await request.json()
    p = _film(str(body.get("path") or ""))
    try:
        r = await asyncio.to_thread(ed.recenzja_decyzja, p, str(body.get("id") or ""), str(body.get("decyzja") or ""),
                                    str(body.get("notatka") or ""), _regula_skarbca)
    except (ed.ProjectError, OSError, ValueError) as e:
        raise HTTPException(400, str(e)) from e
    if (r.get("regula") or {}).get("blad"):
        _log_hq(f"jarvo-hq: recenzja: reguła bez skarbca ({r['regula']['blad'][:120]})")
    pp = ed.project_path(p)
    return {**r, "zmiana": ed.zmiana_na_liste(r["zmiana"]), "zmiany": [ed.zmiana_na_liste(z) for z in r["zmiany"]],
            "project_mtime": pp.stat().st_mtime if pp.is_file() else 0.0}


@router.get("/edit/zmiana")
async def edit_zmiana_stany(path: str, id: str):
    """Fragmenty przed i po jednej zmiany Wideografa (podgląd Przed/Po; lista w /edit/info jest bez nich)."""
    p = _media_path(path)
    if p is None or ed.media_kind(p) != "video":
        raise HTTPException(404, "Film poza katalogami floty")
    stany = await asyncio.to_thread(ed.zmiana_stany, p, id)
    if stany is None:
        raise HTTPException(404, f"Nie ma zmiany {id}")
    return stany


_stamp_cache: dict[str, tuple[float, str | None]] = {}


@router.get("/edit/stamp")
async def edit_stamp(path: str):
    """Kiedy i kto ostatnio zmienił projekt (edytor pyta co kilka sekund: zmiany agenta wczytuje sam)."""
    p = _media_path(path)
    if p is None:
        raise HTTPException(404, "Film poza katalogami floty")
    pp = ed.project_path(p)
    if not pp.is_file():
        return {"mtime": 0.0}
    mtime = pp.stat().st_mtime
    hit = _stamp_cache.get(str(pp))
    if hit and hit[0] == mtime:                  # projekt (do 2 MB) parsowany tylko po zmianie, nie co 3 s
        return {"mtime": mtime, "kto": hit[1]}
    try:
        who = (json.loads(pp.read_text(encoding="utf-8")).get("zmienil") or {}).get("kto")
    except (OSError, ValueError):
        who = None
    if len(_stamp_cache) > 256:
        _stamp_cache.clear()
    _stamp_cache[str(pp)] = (mtime, who)
    return {"mtime": mtime, "kto": who}


# ------------------------------------------------------------------ edytor: podgląd pracy Wideografa na żywo
# Tryb na żywo edytora (45-nazywo.js) pyta o katalog zadania co 3 s, przycisk w zadaniu rozmowy co 5 s: odpowiedź
# to same stat/scandir (edytor.NaZywo) i odczyt wiersza zadania z kanban.db pamiętany po mtime bazy i jej WAL.
# W katalogu zadania, nad którym agent jeszcze pracuje, edytor niczego nie zapisuje (_do_zapisu: 423).
_NAZYWO = ed.NaZywo()
_zadania_kanbana: dict[str, tuple[tuple, dict | None]] = {}
ZADANIE_KONIEC = {"done", "archived"}
NIE_WIEM_CZY_PRACUJE = ("Nie mogę teraz sprawdzić, czy agent pracuje nad tym filmem, więc nic nie zapisuję. Spróbuj za chwilę. / "
                        "I can't check right now whether an agent is working on this film, so nothing was saved. Try again in a moment.")


def _zadanie_kanbana(tid: str) -> dict | None:
    """{status, agent, katalog} zadania z kanban.db (tylko odczyt), pamiętane po mtime bazy i jej WAL; None = brak.
    Nieudany odczyt to sqlite3.Error, a nie „karty nie ma”: zapis przeszedłby mimo pracującego agenta."""
    db = HOME / "kanban.db"
    klucz = tuple(x.stat().st_mtime_ns if x.is_file() else 0 for x in (db, db.with_name("kanban.db-wal")))
    hit = _zadania_kanbana.get(tid)
    if hit and hit[0] == klucz:
        return hit[1]
    t = None
    conn = core._connect_ro(db)
    if conn is not None:
        try:
            r = conn.execute("SELECT status, assignee, workspace_path FROM tasks WHERE id = ?", (tid,)).fetchone()
            t = {"status": r["status"], "agent": r["assignee"],
                 "katalog": r["workspace_path"] or str(HOME / "kanban" / "workspaces" / tid)} if r else None
        finally:
            conn.close()
    if len(_zadania_kanbana) > 256:
        _zadania_kanbana.clear()
    _zadania_kanbana[tid] = (klucz, t)
    return t


def _do_zapisu(p: Path) -> Path:
    """Plik edytora w katalogu zadania kanbana zapisujemy dopiero po zakończeniu zadania (agent jeszcze pracuje)."""
    try:
        tid = p.resolve().relative_to((HOME / "kanban" / "workspaces").resolve()).parts[0]
    except (ValueError, IndexError, OSError):
        return p
    try:
        t = _zadanie_kanbana(tid) if ed.NAZYWO_ID.match(tid) else None
    except sqlite3.Error as exc:
        raise HTTPException(503, NIE_WIEM_CZY_PRACUJE) from exc
    if t is not None and t["status"] not in ZADANIE_KONIEC:
        raise HTTPException(423, "Agent jeszcze pracuje nad tym filmem: edycja po zakończeniu zadania / "
                                 "The agent is still working on this film: edit it once the task is done")
    return p


@router.get("/edit/nazywo")
async def edit_nazywo(zadanie: str, znak: str = ""):
    """Stan pracy nad filmem w katalogu zadania: {pracuje, status, agent, katalog, etapy [{id, pliki, czas}], wideo
    [{path, nazwa, etap, mtime, rozmiar, gotowy}], film (najnowszy skończony), plan (z edl.json), edl, mowa, znak}.
    Ten sam `znak` co w pytaniu = {znak, bez_zmian: true}."""
    if not ed.NAZYWO_ID.match(zadanie):
        raise HTTPException(404, "Nie ma takiego zadania")

    def zbierz():
        t = _zadanie_kanbana(zadanie)
        ws = t and ed.nazywo_katalog(t["katalog"], ROOTS.allowed())
        if not ws:
            return None
        return {"pracuje": t["status"] in core.OPEN and t["status"] != "blocked", "status": t["status"], "agent": t["agent"],
                **_NAZYWO.stan(ws, time.time())}

    try:
        wynik = await asyncio.to_thread(zbierz)
    except sqlite3.Error as exc:                 # baza zajęta: edytor zapyta znowu za 3 s
        raise HTTPException(503, "Tablica zadań jest zajęta / The task board is busy") from exc
    if wynik is None:
        raise HTTPException(404, "Zadanie bez katalogu w katalogach floty")
    import hashlib
    z = hashlib.sha1(json.dumps(wynik, sort_keys=True).encode()).hexdigest()[:16]
    return {"znak": z, "bez_zmian": True} if znak == z else {**wynik, "znak": z}


@router.get("/edit/srt")
async def edit_srt(path: str):
    """Plik napisów z katalogu floty → lista {start, end, text} (czas źródła)."""
    p = core.safe_path(path, ROOTS)
    if p is None or p.suffix.lower() != ".srt" or p.stat().st_size > 5 * 2**20:
        raise HTTPException(404, "Napisy poza katalogami floty albo to nie plik .srt")
    return {"captions": ed.parse_srt(p.read_text(encoding="utf-8", errors="replace"))}


@router.post("/edit/napisy")
async def edit_napisy(request: Request):
    """Słowa osi [[start, end, tekst]] → napisy wg zasad Netflix (ed.lines_from_words, to samo co SRT Wideografa):
    `fps`, `ciecia` (granice klipów na osi), `pion` = linie po NAPIS_ZNAKI_PION znaków, `karaoke` = jedna linia."""
    body = await request.json()
    words, ciecia = body.get("words") or [], body.get("ciecia") or []
    if not isinstance(words, list) or len(words) > 50000 or not isinstance(ciecia, list) or len(ciecia) > 10000:
        raise HTTPException(400, "Za dużo słów albo cięć albo zły format")
    try:
        fps = float(body.get("fps") or 30)
        if not 1 <= fps <= 240:
            raise ValueError(f"fps {fps:g}")
        # film 2 h to ok. 1 s liczenia: w wątku, pętla zdarzeń panelu nie staje
        lines = await asyncio.to_thread(ed.lines_from_words, [[float(w[0]), float(w[1]), str(w[2])] for w in words],
                                        max_chars=ed.NAPIS_ZNAKI_PION if body.get("pion") else ed.NAPIS_ZNAKI,
                                        max_lines=1 if body.get("karaoke") else 2, fps=fps, ciecia=[float(c) for c in ciecia])
    except (TypeError, ValueError, IndexError, OverflowError) as e:
        raise HTTPException(400, f"Zły format słów: {e}") from e
    return {"captions": lines}


async def _uruchom(*args: str, timeout: float = 3600) -> tuple[int, bytes, str]:
    """Program (ffmpeg, jarvo-stt, film.py, kolor.py) w wątku (przenosne.uruchom: także na Windows) → (kod, stdout,
    stderr). Na Windows program dostaje zaraz po starcie własny Job Object (edytor.przypnij_drzewo): limit czasu
    i przerwana trasa kończą całe drzewo (lektor: launcher venvu → python film.py → jarvo-tts i jarvo-stt z Pythonem),
    a padnięty albo zrestartowany panel zamyka uchwyt zadania razem z programami. Poza Windows bez zmian (kill programu)."""
    uruchomione = []

    def start(proc) -> None:
        uruchomione.append(proc)
        ed.przypnij_drzewo(proc)
    try:
        code, out, err = await przenosne.uruchom(args, timeout=timeout, przy_starcie=start)
    except asyncio.TimeoutError:
        for proc in uruchomione:                 # przenosne zabił sam program: wnuki (jarvo-tts, Python) też
            ed.zabij_drzewo(proc)
        raise RuntimeError("Przekroczony czas") from None
    except BaseException:
        for proc in uruchomione:
            ed.zabij_drzewo(proc)
        raise
    return code, out or b"", err.decode("utf-8", "replace")


async def _proc(*args: str, timeout: float = 3600) -> tuple[int, str]:
    """_uruchom bez wyjścia programu: (kod, stderr)."""
    code, _out, err = await _uruchom(*args, timeout=timeout)
    return code, err


async def _run_speech(job: dict, src: Path) -> None:
    """Cisze (ffmpeg silencedetect, dokładne) + słowa (jarvo-stt, jeśli jest; w polskiej mowie czasy wyrównane CTC)
    → <źródło>.mowa.json obok pliku: granice słów dociągnięte do ciszy, plan cięcia i krawędzie słów
    (edytor.speech_data, to samo co ciecie.py)."""
    t = ed.tools()
    tmp = core.JARVO_DIR / "state" / "edytor" / f"mowa-{job['id']}.json"
    tmp.parent.mkdir(parents=True, exist_ok=True)
    try:
        info = await asyncio.to_thread(ed.probe, src)
        code, log = await _proc(*ed.cisze_cmd(src, t["ffmpeg"]), timeout=900)
        if code != 0:
            raise RuntimeError((log.strip().splitlines() or ["ffmpeg: błąd"])[-1][:300])
        cisze = ed.parse_silences(log, info.get("duration"))
        job["progress"] = 0.2
        words = []
        if t["stt"]:
            code, err = await _proc(t["stt"], str(src), "--json", str(tmp), "--wyrownaj")
            if code != 0 or not tmp.is_file():
                raise RuntimeError((err.strip().splitlines() or [f"jarvo-stt: kod {code}"])[-1][:300])
            words = json.loads(tmp.read_text(encoding="utf-8")).get("words") or []
        data = ed.speech_data(words, [], info.get("duration"), cisze, fps=info.get("fps") or 24.0)
        ed.speech_path(src).write_text(json.dumps(data, ensure_ascii=False), encoding="utf-8")
        if data["lines"]:   # napisy także jako .srt: widzi je agent i inne narzędzia
            ed.auto_srt_path(src).write_text(ed.to_srt(data["lines"]), encoding="utf-8", newline="\n")
        job.update(state="done", progress=1.0, speech=data)
    except Exception as exc:
        job.update(state="error", error=str(exc)[:400])
    finally:
        job["ended"] = time.time()
        tmp.unlink(missing_ok=True)


def _read_speech(src: Path) -> dict | None:
    p = ed.speech_path(src)
    try:
        return json.loads(p.read_text(encoding="utf-8")) if p.is_file() else None
    except (OSError, ValueError):
        return None


async def _speech_v2(src: Path, data: dict) -> dict:
    """Analiza z granicami słów prosto z ASR (v1: starszy panel, clipmaker) → v2 z samego pomiaru ciszy (bez
    ponownej transkrypcji), zapisana na miejscu; bez ffmpeg zostaje v1."""
    ff = ed.tools()["ffmpeg"]
    if int(data.get("v") or 1) >= 2 or not ff or not data.get("words"):
        return data
    code, log = await _proc(*ed.cisze_cmd(src, ff), timeout=900)
    if code != 0:
        return data
    data = ed.mowa_v2(data, ed.parse_silences(log, data.get("duration")))
    ed.speech_path(src).write_text(json.dumps(data, ensure_ascii=False), encoding="utf-8")
    return data


@router.get("/edit/speech")
async def edit_speech_get(src: str):
    """Zapisana wcześniej analiza mowy źródła (albo {"brak": True}, gdy jeszcze jej nie było); v1 przechodzi na v2."""
    p = _media_path(src)
    if p is None:
        raise HTTPException(404, "Źródło poza katalogami floty albo nie istnieje")
    data = _read_speech(p)
    if data is None:
        return {"brak": True}
    return await _speech_v2(p, data)


@router.post("/edit/speech")
async def edit_speech(request: Request):
    """Analiza mowy: pauzy z ffmpeg i słowa z Parakeeta (w tle, wynik przez /edit/job)."""
    import uuid

    body = await request.json()
    src = _media_path(str(body.get("src") or ""))
    if src is None or ed.media_kind(src) not in ("video", "audio"):
        raise HTTPException(404, "Źródło poza katalogami floty albo bez dźwięku")
    _do_zapisu(src)
    jid = uuid.uuid4().hex[:12]
    cached = None if body.get("force") else _read_speech(src)
    if cached is not None:
        cached = await _speech_v2(src, cached)
    if cached is not None:
        job = {"id": jid, "kind": "speech", "state": "done", "progress": 1.0, "speech": cached, "ended": time.time()}
    else:
        if not ed.tools()["ffmpeg"]:
            raise HTTPException(503, "Brak ffmpeg")
        if any(j.get("state") == "running" and j.get("kind") == "speech" for j in _edit.jobs.values()):
            raise HTTPException(409, "Trwa już analiza mowy: poczekaj, aż się skończy")
        job = {"id": jid, "kind": "speech", "state": "running", "progress": 0.0, "started": time.time()}
        job["task"] = asyncio.create_task(_run_speech(job, src))
    _edit.jobs[jid] = job
    return _job_view(job)


# kopia podglądowa (WebM VP9) dla filmów, których kodeka przeglądarka nie odtwarza (np. Chromium bez H.264)
# i dla filmów HDR z telefonu: podgląd po przeliczeniu kolorów, jak eksport (przeglądarka pokazałaby oryginał HDR)
def _proxy_file(src: Path) -> Path:
    return core.JARVO_DIR / "state" / "edytor" / "proxy" / f"{ed.proxy_key(src, _probe(src).get('sdr', ''))}.webm"


async def _run_proxy(job: dict, src: Path, out: Path) -> None:
    part = out.with_name(f".{out.stem}.part.webm")
    try:
        code, err = await _proc(*ed.proxy_command(src, part, ffmpeg=ed.tools()["ffmpeg"], sdr=_probe(src).get("sdr", "")),
                                timeout=3600)
        if code != 0 or not part.is_file():
            raise RuntimeError((err.strip().splitlines() or [f"ffmpeg: kod {code}"])[-1][:300])
        part.replace(out)
        job.update(state="done", progress=1.0)
    except Exception as exc:
        job.update(state="error", error=str(exc)[:400])
    finally:
        job["ended"] = time.time()
        part.unlink(missing_ok=True)


@router.post("/edit/proxy")
async def edit_proxy(request: Request):
    import uuid

    body = await request.json()
    src = _media_path(str(body.get("src") or ""))
    if src is None or ed.media_kind(src) != "video":
        raise HTTPException(404, "Film poza katalogami floty")
    running = next((j for j in _edit.jobs.values()
                    if j.get("kind") == "proxy" and j.get("src") == src.as_posix() and j.get("state") == "running"), None)
    if running:
        return _job_view(running)
    out = _proxy_file(src)
    jid = uuid.uuid4().hex[:12]
    if out.is_file():
        job = {"id": jid, "kind": "proxy", "src": src.as_posix(), "state": "done", "progress": 1.0, "ended": time.time()}
    else:
        if not ed.tools()["ffmpeg"]:
            raise HTTPException(503, "Brak ffmpeg")
        out.parent.mkdir(parents=True, exist_ok=True)
        for old in out.parent.glob("*.webm"):     # stare kopie (ponad 7 dni) sprzątamy przy okazji
            if time.time() - old.stat().st_mtime > 7 * 86400:
                old.unlink(missing_ok=True)
        job = {"id": jid, "kind": "proxy", "src": src.as_posix(), "state": "running", "progress": 0.0, "started": time.time()}
        job["task"] = asyncio.create_task(_run_proxy(job, src, out))
    _edit.jobs[jid] = job
    return _job_view(job)


@router.get("/edit/proxy-file")
async def edit_proxy_file(src: str):
    p = _media_path(src)
    out = _proxy_file(p) if p else None
    if out is None or not out.is_file():
        raise HTTPException(404, "Kopia podglądowa jeszcze nie gotowa")
    return FileResponse(out, media_type="video/webm", headers={"Cache-Control": "private, max-age=3600"})


def _data_png(url: str, dest: Path) -> None:
    import base64
    head, _, data = str(url).partition(",")
    if head != "data:image/png;base64" or not data:
        raise ed.ProjectError("Napis musi być obrazem PNG (data URL).")
    raw = base64.b64decode(data, validate=True)
    if len(raw) > 12 * 2**20 or not raw.startswith(b"\x89PNG"):
        raise ed.ProjectError("Obraz napisu jest uszkodzony albo za duży.")
    dest.write_bytes(raw)


def _data_klatka(url: str, base: Path) -> Path:
    """Klatka typografii z przeglądarki: WebP (edytor, lżejszy) albo PNG; rozszerzenie z zawartości, nie z nagłówka."""
    import base64
    head, _, data = str(url).partition(",")
    if head not in ("data:image/png;base64", "data:image/webp;base64") or not data:
        raise ed.ProjectError("Klatka typografii musi być obrazem PNG albo WebP (data URL).")
    raw = base64.b64decode(data, validate=True)
    ext = ".png" if raw.startswith(b"\x89PNG") else ".webp" if raw[:4] == b"RIFF" and raw[8:12] == b"WEBP" else None
    if ext is None or len(raw) > 12 * 2**20:
        raise ed.ProjectError("Klatka typografii jest uszkodzona albo za duża.")
    dest = base.with_suffix(ext)
    dest.write_bytes(raw)
    return dest


def _typo_warstwy(raw, proj: dict, tmpdir: Path) -> dict:
    """Klatki typografii z przeglądarki ({"tyl"|"przod": [[od, do, WebP/PNG albo null], …], "pusty": przezroczysta
    klatka}, numery klatek) → listy concat. Odcinki muszą iść po kolei i nie wychodzić poza film. Wszystkie klatki
    i pusta w jednym formacie: demuxer concat dekoduje całą listę kodekiem pierwszego pliku (PNG wśród WebP = błąd
    dekodera i warstwa znika z filmu)."""
    if not isinstance(raw, dict):
        return {}
    fps = proj["canvas"]["fps"]
    limit = int(math.ceil(proj["duration"] * fps)) + 2
    listy = {}
    for warstwa in ("tyl", "przod"):
        segs = raw.get(warstwa)
        if not segs:
            continue
        if not isinstance(segs, list) or len(segs) > 20000:
            raise ed.ProjectError("Typografia: za dużo odcinków albo zły format.")
        lista, prev = [], 0
        for k, seg in enumerate(segs):
            if not isinstance(seg, list) or len(seg) != 3:
                raise ed.ProjectError("Typografia: zły odcinek.")
            a, b = int(seg[0]), int(seg[1])
            if a != prev or b <= a or b > limit:
                raise ed.ProjectError("Typografia: odcinki nie idą po kolei.")
            prev = b
            dest = _data_klatka(seg[2], tmpdir / f"typo-{warstwa}-{k:05d}") if seg[2] else None
            lista.append(((b - a) / fps, dest))
        listy[warstwa] = lista
    if not listy:
        return {}
    cv = proj["canvas"]
    blank = (_data_klatka(raw["pusty"], tmpdir / "typo-pusty") if raw.get("pusty")
             else ed.blank_png(tmpdir / "typo-pusty.png", cv["w"], cv["h"]))
    if {d.suffix for lista in listy.values() for _t, d in lista if d} - {blank.suffix}:
        raise ed.ProjectError("Typografia: klatki w różnych formatach (PNG i WebP). Odśwież edytor i eksportuj jeszcze raz.")
    out = {}
    for warstwa, lista in listy.items():
        d = ed.typo_concat(lista, blank, tmpdir / f"typo-{warstwa}.ffconcat")
        if d:
            out[warstwa] = d
    return out


async def _run_export(job: dict, cmd: list[str], total: float, tmpdir: Path, out: Path) -> None:
    part = out.with_name(f".{out.stem}.part.mp4")
    cmd = cmd[:-1] + [str(part)]
    buf = ""

    def start(proc) -> None:                     # Windows: ffmpeg w Job Object panelu (restart = koniec ffmpeg)
        ed.przypnij_drzewo(proc)
        job.update(proc=proc)

    def postep(line: bytes) -> None:          # w wątku programu (przenosne.uruchom): blok `-progress` ffmpeg
        nonlocal buf
        buf += line.decode("utf-8", "replace").replace("\r\n", "\n")
        if buf.endswith("progress=continue\n") or buf.endswith("progress=end\n"):
            sec = ed.parse_progress(buf)
            if sec is not None and total > 0:
                job["progress"] = min(0.999, sec / total)
            buf = ""

    try:
        ed.zapisz_eksport(tmpdir, part)          # gdyby panel padł w trakcie: następny eksport sprząta plik częściowy
        code, _out, err = await przenosne.uruchom(cmd, na_linie=postep, przy_starcie=start)
        err = err.decode("utf-8", "replace").strip()
        if job.get("state") == "cancelled":
            return
        if code != 0 or not part.is_file():
            job.update(state="error", error=(err.splitlines() or [f"ffmpeg zakończył się kodem {code}"])[-1][:400])
            return
        part.replace(out)
        job.update(state="done", progress=1.0, out=out.as_posix(), size=out.stat().st_size)
    except Exception as exc:  # zadanie ma skończyć się stanem, nie wiszącym „w toku”
        job.update(state="error", error=str(exc)[:400])
    finally:
        proc = job.pop("proc", None)
        if proc is not None:                     # przerwane zadanie (koniec pętli panelu): nic nie koduje dalej
            ed.zabij_drzewo(proc)
        job["ended"] = time.time()
        part.unlink(missing_ok=True)
        shutil.rmtree(tmpdir, ignore_errors=True)


@router.post("/edit/export")
async def edit_export(request: Request):
    import uuid

    body = await request.json()
    p = _media_path(str(body.get("path") or ""))
    if p is None or ed.media_kind(p) != "video":
        raise HTTPException(404, "Film poza katalogami floty")
    _do_zapisu(p)
    t = ed.tools()
    if not (t["ffmpeg"] and t["ffprobe"]):
        raise HTTPException(503, "Brak ffmpeg")
    if any(j.get("state") == "running" and j.get("kind", "export") == "export" for j in _edit.jobs.values()):
        raise HTTPException(409, "Trwa inny eksport: poczekaj, aż się skończy / Another export is running: wait until it ends")
    try:
        proj = ed.normalize(body.get("project") or {}, _media_path)
        pngs = body.get("texts") or []
        if len(pngs) != len((body.get("project") or {}).get("texts") or []):
            raise ed.ProjectError("Liczba obrazów napisów nie zgadza się z projektem.")
        kpngs = body.get("karaoke") or {}
        raw_texts = (body.get("project") or {}).get("texts") or []
        for x in proj["texts"]:
            if x.get("kara") and len(kpngs.get(str(x["i"])) or []) != len(raw_texts[x["i"]].get("words") or []):
                raise ed.ProjectError("Napisy karaoke: liczba obrazów słów nie zgadza się z projektem.")
    except ed.ProjectError as exc:
        raise HTTPException(400, str(exc))
    # eksporty przerwane padnięciem albo restartem panelu: ffmpeg skończył się z Job Object (Windows) albo z procesem
    # panelu, a plik częściowy obok filmu i katalog roboczy zostały
    await asyncio.to_thread(ed.sprzataj_porzucone_eksporty, core.JARVO_DIR / "state" / "edytor")
    tmpdir = core.JARVO_DIR / "state" / "edytor" / uuid.uuid4().hex[:12]
    tmpdir.mkdir(parents=True, exist_ok=True)
    try:
        # znacznik od razu: katalog po panelu, który padł przed startem ffmpeg, sprzątnie następny eksport
        ed.zapisz_eksport(tmpdir, Path())
        files = []   # tylko napisy, które przeszły walidację, w kolejności proj["texts"]
        kara: dict[int, list] = {}
        for k, x in enumerate(proj["texts"]):
            dest = tmpdir / f"napis-{k}.png"
            _data_png(pngs[x["i"]], dest)
            files.append(dest)
            if x.get("kara"):     # karaoke: obraz na każde słowo (aktywne w kolorze), sklejone w jedną warstwę
                kara[x["i"]] = []
                for j, data in enumerate(kpngs[str(x["i"])]):
                    kd = tmpdir / f"napis-{k}-slowo-{j}.png"
                    _data_png(data, kd)
                    kara[x["i"]].append(kd)
        layer = None
        if kara:
            cv = proj["canvas"]
            layer = ed.karaoke_concat(proj, kara, ed.blank_png(tmpdir / "pusty.png", cv["w"], cv["h"]), tmpdir / "karaoke.ffconcat")
        typo = _typo_warstwy(body.get("typo"), proj, tmpdir)
        has_audio, sdr = {}, {}
        for c in proj["clips"]:
            if c["kind"] == "video" and str(c["src"]) not in has_audio:
                info = await asyncio.to_thread(ed.probe, c["src"])
                has_audio[str(c["src"])], sdr[str(c["src"])] = info.get("audio", False), info.get("sdr", "")
        szum = {s: await _tlo(Path(s), a, d) for s, (a, d) in ed.szum_zakresy(proj).items()}   # czysty głos
        out = ed.export_name(p)
        maska = ed.maska_concat(p, body.get("project") or {}, proj, tmpdir) if typo.get("tyl") else None
        cmd = ed.build_command(proj, has_audio, files, out, ffmpeg=t["ffmpeg"], karaoke=layer, typo=typo, maska=maska,
                               sdr=sdr, szum=szum)
    except BaseException as exc:                 # także przerwane żądanie: przygotowanie nie zostawia plików roboczych
        shutil.rmtree(tmpdir, ignore_errors=True)
        if isinstance(exc, ValueError):          # w tym ed.ProjectError
            raise HTTPException(400, str(exc)) from exc
        if isinstance(exc, OSError):
            raise HTTPException(507, f"Nie udało się przygotować eksportu: {exc} / Could not prepare the export: {exc}") from exc
        raise
    for jid in [k for k, j in _edit.jobs.items() if j.get("ended") and time.time() - j["ended"] > 3600]:
        _edit.jobs.pop(jid, None)
    jid = uuid.uuid4().hex[:12]
    job = {"id": jid, "state": "running", "progress": 0.0, "started": time.time(), "duration": proj["duration"], "target": out.as_posix()}
    _edit.jobs[jid] = job
    job["task"] = asyncio.create_task(_run_export(job, cmd, proj["duration"], tmpdir, out))
    return _job_view(job)


def _job_view(job: dict) -> dict:
    return {k: v for k, v in job.items() if k not in ("proc", "task")}


@router.get("/edit/job/{jid}")
async def edit_job(jid: str):
    job = _edit.jobs.get(jid)
    if not job:
        raise HTTPException(404, "Nie ma takiego eksportu")
    return _job_view(job)


@router.post("/edit/job/{jid}/cancel")
async def edit_cancel(jid: str):
    job = _edit.jobs.get(jid)
    if not job:
        raise HTTPException(404, "Nie ma takiego eksportu")
    if job.get("state") == "running":
        job["state"] = "cancelled"
        proc = job.get("proc")
        if proc is not None:                     # Windows: całe zadanie (TerminateJobObject), poza nim kill()
            ed.zabij_drzewo(proc)
    return _job_view(job)


# ------------------------------------------------------------------ edytor: przekazanie do programów montażowych
# Projekt → FCPXML, OTIO, SRT, VTT albo rozdziały YouTube obok filmu, albo folder przekazania <film>-nle/ z notatką,
# co nie przechodzi 1:1 (eksport_nle.py, ten sam co `projekt.py eksport-nle` Wideografa).
nle = _load("jarvo_hq_eksport_nle", "eksport_nle.py")


@router.post("/edit/nle")
async def edit_nle(request: Request):
    """{path, format: fcpxml|otio|srt|vtt|rozdzialy|folder, project?, kopie?}: bez `project` bierze zapisany projekt;
    odpowiedź: ścieżka pliku albo folderu, `braki` (co nie przechodzi 1:1), przy rozdziałach i folderze ich tekst."""
    body = await request.json()
    film = _film(str(body.get("path") or ""))
    fmt = str(body.get("format") or "")
    if fmt not in (*nle.FORMATY, "folder"):
        raise HTTPException(400, f"Format: {', '.join(nle.FORMATY)} albo folder")

    def zrob() -> dict:
        proj = body.get("project")
        if proj is None:
            try:
                proj = json.loads(ed.project_path(film).read_text(encoding="utf-8"))
            except (OSError, ValueError):
                raise HTTPException(404, "Film nie ma zapisanego projektu edytora")
        o = nle.os_nle(proj, _media_path, info=_probe, nazwa=film.stem)
        out = {"braki": o["braki"]}
        if fmt == "folder":              # `pliki`: do pobrania, względem folderu (bez kopii mediów)
            cel = film.with_name(f"{film.stem}-nle")
            out["pliki"] = nle.folder_przekazania(o, cel, kopie=bool(body.get("kopie")))
        else:
            cel = nle.zapisz(o, fmt, film.with_name(film.stem + nle.OBOK_FILMU[fmt]))
        out["path"] = cel.as_posix()
        if fmt in ("rozdzialy", "folder"):
            out.update(rozdzialy=nle.rozdzialy_tekst(o), ostrzezenie=nle.ostrzezenie_rozdzialow(o))
        return out

    try:
        return await asyncio.to_thread(zrob)
    except ed.ProjectError as exc:
        raise HTTPException(400, str(exc))


# ------------------------------------------------------------------ edytor: „Edytuj ujęcie” filmu z kodu
# Klip, którego obraz powstał ze strony animacji (projekt.py z-kodu --strona): nowe wartości parametrów strony idą do
# parametry.json, a projekt.py popraw-ujecie w tle renderuje tylko odcinek strony tego klipu i podmienia jego obraz
# w projekcie. Stary plik zostaje w <film>-sciezki/, więc „Cofnij” w edytorze wraca do niego; film składa eksport.
async def _run_ujecie(job: dict, cmd: list[str], parametry: Path | None, stare: str | None) -> None:
    def start(proc) -> None:
        ed.przypnij_drzewo(proc)
        job.update(proc=proc)

    def postep(line: bytes) -> None:             # w wątku programu: html_wideo.py pisze „klatka” po każdej klatce
        if line.strip() == b"klatka":
            job["klatki"] = job.get("klatki", 0) + 1
            job["progress"] = min(0.95, job["klatki"] / max(1, job["klatek"]))

    try:
        code, _out, err = await przenosne.uruchom(cmd, na_linie=postep, przy_starcie=start)
        if job.get("state") == "cancelled":
            return
        if code != 0:
            linie = [x for x in err.decode("utf-8", "replace").splitlines() if x.strip()]
            job.update(state="error", error=(linie or [f"projekt.py zakończył się kodem {code}"])[-1][:400])
            return
        job.update(state="done", progress=1.0)
    except Exception as exc:  # zadanie ma skończyć się stanem, nie wiszącym „w toku”
        job.update(state="error", error=str(exc)[:400])
    finally:
        proc = job.pop("proc", None)
        if proc is not None:
            ed.zabij_drzewo(proc)
        job["ended"] = time.time()
        if job.get("state") != "done" and parametry is not None and stare is not None:
            # ujęcie zostało stare: parametry.json też wraca, żeby strona dalej opisywała obraz z filmu
            tmp = parametry.with_name(f".{parametry.name}.part")
            tmp.write_text(stare, encoding="utf-8", newline="\n")
            anim._zastap(tmp, parametry)


@router.post("/edit/ujecie")
async def edit_ujecie(request: Request):
    """{path, id, wartosci}: parametry strony → parametry.json, render tylko zakresu strony klipu `id` (zapisany
    projekt) i podmiana jego obrazu; postęp przez /edit/job, błąd albo przerwanie przywraca parametry.json."""
    import uuid

    body = await request.json()
    film = _film(str(body.get("path") or ""))
    try:
        proj = json.loads(ed.project_path(film).read_text(encoding="utf-8"))
    except (OSError, ValueError):
        raise HTTPException(404, "Film nie ma zapisanego projektu edytora")
    c = next((x for x in proj.get("clips") or [] if isinstance(x, dict) and x.get("id") == body.get("id")), None)
    if c is None:
        raise HTTPException(404, "Nie ma tego klipu w zapisanym projekcie")
    zakres = ed.zakres_strony(proj, c)
    if zakres is None:
        raise HTTPException(400, "Ten klip nie powstał ze strony animacji (projekt.py z-kodu --strona)")
    if abs(float(c.get("speed") or 1) - 1) > 1e-6:
        raise HTTPException(400, "Ujęcie da się przerenderować tylko w tempie 1×")
    strona = core.safe_path(str(proj["zKodu"]["strona"]["plik"]), ROOTS)
    if strona is None:
        raise HTTPException(404, "Strona animacji poza katalogami floty albo nie istnieje")
    skrypt = _wideo_skrypt("projekt.py")
    if skrypt is None:
        raise HTTPException(503, "Brak projekt.py (profil Wideografa nie jest zainstalowany)")
    if any(j.get("state") == "running" and j.get("kind") == "ujecie" for j in _edit.jobs.values()):
        raise HTTPException(409, "Trwa render innego ujęcia: poczekaj, aż się skończy / Another shot is rendering: wait until it ends")
    wartosci = body.get("wartosci") or {}
    parametry, stare = None, None
    if wartosci:
        parametry = strona.parent / anim.PARAMETRY
        if not parametry.is_file():
            raise HTTPException(400, "Strona nie ma parametry.json")
        stare = await asyncio.to_thread(parametry.read_text, encoding="utf-8")
        try:
            await asyncio.to_thread(anim.zapisz, strona, wartosci)
        except anim.ParamError as exc:
            raise HTTPException(400, str(exc))
    for jid in [k for k, j in _edit.jobs.items() if j.get("ended") and time.time() - j["ended"] > 3600]:
        _edit.jobs.pop(jid, None)
    fps = float((proj.get("canvas") or {}).get("fps") or 30)
    jid = uuid.uuid4().hex[:12]
    job = {"id": jid, "kind": "ujecie", "state": "running", "progress": 0.0, "started": time.time(), "klip": c["id"],
           "zakres": list(zakres), "klatek": max(1, round((zakres[1] - zakres[0]) * fps) + 1)}
    _edit.jobs[jid] = job
    # Python venvu narzędzi (@@PY@@ skilli: Playwright do renderu strony); bez niego ten sam Python co panel
    py = os.environ.get("JARVO_TOOLS_PYTHON") or sys.executable
    cmd = [py, str(skrypt), "popraw-ujecie", str(film), str(c["id"]), "--bez-renderu", "--postep"]
    job["task"] = asyncio.create_task(_run_ujecie(job, cmd, parametry, stare))
    return _job_view(job)


# ------------------------------------------------------------------ „Odpal”: podgląd stron na :9120
# Strona zrobiona przez agenta otwiera się w nowej karcie z osobnego portu, pod adresem z losowym
# tokenem (wydaje go zalogowany dashboard albo agent przez scripts/jarvo_link.py; wspólny plik linków). Nagłówek CSP sandbox daje jej nieprzezroczyste
# pochodzenie: skrypty strony działają, ale nie widzą sesji dashboardu i nie wyślą do niego ciasteczek.
PREVIEW_PORT = int(os.environ.get("JARVO_PREVIEW_PORT", "9120"))
# adres nasłuchu podglądu: sam komputer (0.0.0.0 otworzyłoby okno zapory i port w sieci lokalnej)
PREVIEW_BIND = os.environ.get("JARVO_PREVIEW_BIND") or "127.0.0.1"
PREVIEW_CSP = ("sandbox allow-scripts allow-forms allow-popups allow-modals allow-downloads "
               "allow-popups-to-escape-sandbox")
# stan wspólny dla ponownych importów pluginu (dashboard może przeładować pluginy w tym samym procesie)
_preview = sys.modules.setdefault("jarvo_hq_preview_state", type(sys)("jarvo_hq_preview_state"))
if not hasattr(_preview, "error"):
    _preview.error = None


def _port_podgladu() -> int:
    """Port, na którym serwer podglądu naprawdę słucha (po zapasowym porcie od systemu inny niż JARVO_PREVIEW_PORT)."""
    return getattr(_preview, "port", None) or PREVIEW_PORT


def _adres_podgladu() -> str:
    """Adres serwera podglądu dla agentów (state/preview.json, scripts/jarvo_link.py): 127.0.0.1 (localhost bywa najpierw
    ::1, a serwer słucha tylko na IPv4)."""
    return os.environ.get("JARVO_PREVIEW_URL") or f"http://127.0.0.1:{_port_podgladu()}"


def _klasa_serwera(baza):
    """Serwer nasłuchu podglądu i ekranu. Na Windows SO_EXCLUSIVEADDRUSE zamiast SO_REUSEADDR: z SO_REUSEADDR inny
    proces może przypiąć się do tego samego portu i przejąć połączenia (W10)."""
    import socket

    class Serwer(baza):
        daemon_threads = True
        allow_reuse_address = os.name != "nt"

        def server_bind(self):
            if os.name == "nt" and hasattr(socket, "SO_EXCLUSIVEADDRUSE"):
                self.socket.setsockopt(socket.SOL_SOCKET, socket.SO_EXCLUSIVEADDRUSE, 1)
            # bez HTTPServer.server_bind: ten woła socket.getfqdn(adres), a odwrotny DNS adresu pętli zwrotnej
            # potrafi trwać sekundami (macOS w CI); nazwy serwera handler i tak nie używa
            import socketserver
            socketserver.TCPServer.server_bind(self)
            host, port = self.server_address[:2]
            self.server_name, self.server_port = str(host), port

    return Serwer


def nasluch(baza, adres: str, port: int, handler):
    """Serwer na (adres, port). Windows: WinError 10013 (port w zakresie, który Hyper-V albo WinNAT zarezerwował po
    starcie systemu) = zapasowo port od systemu (0); wołający czyta prawdziwy z `server_address`."""
    klasa = _klasa_serwera(baza)
    try:
        return klasa((adres, port), handler)
    except PermissionError as exc:
        if os.name != "nt" or getattr(exc, "winerror", None) != 10013 or not port:
            raise
        return klasa((adres, 0), handler)


_ZAKRES = re.compile(r"bytes=(\d*)-(\d*)")


def _zakres(naglowek: str | None, rozmiar: int) -> tuple[int, int] | None:
    """Nagłówek Range → (pierwszy, ostatni bajt); None = cały plik (brak, kilka zakresów, zły zapis). ValueError =
    zakres poza plikiem (416)."""
    m = _ZAKRES.fullmatch((naglowek or "").strip())
    if not m or not (m[1] or m[2]):
        return None
    if not m[1]:                                 # „-N”: ostatnie N bajtów
        a, b = max(0, rozmiar - int(m[2])), rozmiar - 1
    else:
        a, b = int(m[1]), int(m[2]) if m[2] else rozmiar - 1
        if m[2] and b < a:
            return None
    if a >= rozmiar:
        raise ValueError("zakres poza plikiem")
    return a, min(b, rozmiar - 1)


def _preview_handler():
    from http.server import BaseHTTPRequestHandler
    from urllib.parse import unquote, urlsplit

    class Handler(BaseHTTPRequestHandler):
        server_version = "jarvo-preview"
        sys_version = ""

        def log_message(self, *a):  # bez logów każdego żądania
            pass

        def _fail(self, code: int, text: str):
            # send_error wkłada tekst do linii statusu (latin-1): polskie znaki by go wysadziły
            data = f"<!doctype html><meta charset=utf-8><title>{code}</title><p>{text}</p>".encode()
            self.send_response(code)
            self.send_header("Content-Type", "text/html; charset=utf-8")
            self.send_header("Content-Length", str(len(data)))
            self.send_header("Content-Security-Policy", "sandbox")
            self.end_headers()
            self.wfile.write(data)

        def _static(self, data: bytes, ctype: str, body: bool, csp: str | None = None):
            self.send_response(200)
            self.send_header("Content-Type", ctype)
            self.send_header("Content-Length", str(len(data)))
            if csp:
                self.send_header("Content-Security-Policy", csp)
            self.send_header("X-Content-Type-Options", "nosniff")
            self.send_header("Cache-Control", "no-store")
            self.send_header("Access-Control-Allow-Origin", "*")
            self.end_headers()
            if body:
                self.wfile.write(data)

        def _serve(self, body: bool):
            parts = urlsplit(self.path)
            path = unquote(parts.path)
            # mostek podglądu animacji (HQ ↔ strona przez postMessage) i wspólne biblioteki animacji (three, gsap)
            if path == "/_jarvo/most.js":
                return self._static(anim.MOST_JS.encode(), "text/javascript; charset=utf-8", body)
            if path.startswith("/_lib/"):
                lib = core.lib_file(path[len("/_lib/"):])
                if lib is None:
                    return self._fail(404, "Nie ma takiej biblioteki.")
                return self._static(lib.read_bytes(), core.typ_pliku(lib.name), body)
            token, _, rel = path.lstrip("/").partition("/")
            root = core.link_root(core.LINKS_FILE, token, time.time())
            if root is None:
                return self._fail(404, "Link wygasł albo jest błędny. Kliknij „▶ Odpal” w Jarvo HQ jeszcze raz. "
                                       "/ This link expired or is wrong: click “▶ Run” in Jarvo HQ again.")
            if not rel and not path.endswith("/"):
                self.send_response(301)
                self.send_header("Location", f"/{token}/")
                return self.end_headers()
            p = core.site_file(root, rel, ROOTS)
            if p is None:
                return self._fail(404, "Nie ma takiego pliku.")
            ctype = core.typ_pliku(p.name)              # jawna mapa: rejestr Windows nie zmieni typów (W10)
            z_mostem = "jarvo-podglad=1" in parts.query and p.suffix.lower() in (".html", ".htm")
            try:                                        # most: tylko podgląd animacji w HQ, nie „▶ Odpal”
                f = io.BytesIO(anim.wstrzyknij_most(p.read_bytes())) if z_mostem else p.open("rb")
            except OSError:                             # zniknął po sprawdzeniu, bez prawa odczytu
                return self._fail(404, "Nie ma takiego pliku.")
            with f:
                try:
                    self._plik(f, ctype, body)
                except ConnectionError:                 # odtwarzacz przewinął albo zamknął kartę
                    self.close_connection = True

        def _plik(self, f, ctype: str, body: bool):
            """Plik strumieniem i z `Range` (206): bez zakresów Safari nie odtwarza filmu, a cały duży plik szedł do
            pamięci panelu. Bez ETag nie ma czego porównać z `If-Range`, więc taka prośba dostaje całość."""
            rozmiar = f.seek(0, os.SEEK_END)
            try:
                zakres = _zakres(self.headers.get("Range"), rozmiar) if body and not self.headers.get("If-Range") else None
            except ValueError:
                self.send_response(416)
                self.send_header("Content-Range", f"bytes */{rozmiar}")
                self.send_header("Content-Length", "0")
                return self.end_headers()
            a, b = zakres or (0, rozmiar - 1)
            self.send_response(206 if zakres else 200)
            self.send_header("Content-Type", ctype)
            self.send_header("Content-Length", str(b - a + 1))
            self.send_header("Accept-Ranges", "bytes")
            if zakres:
                self.send_header("Content-Range", f"bytes {a}-{b}/{rozmiar}")
            self.send_header("Content-Security-Policy", PREVIEW_CSP)
            self.send_header("X-Content-Type-Options", "nosniff")
            self.send_header("Referrer-Policy", "no-referrer")
            self.send_header("Cache-Control", "no-store")
            self.send_header("Access-Control-Allow-Origin", "*")   # moduły JS i fonty z nieprzezroczystego pochodzenia
            self.end_headers()
            f.seek(a)
            zostalo = b - a + 1 if body else 0
            while zostalo and (kawalek := f.read(min(zostalo, 256 * 1024))):
                self.wfile.write(kawalek)
                zostalo -= len(kawalek)

        def do_GET(self):
            self._serve(True)

        def do_HEAD(self):
            self._serve(False)

    return Handler


def _zapisz_info_podgladu() -> None:
    """state/preview.json dla agentów (scripts/jarvo_link.py): adres podglądu na tym komputerze i, gdy panel słucha
    w sieci Tailscale, adres w sieci (link z niego otwiera się na telefonie i komputerze właściciela)."""
    try:
        info = core.JARVO_DIR / "state" / "preview.json"
        info.parent.mkdir(parents=True, exist_ok=True)
        tmp = info.with_suffix(".tmp")
        siec_srv = getattr(_preview, "siec", None)
        dane = {"url": _adres_podgladu(), "port": _port_podgladu()}
        if siec_srv is not None:
            dane["url_siec"] = f"http://{siec_srv.server_address[0]}:{siec_srv.server_address[1]}"
        tmp.write_text(json.dumps(dane), encoding="utf-8")
        przenosne.zastap(tmp, info)
    except OSError:
        pass


def podglad_w_sieci(adres: str | None) -> None:
    """Podgląd stron (losowy token, CSP sandbox) także na adresie panelu w sieci Tailscale, póki panel tam słucha:
    „Odpal stronę” z telefonu i Maca otwiera http://<adres sieci>:<port podglądu>/… (12.12: w instalacji natywnej
    podgląd słuchał tylko na 127.0.0.1, więc strona z panelu w sieci się nie otwierała). None = koniec nasłuchu."""
    import threading
    from http.server import ThreadingHTTPServer

    stary = getattr(_preview, "siec", None)
    if stary is not None and stary.server_address[0] != adres:
        _preview.siec = None
        stary.shutdown()
        stary.server_close()
    if adres and getattr(_preview, "siec", None) is None and getattr(_preview, "server", None) \
            and PREVIEW_BIND not in ("0.0.0.0", "::"):
        try:
            srv = nasluch(ThreadingHTTPServer, adres, _port_podgladu(), _preview_handler())
        except OSError as exc:
            _log_hq(f"podgląd stron w sieci: nie słucham na {adres}:{_port_podgladu()} ({exc.strerror})")
            return
        _preview.siec = srv
        threading.Thread(target=srv.serve_forever, name="jarvo-preview-siec", daemon=True).start()
    _zapisz_info_podgladu()


def _start_preview() -> None:
    if getattr(_preview, "server", None) or PREVIEW_PORT == 0:
        return
    import threading
    from http.server import ThreadingHTTPServer

    try:
        srv = nasluch(ThreadingHTTPServer, PREVIEW_BIND, PREVIEW_PORT, _preview_handler())
    except OSError as exc:
        _preview.error = f"port {PREVIEW_PORT} zajęty ({exc.strerror})"
        return
    _preview.server, _preview.port = srv, srv.server_address[1]
    threading.Thread(target=srv.serve_forever, name="jarvo-preview", daemon=True).start()
    _zapisz_info_podgladu()


try:
    _start_preview()
except Exception as _exc:
    _preview.error = str(_exc)


@router.post("/site")
async def site(request: Request):
    """Adres podglądu strony dla pliku wynikowego (HTML): {port, path}; przeglądarka składa host."""
    body = await request.json()
    p = core.safe_path(str(body.get("path") or ""), ROOTS)
    if p is None:
        raise HTTPException(404, "Plik poza katalogami floty albo nie istnieje")
    if not getattr(_preview, "server", None):
        raise HTTPException(503, f"Podgląd stron nie działa: {_preview.error or 'serwer nie wystartował'}")
    root = core.site_root(p, ROOTS)
    token = await asyncio.to_thread(core.link_for, core.LINKS_FILE, root, time.time())
    # nazwy z „#”, „?”, „%” i spacjami (np. „raport #1.html”) jako jeden adres; serwer podglądu robi unquote
    from urllib.parse import quote
    rel = quote(p.relative_to(root).as_posix(), safe="/")
    return {"port": _port_podgladu(), "path": f"/{token}/{rel}"}


# ------------------------------------------- animacja HTML: podgląd na żywo i parametry (animacja.py)


@router.post("/anim/info")
async def anim_info(request: Request):
    """Link podglądu (mostek przez postMessage, bez pętli podglądu strony), parametry ze schematu i stan pomiaru.
    POST, bo wydaje token podglądu (zapis w state/preview-links.json): trasy GET niczego nie zapisują (ochrona.py)."""
    body = await request.json()
    p = core.safe_path(str(body.get("path") or ""), ROOTS)
    if p is None or not anim.to_animacja(p):
        raise HTTPException(404, "To nie animacja z kontraktem __seek (kontrakt-html.md) albo plik poza katalogami floty")
    if not getattr(_preview, "server", None):
        raise HTTPException(503, f"Podgląd stron nie działa: {_preview.error or 'serwer nie wystartował'}")
    from urllib.parse import quote
    root = p.parent
    token = await asyncio.to_thread(core.link_for, core.LINKS_FILE, root, time.time())
    return {"plik": p.as_posix(), "podglad": {"port": _port_podgladu(),
                                              "path": f"/{token}/{quote(p.name)}?render=1&jarvo-podglad=1"},
            "parametry": await asyncio.to_thread(anim.wczytaj, p), "pomiar": await asyncio.to_thread(anim.pomiar, p)}


# ------------------------------------------------------ „Pokaż w folderze”
# Folder otwiera sam dashboard: Eksplorator z zaznaczonym plikiem (Windows), Finder (`open -R`, macOS),
# menedżer plików z katalogiem (`xdg-open`, Linux z pulpitem); ścieżka po safe_path, program bez powłoki.


def _otworz_folder(polecenie: list[str] | str) -> None:
    """Program menedżera plików bez czekania (explorer.exe kończy się kodem 1 także po sukcesie); wątek zbiera kod
    wyjścia, żeby na POSIX nie zostawał proces zombie."""
    import subprocess
    import threading

    proc = subprocess.Popen(polecenie, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                            stderr=subprocess.DEVNULL, close_fds=True)
    threading.Thread(target=proc.wait, name="jarvo-folder", daemon=True).start()


@router.post("/reveal")
async def reveal(request: Request):
    body = await request.json()
    p = core.safe_path(str(body.get("path") or ""), ROOTS)
    if p is None:
        raise HTTPException(404, "Plik poza katalogami floty albo nie istnieje")
    polecenie = core.polecenie_folderu(p)
    if polecenie is None:
        raise HTTPException(503, "Na tym komputerze nie ma pulpitu, więc folderu nie otworzę. Ścieżkę możesz "
                                 "skopiować.")
    try:
        await asyncio.to_thread(_otworz_folder, polecenie)
    except OSError as exc:
        raise HTTPException(503, f"Nie udało się otworzyć folderu ({exc.__class__.__name__}). Ścieżkę możesz "
                                 "skopiować.") from None
    return JSONResponse({"ok": True}, status_code=202)


@router.get("/host")
async def host_info():
    """Co umie host: otwieranie folderów, ścieżka danych po stronie Windows, port podglądu, korzeń danych
    (`katalog_danych`, z „/”: przeglądarka rozpoznaje po nim ścieżki floty w tekście, 07-sciezki.js)."""
    st = _update_state()
    h = st.get("host") or {}
    folder = core.polecenie_folderu(HOME) is not None
    return {"explorer": folder, "data_win": h.get("data_win"),
            "data_host": h.get("data_host"), "preview": bool(getattr(_preview, "server", None)),
            "preview_port": _port_podgladu(), "katalog_danych": sciezki.jako_tekst(HOME)}


# --------------------------------------------------------------------------- REACTOR (Kernel i model Local AI)
# Liczby monitora `reactor` z serwera GPU: reactor_api.py tam (KERNEL/monitor), tunel SSH Kernela tutaj
# (reactor-tunel.service → 127.0.0.1:18797). Gdy zdalny tunel nie odpowiada, odczyt daje lokalny `llama-server`
# (reaktor_lokalny.py: dziennik `--log-file` + `GET /slots`, bez /proc). Brak obu = {"ok": false}.
REACTOR_URL = os.environ.get("JARVO_REACTOR_URL", "http://127.0.0.1:18797/json")
REAKTOR_LOKALNY = None


@router.get("/reactor")
async def reactor():
    try:
        async with httpx.AsyncClient(timeout=1.5) as c:
            r = await c.get(REACTOR_URL)
        if r.status_code == 200:
            return Response(r.content, media_type="application/json", headers={"Cache-Control": "no-store"})
    except httpx.HTTPError:
        pass
    if REAKTOR_LOKALNY is not None:
        dane = _pisanie_mlx(await asyncio.to_thread(REAKTOR_LOKALNY.odczyt))
        return JSONResponse(dane, headers={"Cache-Control": "no-store"})
    return {"ok": False}


_MLX_PISANIE: dict[str, Any] = {"pid": "", "proby": []}     # (czas, tokeny) bieżącej odpowiedzi modelu MLX
_MLX_LOKALNE: dict[str, bool] = {}                            # przebieg → czy idzie na model lokalny


def _pisanie_mlx(dane: Mapping) -> Mapping:
    """Pisanie modelu MLX w REACTOR: `mlx_lm server` nie loguje tokenów odpowiedzi, więc faza i tempo pisania biorą się
    z tekstu, który panel dostaje w strumieniu tury na modelu lokalnym (ok. 4 znaki na token, oznaczone jako szacunek).
    Zwraca kopię z nadpisanym `llm`, żeby nie mutować buforowanego wyniku `REAKTOR_LOKALNY.odczyt()`."""
    llm = dane.get("llm") if isinstance(dane, Mapping) else None
    if not isinstance(llm, dict) or llm.get("backend") != "mlx-lm" or llm.get("phase") == "prefill":
        return dane
    s = _silnik()
    rej = getattr(s, "rejestr", None) if s is not None else None
    if rej is None:
        return dane
    teraz = time.monotonic()
    pid_akt, znaki = "", 0
    for pid, dz in list(getattr(rej, "_dzienniki", {}).items()):
        if getattr(dz, "koniec_at", None) is not None:
            continue
        lok = _MLX_LOKALNE.get(pid)
        if lok is None:
            try:
                lok = rej._dostawca_przebiegu(rej.db.przebieg(pid)).removeprefix("custom:") == "local-ai"
            except Exception:
                lok = False
            _MLX_LOKALNE[pid] = lok
        if lok and getattr(dz, "tekst", ""):
            pid_akt, znaki = pid, len(dz.tekst)
    if len(_MLX_LOKALNE) > 200:
        _MLX_LOKALNE.clear()
    llm_kopia = dict(llm)
    roz.reaktor_lokalny.pisanie_z_tekstu(llm_kopia, _MLX_PISANIE, teraz, pid_akt, znaki)
    return {**dane, "llm": llm_kopia}


# --------------------------------------------------------------------------- czat

def _read_env(path: Path) -> dict[str, str]:
    out = {}
    try:
        for line in path.read_text(encoding="utf-8").splitlines():
            if "=" in line and not line.lstrip().startswith("#"):
                k, _, v = line.partition("=")
                out[k.strip().removeprefix("export ").strip()] = v.strip().strip('"').strip("'")
    except OSError:
        pass
    return out


def _api_target(name: str) -> tuple[str, str]:
    """(bazowy URL profilu, klucz). Profil domyślny bez prefiksu, nazwany pod /p/<profil>."""
    if name in ("default", ""):
        key = _read_env(HOME / ".env").get("API_SERVER_KEY", "")
        return API_BASE, key
    key = _read_env(HOME / "profiles" / name / ".env").get("API_SERVER_KEY", "")
    return f"{API_BASE}/p/{name}", key


def _sessions() -> dict:
    try:
        return json.loads(SESSIONS_FILE.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return {}


def _save_sessions(data: dict) -> None:
    SESSIONS_FILE.parent.mkdir(parents=True, exist_ok=True)
    tmp = SESSIONS_FILE.with_suffix(".tmp")
    tmp.write_text(json.dumps(data, indent=1), encoding="utf-8")
    przenosne.zastap(tmp, SESSIONS_FILE)          # czytany równolegle przez inne trasy czatu (W08)


async def _ensure_session(client: httpx.AsyncClient, name: str, base: str, key: str) -> str:
    sid = _sessions().get(name)
    headers = {"Authorization": f"Bearer {key}"}
    if sid and sid != "None":
        r = await client.get(f"{base}/api/sessions/{sid}", headers=headers)
        if r.status_code == 200:
            return sid
        if r.status_code != 404:
            # chwilowy błąd gatewaya (restart): nie zakładamy nowej sesji, żeby nie zgubić rozmowy
            raise HTTPException(502, _api_error(r, name))
    # tytuły sesji w Hermesie są unikalne: agent + czas
    title = f"Jarvo HQ · {name} · {time.strftime('%Y-%m-%d %H:%M:%S')}"
    r = await client.post(f"{base}/api/sessions", headers=headers, json={"title": title})
    if r.status_code >= 300:
        raise HTTPException(502, _api_error(r, name))
    sid = session_id_from(r.json())
    if not sid:
        raise HTTPException(502, "Gateway nie zwrócił identyfikatora sesji")
    data = _sessions()
    data[name] = sid
    _save_sessions(data)
    return sid


def session_id_from(body: dict) -> str | None:
    """Id sesji z odpowiedzi POST /api/sessions ({"object": "hermes.session", "session": {"id": …}})."""
    sess = body.get("session") if isinstance(body.get("session"), dict) else body
    sid = sess.get("id") or sess.get("session_id")
    return str(sid) if sid else None


def _api_error(r: httpx.Response, name: str) -> str:
    if r.status_code == 401:
        return f"Gateway odrzucił klucz profilu {name} (API_SERVER_KEY w jego .env). Uruchom deploy ponownie."
    try:
        body = r.json()
    except ValueError:
        body = None
    detail = body.get("error") if isinstance(body, dict) else None
    if isinstance(detail, dict):
        detail = detail.get("message") or detail.get("code")
    return f"Gateway ({r.status_code}): {detail or r.text[:200]}"


_chat_runs: set = set()


@router.post("/chat/{name}/send")
async def chat_send(name: str, request: Request):
    _agent(name)
    body = await request.json()
    attachments = []
    for raw in body.get("attachments") or []:
        p = core.safe_path(str(raw), ROOTS)
        if p is None:
            raise HTTPException(400, f"Załącznik poza katalogami floty albo nie istnieje: {raw}")
        attachments.append(p.as_posix())
    message = core.compose_message(str(body.get("message") or ""), attachments)
    if not message:
        raise HTTPException(400, "Pusta wiadomość")
    # obrazy idą też jako części wiadomości: model z widzeniem je zobaczy, bez widzenia Hermes zamieni je
    # na opis (vision_analyze). Tylko data:image, najwyżej 4 i ~8 MB razem (limit gatewaya to 10 MB).
    images = [str(u) for u in (body.get("images") or [])[:4]
              if isinstance(u, str) and u.startswith(("data:image/png;", "data:image/jpeg;", "data:image/webp;", "data:image/gif;"))]
    if sum(len(u) for u in images) > 8_000_000:
        raise HTTPException(413, "Obrazy są za duże (razem ponad ~6 MB). Wyślij mniej naraz.")
    payload = [{"type": "text", "text": message}, *({"type": "image_url", "image_url": {"url": u}} for u in images)] \
        if images else message
    base, key = _api_target(name)
    if not key:
        raise HTTPException(503, f"Profil {name} nie ma API_SERVER_KEY. Uruchom deploy (install-fleet go generuje).")

    client = httpx.AsyncClient(timeout=httpx.Timeout(connect=10, read=None, write=30, pool=10))
    try:
        sid = await _ensure_session(client, name, base, key)
    except httpx.HTTPError as exc:
        await client.aclose()
        raise HTTPException(503, f"Gateway niedostępny: {exc}") from exc
    except HTTPException:
        await client.aclose()
        raise

    # Odbiór od gatewaya w tle, niezależnie od przeglądarki: zamknięta karta, odświeżenie albo zerwane Wi-Fi nie
    # przerywają pracy agenta (zerwany strumień = przerwany run). Wynik zostaje w sesji i w historii czatu HQ.
    queue: asyncio.Queue = asyncio.Queue()
    listening = {"on": True}

    async def pump():
        try:
            async with client.stream(
                    "POST", f"{base}/api/sessions/{sid}/chat/stream",
                    headers={"Authorization": f"Bearer {key}", "Accept": "text/event-stream"},
                    json={"message": payload}) as r:
                if r.status_code >= 300:
                    await r.aread()
                    err = {"message": _api_error(r, name)}
                    queue.put_nowait(f"event: error\ndata: {json.dumps(err, ensure_ascii=False)}\n\n".encode())
                    return
                async for chunk in r.aiter_raw():
                    if listening["on"]:
                        queue.put_nowait(chunk)
        except Exception as exc:  # noqa: BLE001 - każdy koniec bez odpowiedzi musi być widoczny w rozmowie
            if listening["on"]:
                opis = str(exc) or type(exc).__name__
                queue.put_nowait(f"event: error\ndata: {json.dumps({'message': f'Gateway: {opis}'})}\n\n".encode())
        finally:
            queue.put_nowait(None)
            await client.aclose()

    task = asyncio.create_task(pump())
    _chat_runs.add(task)                       # silna referencja: zadanie żyje do końca runu
    task.add_done_callback(_chat_runs.discard)

    async def stream():
        try:
            while True:
                item = await queue.get()
                if item is None:
                    return
                yield item
        finally:
            listening["on"] = False            # przeglądarka odeszła: pump dalej opróżnia strumień do końca

    return StreamingResponse(stream(), media_type="text/event-stream",
                             headers={"Cache-Control": "no-cache", "X-Accel-Buffering": "no",
                                      "X-Jarvo-HQ-Session": sid})


async def _przyjmij(request: Request, limit: int) -> dict | JSONResponse:
    """Plik z przeglądarki strumieniem → /opt/data/jarvo/inbox/<data>/<nazwa> (nazwa z X-File-Name, oczyszczona).
    Strumień idzie do pliku tymczasowego o losowej nazwie; docelowa nazwa jest rezerwowana atomowo (`O_EXCL`, jak
    obrazy rozmów w trasy_rozmow.py) dopiero po odebraniu całości, więc dwie równoczesne wysyłki o tej samej nazwie
    (albo wysyłka i obraz z wiadomości) nie nadpiszą sobie plików."""
    import secrets
    from urllib.parse import unquote

    inbox = core.JARVO_DIR / "inbox"
    nazwa = unquote(request.headers.get("X-File-Name", ""))
    teraz = time.time()                         # jedna data katalogu (wysyłka przez północ: katalog już istnieje)
    target = core.upload_target(inbox, nazwa, teraz)
    tmp = target.parent / f".{secrets.token_hex(8)}.part"
    size, rezerwacja = 0, None
    try:
        target.parent.mkdir(parents=True, exist_ok=True)
        with tmp.open("wb") as f:
            async for chunk in request.stream():
                size += len(chunk)
                if size > limit:
                    mb = limit // 2**20
                    return trasy_rozmow.blad(413, "za_duze", f"Plik większy niż {mb} MB",
                                             f"The file is larger than {mb} MB")
                f.write(chunk)
        if not size:
            return trasy_rozmow.blad(400, "pusty_plik", "Pusty plik", "The file is empty")
        for _proba in range(100):
            try:
                if os.path.lexists(target):     # Windows: O_EXCL przechodzi przez wiszące dowiązanie i tworzy jego cel
                    raise FileExistsError(target)
                os.close(os.open(target, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o644))
            except FileExistsError:
                target = core.upload_target(inbox, nazwa, teraz)
                continue
            rezerwacja = target
            break
        else:
            return trasy_rozmow.blad(409, "zapis", "Nie da się zapisać pliku, spróbuj jeszcze raz",
                                     "The file could not be saved, please try again")
        tmp.replace(target)                     # nadpisuje tylko własną, pustą rezerwację
        rezerwacja = None
        return core.file_entry(target, inbox)
    except OSError as exc:
        _log_hq(f"jarvo-hq: wysłany plik: zapis {type(exc).__name__}")
        return trasy_rozmow.blad(507, "dysk", "Nie da się zapisać pliku na dysku, sprawdź wolne miejsce",
                                 "The file could not be saved to disk, check free space")
    finally:
        for p in (tmp, rezerwacja):             # pusta rezerwacja nazwy po nieudanym zapisie też znika
            if p is not None:
                try:
                    p.unlink(missing_ok=True)
                except OSError:
                    pass


@router.post("/upload")
async def upload(request: Request):
    """Plik z czatu HQ (wklejony, przeciągnięty, z 📎) → inbox; limit jak dla załącznika rozmowy."""
    return await _przyjmij(request, core.UPLOAD_MAX)


@router.get("/health")
async def health():
    report = {"fleet": len(_fleet()), "kanban": (HOME / "kanban.db").exists(), "api_base": API_BASE, "agents": {}}
    async with httpx.AsyncClient(timeout=5) as client:
        for a in _fleet():
            base, key = _api_target(a["name"])
            entry = {"key": bool(key)}
            if key:
                try:
                    r = await client.get(f"{base}/v1/capabilities", headers={"Authorization": f"Bearer {key}"})
                    entry["api"] = r.status_code
                except httpx.HTTPError as exc:
                    entry["api"] = f"błąd: {exc.__class__.__name__}"
            report["agents"][a["name"]] = entry
    report.update(await _zdrowie_rozmow())
    return report


profil = _load("jarvo_hq_profil", "profil.py")


_profil_lock = asyncio.Lock()


@router.get("/diag/profil")
async def diag_profil(sekundy: float = 10.0):
    """Gdzie panel spędza czas procesora (profil.py): stosy wątków ważone czasem CPU, bez py-spy i ptrace. Pomiary
    po kolei: równoległe zajmowałyby wątki puli panelu do minuty i liczyłyby siebie nawzajem."""
    async with _profil_lock:
        return await asyncio.to_thread(profil.probkuj, min(max(sekundy, 1.0), 60.0))


# ----------------------------------------------------------------------------- aktualizacje
# Stan pisze pomocnik aktualizacji: usługa `aktualizacje` nadzorcy Jarva (`jarvo update --pomocnik`,
# jarvo/aktualizacja.py). Dashboard może tylko poprosić o sprawdzenie albo aktualizację tej samej gałęzi
# (plik update-request); poleceń nie wykonuje.
UPDATE_FILE = core.JARVO_DIR / "state" / "update.json"
UPDATE_REQUEST = core.JARVO_DIR / "state" / "update-request"
UPDATER_STALE = 5 * 60  # pomocnik daje znać co minutę (puls); dłuższa cisza = nie działa
RADA_POMOCNIKA = (
    "Pomocnik aktualizacji nie działa. W terminalu: jarvo serwis --restart aktualizacje (gdy serwis Jarva "
    "stoi: jarvo up). Zaktualizować możesz też poleceniem jarvo update.",
    "The update helper is not running. In a terminal run: jarvo serwis --restart aktualizacje (if the Jarvo "
    "service is stopped: jarvo up). You can also update with: jarvo update.",
    "jarvo serwis --restart aktualizacje",
)
PRACA_FILE = core.JARVO_DIR / "state" / "praca.json"
PRACA_STALE = 2 * 60     # silnik odświeża praca.json co minutę


def _praca() -> dict:
    """Praca floty z praca.json silnika (spec §15.3): {aktywne, opis}; stary albo brak pliku = 0."""
    try:
        d = json.loads(PRACA_FILE.read_text(encoding="utf-8"))
        if time.time() - float(d.get("at") or 0) < PRACA_STALE:
            return {"aktywne": int(d.get("aktywne") or 0), "opis": [str(x)[:120] for x in (d.get("opis") or [])][:12]}
    except (OSError, ValueError, TypeError):
        pass
    return {"aktywne": 0, "opis": []}


def _po_pracy() -> float | None:
    """Czas prośby „Zaktualizuj, gdy skończą” (meta silnika `aktualizacja_po_pracy`); None = nie czeka."""
    s = _silnik()
    if s is None or s.db is None:
        return None
    try:
        v = s.db.meta("aktualizacja_po_pracy")
        return float(v) if v else None
    except Exception:
        return None


def _update_state() -> dict:
    try:
        state = json.loads(UPDATE_FILE.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        state = {"online": False, "state": "unknown", "behind": 0}
    else:
        last = max(state.get(k) or 0 for k in ("checked_at", "started_at", "finished_at", "beat"))
        state["online"] = time.time() - last < UPDATER_STALE
        state["pending"] = UPDATE_REQUEST.exists()
        state["silent_for"] = int(time.time() - last) if last else None
        # pomocnik zniknął w trakcie (zamknięty WSL, restart, zawieszony deploy): nie udajemy, że trwa
        if not state["online"] and (state.get("state") == "updating" or state["pending"]):
            state["state"] = "stalled"
    state["natywnie"] = True
    if not state.get("online"):
        pl, en, polecenie = RADA_POMOCNIKA
        state["rada"] = {"komunikat": pl, "komunikat_en": en, "polecenie": polecenie}
    state["praca"] = _praca()
    state["po_pracy"] = _po_pracy()
    return state


@router.get("/update")
async def update_status():
    return await asyncio.to_thread(_update_state)


def _blad_update(status: int, kod: str, pl: str, en: str) -> JSONResponse:
    # `detail` zostaje dla zgodności, `blad` dla aplikacji
    return JSONResponse({"detail": pl, "blad": {"kod": kod, "komunikat": pl, "komunikat_en": en}}, status_code=status)


@router.post("/update")
async def update_request(request: Request):
    """`{action: check|update|cancel, gdy?: teraz|wolne}` (spec §15.3). `gdy: wolne` zapisuje w rozmowy.db prośbę
    „Zaktualizuj, gdy skończą”: plik update-request pisze silnik po 30 s bez pracy. `cancel` ją kasuje. Natywnie
    `teraz` przy karcie kanbana w toku też czeka (odpowiedź `gdy: wolne, powod: karty`): `jarvo update` i tak nie
    zaczyna w trakcie karty, a jego odmowa nie dochodziła do panelu (prośba „znikała” bez słowa)."""
    try:
        body = await request.json()
    except ValueError:
        body = None
    if not isinstance(body, dict):
        return _blad_update(422, "zle_dane", "Treść musi być obiektem JSON.", "The body must be a JSON object.")
    action, gdy = body.get("action"), body.get("gdy") or "teraz"
    if action not in ("check", "update", "cancel") or gdy not in ("teraz", "wolne"):
        return _blad_update(400, "zle_dane", "action: check, update albo cancel; gdy: teraz albo wolne.",
                            "action: check, update or cancel; gdy: teraz or wolne.")
    if action == "cancel":
        s = _silnik()
        if s is not None and s.dziala():
            await s.wykonaj_fn(s.db.usun_meta, "aktualizacja_po_pracy")
        HUB.nadaj("aktualizacja", await asyncio.to_thread(_update_state))
        return JSONResponse({"ok": True, "action": action}, status_code=200)
    state = await asyncio.to_thread(_update_state)
    if not state.get("online"):
        pl, en, _polecenie = RADA_POMOCNIKA
        return _blad_update(503, "pomocnik", pl, en)
    if state.get("state") == "updating":
        return _blad_update(409, "trwa", "Aktualizacja już trwa.", "An update is already running.")
    karty = []
    if action == "update" and gdy == "teraz":
        karty = await asyncio.to_thread(roz.prace.karty_w_toku, HOME / "kanban.db")
        if karty:
            gdy = "wolne"
    if action == "update" and gdy == "wolne":
        s = _silnik()
        if s is None or not s.dziala():
            if karty:
                return _blad_update(409, "karty", "Na tablicy pracuje agent, a aktualizacja nie może zaczekać, bo silnik "
                                    "rozmów nie działa. Spróbuj, gdy karta się skończy.",
                                    "An agent is working on the board and the update cannot wait because the "
                                    "conversation engine is not running. Try again when the card finishes.")
            return _blad_update(503, "silnik", "Silnik rozmów nie działa, więc nie mogę poczekać na koniec pracy.",
                                "The conversation engine is not running, so I cannot wait for work to finish.")
        await s.wykonaj_fn(s.db.ustaw_meta, "aktualizacja_po_pracy", repr(time.time()))
        HUB.nadaj("aktualizacja", await asyncio.to_thread(_update_state))
        odp = {"ok": True, "action": action, "gdy": gdy}
        if karty:
            odp.update(powod="karty", karty=[k["tytul"] for k in karty][:5])
        return JSONResponse(odp, status_code=202)
    UPDATE_REQUEST.parent.mkdir(parents=True, exist_ok=True)
    UPDATE_REQUEST.write_text(action, encoding="utf-8")
    if action == "update":
        s = _silnik()
        if s is not None and s.dziala():
            await s.wykonaj_fn(s.db.usun_meta, "aktualizacja_po_pracy")
    return JSONResponse({"ok": True, "action": action}, status_code=202)


# ------------------------------------------------------- powłoka /jarvo: zasoby aplikacji, próba ochrony zapisu
# Loader dist/index.js (scripts/hqbuild.py) wczytuje pakiet aplikacji dopiero na /jarvo, stąd: nazwy z hashem treści,
# bliźniak .gz i cache na rok (pliki pluginu dashboard serwuje z no-store). Tylko nazwy z białej listy.
ZASOBY = _HERE / "dist" / "zasoby"
# pakiety aplikacji (scripts/hqbuild.py PAKIETY): app-<pakiet>-<skrót>, mozg-<skrót>; narzędzia; kroje
ZASOB_WZOR = re.compile(r"^(?:(?:app(?:-[a-z]+)?|narzedzia|mozg)-[0-9a-f]{12}\.(?:js|css)|kroje/[A-Za-z0-9_.-]+\.(?:woff2|ttf))$")
ZASOB_TYPY = {".js": "text/javascript; charset=utf-8", ".css": "text/css; charset=utf-8",
              ".woff2": "font/woff2", ".ttf": "font/ttf"}
ZASOB_NAGLOWKI = {"Cache-Control": "private, max-age=31536000, immutable", "Vary": "Accept-Encoding",
                  "X-Content-Type-Options": "nosniff"}


def _zasob(nazwa: str, gzip_ok: bool) -> tuple[Path, dict] | None:
    """Plik zasobu do wysłania i nagłówki (gzip, gdy przeglądarka go przyjmuje i jest bliźniak .gz); None = 404."""
    if not ZASOB_WZOR.match(nazwa or ""):
        return None
    p = ZASOBY / nazwa
    if not core._within(p.resolve(), ZASOBY.resolve()):
        return None
    naglowki = dict(ZASOB_NAGLOWKI)
    gz = p.with_name(p.name + ".gz")
    if gzip_ok and gz.is_file():
        naglowki["Content-Encoding"] = "gzip"
        return gz, naglowki
    return (p, naglowki) if p.is_file() else None


@router.get("/zasoby/{nazwa:path}")
async def zasoby(nazwa: str, request: Request):
    hit = _zasob(nazwa, "gzip" in request.headers.get("accept-encoding", "").lower())
    if hit is None:
        raise HTTPException(404, "Nie ma takiego zasobu")
    return FileResponse(hit[0], media_type=ZASOB_TYPY[Path(nazwa).suffix], headers=hit[1])


# ----------------------------------------------------------------------------- rozmowy: silnik i trasy
# Silnik rozmów aplikacji (docs/HQ.md „Rozmowy”): wątek tła startowany przy imporcie wtyczki (aplikacja dashboardu
# ma lifespan, więc on_startup routera się nie wykona), jeden na proces; trasy w trasy_rozmow.py na tym routerze
# (ochrona CSRF z ochrona.Trasa). JARVO_HQ_SILNIK=0 wyłącza silnik (testy), trasy odpowiadają wtedy 503 `silnik`.
from types import SimpleNamespace  # noqa: E402

roz = SimpleNamespace(hq_core=core, ochrona=ochrona)
for _nazwa in ("agenci", "rozmowy", "czytnik", "kontekst", "wzmianki", "budzenia", "scalanie", "brama", "strumien",
               "przebiegi", "prace", "karty", "obserwator", "aplikacja", "podpowiedzi", "glos", "mozg",
               "omp_sesje", "czytnik_omp", "podagenci_omp", "rozmowcy", "raporty", "aktualizacje", "os_floty",
               "silnik", "opowiesc", "pierwsza_sesja",
               "komendy", "klucze_omp", "lokalne", "reaktor_lokalny", "wklejki"):
    setattr(roz, _nazwa, _load(f"jarvo_hq_{_nazwa}", f"{_nazwa}.py"))
trasy_rozmow = _load("jarvo_hq_trasy_rozmow", "trasy_rozmow.py")
roz.odzyskaj_zgody = trasy_rozmow.odzyskaj_zgody
trasy_aplikacji = _load("jarvo_hq_trasy_aplikacji", "trasy_aplikacji.py")
# kanał Aktualizacje (raporty.py, brief_dnia.py, aktualizacje.py): archiwum raportów rutyn z cron/output profili, które
# zbiera pętla silnika, lista spraw i poranny brief
RAPORTY = roz.aktualizacje.Aktualizacje(HOME, core.JARVO_DIR / "state" / "raporty.db", utajnij=ochrona.utajnij)
_dziennik_hq = roz.silnik.ustaw_dziennik(HOME / "logs" / "jarvo-hq.log"
                                         if os.environ.get("JARVO_HQ_SILNIK", "1") != "0" else None)
AGENCI = roz.agenci.Agenci(FLEET_FILE, core.JARVO_DIR / "state" / "agenci.json")
# oś zadań floty (os_floty.py, docs/HQ.md „Oś floty”): zbieracz w pętli silnika (czytnik state.db daje mu silnik),
# telefon-zadania.json pisze strażnik telefonu zgód w <stan> obok korzenia danych (jak zgody/plugin _zajmij_telefon)
OS_FLOTY = roz.os_floty.Zbieracz(
    core.JARVO_DIR / "state" / "os-floty.db", dane=HOME, rozmowy_db=core.JARVO_DIR / "state" / "rozmowy.db",
    kanban_db=HOME / "kanban.db", raporty_db=core.JARVO_DIR / "state" / "raporty.db",
    telefony=HOME.parent / "stan" / "telefon-zadania.json", omp=roz.omp_sesje,
    utajnij=ochrona.utajnij, log=_dziennik_hq.info)
# obraz „teraz” (flota_obraz.py, docs/HQ.md „Kto, co, czym”): kto pracuje, na czym i ile zajmuje; składa go runda osi
flota_obraz = _load("jarvo_hq_flota_obraz", "flota_obraz.py")
OS_FLOTY.obraz = flota_obraz.Teraz(
    core.JARVO_DIR, profile=HOME / "profiles", utajnij=ochrona.utajnij_krok, log=_dziennik_hq.info,
    model_profilu=lambda agent: _model_profilu(HOME / "profiles" / agent))


def _model_profilu(profil: Path) -> str:
    m = roz.aplikacja._config(profil).get("model")
    return str(m.get("default") or m.get("model") or "") if isinstance(m, dict) else str(m or "")


def _log_hq(linia: str) -> None:
    _dziennik_hq.info(linia)


def _wersja_paczki() -> str:
    """Wersja do `hello` strumienia: skrót paczki aplikacji (zmienia się po każdej aktualizacji)."""
    for p in sorted(ZASOBY.glob("app-rdzen-*.js")):
        return p.stem.rsplit("-", 1)[1]
    try:
        return json.loads((_HERE / "manifest.json").read_text(encoding="utf-8")).get("version", "")
    except (OSError, ValueError):
        return ""


WERSJA = _wersja_paczki()
_WERSJA_E2E: list[str] = []          # tylko test E2E nowej wersji (POST /e2e/wersja): wersja w hello zamiast WERSJA


mozg_zrodla = _load("jarvo_hq_mozg_zrodla", "mozg_zrodla.py")


def _silnik():
    return roz.silnik.instancja()


def _hello() -> dict:
    """Stan silnika w `hello` strumienia, tak samo jak w /health (`_zdrowie_rozmow`): brak instancji przy
    włączonym silniku = start się nie udał (`awaria`), przy JARVO_HQ_SILNIK=0 = `wylaczony`."""
    s = _silnik()
    if s is None:
        stan = "wylaczony" if os.environ.get("JARVO_HQ_SILNIK", "1") == "0" else "awaria"
    else:
        stan = "ok" if s.dziala() else ("awaria" if s.stan == "awaria" else "start")
    return {"wersja": _WERSJA_E2E[-1] if _WERSJA_E2E else WERSJA, "silnik": stan}


LOKALNE = roz.lokalne.Lokalne(zapisz_klucz=lambda k: (roz.mozg.ustaw_zmienna(HOME / ".env", roz.lokalne.KLUCZ_ENV, k),
                                                      _rozdaj_klucze(HOME)))
_KORZEN_STANU = Path(os.environ["JARVO_ROOT"]) if os.environ.get("JARVO_ROOT") else HOME.parent
REAKTOR_LOKALNY = roz.reaktor_lokalny.ReaktorLokalny(
    stan_dir=_KORZEN_STANU / "stan", logi_dir=_KORZEN_STANU / "logi", lokalne=LOKALNE,
)
LOKALNE.prefill_fn = REAKTOR_LOKALNY.prefill_zmierzony
threading.Thread(target=LOKALNE.serwery, name="jarvo-lokalne", daemon=True).start()


roz.po_koncu = lambda _przebieg, stan, tekst: LEKKIE.z_odpowiedzi(tekst) if stan == "gotowe" else None
OS_FLOTY.oddane = _oddane_filmy


def _start_silnika():
    stary = roz.silnik.instancja()
    if stary is not None:                     # drugi import wtyczki w tym samym procesie: ten sam silnik i hub
        return stary.hub
    hub = roz.strumien.Hub(log=_log_hq, hello=_hello)
    if os.environ.get("JARVO_HQ_SILNIK", "1") == "0":
        return hub
    try:
        s = roz.silnik.Silnik(moduly=roz, home=HOME, jarvo_dir=core.JARVO_DIR, api_base=API_BASE, agenci=AGENCI,
                              hub=hub, log=_log_hq, stan_aktualizacji=_update_state, raporty=RAPORTY, os_floty=OS_FLOTY,
                              lokalne=LOKALNE, mozg=mozg_zrodla.Zmiany(
                                  os.environ.get("JARVO_KNOWLEDGE_DIR") or core.JARVO_DIR / "knowledge",
                                  os.environ.get("JARVO_STATE_DIR") or core.JARVO_DIR / "state"))
        RAPORTY.angielski = s.angielski
        roz.silnik.zarejestruj(s).start(czekaj=2.0)
        roz.silnik.zahacz_uvicorn(hub.zamknij_wszystkie)
    except Exception as exc:  # wtyczka działa dalej (stare trasy), /health i hello mówią „awaria”
        _log_hq(f"jarvo-hq: silnik rozmów nie wystartował ({type(exc).__name__})")
    return hub


def _prace_sesji(klucz: str) -> list[dict] | None:
    """None oznacza, że czujnik sesji omp jeszcze nie zebrał stanu."""
    czujnik = getattr(getattr(_silnik(), "rozmowcy", None), "podagenci", None)
    stan = czujnik.stan(f"s:{klucz}") if czujnik is not None else {}
    return stan["podagenci"] if stan.get("podagenci_at") else None


OS_FLOTY.zrodlo_prac = _prace_sesji
HUB = _start_silnika()
trasy_rozmow.dolacz(router, m=roz, silnik=_silnik, hub=HUB, agenci=AGENCI, inbox=core.JARVO_DIR / "inbox", log=_log_hq)
# komendy po „/” w kompozytorze (komendy.py, docs/HQ.md „Komendy”): brama ich nie wykonuje, robi to panel
# model na tym komputerze (lokalne.py, docs/HQ.md „Model na tym komputerze”): serwery na standardowych portach
# 127.0.0.1 w oknie MODEL, podpięcie kodem `jarvo local-ai on`; pierwsze skanowanie w tle przy starcie panelu
# listy modeli dostawców z models.yml omp (odswiezanie_omp.py): pytane w tle, okno wyboru na nie nie czeka
ODSWIEZANIE_OMP = _load("jarvo_hq_odswiezanie_omp", "odswiezanie_omp.py").Odswiezanie(
    klucze=roz.klucze_omp, wpisy=lambda: roz.omp_sesje.wpisy(HOME).values(), env=roz.omp_sesje.env_sekretow,
    program=roz.omp_sesje.program_omp, log=_log_hq)
WYKONAWCA = roz.komendy.Wykonawca(m=roz, lokalne=LOKALNE, odswiezanie=ODSWIEZANIE_OMP)
if os.environ.get("JARVO_HQ_SILNIK", "1") != "0":
    ODSWIEZANIE_OMP.uruchom()
    threading.Thread(target=WYKONAWCA.podgrzej, args=(_silnik,), name="jarvo-modele-start", daemon=True).start()
roz.komendy.dolacz(router, m=roz, trasy=trasy_rozmow, silnik=_silnik, agenci=AGENCI, hub=HUB, log=_log_hq,
                   wykonawca=WYKONAWCA)


def _po_koncie_omp(dostawca: str) -> None:
    """Nowy klucz albo logowanie w omp: pasek nie pokazuje limitu poprzedniego konta, a dostawca dostaje nową próbę."""
    _limity_panelu.po_zapisie()
    if dostawca:
        ODSWIEZANIE_OMP.po_zapisie(dostawca)


# „Dodaj model” w rozmowie z sesją omp (klucze_omp.py, docs/HQ.md „Klucz API dla sesji omp”): klucz tej sesji do
# sejfu konfig/omp-klucze, `panel.sekrety` w sesje.json i (Anthropic, zgodny z OpenAI) models.yml omp
roz.klucze_omp.dolacz(router, trasy=trasy_rozmow, omp=roz.omp_sesje, dane=HOME, utajnij=ochrona.utajnij, log=_log_hq,
                      okna=lambda i: int(WYKONAWCA.model_omp(f"anthropic/{i}").get("okno") or 0),
                      po_zapisie=WYKONAWCA.zapomnij_katalog, po_koncie=_po_koncie_omp)
# panel w sieci Tailscale (siec.py, docs/HQ.md „Panel w sieci”): drugi nasłuch tego dashboardu z logowaniem kluczem
# jednorazowym, gdy <dane>/jarvo/konfig/panel-siec.json ma wlaczony (jarvo panel siec on); 127.0.0.1 bez zmian
siec = _load("jarvo_hq_siec", "siec.py")
siec.zahacz(core.JARVO_DIR, _log_hq, podglad=podglad_w_sieci)
try:
    BILETY = bilety.podepnij(siec._hermes_app(), BILETY, _log_hq)
except ImportError:                              # poza Hermesem (testy)
    pass
BILETY.odpowiedz = _plik_z_biletu
siec.Bramka.wpusc = staticmethod(BILETY.z_zadania)
# start aplikacji (GET /app, podpowiedzi N0): gotowość bez sekretów (aplikacja.py), nawyki.db (podpowiedzi.py);
# rutyny Jarva włączają się same po podłączeniu mózgu (aplikacja.Rutyny, instalacja natywna)
RUTYNY = roz.aplikacja.Rutyny(log=_log_hq)
GOTOWOSC = roz.aplikacja.Gotowosc(home=HOME, profil=HOME / "profiles" / "jarvo",
                                  user_md=core.JARVO_DIR / "knowledge" / "user" / "USER.md", api_base=API_BASE,
                                  rutyny=RUTYNY.dzialaja,
                                  watki_z_odpowiedzia=lambda **kw: _silnik().db.watki_z_odpowiedzia(**kw),
                                  przebiegi_watku=lambda wid: _silnik().db.przebiegi_watku(wid))
NAWYKI = roz.podpowiedzi.Nawyki(core.JARVO_DIR / "state" / "nawyki.db")
GLOS = roz.glos.Glos(core.JARVO_DIR / "state" / "glos")   # głos Jarva w aplikacji (lokalny jarvo-tts, pamięć WAV)
def _decyzje() -> list[dict]:
    """Pytania zespołu (zablokowane karty kanbana) dla „Czeka na Ciebie” w aplikacji."""
    return _cached("decyzje", 5.0, lambda: core.decisions(core.read_board(HOME / "kanban.db", time.time())))


def _rozdaj_klucze(home: Path, zmienna: str = "") -> None:
    """Klucz wklejony w aplikacji od razu u wszystkich agentów (share_keys.sync; wątek wtyczki zrobiłby to za ~3 s);
    `zmienna` zastępuje też własne kopie agentów."""
    spec = importlib.util.spec_from_file_location("jarvo_share_keys_sync", _HERE / "share_keys.py")
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    mod.sync(home, frozenset({zmienna}) if zmienna else frozenset())
    if zmienna:
        _limity_panelu.po_zapisie()


# mózg z aplikacji (mozg.py): klucz API albo ChatGPT w pierwszym spotkaniu przełącza flotę; fleet.json czytany na
# nowo przy każdym wywołaniu (po aktualizacji floty ma nowe zestawy), wybór dla buildu w state/dostawca-modeli.json
MOZG = {"home": HOME, "flota": lambda: json.loads(FLEET_FILE.read_text(encoding="utf-8")),
        "stan": core.JARVO_DIR / "state" / "dostawca-modeli.json",
        "build_json": (Path(os.environ["JARVO_BUILD_DIR"]) / "BUILD.json" if os.environ.get("JARVO_BUILD_DIR") else None),
        "rozdaj": _rozdaj_klucze, "status": roz.aplikacja.status_hermesa}
# aplikacje agentów (aplikacje_agentow.py, docs/HQ.md „Aplikacje agentów”): profil z app/app.json dostaje widok
# #/app/<agent>; panel uruchamia tylko polecenia z manifestu, w katalogu roboczym agenta, z limitem czasu
aplikacje_agentow = _load("jarvo_hq_aplikacje_agentow", "aplikacje_agentow.py")
APLIKACJE = aplikacje_agentow.Aplikacje(HOME, core.JARVO_DIR, AGENCI.nazwy, uruchom=przenosne.uruchom, log=_log_hq)
aplikacje_agentow.dolacz(router, trasy=trasy_rozmow, ochrona=ochrona, aplikacje=APLIKACJE, log=_log_hq)
trasy_aplikacji.dolacz(router, m=roz, trasy=trasy_rozmow, silnik=_silnik, agenci=AGENCI, gotowosc=GOTOWOSC,
                       nawyki=NAWYKI, stan_aktualizacji=_update_state, hello=_hello, decyzje=_decyzje, glos=GLOS,
                       mozg=MOZG, dostep=lambda: siec.dostep(siec.Sciezki(core.JARVO_DIR)), raporty=RAPORTY.licznik,
                       rutyny=RUTYNY, agenci_wlasni=roz.aplikacja.AgenciWlasni(), aplikacje=APLIKACJE.lista,
                       lokalne=LOKALNE, log=_log_hq)
# pierwsze spotkanie (spotkanie.py): zapisane odpowiedzi do poprawienia i nagrania głosu z dysku instalacji
_spotkanie = _load("jarvo_hq_spotkanie", "spotkanie.py")
_spotkanie.dolacz(router, trasy=trasy_rozmow, ochrona=ochrona, gotowosc=GOTOWOSC, log=_log_hq,
                  nagrania=_spotkanie.Nagrania(core.JARVO_DIR / "glos-spotkania"))
# Mózg aplikacji (#/mozg): skarbiec Jarva i grafy z konfig/mozg.json instalacji (mozg_zrodla.py)
mozg_zrodla.dolacz(router, konfig=core.JARVO_DIR / "konfig" / "mozg.json", log=_log_hq)
# Aktualizacje (#/aktualizacje): /aktualizacje (lista i brief), /raporty (Historia); wątek redaktora działa z silnikiem
roz.aktualizacje.dolacz(router, archiwum=RAPORTY, hub=HUB, log=_log_hq, silnik=_silnik,
                        redaktor=os.environ.get("JARVO_HQ_SILNIK", "1") != "0")
# Oś floty: GET /flota/os, GET /flota/os/{id} (tylko odczyt os-floty.db)
roz.os_floty.dolacz(router, plik=OS_FLOTY.plik, log=_log_hq)
flota_obraz.dolacz(router, obraz=OS_FLOTY.obraz, log=_log_hq)


# limity planów modeli w pasku (limity.py, docs/HQ.md „Limity planów”): GET /limity z `omp usage --json`
_limity = _load("jarvo_hq_limity", "limity.py")
_limity_panelu = _limity.Limity(flota=lambda: _limity.z_floty(HOME / "profiles" / "jarvo", roz.aplikacja.dostawca), dane=HOME)
_limity.dolacz(router, limity=_limity_panelu, log=_log_hq)
# Podgląd na żywo (podglad_zywo.py, docs/HQ.md „Podgląd na żywo”): telefony floty (scrcpy-server przez adb) i Komputer
# Jarva jednym WebSocketem /podglad/ws z uwierzytelnieniem WebSocketów dashboardu; strumień tylko, gdy ktoś patrzy
podglad_zywo = _load("jarvo_hq_podglad_zywo", "podglad_zywo.py")
podglad_zywo.dolacz(router, podglad=podglad_zywo.Podglad.z_otoczenia(log=_log_hq))


async def _zdrowie_rozmow() -> dict:
    """Część /health silnika rozmów (docs/HQ.md „Rozmowy”): bez treści, same liczby i stany."""
    s = _silnik()
    if s is None:
        return {"silnik": "wylaczony" if os.environ.get("JARVO_HQ_SILNIK", "1") == "0" else "awaria",
                "pid": os.getpid(), "strumien": {"polaczenia": HUB.liczba_polaczen()},
                "csrf_odmowy": ochrona.ODMOWY["razem"]}
    out = s.zdrowie()
    if s.db is not None:
        db = await asyncio.to_thread(s.db.zdrowie)
        out["rozmowy"] = {k: db.get(k) for k in ("db_ok", "wersja", "watki", "przebiegi_aktywne", "kolejka")}
        out["rozmowy"]["limit"] = s.limit
        out["sesje_nieprzypiete"] = db.get("sesje_nieprzypiete", 0)

    def _schemat() -> str:
        try:
            braki = [b for a in AGENCI.nazwy() if (HOME / "profiles" / a / "state.db").exists()
                     for b in s.czytnik.schemat(a)]
        except Exception:
            return "nieznany"
        return "zmieniony" if braki else "ok"

    out["schemat_hermesa"] = await asyncio.to_thread(_schemat)
    out["csrf_odmowy"] = ochrona.ODMOWY["razem"]
    return out


if os.environ.get("JARVO_E2E") == "1":
    @router.post("/csrf-proba")
    async def csrf_proba():
        """Trasa zapisu bez skutków ubocznych dla testu ochrony zapisu (`tests/live/jarvo_e2e.cjs`); tylko z JARVO_E2E=1."""
        return {"ok": True}

    @router.post("/e2e/limit")
    async def e2e_limit(request: Request):
        """Limit przebiegów silnika na czas testu E2E (to samo co JARVO_HQ_MAX_PRZEBIEGOW, bez restartu dashboardu;
        restart wraca do wartości z env); tylko z JARVO_E2E=1. Treść `{"limit": 1..50}`, odpowiedź z poprzednim."""
        try:
            limit = int((await request.json()).get("limit"))
        except (ValueError, TypeError, AttributeError):
            return JSONResponse({"blad": {"kod": "zle_dane", "komunikat": "Podaj limit 1–50.",
                                          "komunikat_en": "Give a limit 1–50."}}, status_code=422)
        s = _silnik()
        if s is None or not s.dziala() or not 1 <= limit <= 50:
            return JSONResponse({"blad": {"kod": "zle_dane" if s is not None and s.dziala() else "silnik",
                                          "komunikat": "Limit 1–50 przy działającym silniku.",
                                          "komunikat_en": "Limit 1–50 with the engine running."}},
                                status_code=422 if s is not None and s.dziala() else 503)

        def _ustaw() -> int:
            stary = s.rejestr.limit
            s.rejestr.limit = s.limit = limit
            s.rejestr.zmiana_stanu()          # dyspozytor od razu sprawdza kolejkę z nowym limitem
            _log_hq(f"jarvo-hq: limit przebiegów {stary}→{limit} (test E2E)")
            return stary

        return {"limit": limit, "poprzedni": await s.wykonaj_fn(_ustaw)}

    @router.post("/e2e/gotowosc")
    async def e2e_gotowosc(request: Request):
        """Test ekranu startu (`tests/live/jarvo_e2e.cjs etap3`): `{"brama": "startuje"|null}` wymusza stan bramy w gotowości
        (młoda brama bez restartu), każde wywołanie czyści pamięć gotowości (model, brama); tylko z JARVO_E2E=1."""
        try:
            brama = (await request.json()).get("brama")
        except (ValueError, AttributeError):
            brama = None
        GOTOWOSC.brama_wymuszona = brama if brama in ("startuje", "niedostepna") else None
        GOTOWOSC.odswiez()
        return {"brama": GOTOWOSC.brama_wymuszona}

    @router.post("/e2e/wersja")
    async def e2e_wersja(request: Request):
        """Test „Nowa wersja Jarva” (etap3): `{"wersja": "<napis>"|null}` podmienia wersję w hello i rozłącza każdy
        strumień (jak restart dashboardu po aktualizacji, bez restartu); null wraca do wersji paczki; tylko z JARVO_E2E=1."""
        try:
            w = (await request.json()).get("wersja")
        except (ValueError, AttributeError):
            w = None
        _WERSJA_E2E.clear()
        if isinstance(w, str) and re.fullmatch(r"[A-Za-z0-9._-]{1,40}", w):
            _WERSJA_E2E.append(w)
        return {"wersja": _hello()["wersja"], "rozlaczone": HUB.rozlacz_wszystkie()}
