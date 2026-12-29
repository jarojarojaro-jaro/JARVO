"""API skarbca wiedzy dla widoku Mózg w panelu HQ (montowane pod /api/plugins/jarvo-wiedza/).

Działa w procesie dashboardu (za jego logowaniem). Logika w panel.py (bez FastAPI), skarbiec przez wiedza.py obok.
Odczyt: note, graph, search, pamiec. Zapis tylko: POST remark (uwaga do notatki = szkic), PUT pamiec/{memory|user}?profil=
(wpisy pamięci agenta floty, domyślnie Jarva: plik Hermesa, potem lustro w skarbcu). Każdy zapis przechodzi
ochrona.wymagaj_zapisu (ten sam plik co w jarvo-hq): tylko z panelu albo z nagłówkiem X-Jarvo-Request: 1.
"""
from __future__ import annotations

import asyncio
import importlib.util
import json
import os
import sys
from pathlib import Path

from fastapi import APIRouter, HTTPException, Request
from fastapi.responses import JSONResponse, Response

_HERE = Path(__file__).resolve().parent


def _load(name: str, plik: str):
    mod = sys.modules.get(name)
    if mod is not None:
        return mod
    spec = importlib.util.spec_from_file_location(name, _HERE / plik)
    mod = importlib.util.module_from_spec(spec)
    sys.modules[name] = mod
    spec.loader.exec_module(mod)
    return mod


def _dane_bez_hermesa() -> str:
    """Bez HERMES_HOME i bez Hermesa (testy, skrypt): katalog danych w układzie natywnym (JARVO_ROOT,
    %LOCALAPPDATA%/Jarvo, ~/.jarvo, XDG_DATA_HOME/jarvo lub ~/.local/share/jarvo)."""
    if os.environ.get("JARVO_ROOT"):
        return str(Path(os.environ["JARVO_ROOT"]).expanduser() / "dane")
    if os.name == "nt":
        return str(Path(os.environ.get("LOCALAPPDATA") or Path.home() / "AppData" / "Local") / "Jarvo" / "dane")
    if sys.platform == "darwin":
        return str(Path.home() / ".jarvo" / "dane")
    return str(Path(os.environ.get("XDG_DATA_HOME") or Path.home() / ".local" / "share") / "jarvo" / "dane")


def _hermes_home() -> str:
    """HERMES_HOME dashboardu; bez zmiennej katalog domowy Hermesa (hermes_constants), poza Hermesem katalog danych
    w układzie natywnym."""
    if os.environ.get("HERMES_HOME"):
        return os.environ["HERMES_HOME"]
    try:
        from hermes_constants import get_hermes_home
        return str(get_hermes_home())
    except Exception:
        return _dane_bez_hermesa()


panel_mod = _load("jarvo_wiedza_panel", "panel.py")
przywolanie = _load("jarvo_przywolanie", "../przywolanie.py")
# ochrona zapisu (CSRF) wspólna z jarvo-hq: scripts/build.py kopiuje hq/plugin/ochrona.py obok; w repo czytamy oryginał
ochrona = _load("jarvo_wiedza_ochrona", str(next(p for p in (_HERE / "ochrona.py", _HERE.parents[2] / "hq" / "plugin" / "ochrona.py")
                                                 if p.is_file())))
HOME = panel_mod.korzen_danych(_hermes_home())
JARVO_DIR = Path(os.environ.get("JARVO_DATA_DIR", str(HOME / "jarvo")))
PANEL = panel_mod.Panel(os.environ.get("JARVO_KNOWLEDGE_DIR") or JARVO_DIR / "knowledge",
                        os.environ.get("JARVO_STATE_DIR") or JARVO_DIR / "state",
                        dane=HOME)
router = APIRouter(route_class=ochrona.Trasa)   # każda trasa POST: ochrona.wymagaj_zapisu


def _blad(e: Exception) -> HTTPException:
    if isinstance(e, (ValueError, FileNotFoundError)):
        return HTTPException(400 if isinstance(e, ValueError) else 404, str(e))
    return HTTPException(500, f"błąd skarbca: {e}")


async def _w(fn, *args):
    try:
        return await asyncio.to_thread(fn, *args)
    except HTTPException:
        raise
    except Exception as e:
        raise _blad(e)


@router.get("/note")
async def note(path: str):
    return await _w(PANEL.note, path)


@router.get("/graph")
async def graph(request: Request):
    """Graf skarbca z pamięci procesu (Panel.graf_gotowy) z `ETag`; to samo `If-None-Match` = 304 bez ciała."""
    graf = await _w(PANEL.graf_gotowy)
    naglowki = {"ETag": graf.etag, "Vary": "Accept-Encoding", "Cache-Control": "private, no-cache"}
    znane = (e.strip().removeprefix("W/") for e in request.headers.get("if-none-match", "").split(","))
    if graf.etag in znane:
        return Response(status_code=304, headers=naglowki)
    if "gzip" in request.headers.get("accept-encoding", "").lower():
        return Response(graf.gzip, media_type="application/json", headers={**naglowki, "Content-Encoding": "gzip"})
    return Response(graf.dane, media_type="application/json", headers=naglowki)


@router.get("/search")
async def search(q: str, folder: str = "", limit: int = 12):
    return {"wyniki": await _w(PANEL.search, q, folder or None, limit)}


@router.post("/szkic")
async def szkic(request: Request):
    """Przygotowanie wyszukiwania w RAM. Nie zwracamy notatek ani nie zapisujemy tekstu."""
    dane = bytearray()
    async for fragment in request.stream():
        if len(dane) + len(fragment) > 32768:
            raise HTTPException(413)
        dane.extend(fragment)
    try:
        body = json.loads(dane)
    except ValueError:
        raise HTTPException(400) from None
    if not isinstance(body, dict):
        raise HTTPException(400)
    klucz, nr, tekst = body.get("klucz"), body.get("nr"), body.get("tekst")
    if (not isinstance(klucz, str) or not 1 <= len(klucz) <= 64 or type(nr) is not int or nr < 0
            or not isinstance(tekst, str) or len(tekst) > 4096):
        raise HTTPException(400)
    if tekst:
        tekst = przywolanie.zapytanie(PANEL.lib, tekst)
    klient = PANEL.lib.KlientWektorow(PANEL.sk.stan)
    ok = klient.dostepny and await asyncio.to_thread(klient.przygotuj_pytanie, klucz, nr, tekst)
    return {"ok": ok}


@router.post("/remark")
async def add_remark(request: Request):
    body = await request.json()
    return await _w(PANEL.add_remark, str(body.get("path") or ""), str(body.get("uwaga") or ""))


@router.get("/pamiec")
async def pamiec(profil: str = ""):
    return await _w(PANEL.pamiec, profil)


@router.put("/pamiec/{cel}")
async def zapisz_pamiec(cel: str, request: Request, profil: str = ""):
    """Wpisy pamięci agenta `profil` (agent floty z wiedza-agenci.json, domyślnie Jarvo) z Mózgu: {"wpisy": [str], "wersja":
    sha256 z GET}. 409 {"blad": {"kod": "zmieniona", "aktualna"}} gdy plik zmienił się od odczytu, 400 {"blad": {"kod":
    "limit" | "pusty_wpis" | "zly_wpis"}}, 503 `zajeta` i `skaner_niedostepny` (komunikat po polsku i angielsku); profil
    spoza floty 400, niezainstalowany 404. Zapisana pamięć, której notatka w skarbcu jeszcze czeka: 200 z `lustro: false`."""
    try:
        body = await request.json()
    except ValueError:
        body = None
    if not isinstance(body, dict):
        return JSONResponse({"blad": {"kod": "zly_wpis", "opis": "ciało to JSON {\"wpisy\": [...], \"wersja\": \"...\"}"}}, 400)
    try:
        return await asyncio.to_thread(PANEL.zapisz_pamiec, cel, body.get("wpisy"), str(body.get("wersja") or ""), profil)
    except PANEL.lib.BladPamieci as e:
        return JSONResponse(e.jako_json(), e.status)
    except Exception as e:
        raise _blad(e)
