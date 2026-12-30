"""Dowód skutku działania na stronie (sterownik_cdp.py, docs/KOMPUTER.md §5): czy pole ma po wpisie to, co miało być
wpisane, i gdzie leżą elementy, których sam napis nie wskazuje (bez nazwy albo kilka takich samych).

Czyste funkcje bez przeglądarki: treść i stan elementu odczytuje sterownik (JS_POLE w odizolowanym świecie strony).
"""
from __future__ import annotations

import re

MAKS_SASIAD = 80                  # najdłuższy napis sąsiada w opisie położenia
CYFRY = frozenset("0123456789")
MINUSY = ("-", "−")

# Treść i stan elementu; etykieta oddaje stan swojego pola, część pola daty całe pole, element usunięty ze strony nic.
# `haslo`: treść porównujemy znak po znaku; `tajne`: porównujemy, ale nie pokazujemy.
JS_POLE = """function(){
  const g = this.getRootNode && this.getRootNode().host;
  const e = g && g.tagName === 'INPUT' ? g : this.tagName === 'LABEL' && this.control ? this.control : this;
  if (!e.isConnected || !e.getAttribute) return null;
  const t = (e.tagName || '').toLowerCase(), typ = String(e.type || '').toLowerCase();
  const w = {wartosc: null, co: null, stan: null, haslo: typ === 'password',
    wieleWierszy: t === 'textarea' || e.isContentEditable,
    telefon: t === 'input' && (typ === 'tel' || /(^|\\s)tel(?:-national)?(\\s|$)/i.test(e.autocomplete)),
    tajne: typ === 'password' || /(^|\\s)(cc-|one-time-code|current-password|new-password)/.test(
      String(e.getAttribute('autocomplete') || ''))};
  if (t === 'input' && (typ === 'checkbox' || typ === 'radio')) {
    w.co = typ === 'radio' ? 'radio' : 'checked'; w.stan = e.checked;
    return w;
  }
  for (const n of ['checked', 'pressed', 'selected', 'expanded']) {
    const v = e.getAttribute('aria-' + n);
    if (v === 'true' || v === 'false') { w.co = n; w.stan = v === 'true'; break; }
  }
  if (t === 'select') w.wartosc = e.selectedIndex < 0 ? '' : e.options[e.selectedIndex].text;
  else if (t === 'textarea' || (t === 'input' && !['button', 'submit', 'reset', 'image'].includes(typ))) w.wartosc = String(e.value);
  else if (e.isContentEditable) w.wartosc = String(e.innerText);
  return w;
}"""

# Wynik porównania wpisu z treścią pola
TA, INNY_ZAPIS, Z_RESZTA, INNA = "ta", "inny_zapis", "z_reszta", "inna"

_NAZWY_STANU = {("pressed", True): "wciśnięte", ("pressed", False): "niewciśnięte",
                ("selected", True): "wybrane", ("selected", False): "niewybrane",
                ("expanded", True): "rozwinięte", ("expanded", False): "zwinięte"}


def _bez_spacji(tekst: str) -> str:
    return " ".join(str(tekst or "").split())


def _tysiace(tekst: str, znak: str) -> bool:
    grupy = tekst.split(znak)
    return 1 <= len(grupy[0]) <= 3 and not grupy[0].startswith("0") and all(len(g) == 3 for g in grupy[1:])


def _liczba(zapis: str) -> tuple[str, str | None] | None:
    """(część całkowita, część dziesiętna albo None, gdy zapis jej nie ma): „1 250,00”, „1,250.00” i „1250” to ta sama
    część całkowita. None: data, godzina albo numer z kropkami, czyli nie liczba."""
    zapis = zapis.strip()
    if zapis[:1] in (".", ",") and zapis[1:2] not in CYFRY:      # „.50” to pół, a w „cena, 5” przecinek jest zdania
        zapis = zapis[1:]
    zapis = re.sub(r"[\s'’]", "", zapis).rstrip(".,")

    def bez_zer(t: str) -> str:
        return "".join(c for c in t if c in CYFRY).lstrip("0")
    i = max(zapis.rfind("."), zapis.rfind(","))
    if i < 0:
        return bez_zer(zapis), None
    znak, inny = (".", ",") if zapis[i] == "." else (",", ".")
    if inny not in zapis and _tysiace(zapis, znak):
        return bez_zer(zapis), None
    calosc, ulamek = zapis[:i], zapis[i + 1:]
    data = len(calosc) > 1 and calosc.startswith("0")
    if znak in calosc or data or (inny in calosc and not _tysiace(calosc, inny)):
        return None
    return bez_zer(calosc), ulamek.rstrip("0")


def _ujemna(przed: str, dziesietna: bool) -> bool:
    """Czy liczba, przed którą stoi `przed`, jest ujemna: „-50”, „-$50”, „PLN -50”, „Kwota: -50”, „CHF-50.00”. Myślnik
    w „10:00-12:00”, „AB-123” i „Rata - 50 zł” to nie minus."""
    i = max(przed.rfind(m) for m in MINUSY)
    if i < 0:
        return False
    przed, waluta = przed[:i], przed[i + 1:]
    if any(c in CYFRY for c in waluta) or sum(c.isalpha() for c in waluta) > 3:
        return False
    if not przed:
        return True
    if przed[-1].isalpha():
        return dziesietna and not waluta
    return not przed[-1].isnumeric() and not waluta[:1].isspace()


_KAWALEK_LICZBY = re.compile(r"[0-9\s.,'’]*[^0-9\s.,'’]|[0-9\s.,'’]+$")


def _kwoty(tekst: str) -> list[tuple[bool, tuple[str, str | None] | None]]:
    """Kolejne liczby tekstu: (czy ujemna, _liczba)."""
    wynik = []
    for m in _KAWALEK_LICZBY.finditer(tekst):
        cyfra = re.search(r"[0-9]", m[0])
        if cyfra is None:
            continue
        liczba = _liczba(re.sub(r"[^0-9\s.,'’]$", "", m[0]))
        wynik.append((_ujemna(tekst[:m.start() + cyfra.start()], bool(liczba and liczba[1] is not None)), liczba))
    return wynik


def _te_same_kwoty(a: str, b: str) -> tuple[bool | None, bool]:
    """(czy liczby z częścią dziesiętną są w obu tekstach te same, czy wszystkie liczby są te same). „1250” i „1 250,00 zł”
    to ta sama kwota, a „1250.00” i „125000” nie, choć mają te same cyfry. Inny znak którejkolwiek liczby to inna kwota.
    None: nie ma czego porównać."""
    ka, kb = _kwoty(a), _kwoty(b)
    if not ka or len(ka) != len(kb):
        return None, False
    if any(x[0] != y[0] for x, y in zip(ka, kb)):
        return False, False
    pary = [(x, y) for (_, x), (_, y) in zip(ka, kb)]
    rowne = [bool(x and y) and (x[0], x[1] or "") == (y[0], y[1] or "") for x, y in pary]
    dziesietne = [r for r, (x, y) in zip(rowne, pary) if x and y and (x[1] is not None or y[1] is not None)]
    return all(dziesietne) if dziesietne else None, all(rowne)


def _stoi_osobno(wpis: str, pole: str) -> bool:
    """`wpis` stoi w `pole` osobno, a nie jako część dłuższej liczby („60” w „160”, „250.00” w „1,250.00”) ani po
    minusie."""
    liczba = _liczba(wpis)
    dziesietna = bool(liczba and liczba[1] is not None)
    for m in re.finditer(re.escape(wpis), pole):
        przed, po = pole[:m.start()], pole[m.end():]
        ciag_przed = przed[-1:] in CYFRY or przed[-1:] in (".", ",", " ", "'", "’") and przed[-2:-1] in CYFRY
        ciag_po = po[:1] in CYFRY or po[:1] in (".", ",", " ", "'", "’") and po[1:2] in CYFRY
        if not (wpis[0] in CYFRY and (ciag_przed or _ujemna(przed, dziesietna)) or wpis[-1] in CYFRY and ciag_po):
            return True
    return False


def zgodnosc(chciane: str, jest: str, *, telefon: bool = False) -> str:
    """Porównanie wpisu z treścią pola: TA, INNY_ZAPIS (strona zmieniła zapis: spacje, wielkość liter, myślniki, numer
    kierunkowy, data od roku), Z_RESZTA (wpis stoi obok wcześniejszej treści) albo INNA. Inna kwota to zawsze INNA."""
    a, b = _bez_spacji(chciane), _bez_spacji(jest)
    if a == b:
        return TA
    # Kropki w adresie i wiodące zera identyfikatora mogą wskazywać zupełnie innego odbiorcę.
    if "@" in a or "@" in b:
        return INNY_ZAPIS if a.lower() == b.lower() else INNA
    la, lb = ("".join(c for c in t if c.isalnum()).lower() for t in (a, b))
    if not telefon and la != lb and (re.fullmatch(r"0[0-9]+", a) or re.fullmatch(r"0[0-9]+", b)):
        return INNA
    kwoty, te_same_liczby = _te_same_kwoty(a, b)
    # strona dopisuje grosze i walutę albo jednostkę: „1250” to „1 250,00 zł”
    if la and la == lb and kwoty is not False or te_same_liczby and not any(c.isalpha() for c in a) \
            and sum(c.isalpha() for c in b) <= 3:
        return INNY_ZAPIS
    if la and lb and set(la) <= CYFRY and set(lb) <= CYFRY and kwoty is not False:
        # Same cyfry nie odróżniają numeru telefonu od kwoty. Kierunkowy dopuszcza wyłącznie pole telefonu.
        if len(la) >= 7 and len(la) < len(lb) <= len(la) + 4 and lb.endswith(la):
            if telefon and (len(la) >= 9 or b.startswith(("+", "(")) or lb.startswith("00")):
                return INNY_ZAPIS
            return INNA
        da, db = re.findall(r"[0-9]+", a)[::-1], re.findall(r"[0-9]+", b)
        if len(da) == 3 and da == db and 4 in (len(da[0]), len(da[2])):
            return INNY_ZAPIS
    if a and kwoty is not False and _stoi_osobno(a, b):
        return Z_RESZTA
    return INNA


def nazwa_stanu(co: str, wlaczony: bool) -> str:
    return _NAZWY_STANU.get((co, wlaczony), "zaznaczone" if wlaczony else "niezaznaczone")


def dowod_strony(efekt) -> dict:
    """Dowód działania bez własnego odczytu elementu: porównanie strony sprzed działania i po nim (`effect` paragonu)."""
    if efekt == "confirmed":
        return {"confirmed": True, "text": "strona się zmieniła"}
    if efekt == "suspected_noop":
        return {"confirmed": False, "text": "nic się nie zmieniło"}
    return {"confirmed": None, "text": "skutku nie da się sprawdzić"}


def z_werdyktem(komunikat: str, dowod: dict) -> str:
    """Komunikat kroku z oceną: co jest potwierdzone, a co nie i dlaczego."""
    if dowod.get("confirmed") is True:
        return f"{komunikat} → potwierdzone"
    ocena = "NIEPOTWIERDZONE" if dowod.get("confirmed") is False else "bez dowodu"
    powod = str(dowod.get("text") or "")
    return f"{komunikat} → {ocena}" if powod in komunikat else f"{komunikat} → {ocena}: {powod}"


def zly_wpis(raport: dict) -> bool:
    """Pole odczytane po wpisie ma inną treść niż wpisana (dowód wpisu ma pole `exact`): paczka staje przy każdym
    `stop_on`, bo następny krok („Zapłać”, „Wyślij”) działałby na wartości, której nikt nie chciał."""
    dowod = raport.get("proof") or {}
    return bool(raport.get("ok")) and "exact" in dowod and dowod.get("confirmed") is False


# ---------------------------------------------------------------------- położenie elementów bez wyróżniającego napisu

ROLE_Z_OPISEM = frozenset({"push button", "toggle button", "link", "check box", "radio button", "entry", "spin button",
                           "combo box", "menu item"})


def _wiersz(surowe: list[dict], i: int) -> str:
    """Wiersz tabeli albo pozycja listy, w której leży element: jej tekst bez napisu samego elementu."""
    wlasny, rodzic = surowe[i]["el"]["label"], surowe[i]["rodzic"]
    for _ in range(6):
        if rodzic is None:
            return ""
        r = surowe[rodzic]["el"]
        if r["role"] in ("table row", "list item"):
            tekst = r["label"] if r["label"] and r["label"] != wlasny else ""
            if not tekst:
                czesci: list[str] = []
                for s in surowe[rodzic + 1:]:
                    if s["el"]["depth"] <= r["depth"]:
                        break
                    t = s["el"]["label"]
                    if t and t != wlasny and t not in czesci:
                        czesci.append(t)
                tekst = " ".join(czesci)
            return f"w wierszu „{tekst[:MAKS_SASIAD]}”" if tekst else ""
        rodzic = surowe[rodzic]["rodzic"]
    return ""


def _sasiad(element: dict, napisy: list[tuple]) -> str:
    """Najbliższy napis na stronie i strona, po której od niego leży element. `napisy`: (x, y, w, h, tekst)."""
    if not element["prost"]:
        return ""
    x, y, w, h = element["prost"]
    wlasny, naj, opis = element["el"]["label"], None, ""
    for sx, sy, sw, sh, t in napisy:
        if t == wlasny or sx <= x and sy <= y and sx + sw >= x + w and sy + sh >= y + h:
            continue
        if min(y + h, sy + sh) - max(y, sy) >= min(h, sh) * 0.5:
            odleglosc, gdzie = (max(x - sx - sw, 0), "na prawo od") if sx + sw <= x + w / 2 else (
                max(sx - x - w, 0), "na lewo od")
        else:
            bok = max(sx - x - w, x - sx - sw, 0)
            odleglosc, gdzie = (max(y - sy - sh, 0) * 2 + bok, "pod") if sy + sh <= y + h / 2 else (
                max(sy - y - h, 0) * 2 + bok, "nad")
        if naj is None or odleglosc < naj:
            naj, opis = odleglosc, f"{gdzie} „{t[:MAKS_SASIAD]}”"
    return opis


def _miejsce(prost: tuple | None, sz: float, wy: float) -> str:
    if not prost:
        return ""
    x, y = prost[0] + prost[2] / 2, prost[1] + prost[3] / 2
    if not (0 <= x <= sz and 0 <= y <= wy):
        return "poza widokiem"
    pion = "u góry" if y < wy / 3 else "u dołu" if y > wy * 2 / 3 else "w połowie wysokości"
    return f"{pion} {'po lewej' if x < sz / 3 else 'po prawej' if x > sz * 2 / 3 else 'na środku'}"


def opisz_polozenie(surowe: list[dict], sz: float, wy: float, przykryte: set[int] = frozenset()) -> None:
    """Dokłada `near` elementom, na które można kliknąć, a których napis nie wskazuje: bez nazwy (także miejsce w oknie)
    i takim samym po kilka na stronie. Najpierw wiersz tabeli lub listy, potem nagłówek karty (gdy każdy z takich samych
    ma inny), na końcu najbliższy napis. `przykryte`: pozycje elementów, których agent nie widzi."""
    grupy: dict[tuple, list[tuple[int, str]]] = {}
    naglowek = ""
    for i, s in enumerate(surowe):
        rola, napis = s["el"]["role"], s["el"]["label"]
        if rola == "heading":
            naglowek = napis
        elif rola in ROLE_Z_OPISEM:
            grupy.setdefault((rola, napis), []).append((i, naglowek))
    napisy: list[tuple] | None = None
    for (_, napis), grupa in grupy.items():
        if napis and len(grupa) == 1:
            continue
        rozne = {n for _, n in grupa if n}
        for i, n in grupa:
            opis = _wiersz(surowe, i) or (f"w części „{n[:MAKS_SASIAD]}”" if napis and len(rozne) == len(grupa) else "")
            if not opis:
                if napisy is None:
                    napisy = [(*s["prost"], s["el"]["label"]) for j, s in enumerate(surowe)
                              if s["el"]["label"] and j not in przykryte and s["prost"]
                              and s["prost"][2] >= 1 and s["prost"][3] >= 1]
                opis = _sasiad(surowe[i], napisy)
            czesci = [opis] if napis else [opis, _miejsce(surowe[i]["prost"], sz, wy)]
            tekst = ", ".join(c for c in czesci if c)
            if tekst:
                surowe[i]["el"]["near"] = tekst


def opis_elementu(el: dict) -> str:
    """Element w wierszu wyniku: rola i napis, a bez napisu położenie, nigdy zgadnięta nazwa."""
    napis, obok = str(el.get("label") or ""), str(el.get("near") or "")
    return f"{el.get('role')}{f' „{napis[:60]}”' if napis else ' bez nazwy'}{f' ({obok})' if obok else ''}"
