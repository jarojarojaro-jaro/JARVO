"""PSD i PSB: gotowy obraz spłaszczony, który Photoshop zapisuje na końcu pliku (Pillow czyta tylko 8-bitowe PSD).

Kanały składa Pillow. Plik bez spłaszczonego obrazu kończy się radą, a nie białą kartką."""
from __future__ import annotations

import struct
import zlib
from itertools import accumulate
from pathlib import Path

from PIL import Image, ImageChops, ImageMath

from _konw_blad import Blad
from _skrypt import dw

MAX_PIKSELI = 180_000_000
# tryb → (nazwa, nazwa angielska, potrzebne kanały; 0 = nieobsługiwany)
TRYBY = {0: ("bitmapa", "Bitmap", 1), 1: ("szarość", "Grayscale", 1), 2: ("paleta", "Indexed Color", 1),
         3: ("RGB", "RGB", 3), 4: ("CMYK", "CMYK", 4), 8: ("duotone", "Duotone", 1), 9: ("Lab", "Lab", 0)}
BEZ_KOMPRESJI, RLE, ZIP, ZIP_ROZNICE = range(4)


def jest_psd(p: Path) -> bool:
    with open(p, "rb") as f:
        return f.read(4) == b"8BPS"


def _uszkodzony(pl: str, en: str) -> Blad:
    return Blad(dw(f"PSD jest uszkodzony ({pl})", f"the PSD is damaged ({en})"))


class _Czytnik:
    def __init__(self, d):
        self.d, self.p = memoryview(d), 0

    def wez(self, n: int) -> memoryview:
        if n > len(self.d) - self.p:
            raise Blad(dw("PSD jest ucięty", "the PSD is truncated"))
        self.p += n
        return self.d[self.p - n:self.p]

    def liczby(self, wzor: str) -> tuple:
        return struct.unpack(">" + wzor, self.wez(struct.calcsize(">" + wzor)))

    def liczba(self, wzor: str) -> int:
        return self.liczby(wzor)[0]

    def reszta(self) -> int:
        return len(self.d) - self.p


def _zasoby(d: memoryview) -> bytes | None:
    """Profil kolorów z zasobów obrazu; Blad, gdy zasób 1057 mówi, że spłaszczonego obrazu w pliku nie ma."""
    z, icc = _Czytnik(d), None
    while z.reszta() >= 12:
        z.wez(4)
        nr, dl = z.liczby("HB")
        z.wez(dl + (dl + 1) % 2)
        ile = z.liczba("I")
        tresc = z.wez(ile)
        z.wez(min(ile % 2, z.reszta()))
        if nr == 1057 and ile > 4 and tresc[4] == 0:
            raise Blad(dw("PSD zapisano bez spłaszczonego obrazu: w Photoshopie włącz „Maksymalizuj zgodność” i zapisz "
                          "jeszcze raz", "the PSD was saved without a flattened image: turn on “Maximize Compatibility” "
                          "in Photoshop and save it again"))
        if nr == 1039:
            icc = bytes(tresc)
    return icc


def _bez_roznic(d: bytes, wiersz: int, glebia: int) -> bytes:
    """Wiersze zapisane jako różnice sąsiednich próbek → próbki (dla 16 bitów tylko starszy bajt się przyda, ale
    suma potrzebuje obu)."""
    out = bytearray()
    for p in range(0, len(d), wiersz):
        if glebia == 16:
            probki = struct.unpack(f">{wiersz // 2}H", d[p:p + wiersz])
            out += struct.pack(f">{wiersz // 2}H", *(x & 0xFFFF for x in accumulate(probki)))
        else:
            out += bytes(x & 0xFF for x in accumulate(d[p:p + wiersz]))
    return bytes(out)


def _plaszczyzny(r: _Czytnik, ile: int, wszystkich: int, wiersz: int, h: int, glebia: int, psb: bool) -> list[bytes]:
    """Surowe wiersze pierwszych `ile` kanałów."""
    kompresja, plan = r.liczba("H"), wiersz * h
    if kompresja == BEZ_KOMPRESJI:
        return [bytes(r.wez(plan)) for _ in range(ile)]
    if kompresja == RLE:
        dlugosci = r.liczby(f"{h * wszystkich}{'I' if psb else 'H'}")
        wynik = []
        for k in range(ile):
            dane = bytes(r.wez(sum(dlugosci[k * h:(k + 1) * h])))
            try:
                wynik.append(Image.frombytes("L", (wiersz, h), dane, "packbits", "L").tobytes())
            except (ValueError, OSError):
                raise _uszkodzony("wiersz obrazu", "image row") from None
        return wynik
    if kompresja in (ZIP, ZIP_ROZNICE):
        try:
            d = zlib.decompressobj().decompress(r.wez(r.reszta()), plan * ile)
        except zlib.error:
            d = b""
        if len(d) < plan * ile:
            raise _uszkodzony("dane skompresowane", "compressed data")
        if kompresja == ZIP_ROZNICE:
            d = _bez_roznic(d, wiersz, glebia)
        return [d[k * plan:(k + 1) * plan] for k in range(ile)]
    raise _uszkodzony("kompresja", "compression")


def _bez_bialego_tla(kolor: Image.Image, alfa: Image.Image) -> Image.Image:
    """Photoshop zapisuje spłaszczony obraz na białym tle: półprzezroczyste piksele wracają do swojego koloru."""
    return ImageMath.lambda_eval(
        lambda a: a["convert"](a["max"](a["min"]((a["c"] - 255) * 255 / a["maska"] + 255, 255), 0), "L"),
        c=kolor, maska=alfa)


def czytaj(p: Path) -> Image.Image:
    """Obraz L, RGB, LA albo RGBA; profil kolorów w `info["icc_profile"]`."""
    r = _Czytnik(p.read_bytes())
    r.wez(4)
    wersja, _, kanalow, h, w, glebia, tryb = r.liczby("H6sHIIHH")
    if wersja not in (1, 2):
        raise Blad(dw("nieznana wersja pliku PSD", "unknown PSD file version"))
    psb = wersja == 2
    if not w or not h:
        raise Blad(dw("obraz ma zerowy wymiar", "the image has zero size"))
    if w * h > MAX_PIKSELI:
        raise Blad(dw(f"obraz {w}×{h} jest za duży", f"the {w}×{h} image is too large"))
    nazwa, name, potrzeba = TRYBY.get(tryb, ("wielokanałowy", "Multichannel", 0))
    if not potrzeba:
        raise Blad(dw(f"PSD w trybie {nazwa} nie jest obsługiwany: zmień tryb obrazu na RGB i zapisz jeszcze raz",
                      f"PSD in {name} mode is not supported: change the image mode to RGB and save it again"))
    if not potrzeba <= kanalow <= 56 or (glebia == 1) != (tryb == 0) or glebia not in (1, 8, 16):
        raise Blad(dw(f"PSD {nazwa} z {glebia} bitami na kanał nie jest obsługiwany: zapisz go jako 8 albo 16 bitów",
                      f"{name} PSD with {glebia} bits per channel is not supported: save it with 8 or 16 bits"))
    paleta = bytes(r.wez(r.liczba("I")))
    if tryb == 2 and len(paleta) < 768:
        raise _uszkodzony("paleta", "palette")
    icc = _zasoby(r.wez(r.liczba("I")))
    warstwy = r.wez(r.liczba("Q" if psb else "I"))
    # ujemna liczba warstw: pierwszy dodatkowy kanał to przezroczystość całości
    pole = 8 if psb else 4
    alfa = kanalow > potrzeba and len(warstwy) >= pole + 2 and any(warstwy[:pole]) and warstwy[pole] >= 128

    wiersz = (w * glebia + 7) // 8
    plany = _plaszczyzny(r, potrzeba + alfa, kanalow, wiersz, h, glebia, psb)
    if tryb == 0:
        return Image.frombytes("1", (w, h), plany[0], "raw", "1;I").convert("L")
    if glebia == 16:
        plany = [x[::2] for x in plany]                         # starszy bajt próbki: różnica najwyżej 1 z 255
    kanaly = [Image.frombytes("L", (w, h), x) for x in plany]
    if tryb == 2:
        obraz = kanaly[0].copy()
        obraz.putpalette(b"".join(paleta[i::256][:3] for i in range(256)))
        return obraz.convert("RGB")
    kolory = kanaly[:potrzeba]
    if tryb == 4:                                               # w PSD 255 znaczy „bez farby”
        kolory = [ImageChops.multiply(x, kolory[3]) for x in kolory[:3]]
    if alfa:
        maska = kanaly[potrzeba]
        if maska.getextrema() != (255, 255):
            kolory = [_bez_bialego_tla(x, maska) for x in kolory]
            kolory.append(maska)
    obraz = Image.merge({1: "L", 2: "LA", 3: "RGB", 4: "RGBA"}[len(kolory)], kolory)
    if icc and icc[16:20] == b"RGB " and tryb == 3:
        obraz.info["icc_profile"] = icc
    return obraz
