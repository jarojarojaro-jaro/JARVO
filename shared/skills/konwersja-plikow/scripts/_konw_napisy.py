"""Napisy SRT, WebVTT i ASS w obie strony. Format wejścia rozpoznaje treść, nie końcówka, a wynik jest czytany od nowa
i porównywany ze źródłem (liczba napisów, czasy, tekst)."""
from __future__ import annotations

import re
from dataclasses import dataclass

from _konw_blad import Blad
from _skrypt import dw

FORMATY = ("srt", "vtt", "ass")


@dataclass
class Kwestia:
    od: int             # ms
    do: int
    tekst: str          # ze znacznikami <b>, <i>, <u>; reszta to zwykłe znaki
    gora: bool = False


def na_tekst(d: bytes) -> str:
    """UTF-8, UTF-16 ze znacznikiem albo polskie strony kodowe (Windows-1250, ISO 8859-2)."""
    if d.startswith((b"\xff\xfe", b"\xfe\xff")):
        return d.decode("utf-16", "replace")
    if b"\0" in d:
        raise Blad(dw("to nie jest plik tekstowy z napisami", "this is not a text file with subtitles"))
    try:
        return d.decode("utf-8-sig")
    except UnicodeDecodeError:
        pass
    # ą, ś, ź mają w obu stronach kodowych inne numery: liczymy, których jest więcej
    iso, windows = (sum(map(d.count, znaki)) for znaki in (
        (b"\xb1", b"\xb6", b"\xbc", b"\xa1", b"\xa6", b"\xac"), (b"\xb9", b"\x9c", b"\x9f", b"\xa5", b"\x8c", b"\x8f")))
    return d.decode("iso8859-2" if iso > windows else "cp1250", "replace")


# ---------------------------------------------------------------- odczyt

_CZAS = re.compile(r"(?:(\d{1,6}):)?(\d{1,2}):(\d{1,2})(?:[.,](\d+))?", re.A)


def _czas(s: str) -> int | None:
    """„01:02:03,456”, „02:03.456” albo ASS „1:02:03.45” → milisekundy."""
    m = _CZAS.fullmatch(s.strip())
    if not m or int(m[2]) > 59 or int(m[3]) > 59:
        return None
    return ((int(m[1] or 0) * 60 + int(m[2])) * 60 + int(m[3])) * 1000 + int(((m[4] or "") + "000")[:3])


def _wiersz_czasu(linia: str) -> tuple[int, int, str] | None:
    """„początek --> koniec ustawienia”."""
    lewa, strzalka, prawa = linia.partition("-->")
    koniec, _, ustawienia = prawa.strip().replace("\t", " ").partition(" ")
    od, do = _czas(lewa), _czas(koniec)
    return None if not strzalka or od is None or do is None else (od, do, ustawienia)


_ENCJE = {"&amp;": "&", "&lt;": "<", "&gt;": ">", "&nbsp;": "\u00a0", "&lrm;": "\u200e", "&rlm;": "\u200f"}
_ENCJA = re.compile("|".join(_ENCJE))
_ZNACZNIK = re.compile(r"<(/?)([^>]*)>")
_OBCE = {"font", "c", "v", "ruby", "rt", "lang", "s"}


def _oczysc(t: str, vtt: bool) -> str:
    """Zostawia <b>, <i>, <u> (niedomknięte domyka, nadmiarowe pomija); inne znaczniki (font, c, v, czas w środku)
    wypadają, zwykłe „<” zostaje znakiem."""
    out, p, otwarte = [], 0, []

    def zwykly(kawalek: str) -> str:
        return _ENCJA.sub(lambda e: _ENCJE[e[0]], kawalek) if vtt else re.sub(r"\{\\[^}]*\}", "", kawalek)
    while m := _ZNACZNIK.search(t, p):
        nazwa = re.split(r"[ .\t]", m[2], maxsplit=1)[0].lower()
        if nazwa in ("b", "i", "u"):
            out.append(zwykly(t[p:m.start()]))
            if bool(m[1]) == (nazwa in otwarte):
                (otwarte.remove if m[1] else otwarte.append)(nazwa)
                out.append(f"<{m[1]}{nazwa}>")
        elif nazwa in _OBCE or vtt and (not nazwa or _czas(m[2]) is not None):
            out.append(zwykly(t[p:m.start()]))
        else:
            out.append(zwykly(t[p:m.start() + 1]))
            p = m.start() + 1
            continue
        p = m.end()
    out.append(zwykly(t[p:]))
    return "".join(out) + _domknij(otwarte)


def _domknij(otwarte: list[str]) -> str:
    return "".join(f"</{z}>" for z in reversed(otwarte))


def _skrot(s: str) -> str:
    s = s.strip()
    return s if len(s) <= 40 else s[:40] + "…"


def _numer(linia: str) -> bool:
    return linia.strip().isascii() and linia.strip().isdigit()


def _koniec_bloku(linie: list[str], i: int) -> bool:
    while i < len(linie) and not linie[i].strip():
        i += 1
    return i >= len(linie) or "-->" in linie[i] or i + 1 < len(linie) and _numer(linie[i]) and "-->" in linie[i + 1]


def _bloki(linie: list[str], vtt: bool) -> list[Kwestia]:
    """SRT i VTT mają ten sam szkielet: wiersz czasu, potem tekst do pustego wiersza."""
    wynik: list[Kwestia] = []
    i = 0
    if vtt:
        while i < len(linie) and linie[i].strip():
            i += 1
    while i < len(linie):
        if not linie[i].strip():
            i += 1
            continue
        if vtt and linie[i].startswith(("NOTE", "STYLE", "REGION")) and "-->" not in linie[i]:
            while i < len(linie) and linie[i].strip():
                i += 1
            continue
        if "-->" not in linie[i]:           # numer albo nazwa kwestii przed wierszem czasu
            if i + 1 >= len(linie) or "-->" not in linie[i + 1] or not (vtt or _numer(linie[i])):
                raise Blad(dw(f"wiersz {i + 1}: spodziewałem się czasu „00:00:01,000 --> 00:00:02,000”, jest „{_skrot(linie[i])}”",
                              f"line {i + 1}: expected a time like “00:00:01,000 --> 00:00:02,000”, found “{_skrot(linie[i])}”"))
            i += 1
        czas = _wiersz_czasu(linie[i])
        if czas is None:
            raise Blad(dw(f"wiersz {i + 1}: nieczytelny czas „{_skrot(linie[i])}”",
                          f"line {i + 1}: unreadable time “{_skrot(linie[i])}”"))
        od, do, ustawienia = czas
        if do < od:
            raise Blad(dw(f"wiersz {i + 1}: koniec napisu jest przed początkiem",
                          f"line {i + 1}: the subtitle ends before it starts"))
        i += 1
        tekst = []
        # pusty wiersz w środku kwestii SRT: koniec dopiero, gdy dalej jest numer i czas albo koniec pliku
        while i < len(linie) and (linie[i].strip() or not vtt and not _koniec_bloku(linie, i)):
            if _wiersz_czasu(linie[i]):
                raise Blad(dw(f"wiersz {i + 1}: czas w środku napisu (brakuje pustego wiersza)",
                              f"line {i + 1}: a time inside a subtitle (missing blank line)"))
            tekst.append(linie[i])
            i += 1
        t = "\n".join(tekst)
        gora = bool(re.search(r"\bline:(0|5%|10%)(?!\d)", ustawienia) if vtt else re.search(r"\{\\an[789]\}", t))
        wynik.append(Kwestia(od, do, _oczysc(t, vtt), gora))
    return wynik


_ASS = re.compile(r"\\(?P<nawias>[{}])|\\(?P<ukosnik>\u2060)|\\(?P<wiersz>[Nn])|\\(?P<spacja>h)|\{(?P<styl>[^}]*)\}")


def _z_ass(t: str) -> tuple[str, bool]:
    """Tylko niecytowany blok stylu może zmienić położenie napisu albo oznaczać rysunek."""
    otwarte: list[str] = []
    rysunek = gora = False

    def zamien(m: re.Match) -> str:
        nonlocal rysunek, gora
        if m["nawias"]:
            return m["nawias"]
        if m["ukosnik"]:
            return "\\"
        if m["wiersz"]:
            return "\n"
        if m["spacja"]:
            return "\u00a0"
        rysunek |= bool(re.search(r"\\p[1-9]", m["styl"]))
        gora |= bool(re.search(r"\\an[789]", m["styl"]))
        out = ""
        for znak, stan in re.findall(r"\\([biu])([01])(?=\\|$)", m["styl"]):
            if stan == "1" and znak not in otwarte:
                otwarte.append(znak)
                out += f"<{znak}>"
            elif stan == "0" and znak in otwarte:
                otwarte.remove(znak)
                out += f"</{znak}>"
        return out
    t = _ASS.sub(zamien, t)
    return ("" if rysunek else t + _domknij(otwarte)), gora


def _czytaj_ass(linie: list[str]) -> list[Kwestia]:
    wynik: list[Kwestia] = []
    zdarzenia, kolumny = False, []
    for nr, linia in enumerate(linie, 1):
        t = linia.strip()
        if t.startswith("["):
            zdarzenia = t.lower() == "[events]"
        elif zdarzenia and t.startswith("Format:"):
            kolumny = [x.strip().lower() for x in t[7:].split(",")]
        elif zdarzenia and t.startswith("Dialogue:"):
            pola = t[9:].lstrip().split(",", max(len(kolumny) - 1, 0))
            if len(pola) < len(kolumny):
                raise Blad(dw(f"wiersz {nr}: za mało pól w Dialogue", f"line {nr}: too few fields in Dialogue"))
            d = dict(zip(kolumny, pola))
            od, do, tekst = _czas(d.get("start", "")), _czas(d.get("end", "")), d.get("text", "")
            if od is None or do is None or do < od:
                raise Blad(dw(f"wiersz {nr}: nieczytelny czas w Dialogue", f"line {nr}: unreadable time in Dialogue"))
            podpis, gora = _z_ass(tekst)
            if podpis:
                wynik.append(Kwestia(od, do, podpis, gora))
    return wynik


def rozpoznaj(t: str) -> str | None:
    if t.startswith("WEBVTT"):
        return "vtt"
    if "[Script Info]" in t or "[Events]" in t:
        return "ass"
    return "srt" if "-->" in t else None


def czytaj(t: str, fmt: str) -> list[Kwestia]:
    linie = [x.removesuffix("\r") for x in t.split("\n")]
    v = _czytaj_ass(linie) if fmt == "ass" else _bloki(linie, fmt == "vtt")
    v = sorted((k for k in v if re.sub(r"</?[biu]>", "", k.tekst).strip()), key=lambda k: (k.od, k.do))
    if not v:
        raise Blad(dw("w pliku nie ma żadnego napisu", "the file has no subtitles"))
    return v


# ---------------------------------------------------------------- zapis

def _zapisz_czas(ms: int, fmt: str) -> str:
    g, m, s, u = ms // 3_600_000, ms // 60_000 % 60, ms // 1000 % 60, ms % 1000
    if fmt == "ass":
        return f"{g}:{m:02d}:{s:02d}.{u // 10:02d}"
    return f"{g:02d}:{m:02d}:{s:02d}{',' if fmt == 'srt' else '.'}{u:03d}"


def _do_vtt(t: str) -> str:
    """„&”, „<” i „>” w tekście VTT to encje; <b>, <i>, <u> zostają znacznikami."""
    czesci = re.split(r"(</?[biu]>)", t)
    for i in range(0, len(czesci), 2):
        czesci[i] = czesci[i].replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")
    return "".join(czesci)


def _do_ass(t: str) -> str:
    """Nawiasy klamrowe to w ASS style, a „\\n”, „\\N” i „\\h” to znaki sterujące: w zwykłym tekście dostają ukośnik
    albo niewidoczny łącznik U+2060."""
    t = t.replace("{", "\\{").replace("}", "\\}")
    t = re.sub(r"\\(?=[nNh\u2060]|</?[biu]>)", "\\\\\u2060", t).replace("\n", "\\N")
    return re.sub(r"<(/?)([biu])>", lambda m: "{\\" + m[2] + ("0" if m[1] else "1") + "}", t)


def _bez_pustych(t: str) -> str:
    """Pusty wiersz kończy kwestię, więc ze środka tekstu wypada."""
    return "\n".join(x.rstrip() for x in t.split("\n") if x.strip())


GLOWA_ASS = """[Script Info]
ScriptType: v4.00+
PlayResX: 1920
PlayResY: 1080
WrapStyle: 0
ScaledBorderAndShadow: yes

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, \
StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,64,&H00FFFFFF,&H000000FF,&H00000000,&H80000000,0,0,0,0,100,100,0,0,1,3,1,2,60,60,50,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
"""


def zapisz(v: list[Kwestia], fmt: str) -> str:
    out = [{"vtt": "WEBVTT\n\n", "ass": GLOWA_ASS}.get(fmt, "")]
    for nr, k in enumerate(v, 1):
        t, od, do = _bez_pustych(k.tekst), _zapisz_czas(k.od, fmt), _zapisz_czas(k.do, fmt)
        gora = "{\\an8}" if k.gora else ""
        if fmt == "ass":
            out.append(f"Dialogue: 0,{od},{do},Default,,0,0,0,,{gora}{_do_ass(t)}\n")
        elif fmt == "srt":
            out.append(f"{nr}\n{od} --> {do}\n{gora}{t}\n\n")
        else:
            out.append(f"{od} --> {do}{' line:0' if k.gora else ''}\n{_do_vtt(t)}\n\n")
    return "".join(out)


def _sprawdz(v: list[Kwestia], wynik: str, fmt: str) -> None:
    krok = 10 if fmt == "ass" else 1                    # ASS ma setne sekundy, więc kolejność liczymy po zaokrągleniu

    def klucz(k: Kwestia) -> tuple[int, int]:
        return k.od // krok, k.do // krok
    po = czytaj(wynik, fmt)
    if len(po) != len(v):
        raise Blad(dw(f"kontrola: w wyniku jest {len(po)} napisów zamiast {len(v)}",
                      f"check: the result has {len(po)} subtitles instead of {len(v)}"))
    for nr, (a, b) in enumerate(zip(sorted(v, key=klucz), po), 1):
        if klucz(a) != klucz(b):
            raise Blad(dw(f"kontrola: napis {nr} ma inny czas", f"check: subtitle {nr} has a different time"))
        if _bez_pustych(a.tekst) != _bez_pustych(b.tekst):
            raise Blad(dw(f"kontrola: napis {nr} ma inny tekst", f"check: subtitle {nr} has a different text"))


def zamien(d: bytes, na: str) -> bytes:
    t = na_tekst(d)
    ze = rozpoznaj(t)
    if ze is None:
        raise Blad(dw("to nie są napisy SRT, VTT ani ASS", "these are not SRT, VTT or ASS subtitles"))
    v = czytaj(t, ze)
    wynik = zapisz(v, na)
    _sprawdz(v, wynik, na)
    return wynik.encode("utf-8")
