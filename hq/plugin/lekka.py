"""Lżejsza wersja filmu oddanego właścicielowi (docs/HQ.md „Lżejsza wersja filmu”): ta sama jakość na oko, wyraźnie
mniejszy plik. Powstaje w tle po oddaniu (`MEDIA:` albo ścieżka filmu w odpowiedzi, wynik i załącznik skończonej karty)
i przy otwarciu starszego filmu, jedna naraz i z niskim priorytetem. Gra ją podgląd i daje „Pobierz” (bilety.py).
Oryginał zostaje nietknięty pod swoją ścieżką, więc agent wgrywa na zewnątrz dokładnie to, co zrobił.

Pliki: `<dane>/jarvo/state/filmy/<klucz>.mp4`; `<klucz>.nie` = film bez lżejszej wersji (pusty) albo nieudana próba
(z powodem, ważna dobę). Klucz zależy od ścieżki, rozmiaru i czasu filmu, więc po zmianie filmu wersja jest nowa."""

from __future__ import annotations

import hashlib
import os
import queue
import re
import shutil
import subprocess
import threading
import time
from pathlib import Path
from typing import Callable

MIN_BAJTOW = 1024 * 1024            # mniejszy film i tak przychodzi od razu
MIN_BITOW_NA_PIKSEL = 0.05          # poniżej CRF 20 nie zejdzie o ćwierć, a kodowanie długiego filmu trwa
KODOWANIE_S = 3 * 3600
TRZYMAJ_S = 30 * 86400              # starsze wersje odchodzą; otwarcie filmu zrobi je od nowa
PO_BLEDZIE_S = 86400
PORZUCONA_S = 600                   # plik częściowy, do którego nikt od tylu sekund nie pisze (panel padł w trakcie)

_FILM = r"\.(?:mp4|webm|mov|mkv|m4v)"
FILM_MEDIA = re.compile(rf"""(?i)MEDIA:[ \t]*["'`]?([^\n"'`]+?{_FILM})\b""")
FILM_SCIEZKA = re.compile(rf"""(?i)(?<![\w/:.])(?:/|[a-z]:[\\/])[^\s"'`<>|()\[\]]+{_FILM}\b""")


def filmy_w_tekscie(tekst: str) -> list[str]:
    """Ścieżki filmów z odpowiedzi agenta: po `MEDIA:` (także ze spacjami) i zwykłe ścieżki, bez adresów http."""
    tekst = str(tekst or "")
    return sorted({*FILM_MEDIA.findall(tekst), *FILM_SCIEZKA.findall(tekst)})


def polecenie(ffmpeg: str, film: Path, cel: Path, kodek_dzwieku: str | None) -> list[str]:
    """libx264 medium CRF 20 (na filmie 720x720 7,3 Mbit/s: 2,2 MB z 7,3 MB przy VMAF 96). AAC zostaje co do bajtu;
    innego dźwięku Safari z pliku MP4 nie zagra."""
    nice = shutil.which("nice") if os.name != "nt" else None
    dzwiek = ["-c:a", "copy"] if kodek_dzwieku == "aac" else ["-c:a", "aac", "-b:a", "192k"]
    return [*([nice, "-n", "15"] if nice else []), ffmpeg, "-nostdin", "-hide_banner", "-loglevel", "error", "-y",
            "-i", str(film), "-map", "0:v:0", "-map", "0:a?", "-map_metadata", "0",
            "-vf", "crop=trunc(iw/2)*2:trunc(ih/2)*2", "-c:v", "libx264", "-preset", "medium", "-crf", "20",
            "-pix_fmt", "yuv420p", "-threads", "2", *dzwiek, "-movflags", "+faststart", "-f", "mp4", str(cel)]


def warto(info: dict, bajty: int) -> bool:
    """Film dość ciężki na swoje wymiary. HDR zakodowany jako zwykłe yuv420p wyszedłby wyprany z kolorów."""
    piksele = 1.0
    for k in ("w", "h", "fps", "duration"):
        piksele *= float(info.get(k) or 0)
    return bool(info.get("video")) and not info.get("hdr") and piksele > 0 and bajty * 8 / piksele > MIN_BITOW_NA_PIKSEL


class Lekkie:
    """`film(ścieżka z tekstu)`: plik w katalogach floty albo None; `ed`: moduł edytor (probe, tools, media_kind)."""

    def __init__(self, katalog: Path, *, film: Callable[[str], Path | None], ed, popen: Callable = subprocess.Popen,
                 log: Callable[[str], None] = lambda _l: None):
        self.katalog, self.film, self.ed, self.popen, self.log = Path(katalog), film, ed, popen, log
        self._kolejka: queue.Queue[str] = queue.Queue()
        self._czekaja: set[str] = set()
        self._zamek = threading.Lock()
        self._watek: threading.Thread | None = None

    def z_odpowiedzi(self, tekst: str) -> None:
        for sciezka in filmy_w_tekscie(tekst):
            self.zlec(sciezka)

    def zlec(self, sciezka: str) -> None:
        """Film do kolejki; dysk sprawdza dopiero wątek w tle."""
        with self._zamek:
            if sciezka in self._czekaja:
                return
            self._czekaja.add(sciezka)
            if self._watek is None:
                self._watek = threading.Thread(target=self._pracuj, name="jarvo-lekkie-filmy", daemon=True)
                self._watek.start()
        self._kolejka.put(sciezka)

    def _pracuj(self) -> None:
        while True:
            sciezka = self._kolejka.get()
            try:
                film = self.film(sciezka)
                if film is not None:
                    self.zrob(film)
            except Exception as exc:  # noqa: BLE001 - jeden film nie zatrzymuje kolejki
                self.log(f"jarvo-hq: lżejsza wersja filmu nie powstała: {str(exc)[:300]}")
            finally:
                with self._zamek:
                    self._czekaja.discard(sciezka)

    def _miejsce(self, film: Path) -> Path:
        st = film.stat()
        klucz = hashlib.sha256(f"{film}|{st.st_size}|{st.st_mtime_ns}".encode("utf-8", "surrogateescape")).hexdigest()[:20]
        return self.katalog / f"{klucz}.mp4"

    def gotowa(self, film: Path) -> Path | None:
        try:
            p = self._miejsce(film)
        except OSError:
            return None
        return p if p.is_file() else None

    def zrob(self, film: Path) -> None:
        """Koduje film, gdy to coś daje; bez zysku i po błędzie zostaje znacznik, żeby nie liczyć go w kółko."""
        if self.ed.media_kind(film) != "video":
            return
        bajty = film.stat().st_size
        cel = self._miejsce(film)
        nie = cel.with_suffix(".nie")
        if bajty < MIN_BAJTOW or cel.is_file() or self._odrzucony(nie):
            return
        t = self.ed.tools()
        if not (t["ffmpeg"] and t["ffprobe"]):
            return
        self.katalog.mkdir(parents=True, exist_ok=True)
        self._sprzatnij()
        info = self.ed.probe(film)
        if not warto(info, bajty):
            nie.write_bytes(b"")
            return
        czesc = cel.with_suffix(f".{os.getpid()}.part")
        try:
            self._koduj(polecenie(t["ffmpeg"], film, czesc, info.get("acodec")), czesc, info)
            if czesc.stat().st_size * 4 > bajty * 3:
                nie.write_bytes(b"")
            elif self._miejsce(film) == cel:             # w trakcie kodowania agent mógł podmienić film
                czesc.replace(cel)
        except (OSError, RuntimeError) as exc:
            nie.write_text(str(exc)[:300] or type(exc).__name__, encoding="utf-8")
            raise
        finally:
            czesc.unlink(missing_ok=True)

    @staticmethod
    def _odrzucony(nie: Path) -> bool:
        try:
            st = nie.stat()
        except OSError:
            return False
        return st.st_size == 0 or time.time() - st.st_mtime < PO_BLEDZIE_S

    def _koduj(self, cmd: list[str], cel: Path, info: dict) -> None:
        priorytet = {"creationflags": subprocess.BELOW_NORMAL_PRIORITY_CLASS} if os.name == "nt" else {}
        proc = self.popen(cmd, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, **priorytet)
        self.ed.przypnij_drzewo(proc)
        try:
            _out, err = proc.communicate(timeout=KODOWANIE_S)
        except subprocess.TimeoutExpired:
            self.ed.zabij_drzewo(proc)
            proc.communicate()
            raise RuntimeError("kodowanie trwało za długo") from None
        if proc.returncode != 0:
            raise RuntimeError(f"ffmpeg: kod {proc.returncode}, {(err.decode('utf-8', 'replace').strip().splitlines() or [''])[-1]}")
        # uszkodzone źródło kończy się kodem 0 i uciętym filmem
        if abs((self.ed.probe(cel).get("duration") or 0) - info["duration"]) > 0.5:
            raise RuntimeError("wynik ma inną długość niż film")

    def _sprzatnij(self) -> None:
        teraz = time.time()
        for p in self.katalog.iterdir():
            try:
                if teraz - p.stat().st_mtime > (PORZUCONA_S if p.suffix == ".part" else TRZYMAJ_S):
                    p.unlink()
            except OSError:              # Windows: plik właśnie gra; zniknie następnym razem
                pass
