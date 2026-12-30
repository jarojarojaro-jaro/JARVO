"""Trasy pierwszego spotkania (docs/HQ.md „Pierwsze spotkanie”) na routerze wtyczki, /api/plugins/jarvo-hq/:

- `GET /app/poznanie`: to, co właściciel podał wcześniej (USER.md i opowieść), w postaci, którą przyjmuje
  `POST /app/poznanie`: powrót do spotkania pokazuje zapisane odpowiedzi do poprawienia.
- `GET /app/glos/nagrania`: `{pl: {kwestia: skrót}, en: …}`, nagrania głosu Jarva na dysku tej instalacji
  (`<dane>/jarvo/glos-spotkania/<język>/<kwestia>.mp3`, pobiera je instalator: jarvo/glos_spotkania.py).
- `GET /app/glos/nagrania/{jezyk}/{kwestia}`: plik `audio/mpeg`. Panel pobiera go z nagłówkiem klucza, więc działa też na
  instalacji bez logowania. Nazwa z białej listy znaków, tylko zwykły plik z tego katalogu.
GET tylko z karty panelu (`Sec-Fetch-Site`), jak w trasy_aplikacji.py. Treści odpowiedzi nie idą do dziennika.
Testy: tests/test_spotkanie.py.
"""

from __future__ import annotations

import asyncio
import hashlib
import re
from pathlib import Path
from typing import Callable

from fastapi import Request
from fastapi.responses import FileResponse, JSONResponse

JEZYKI = ("pl", "en")
KWESTIA = re.compile(r"[a-z][a-z_]{0,31}")
NAGRANIE_MAKS = 1_048_576


class Nagrania:
    """Pliki głosu na dysku instalacji ze skrótem treści (raz na zmianę pliku)."""

    def __init__(self, katalog: Path | str):
        self.katalog = Path(katalog)
        self._skroty: dict[Path, tuple[tuple[int, int], str]] = {}

    def plik(self, jezyk: str, kwestia: str) -> Path | None:
        if jezyk not in JEZYKI or not KWESTIA.fullmatch(kwestia or ""):
            return None
        p = self.katalog / jezyk / f"{kwestia}.mp3"
        try:
            ok = p.is_file() and not p.is_symlink() and 0 < p.stat().st_size <= NAGRANIE_MAKS
        except OSError:
            return None
        return p if ok else None

    def _skrot(self, p: Path) -> str:
        st = p.stat()
        znak = (st.st_mtime_ns, st.st_size)
        jest = self._skroty.get(p)
        if jest is None or jest[0] != znak:
            jest = self._skroty[p] = (znak, hashlib.sha256(p.read_bytes()).hexdigest()[:12])
        return jest[1]

    def spis(self) -> dict[str, dict[str, str]]:
        out: dict[str, dict[str, str]] = {}
        for jezyk in JEZYKI:
            out[jezyk] = {}
            try:
                pliki = sorted((self.katalog / jezyk).glob("*.mp3"))
            except OSError:
                continue
            for p in pliki:
                try:
                    if self.plik(jezyk, p.stem):
                        out[jezyk][p.stem] = self._skrot(p)
                except OSError:                       # plik zniknął w trakcie aktualizacji
                    continue
        return out


def dolacz(router, *, trasy, ochrona, gotowosc, nagrania: Nagrania, log: Callable[[str], None] | None = None) -> None:
    """`trasy`: trasy_rozmow (blad, ODCZYT_ZRODLA); `gotowosc`: aplikacja.Gotowosc."""
    log = log or (lambda _m: None)

    def odmowa(request: Request):
        skad = (request.headers.get("sec-fetch-site") or "").strip().lower()
        if not skad or skad in trasy.ODCZYT_ZRODLA:
            return None
        ochrona.ODMOWY["razem"] += 1
        log(f"jarvo-hq: odczyt odrzucony GET {request.url.path} (sec-fetch-site={skad[:20]})")
        return trasy.blad(403, "csrf", "Odmowa odczytu: żądanie nie przyszło z panelu Jarvo.",
                          "Read refused: the request did not come from the Jarvo dashboard.")

    @router.get("/app/poznanie")
    async def poznanie_zapisane(request: Request):
        if (nie := odmowa(request)) is not None:
            return nie
        try:
            profil = await asyncio.to_thread(gotowosc.poznanie_zapisane)
        except OSError as exc:
            log(f"jarvo-hq: poznanie: odczyt profilu ({type(exc).__name__})")
            return trasy.blad(503, "odczyt_profilu", "Nie udało się wczytać profilu. Odśwież stronę.",
                              "Could not load your profile. Reload the page.")
        return JSONResponse(profil, headers={"Cache-Control": "no-store"})

    @router.get("/app/glos/nagrania")
    async def spis(request: Request):
        return odmowa(request) or JSONResponse(await asyncio.to_thread(nagrania.spis), headers={"Cache-Control": "no-store"})

    @router.get("/app/glos/nagrania/{jezyk}/{kwestia}")
    async def nagranie(jezyk: str, kwestia: str, request: Request):
        if (nie := odmowa(request)) is not None:
            return nie
        p = await asyncio.to_thread(nagrania.plik, jezyk, kwestia)
        if p is None:
            return trasy.blad(404, "brak", "Nie ma takiego nagrania.", "No such recording.")
        return FileResponse(p, media_type="audio/mpeg", headers={"Cache-Control": "private, max-age=86400",
                                                                 "X-Content-Type-Options": "nosniff"})
