"""Modele 3D: GLB na STL (binarny) i OBJ, sam kształt bez kolorów i tekstur.

Czyta siatki zwykłe, rzadkie (sparse), spakowane meshoptem (_konw_meshopt.py) i Draco (biblioteka z venvu konwertera
przez `draco`), układa je według drzewa sceny, a postać ze szkieletem w pozie z pliku. Uszkodzony plik kończy się
powodem, a wynik jest czytany od nowa: ta sama liczba trójkątów i te same punkty."""
from __future__ import annotations

import json
import math
import struct
from array import array
from typing import Callable

import _konw_meshopt as meshopt
from _konw_blad import Blad, Nie
from _skrypt import dw

JEDN = (1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0)      # kolumnami, jak w glTF
MAX_PUSTY_AKCESOR = 1_000_000
# punktów i trójkątów najwyżej tyle, ile wynika z wagi pliku: mały plik z tysiącem kopii siatki nie zajmie pamięci
LIMIT_BAZA, LIMIT_NA_BAJT, LIMIT_MAKS = 5_000_000, 10, 20_000_000
SKLADOWE = {"SCALAR": 1, "VEC2": 2, "VEC3": 3, "VEC4": 4, "MAT2": 4, "MAT3": 9, "MAT4": 16}
TYPY = {5120: ("b", 127), 5121: ("B", 255), 5122: ("h", 32767), 5123: ("H", 65535), 5125: ("I", 0), 5126: ("f", 0)}
# rozszerzenia, które nie zmieniają kształtu (materiały, tekstury, światła) albo które umiemy
ZNANE = {"KHR_draco_mesh_compression", "EXT_meshopt_compression", "KHR_meshopt_compression", "KHR_mesh_quantization",
         "KHR_texture_transform", "KHR_texture_basisu", "KHR_lights_punctual", "EXT_texture_webp", "EXT_texture_avif",
         "KHR_animation_pointer", "KHR_node_visibility"}
# bajty Draco, {nazwa atrybutu: numer w strumieniu}, limit → ({nazwa: (typ tablicy, dane)}, dane trójkątów uint32)
Draco = Callable[[bytes, dict, int], tuple[dict, bytes]]


def limit_sceny(waga: int) -> int:
    return min(LIMIT_BAZA + waga * LIMIT_NA_BAJT, LIMIT_MAKS)


# ---------------------------------------------------------------- opis sceny: prawie każde pole jest nieobowiązkowe

def _pole(o, klucz: str):
    return o.get(klucz) if isinstance(o, dict) else None


def _el(o, i: int | None):
    return o[i] if isinstance(o, list) and i is not None and i < len(o) else None


def _lista(o) -> list:
    return o if isinstance(o, list) else []


def _num(o, brak: float) -> float:
    try:
        return float(o) if isinstance(o, (int, float)) and not isinstance(o, bool) else brak
    except OverflowError:               # liczba całkowita z setkami cyfr
        return brak


def _idx(o) -> int | None:
    """Liczba całkowita nieujemna (indeks, rozmiar); niektóre programy zapisują ją jako „3.0”."""
    x = _num(o, -1.0)
    return int(x) if 0 <= x < 4e15 and x == int(x) else None


def _mnoz(a, b) -> tuple[float, ...]:
    return tuple(sum(a[i * 4 + w] * b[k * 4 + i] for i in range(4)) for k in range(4) for w in range(4))


def _wyznacznik(m) -> float:
    return (m[0] * (m[5] * m[10] - m[9] * m[6]) - m[4] * (m[1] * m[10] - m[9] * m[2])
            + m[8] * (m[1] * m[6] - m[5] * m[2]))


def _macierz(wezel) -> tuple[float, ...]:
    m = _lista(_pole(wezel, "matrix"))
    if len(m) == 16:
        return tuple(_num(x, 0.0) for x in m)

    def pola(nazwa: str, domyslne: tuple) -> list[float]:
        v = _pole(wezel, nazwa)
        return [_num(_el(v, i), d) for i, d in enumerate(domyslne)]
    x, y, z, s = pola("rotation", (0.0, 0.0, 0.0, 1.0))
    sx, sy, sz = pola("scale", (1.0, 1.0, 1.0))
    return ((1 - 2 * (y * y + z * z)) * sx, 2 * (x * y + z * s) * sx, 2 * (x * z - y * s) * sx, 0.0,
            2 * (x * y - z * s) * sy, (1 - 2 * (x * x + z * z)) * sy, 2 * (y * z + x * s) * sy, 0.0,
            2 * (x * z + y * s) * sz, 2 * (y * z - x * s) * sz, (1 - 2 * (x * x + y * y)) * sz, 0.0,
            *pola("translation", (0.0, 0.0, 0.0)), 1.0)


def _za_duzo(czego_pl: str, czego_en: str) -> Blad:
    return Blad(dw(f"model jest za duży: ma za dużo {czego_pl}", f"the model is too large: it has too many {czego_en}"))


def _za_duzo_punktow() -> Blad:
    return _za_duzo("punktów", "vertices")


def _za_duzo_trojkatow() -> Blad:
    return _za_duzo("trójkątów", "triangles")


def _uszkodzony(pl: str, en: str) -> Blad:
    return Blad(dw(f"model jest uszkodzony: {pl}", f"the model is damaged: {en}"))


class Bryla:
    def __init__(self, nazwa: str):
        self.nazwa = nazwa
        self.poz, self.norm, self.uv = array("f"), array("f"), array("f")
        self.tr = array("I")                        # po trzy numery punktów


class _Plik:
    def __init__(self, opis: dict, bin_: bytes, limit: int, draco: Draco):
        self.j, self.bin, self.limit, self.draco = opis, bin_, limit, draco
        self.rozpakowane: dict[int, bytes] = {}     # widoki spakowane meshoptem: kilka siatek czyta często ten sam
        self.punktow = self.trojkatow = 0           # dotąd w całej scenie

    def _opis(self, rodzaj: str, nr: int | None):
        return _el(_pole(self.j, rodzaj), nr)

    def _kawalek(self, v) -> bytes:
        """Bajty spod `buffer`, `byteOffset` i `byteLength` opisu `v`."""
        od, ile = _idx(_pole(v, "byteOffset")) or 0, _idx(_pole(v, "byteLength"))
        if ile is None:
            raise Blad(dw("model wskazuje na brakujące dane", "the model points to missing data"))
        if _idx(_pole(v, "buffer")) or _pole(self._opis("buffers", 0), "uri") is not None:
            raise Blad(dw("model trzyma siatkę w osobnym pliku, a nie w środku GLB",
                          "the model keeps its mesh in a separate file, not inside the GLB"))
        if od + ile > len(self.bin):
            raise Blad(dw("model jest ucięty: siatka wychodzi poza koniec pliku",
                          "the model is truncated: the mesh runs past the end of the file"))
        return self.bin[od:od + ile]

    def widok(self, nr: int | None) -> tuple[bytes, int]:
        v = self._opis("bufferViews", nr)
        krok, roz = _idx(_pole(v, "byteStride")) or 0, _pole(v, "extensions")
        m = _pole(roz, "EXT_meshopt_compression") or _pole(roz, "KHR_meshopt_compression")
        if m is None:
            return self._kawalek(v), krok
        if nr not in self.rozpakowane:
            ile, tryb = _idx(_pole(m, "count")) or 0, str(_pole(m, "mode") or "")
            if tryb == "ATTRIBUTES" and ile > self.limit:
                raise _za_duzo_punktow()
            if tryb in ("TRIANGLES", "INDICES") and ile // 3 > self.limit:
                raise _za_duzo_trojkatow()
            try:
                self.rozpakowane[nr] = meshopt.rozpakuj(self._kawalek(m), ile, _idx(_pole(m, "byteStride")) or 0, tryb,
                                                        str(_pole(m, "filter") or ""))
            except meshopt.Zle:
                raise Blad(dw("siatka spakowana meshopt jest uszkodzona",
                              "the meshopt-compressed mesh is damaged")) from None
        return self.rozpakowane[nr], krok

    def _surowe(self, v, ile: int, n: int, ct: int, norm: bool):
        """`ile` elementów po `n` liczb typu `ct` spod `bufferView` i `byteOffset` opisu `v`."""
        b, krok = self.widok(_idx(_pole(v, "bufferView")))
        od, znak = _idx(_pole(v, "byteOffset")) or 0, TYPY[ct][0]
        element = struct.calcsize(znak) * n
        krok = krok or element
        if ile and (krok > 4096 or od + (ile - 1) * krok + element > len(b)):
            raise _uszkodzony("opis siatki nie zgadza się z danymi", "the mesh description does not match the data")
        dane = (b[od:od + ile * element] if krok == element else
                b"".join(b[p:p + element] for p in range(od, od + ile * krok, krok)))
        return _liczby(array(znak, dane), ct, norm)

    def akcesor(self, nr: int, n: int):
        """Dane akcesora jako liczby; `n` składowych na element."""
        a = self._opis("accessors", nr)
        ct, ile = _idx(_pole(a, "componentType")), _idx(_pole(a, "count")) or 0
        if SKLADOWE.get(str(_pole(a, "type"))) != n or ct not in TYPY:
            raise _uszkodzony("zły typ danych siatki", "wrong mesh data type")
        norm = _pole(a, "normalized") is True
        if _pole(a, "bufferView") is not None:
            o = self._surowe(a, ile, n, ct, norm)
        elif ile * n <= MAX_PUSTY_AKCESOR:
            o = array("f", bytes(4 * ile * n))
        else:
            raise _uszkodzony("siatka bez danych", "a mesh without data")
        rzadkie = _pole(a, "sparse")
        if rzadkie is None:
            return o
        m, ind = _idx(_pole(rzadkie, "count")) or 0, _pole(rzadkie, "indices")
        ict = _idx(_pole(ind, "componentType"))
        if ict not in (5121, 5123, 5125):
            raise _uszkodzony("zły typ poprawek siatki", "wrong type of mesh corrections")
        gdzie = self._surowe(ind, m, 1, ict, False)
        co = self._surowe(_pole(rzadkie, "values"), m, n, ct, norm)
        o = list(o)
        for i, g in enumerate(gdzie):
            if g >= ile:
                raise _uszkodzony("poprawka poza siatką", "a correction outside the mesh")
            o[g * n:(g + 1) * n] = co[i * n:(i + 1) * n]
        return o


def _liczby(v: array, ct: int, norm: bool):
    dzielnik = TYPY[ct][1] if norm else 0
    return [max(x / dzielnik, -1.0) for x in v] if dzielnik else v


# ---------------------------------------------------------------- odczyt

def _czesci_glb(d: bytes) -> tuple[dict, bytes]:
    if len(d) < 20 or not d.startswith(b"glTF"):
        raise Blad(dw("to nie jest plik GLB", "this is not a GLB file"))
    wersja, calosc = struct.unpack_from("<II", d, 4)
    if wersja != 2:
        raise Blad(dw(f"GLB w wersji {wersja} nie jest obsługiwany (tylko 2)",
                      f"GLB version {wersja} is not supported (only 2)"))
    if calosc > len(d):
        raise Blad(dw(f"plik GLB jest ucięty: ma {len(d)} B zamiast {calosc} B",
                      f"the GLB file is truncated: it has {len(d)} B instead of {calosc} B"))
    opis, bin_, p = None, b"", 12
    while p + 8 <= calosc:
        ile, typ = struct.unpack_from("<I4s", d, p)
        p += 8
        if ile > calosc - p:
            raise Blad(dw("plik GLB jest uszkodzony: część wychodzi poza koniec",
                          "the GLB file is damaged: a chunk runs past the end"))
        if typ == b"JSON" and opis is None:
            opis = d[p:p + ile]
        elif typ == b"BIN\0" and not bin_:
            bin_ = d[p:p + ile]
        p += ile
    if opis is None:
        raise Blad(dw("GLB nie ma opisu sceny (JSON)", "the GLB has no scene description (JSON)"))
    try:
        j = json.loads(opis.rstrip(b" \0\r\n\t").decode("utf-8"))
        if not isinstance(j, dict):
            raise ValueError("{}")
    except (ValueError, RecursionError) as exc:
        raise Blad(dw(f"opis sceny w GLB jest uszkodzony ({exc})",
                      f"the scene description in the GLB is damaged ({exc})")) from None
    return j, bin_


def czytaj_glb(d: bytes, draco: Draco) -> list[Bryla]:
    j, bin_ = _czesci_glb(d)
    for r in _lista(_pole(j, "extensionsRequired")):
        if not (r in ZNANE or str(r).startswith("KHR_materials_")):
            raise Nie(dw(f"model wymaga rozszerzenia {r}, którego nie obsługuję",
                         f"the model requires the extension {r}, which is not supported"))
    f = _Plik(j, bin_, limit_sceny(len(d)), draco)
    wezly, sceny = _lista(_pole(j, "nodes")), _lista(_pole(j, "scenes"))
    if sceny:
        korzenie = _lista(_pole(_el(sceny, _idx(_pole(j, "scene")) or 0), "nodes"))
    else:
        dzieci = {_idx(c) for w in wezly for c in _lista(_pole(w, "children"))}
        korzenie = [i for i in range(len(wezly)) if i not in dzieci]
    # macierze świata wszystkich węzłów, w kolejności drzewa
    swiat: dict[int, tuple] = {}
    stos = [(_idx(i), JEDN) for i in reversed(korzenie)]
    while stos:
        i, m = stos.pop()
        if i is None or i >= len(wezly) or i in swiat:
            raise _uszkodzony("złe drzewo obiektów", "broken object tree")
        swiat[i] = _mnoz(m, _macierz(wezly[i]))
        stos += [(_idx(c), swiat[i]) for c in reversed(_lista(_pole(wezly[i], "children")))]
    o: list[Bryla] = []
    for i, m in swiat.items():
        siatka = _idx(_pole(wezly[i], "mesh"))
        if siatka is not None:
            o += _siatka(f, siatka, wezly[i], m, swiat)
    if not f.trojkatow:
        raise Blad(dw("w modelu nie ma żadnego trójkąta", "the model has no triangles"))
    return o


def _kosci(f: _Plik, wezel, swiat: dict[int, tuple]) -> list[tuple]:
    """Macierze kości w pozie spoczynkowej sceny (pusta lista bez szkieletu)."""
    skora = f._opis("skins", _idx(_pole(wezel, "skin")))
    nr = _idx(_pole(skora, "inverseBindMatrices"))
    odwrotne = f.akcesor(nr, 16) if nr is not None else []
    wynik = []
    for k, staw in enumerate(_lista(_pole(skora, "joints"))):
        i = _idx(staw)
        if f._opis("nodes", i) is None:
            raise _uszkodzony("zła kość", "a bad bone")
        b = odwrotne[k * 16:(k + 1) * 16]
        wynik.append(_mnoz(swiat.get(i, JEDN), b if len(b) == 16 else JEDN))
    return wynik


def _z_draco(f: _Plik, czesc, atrybuty: dict[str, int]) -> tuple[dict, bytes] | None:
    """Dane siatki ze strumienia Draco: {nazwa: liczby} i trójkąty; bez tego rozszerzenia None."""
    r = _pole(_pole(czesc, "extensions"), "KHR_draco_mesh_compression")
    if r is None:
        return None
    numery = {n: i for n in atrybuty if (i := _idx(_pole(_pole(r, "attributes"), n))) is not None}
    dane, trojkaty = f.draco(f.widok(_idx(_pole(r, "bufferView")))[0], numery,
                             min(f.limit - f.punktow, f.limit - f.trojkatow))
    wynik, dlugosci = {}, set()
    for n, (typ, surowe) in dane.items():
        a = f._opis("accessors", atrybuty[n])
        ct, skladowych = _idx(_pole(a, "componentType")), SKLADOWE.get(str(_pole(a, "type")), 0)
        if ct not in TYPY or TYPY[ct][0] != typ or not skladowych:
            raise _draco_niezgodne()
        ile = _idx(_pole(a, "count"))
        if ile is None or len(surowe) != ile * skladowych * array(typ).itemsize:
            raise _draco_niezgodne()
        v = array(typ, surowe)
        dlugosci.add(ile)
        wynik[n] = _liczby(v, ct, _pole(a, "normalized") is True)
    if len(dlugosci) != 1:
        raise _draco_niezgodne()
    return wynik, trojkaty


def _draco_niezgodne() -> Blad:
    return Blad(dw("siatka spakowana Draco nie zgadza się z opisem modelu",
                   "the Draco-compressed mesh does not match the model description"))


def _siatka(f: _Plik, nr: int, wezel, m, swiat: dict[int, tuple]) -> list[Bryla]:
    opis = f._opis("meshes", nr)
    czesci = _lista(_pole(opis, "primitives"))
    if not czesci:
        raise _uszkodzony("siatka bez części", "a mesh without parts")
    kosci = _kosci(f, wezel, swiat) if _pole(wezel, "skin") is not None else []
    nazwa = str(_pole(wezel, "name") or _pole(opis, "name") or "")
    wynik = []
    for czesc in czesci:
        tryb = _idx(_pole(czesc, "mode"))
        tryb = 4 if tryb is None else tryb
        if tryb < 4:
            continue                                            # punkty i linie nie są bryłą
        if tryb > 6:
            raise _uszkodzony("nieznany rodzaj ścian", "unknown kind of faces")
        atrybuty = {n: i for n, k in (("POSITION", 3), ("NORMAL", 3), ("TEXCOORD_0", 2), ("JOINTS_0", 4),
                                      ("WEIGHTS_0", 4))
                    if (i := _idx(_pole(_pole(czesc, "attributes"), n))) is not None
                    and (k != 4 or kosci)}
        if "POSITION" not in atrybuty:
            raise _uszkodzony("siatka bez położeń punktów", "a mesh without point positions")
        if (_idx(_pole(f._opis("accessors", atrybuty["POSITION"]), "count")) or 0) > f.limit - f.punktow:
            raise _za_duzo_punktow()
        ai = _idx(_pole(czesc, "indices"))
        if tryb == 4 and (_idx(_pole(f._opis("accessors", ai), "count")) or 0) // 3 > f.limit - f.trojkatow:
            raise _za_duzo_trojkatow()
        if "JOINTS_0" in atrybuty:
            stawy_opis = f._opis("accessors", atrybuty["JOINTS_0"])
            if _pole(stawy_opis, "componentType") not in (5121, 5123) or _pole(stawy_opis, "normalized"):
                raise _uszkodzony("zły typ numerów kości", "invalid joint index type")
        draco = _z_draco(f, czesc, atrybuty)

        def dane(n: str, skladowych: int):
            if n not in atrybuty:
                return []
            if draco and n in draco[0]:
                if _pole(f._opis("accessors", atrybuty[n]), "type") != f"VEC{skladowych}":
                    raise _draco_niezgodne()
                return draco[0][n]
            return f.akcesor(atrybuty[n], skladowych)
        punkty = dane("POSITION", 3)
        n = len(punkty) // 3
        f.punktow += n
        normalne, uv = dane("NORMAL", 3), dane("TEXCOORD_0", 2)
        stawy, wagi = dane("JOINTS_0", 4), dane("WEIGHTS_0", 4)
        skora = kosci and n and len(stawy) == len(wagi) == n * 4
        b = Bryla(nazwa)
        if len(normalne) != n * 3:
            normalne = []
        if skora:
            _uloz_na_szkielecie(b, punkty, normalne, stawy, wagi, kosci)
        elif m == JEDN:
            b.poz, b.norm = array("f", punkty), array("f", normalne)
        else:
            _uloz(b, punkty, normalne, m)
        if not all(map(math.isfinite, b.poz)):
            raise _uszkodzony("punkt o nieskończonym położeniu", "a point at an infinite position")
        if len(uv) == n * 2:
            b.uv = array("f", uv)
            b.uv[1::2] = array("f", [1.0 - v for v in b.uv[1::2]])
        numery = array("I", draco[1]) if draco else f.akcesor(ai, 1) if ai is not None else range(n)
        if getattr(numery, "typecode", "") not in ("B", "H", "I") and not isinstance(numery, range):
            raise _uszkodzony("zły typ danych siatki", "wrong mesh data type")
        if len(numery) and max(numery) >= n:
            raise _uszkodzony("trójkąt wskazuje na nieistniejący punkt", "a triangle points to a missing vertex")
        if tryb == 4 and len(numery) % 3:
            raise _uszkodzony("niepełny trójkąt", "an incomplete triangle")
        b.tr = _trojkaty(numery, 4 if draco else tryb, not skora and _wyznacznik(m) < 0)
        f.trojkatow += len(b.tr) // 3
        if f.trojkatow > f.limit:
            raise _za_duzo_trojkatow()
        wynik.append(b)
    return wynik


def _uloz(b: Bryla, punkty, normalne, m) -> None:
    for i in range(0, len(punkty), 3):
        x, y, z = punkty[i:i + 3]
        b.poz.extend((m[0] * x + m[4] * y + m[8] * z + m[12], m[1] * x + m[5] * y + m[9] * z + m[13],
                      m[2] * x + m[6] * y + m[10] * z + m[14]))
    dopelnienia = _dopelnienia(m) if normalne else ()
    for i in range(0, len(normalne), 3):
        b.norm.extend(_normalna(dopelnienia, *normalne[i:i + 3]))


def _uloz_na_szkielecie(b: Bryla, punkty, normalne, stawy, wagi, kosci: list[tuple]) -> None:
    for i in range(len(punkty) // 3):
        m = [0.0] * 16
        for k in range(i * 4, i * 4 + 4):
            waga, staw = wagi[k], int(stawy[k])
            if waga:
                if staw >= len(kosci):
                    raise _uszkodzony("zła kość", "a bad bone")
                m = [a + waga * c for a, c in zip(m, kosci[staw])]
        _uloz(b, punkty[i * 3:i * 3 + 3], normalne[i * 3:i * 3 + 3], m)


def _dopelnienia(m) -> tuple[float, ...]:
    """Macierz dopełnień: normalne wychodzą dobre także przy nierównej skali i odbiciu."""
    z = -1.0 if _wyznacznik(m) < 0 else 1.0
    return tuple(z * x for x in (
        m[5] * m[10] - m[9] * m[6], m[8] * m[6] - m[4] * m[10], m[4] * m[9] - m[8] * m[5],
        m[9] * m[2] - m[1] * m[10], m[0] * m[10] - m[8] * m[2], m[8] * m[1] - m[0] * m[9],
        m[1] * m[6] - m[5] * m[2], m[4] * m[2] - m[0] * m[6], m[0] * m[5] - m[4] * m[1]))


def _normalna(k, x: float, y: float, z: float) -> tuple[float, float, float]:
    o = (k[0] * x + k[1] * y + k[2] * z, k[3] * x + k[4] * y + k[5] * z, k[6] * x + k[7] * y + k[8] * z)
    d = math.hypot(*o)
    return (o[0] / d, o[1] / d, o[2] / d) if 0 < d < math.inf else (0.0, 0.0, 0.0)


def _trojkaty(numery, tryb: int, odwroc: bool) -> array:
    """Zwykłe trójkąty (4), pas (5) albo wachlarz (6) → po trzy numery; odbicie lustrzane odwraca kolejność, żeby
    ściana dalej patrzyła na zewnątrz."""
    if tryb == 4 and not odwroc:
        return array("I", numery)
    o = array("I")
    for i in range(0, len(numery) - 2, 3 if tryb == 4 else 1):
        a, b, c = (numery[0] if tryb == 6 else numery[i]), numery[i + 1], numery[i + 2]
        if tryb == 5 and i % 2:
            a, b = b, a
        if tryb == 4 or a != b != c != a:           # w pasach i wachlarzach zdarzają się trójkąty bez pola: łączniki
            o.extend((a, c, b) if odwroc else (a, b, c))
    return o


# ---------------------------------------------------------------- zapis

_STL = struct.Struct("<12fH")


def _punkty_trojkatow(v: list[Bryla]):
    for b in v:
        p = b.poz
        for i in range(0, len(b.tr), 3):
            k, n, r = b.tr[i] * 3, b.tr[i + 1] * 3, b.tr[i + 2] * 3
            yield (*p[k:k + 3], *p[n:n + 3], *p[r:r + 3])


def stl(v: list[Bryla]) -> bytes:
    ile = sum(len(b.tr) for b in v) // 3
    o = bytearray(84 + ile * 50)
    o[:80] = b"Jarvo STL".ljust(80)
    struct.pack_into("<I", o, 80, ile)
    p = 84
    for t in _punkty_trojkatow(v):
        a, b, c = t[3] - t[0], t[4] - t[1], t[5] - t[2]
        d, e, f = t[6] - t[0], t[7] - t[1], t[8] - t[2]
        x, y, z = b * f - c * e, c * d - a * f, a * e - b * d
        dl = math.hypot(x, y, z)
        n = (x / dl, y / dl, z / dl) if 0 < dl < math.inf else (0.0, 0.0, 0.0)
        _STL.pack_into(o, p, *n, *t, 0)
        p += 50
    return bytes(o)


def _sprawdz_stl(v: list[Bryla], o: bytes) -> None:
    ile = sum(len(b.tr) for b in v) // 3
    if not ile or len(o) != 84 + ile * 50 or struct.unpack_from("<I", o, 80)[0] != ile:
        raise Blad(dw("kontrola: STL ma złą liczbę trójkątów", "check: the STL has the wrong number of triangles"))
    if any(z[3:12] != t for z, t in zip(_STL.iter_unpack(memoryview(o)[84:]), _punkty_trojkatow(v))):
        raise Blad(dw("kontrola: STL ma inne punkty niż model", "check: the STL has different points than the model"))


def obj(v: list[Bryla]) -> str:
    """Liczby z dziewięcioma cyframi znaczącymi: tyle odtwarza każdą liczbę modelu co do bitu."""
    o = ["# Jarvo OBJ\n"]
    p = u = n = 1
    for nr, b in enumerate(v, 1):
        if not b.tr:
            continue
        nazwa = "".join("_" if z.isspace() or not z.isprintable() else z for z in b.nazwa)
        o.append(f"o {nazwa or f'czesc_{nr}'}\n")
        for znak, tab, ile in (("v", b.poz, 3), ("vt", b.uv, 2), ("vn", b.norm, 3)):
            wzor = znak + " %.9g" * ile + "\n"
            o += [wzor % tuple(tab[i:i + ile]) for i in range(0, len(tab), ile)]
        if b.uv and b.norm:
            rog = [f"{p + i}/{u + i}/{n + i}" for i in range(len(b.poz) // 3)]
        elif b.uv or b.norm:
            rog = [f"{p + i}/{u + i}" if b.uv else f"{p + i}//{n + i}" for i in range(len(b.poz) // 3)]
        else:
            rog = [str(p + i) for i in range(len(b.poz) // 3)]
        o += [f"f {rog[b.tr[i]]} {rog[b.tr[i + 1]]} {rog[b.tr[i + 2]]}\n" for i in range(0, len(b.tr), 3)]
        p, u, n = p + len(b.poz) // 3, u + len(b.uv) // 2, n + len(b.norm) // 3
    return "".join(o)


def _sprawdz_obj(v: list[Bryla], o: str) -> None:
    linie = o.split("\n")
    punkty = array("f", (float(x) for w in linie if w.startswith("v ") for x in w[2:].split(" ")))
    scian = sum(w.startswith("f ") for w in linie)
    wzor = array("f")
    for b in v:
        if b.tr:
            wzor.extend(b.poz)
    if not scian or scian != sum(len(b.tr) for b in v) // 3 or punkty != wzor:
        raise Blad(dw("kontrola: OBJ ma inne punkty albo trójkąty niż model",
                      "check: the OBJ has different points or triangles than the model"))


def zamien(d: bytes, na: str, draco: Draco) -> bytes:
    v = czytaj_glb(d, draco)
    if na == "stl":
        o = stl(v)
        _sprawdz_stl(v, o)
        return o
    tekst = obj(v)
    _sprawdz_obj(v, tekst)
    return tekst.encode("utf-8", "replace")
