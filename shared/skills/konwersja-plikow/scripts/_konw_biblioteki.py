"""Zadania konwertera na bibliotekach z venvu `konwerter` (vendor/natywne.yaml, instalowany przy pierwszym użyciu):
SVG (resvg), czcionki (fontTools z Brotli) i siatki Draco (DracoPy).

konwertuj.py woła je u siebie, gdy ma te biblioteki, a inaczej jako ten sam skrypt w Pythonie venvu (POMOCNICY)."""
from __future__ import annotations

import hashlib
import struct
from pathlib import Path

from _konw_blad import Blad
from _skrypt import dw


def svg(z: dict) -> dict:
    """{"svg", "wyjscie", "w", "h"} → PNG w tych wymiarach. Odwołania do plików odcina wcześniej konwertuj.py."""
    import resvg_py
    try:
        png = resvg_py.svg_to_bytes(svg_string=Path(z["svg"]).read_text(encoding="utf-8-sig"), width=z["w"],
                                    height=z["h"])
    except (ValueError, UnicodeDecodeError) as exc:
        raise Blad(dw(f"SVG jest uszkodzony: {exc}", f"the SVG is damaged: {exc}")) from None
    Path(z["wyjscie"]).write_bytes(bytes(png))
    return {}


# ---------------------------------------------------------------- czcionki

def _uszkodzona(exc: BaseException | None = None) -> Blad:
    powod = f" ({exc})" if exc and str(exc) else ""
    return Blad(dw(f"czcionka jest uszkodzona albo ucięta{powod}", f"the font is damaged or truncated{powod}"))


def _odcisk(czcionka) -> tuple:
    """Po czym poznać tę samą czcionkę: litery, znaki i wszystkie kreski."""
    from fontTools.pens.recordingPen import RecordingPen
    litery, suma = czcionka.getGlyphSet(), hashlib.sha256()
    kolejnosc = czcionka.getGlyphOrder()
    for nazwa in kolejnosc:
        pisak = RecordingPen()
        litery[nazwa].draw(pisak)
        suma.update(repr((litery[nazwa].width, pisak.value)).encode())
    return len(kolejnosc), sorted((znak, czcionka.getGlyphID(n)) for znak, n in (czcionka.getBestCmap() or {}).items()), \
        suma.digest()


def _otworz(p: Path):
    from fontTools.ttLib import TTFont
    with open(p, "rb") as f:
        if f.read(4) == b"ttcf":
            raise Blad(dw("w tym pliku jest kilka czcionek (TTC): zapisz jedną z nich osobno",
                          "this file holds several fonts (TTC): save one of them separately"))
    return TTFont(p, recalcBBoxes=False, recalcTimestamp=False)


def czcionka(z: dict) -> dict:
    """{"czcionka", "wyjscie", "na": ttf|otf|woff2}: to samo pismo w innym opakowaniu; kształt liter bez zmian."""
    from fontTools.ttLib import TTLibError
    na, wyjscie = z["na"], Path(z["wyjscie"])
    # uszkodzona tabela kończy się w fontTools różnymi wyjątkami, zależnie od miejsca uszkodzenia
    zle = (TTLibError, AssertionError, struct.error, KeyError, IndexError, ValueError, TypeError, AttributeError,
           EOFError, OSError, OverflowError)
    try:
        f = _otworz(Path(z["czcionka"]))
        for tabela in f.reader.keys():
            f.reader[tabela]                                    # ucięty plik: tabela krótsza, niż mówi spis
        przed = _odcisk(f)
    except Blad:
        raise
    except zle as exc:
        raise _uszkodzona(exc) from None
    jest = "otf" if f.sfntVersion == "OTTO" else "ttf"
    if na != "woff2" and na != jest:
        # w OTF litery są w tabeli CFF, w TTF w glyf: samo przepakowanie jednego w drugie nie zamienia
        raise Blad(dw(f"w środku jest czcionka {jest.upper()}: zapisz ją jako {jest}",
                      f"the file holds a {jest.upper()} font: save it as {jest}"))
    if "DSIG" in f:
        del f["DSIG"]                                           # podpis po przepakowaniu i tak byłby nieważny
    f.flavor = "woff2" if na == "woff2" else None
    try:
        f.save(wyjscie)
        po = _odcisk(_otworz(wyjscie))
    except zle as exc:
        raise Blad(dw(f"tej czcionki nie da się zapisać jako {na.upper()} ({exc})",
                      f"this font cannot be saved as {na.upper()} ({exc})")) from None
    if po != przed:
        raise Blad(dw("kontrola: zapisana czcionka ma inne litery niż źródło",
                      "check: the saved font has different letters than the source"))
    return {}


# ---------------------------------------------------------------- Draco

TYPY_DRACO = {"int8": "b", "uint8": "B", "int16": "h", "uint16": "H", "uint32": "I", "float32": "f"}


def draco(z: dict) -> dict:
    """{"dane", "atrybuty": {nazwa: numer}, "limit", "katalog"} → surowe tablice w plikach katalogu:
    {"atrybuty": {nazwa: [typ, plik]}, "trojkaty": plik}."""
    import DracoPy
    try:
        siatka = DracoPy.decode(Path(z["dane"]).read_bytes())
        punktow, trojkaty = len(siatka.points), siatka.faces
    except Exception as exc:  # noqa: BLE001  (dekoder zgłasza uszkodzenie własnymi wyjątkami i RuntimeError)
        raise Blad(dw(f"siatka spakowana Draco jest uszkodzona ({exc})",
                      f"the Draco-compressed mesh is damaged ({exc})")) from None
    if max(punktow, len(trojkaty)) > z["limit"]:
        raise Blad(dw("model jest za duży: ma za dużo punktów", "the model is too large: it has too many vertices"))
    katalog, atrybuty = Path(z["katalog"]), {}
    skladowe = {"POSITION": 3, "NORMAL": 3, "TEXCOORD_0": 2, "JOINTS_0": 4, "WEIGHTS_0": 4}
    for nazwa, numer in z["atrybuty"].items():
        a = siatka.get_attribute_by_unique_id(numer)
        dane = None if a is None else a["data"]
        if dane is None or dane.shape != (punktow, skladowe.get(nazwa)) or dane.dtype.name not in TYPY_DRACO:
            raise Blad(dw("siatka spakowana Draco nie zgadza się z opisem modelu",
                          "the Draco-compressed mesh does not match the model description"))
        plik = katalog / f"{len(atrybuty)}.bin"
        plik.write_bytes(dane.tobytes())
        atrybuty[nazwa] = [TYPY_DRACO[dane.dtype.name], str(plik)]
    plik = katalog / "trojkaty.bin"
    plik.write_bytes(trojkaty.astype("uint32").tobytes())
    return {"atrybuty": atrybuty, "trojkaty": str(plik)}
