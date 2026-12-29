"""Siatki GLB spakowane meshoptimizerem (rozszerzenia glTF `EXT_meshopt_compression` i `KHR_meshopt_compression`).
Układ danych według wzorcowego dekodera z repo zeux/meshoptimizer (MIT, js/meshopt_decoder_reference.js)."""
from __future__ import annotations

import math
import struct
from array import array

LIMIT = 1 << 30         # więcej po rozpakowaniu to już nie model, tylko plik zrobiony po to, żeby zająć pamięć


class Zle(Exception):
    """Dane siatki są uszkodzone."""


def _odzygzakuj(v: int) -> int:
    return v >> 1 ^ -(v & 1)


_ODZYGZAKUJ_BAJT = [_odzygzakuj(v) & 0xFF for v in range(256)]


class _Czytnik:
    def __init__(self, d: bytes, p: int = 0):
        self.d, self.p = d, p

    def wez(self, n: int) -> bytes:
        kawalek = self.d[self.p:self.p + n]
        if len(kawalek) != n:
            raise Zle
        self.p += n
        return kawalek

    def leb(self) -> int:
        n = 0
        for i in range(5):
            b = self.wez(1)[0]
            n |= (b & 0x7F) << i * 7
            if b < 0x80:
                return n & 0xFFFFFFFF
        raise Zle


def _kolumna(c: _Czytnik, n: int, bity: tuple[int, ...]) -> bytes:
    """Różnice jednego bajtu elementu w bloku: grupy po 16, każda z własną liczbą bitów."""
    grup = (n + 15) // 16
    naglowek = c.wez((grup + 3) // 4)
    out = bytearray()
    for g in range(grup):
        b = bity[naglowek[g // 4] >> g % 4 * 2 & 3]
        if b == 0:
            out += bytes(16)
        elif b == 8:
            out += c.wez(16)
        else:
            maska, zrodlo = (1 << b) - 1, c.wez(2 * b)
            for m in range(16):
                i = m * b % 8
                # jeden bit idzie od najmłodszego, dwa i cztery od najstarszych
                w = zrodlo[m * b // 8] >> (i if b == 1 else 8 - b - i) & maska
                out.append(c.wez(1)[0] if w == maska else w)
    return bytes(out[:n])


def _atrybuty(d: bytes, ile: int, krok: int) -> bytearray:
    if not d or d[0] not in (0xA0, 0xA1) or krok % 4 or not 0 < krok <= 256:
        raise Zle
    v1 = d[0] == 0xA1
    blok = min(8192 // krok & ~15, 256)
    ogon = krok + krok // 4 if v1 else krok
    koniec = len(d) - max(ogon, 24 if v1 else 32)
    # każdy blok zajmuje co najmniej bajt na cztery kolumny: plik nie może obiecać więcej, niż ma
    if koniec < 1 or -(-ile // blok) * (krok // 4) > len(d):
        raise Zle
    stan, kanaly = bytearray(d[len(d) - ogon:][:krok]), d[len(d) - ogon + krok:] if v1 else bytes(krok // 4)
    c = _Czytnik(d[:koniec], 1)
    o = bytearray(ile * krok)
    for start in range(0, ile, blok):
        n = min(blok, ile - start)
        sterowanie = c.wez(krok // 4) if v1 else b""
        kolumny = []
        for k in range(krok):
            tryb = sterowanie[k // 4] >> k % 4 * 2 & 3 if v1 else None
            if tryb == 2:
                kolumny.append(bytes(n))
            elif tryb == 3:
                kolumny.append(c.wez(n))
            else:
                kolumny.append(_kolumna(c, n, {None: (0, 2, 4, 8), 0: (0, 1, 2, 4)}.get(tryb, (1, 2, 4, 8))))
        for k in range(0, krok, 4):
            for i, kolumna in enumerate(_odtworz(kolumny[k:k + 4], stan, k, kanaly[k // 4])):
                o[start * krok + k + i:(start + n) * krok:krok] = kolumna
    if c.p != koniec:
        raise Zle
    return o


def _odtworz(roznice: list[bytes], stan: bytearray, k: int, kanal: int) -> list[bytes]:
    """Cztery kolumny bajtów z różnic względem poprzedniego elementu; `stan` to ostatni element."""
    if kanal & 3 == 0:
        wynik = []
        for i, kolumna in enumerate(roznice):
            s, out = stan[k + i], bytearray()
            for r in kolumna:
                s = s + _ODZYGZAKUJ_BAJT[r] & 0xFF
                out.append(s)
            stan[k + i] = s
            wynik.append(bytes(out))
        return wynik
    if kanal & 3 == 1:
        wynik = []
        for i in (0, 2):
            s, mlodsze, starsze = stan[k + i] | stan[k + i + 1] << 8, bytearray(), bytearray()
            for a, b in zip(roznice[i], roznice[i + 1]):
                s = s + _odzygzakuj(a | b << 8) & 0xFFFF
                mlodsze.append(s & 0xFF)
                starsze.append(s >> 8)
            stan[k + i], stan[k + i + 1] = s & 0xFF, s >> 8
            wynik += [bytes(mlodsze), bytes(starsze)]
        return wynik
    if kanal & 3 == 2:
        obrot, s = kanal >> 4, int.from_bytes(stan[k:k + 4], "little")
        slowa = array("I")
        for a, b, c, d in zip(*roznice):
            r = a | b << 8 | c << 16 | d << 24
            s ^= (r >> obrot | r << 32 - obrot) & 0xFFFFFFFF
            slowa.append(s)
        stan[k:k + 4] = s.to_bytes(4, "little")
        surowe = slowa.tobytes()
        return [surowe[i::4] for i in range(4)]
    raise Zle


class _Ostatnie:
    """Ostatnio użyte numery (rozmiar to potęga dwójki)."""

    def __init__(self, rozmiar: int):
        self.v, self.p, self.maska = [0] * rozmiar, 0, rozmiar - 1

    def wez(self, n: int) -> int:
        return self.v[self.p - 1 - n & self.maska]

    def dodaj(self, x: int) -> None:
        self.v[self.p & self.maska] = x
        self.p += 1


def _trojkaty(d: bytes, ile: int) -> array:
    trojek = ile // 3
    if not d or d[0] != 0xE1 or ile % 3 or len(d) < 17 + trojek:
        raise Zle
    kody, slownik = d[1:1 + trojek], d[-16:]
    c = _Czytnik(d[1 + trojek:-16])
    boki, punkty = _Ostatnie(32), _Ostatnie(16)
    nowy = ostatni = 0
    o = array("I")

    def nastepny() -> int:
        nonlocal nowy
        nowy = nowy + 1 & 0xFFFFFFFF
        return nowy - 1 & 0xFFFFFFFF

    def odczytaj() -> int:
        nonlocal ostatni
        ostatni = ostatni + _odzygzakuj(c.leb()) & 0xFFFFFFFF
        return ostatni
    for kod in kody:
        b0, b1 = kod >> 4, kod & 15
        if b0 < 15:
            a, b = boki.wez(b0 * 2), boki.wez(b0 * 2 + 1)
            if 1 <= b1 <= 12:
                e = punkty.wez(b1)
            else:
                if b1 == 0:
                    e = nastepny()
                elif b1 == 15:
                    e = odczytaj()
                else:
                    e = ostatni = ostatni + (-1 if b1 == 13 else 1) & 0xFFFFFFFF
                punkty.dodaj(e)
            for x in (b, e, e, a):
                boki.dodaj(x)
            o.extend((a, b, e))
            continue
        # z i w: 0 to nowy punkt, 15 numer zapisany wprost (tylko poza słownikiem), reszta to punkt użyty przed chwilą
        wprost = b1 >= 14
        para = c.wez(1)[0] if wprost else slownik[b1]
        if wprost and para == 0:
            nowy = 0
        z, w = para >> 4, para & 15
        a = odczytaj() if b1 == 15 else nastepny()

        def dalej(x: int) -> int:
            return nastepny() if x == 0 else odczytaj() if x == 15 and wprost else punkty.wez(x - 1)
        b = dalej(z)
        e = dalej(w)
        punkty.dodaj(a)
        for x, p in ((z, b), (w, e)):
            if x == 0 or x == 15 and wprost:
                punkty.dodaj(p)
        for x in (a, b, b, e, e, a):
            boki.dodaj(x)
        o.extend((a, b, e))
    if c.p != len(c.d):
        raise Zle
    return o


def _ciag(d: bytes, ile: int) -> array:
    if not d or d[0] != 0xD1 or len(d) < ile + 5:
        raise Zle
    c = _Czytnik(d[:-4], 1)
    ostatnie, o = [0, 0], array("I")
    for _ in range(ile):
        v = c.leb()
        ostatnie[v & 1] = ostatnie[v & 1] + _odzygzakuj(v >> 1) & 0xFFFFFFFF
        o.append(ostatnie[v & 1])
    if c.p != len(c.d):
        raise Zle
    return o


def _numery(v: array, krok: int) -> bytes:
    if krok == 4:
        return v.tobytes()
    if krok == 2:
        return array("H", [x & 0xFFFF for x in v]).tobytes()
    raise Zle


def _zaokraglij(x: float) -> int:
    return int(math.copysign(math.floor(abs(x) + 0.5), x))


def _normalne(o: bytearray, krok: int) -> bytes:
    if krok not in (4, 8):
        raise Zle
    maks, typ = (127, "b") if krok == 4 else (32767, "h")
    v = array(typ, bytes(o))
    for i in range(0, len(v), 4):
        if not v[i + 2]:
            raise Zle
        x, y = v[i] / v[i + 2], v[i + 1] / v[i + 2]
        z = 1.0 - abs(x) - abs(y)
        t = max(-z, 0.0)
        x, y = x - math.copysign(t, x), y - math.copysign(t, y)
        h = maks / math.sqrt(x * x + y * y + z * z)
        v[i], v[i + 1], v[i + 2] = _zaokraglij(x * h), _zaokraglij(y * h), _zaokraglij(z * h)
    return v.tobytes()


def _wykladnicze(o: bytearray) -> bytes:
    def liczba(v: int) -> float:
        return math.ldexp((v & 0xFFFFFF ^ 0x800000) - 0x800000, v >> 24)
    try:
        return b"".join(struct.pack("<f", liczba(v)) for (v,) in struct.iter_unpack("<i", o))
    except OverflowError:
        raise Zle from None


def rozpakuj(d: bytes, ile: int, krok: int, tryb: str, filtr: str) -> bytes:
    """`ile` elementów po `krok` bajtów; Zle, gdy dane są uszkodzone."""
    if ile * krok > LIMIT:
        raise Zle
    if tryb == "ATTRIBUTES":
        o = _atrybuty(d, ile, krok)
        if filtr == "OCTAHEDRAL":
            return _normalne(o, krok)
        if filtr == "EXPONENTIAL":
            return _wykladnicze(o)
        if filtr in ("", "NONE", "QUATERNION", "COLOR"):        # obroty i kolory: konwerter ich nie czyta
            return bytes(o)
    elif tryb == "TRIANGLES":
        return _numery(_trojkaty(d, ile), krok)
    elif tryb == "INDICES":
        return _numery(_ciag(d, ile), krok)
    raise Zle
