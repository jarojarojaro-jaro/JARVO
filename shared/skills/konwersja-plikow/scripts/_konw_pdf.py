"""Zdjęcia jako kolejne strony PDF, bez biblioteki.

JPEG wchodzi do środka bajt w bajt (bez EXIF, opisów i miniatur), a obrót z telefonu robi strona. Inny obraz idzie bez
strat, a zdjęcie, które bez strat byłoby ponad cztery razy większe, jako JPEG. Panorama szersza, niż mieści JPEG
(65500 pikseli), zostaje bez strat."""
from __future__ import annotations

import io
import re
import struct
import zlib
from dataclasses import dataclass
from pathlib import Path
from typing import BinaryIO, Iterable

MAX_BOK_JPG = 65500
MAX_STRONA = 14400.0            # punktów: większej strony nie otworzy Acrobat
MALY = 200_000                  # bajtów: mniejszego obrazu bez strat nie warto kodować stratnie
# Ustawienie obrazu na stronie tak, jak każe obrót z EXIF: miejsce piksela to x = x0 + xu·u + xv·v i tak samo y,
# gdzie u i v to położenie w obrazie od lewej i od góry (0–1)
OBROTY = {1: (0, 1, 0, 0, 0, 1), 2: (1, -1, 0, 0, 0, 1), 3: (1, -1, 0, 1, 0, -1), 4: (0, 1, 0, 1, 0, -1),
          5: (0, 0, 1, 0, 1, 0), 6: (1, 0, -1, 0, 1, 0), 7: (1, 0, -1, 1, -1, 0), 8: (0, 0, 1, 1, -1, 0)}


@dataclass
class Strona:
    dane: bytes
    jpg: bool
    w: int                      # wymiary danych, przed obrotem
    h: int
    kanalow: int                # 1 albo 3
    icc: bytes | None = None
    obrot: int = 1


_KONIEC_SKANU = re.compile(rb"\xff[^\x00\xff\xd0-\xd7]")


def _segmenty(d: bytes):
    """Segmenty JPEG do pierwszego EOI. Za SOS dane skanu mogą zawierać FF 00 i znaczniki restartu."""
    p = 2
    while p + 2 <= len(d) and d[p] == 0xFF:
        znacznik = d[p + 1]
        if znacznik == 0xFF:
            p += 1
            continue
        if znacznik == 0xD9:
            yield znacznik, p, p + 2
            return
        dlugosc = int.from_bytes(d[p + 2:p + 4], "big")
        koniec = p + 2 + dlugosc
        if dlugosc < 2 or koniec > len(d):
            break
        if znacznik == 0xDA:
            granica = _KONIEC_SKANU.search(d, koniec)
            if granica is None:
                break
            koniec = granica.start()
        yield znacznik, p, koniec
        p = koniec
    raise ValueError("JPEG: EOI")


def _bez_metadanych(d: bytes) -> bytes:
    """Bez opisów, miniatur i danych po pierwszym zdjęciu, także dla kolejnych skanów progresywnego JPEG."""
    widok = memoryview(d)
    out = [widok[:2]]
    for znacznik, od, do in _segmenty(d):
        if znacznik == 0xE0 and do - od >= 18 and d[od + 4:od + 9] == b"JFIF\0":
            # JFIF określa kolory i gęstość; ostatnie dwa bajty nagłówka to rozmiar usuwanej miniatury.
            out.append(b"\xff\xe0\x00\x10" + d[od + 4:od + 16] + b"\0\0")
        elif znacznik == 0xEE and do - od == 16 and d[od + 4:od + 9] == b"Adobe":
            out.append(widok[od:do])
        elif not (0xE0 <= znacznik <= 0xEF or znacznik == 0xFE):
            out.append(widok[od:do])
    return b"".join(out)


def strona_z_jpg(d: bytes, icc: bytes | None, obrot: int) -> Strona | None:
    """JPEG bez ponownej kompresji albo None, gdy kolory (np. CMYK) lepiej przeliczyć."""
    for znacznik, od, _do in _segmenty(d):
        if znacznik in (0xC0, 0xC1, 0xC2):
            bity, h, w, kanalow = struct.unpack_from(">BHHB", d, od + 4)
            nazwy = d[od + 10:od + 10 + 3 * kanalow:3]
            if bity != 8 or kanalow not in (1, 3) or not h or nazwy == b"RGB":
                return None
            return Strona(_bez_metadanych(d), True, w, h, kanalow, icc, obrot if obrot in OBROTY else 1)
    return None


def strona_z_obrazu(obraz, icc: bytes | None, jakosc: int | None) -> Strona:
    """Obraz Pillow RGB albo L. `jakosc`: na życzenie zawsze JPEG, o ile się w nim mieści i wychodzi mniejszy."""
    bez_strat = zlib.compress(obraz.tobytes())
    dane, jpg = bez_strat, False
    if (jakosc is not None or len(bez_strat) > MALY) and max(obraz.size) <= MAX_BOK_JPG:
        b = io.BytesIO()
        obraz.save(b, "JPEG", quality=jakosc or 92, optimize=True)
        if b.tell() < len(bez_strat) / (4 if jakosc is None else 1):
            dane, jpg = b.getvalue(), True
    return Strona(dane, jpg, *obraz.size, len(obraz.getbands()), icc)


def _macierz(obrot: int, pw: float, ph: float) -> str:
    x0, xu, xv, y0, yu, yv = OBROTY.get(obrot, OBROTY[1])
    # PDF liczy od dołu strony i od dołu obrazu
    return " ".join(f"{x:.4f}" for x in (xu * pw, -yu * ph, -xv * pw, yv * ph, (x0 + xv) * pw, (1 - y0 - yv) * ph))


class _Pisarz:
    def __init__(self, f: BinaryIO):
        self.f, self.miejsca = f, {}
        f.write(b"%PDF-1.5\n%\xe2\xe3\xcf\xd3\n")

    def obiekt(self, nr: int, slownik: str, strumien: bytes | None = None) -> None:
        self.miejsca[nr] = self.f.tell()
        if strumien is None:
            self.f.write(f"{nr} 0 obj\n<< {slownik} >>\nendobj\n".encode())
            return
        self.f.write(f"{nr} 0 obj\n<< {slownik} /Length {len(strumien)} >>\nstream\n".encode())
        self.f.write(strumien)
        self.f.write(b"\nendstream\nendobj\n")

    def koniec(self) -> None:
        spis, ile = self.f.tell(), len(self.miejsca) + 1
        self.f.write(f"xref\n0 {ile}\n0000000000 65535 f \n".encode())
        self.f.write("".join(f"{self.miejsca[n]:010d} 00000 n \n" for n in range(1, ile)).encode())
        self.f.write(f"trailer\n<< /Size {ile} /Root 1 0 R >>\nstartxref\n{spis}\n%%EOF\n".encode())


def zapisz(strony: Iterable[Strona], cel: Path, dpi: float) -> None:
    """Jedna strona na obraz, w wymiarach obrazu przy `dpi`. Strony idą do pliku po kolei, bez trzymania w pamięci."""
    with open(cel, "wb") as f:
        pdf, numery, nr = _Pisarz(f), [], 3
        for s in strony:
            w, h = (s.h, s.w) if s.obrot >= 5 else (s.w, s.h)
            punkt = min(72 / dpi, MAX_STRONA / max(w, h))
            pw, ph = w * punkt, h * punkt
            tresc = f"q {_macierz(s.obrot, pw, ph)} cm /O Do Q".encode()
            kolory = "/DeviceRGB" if s.kanalow == 3 else "/DeviceGray"
            if s.icc and s.icc[16:20] == (b"RGB " if s.kanalow == 3 else b"GRAY"):
                pdf.obiekt(nr + 3, f"/N {s.kanalow} /Filter /FlateDecode", zlib.compress(s.icc))
                kolory = f"[/ICCBased {nr + 3} 0 R]"
            else:
                pdf.obiekt(nr + 3, "")
            pdf.obiekt(nr, f"/Type /Page /Parent 2 0 R /MediaBox [0 0 {pw:.4f} {ph:.4f}] /Contents {nr + 1} 0 R "
                           f"/Resources << /XObject << /O {nr + 2} 0 R >> >>")
            pdf.obiekt(nr + 1, "", tresc)
            pdf.obiekt(nr + 2, f"/Type /XObject /Subtype /Image /Width {s.w} /Height {s.h} /BitsPerComponent 8 "
                               f"/ColorSpace {kolory} /Filter /{'DCTDecode' if s.jpg else 'FlateDecode'}", s.dane)
            numery.append(nr)
            nr += 4
        pdf.obiekt(1, "/Type /Catalog /Pages 2 0 R")
        pdf.obiekt(2, f"/Type /Pages /Count {len(numery)} /Kids [{' '.join(f'{n} 0 R' for n in numery)}]")
        pdf.koniec()
