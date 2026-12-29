"""Zgoda właściciela dla działań floty (docs/KOMPUTER.md §6), sama biblioteka standardowa.

Dwie drogi, obie czyta tylko zaufany kod (wejście Komputera z numerem karty od bramki, wtyczka zgód), nigdy strona ani
argumenty modelu:

1. Linia w treści karty, którą wpisuje Jarvo (kategorie poza płatnością):
       ZGODA WŁAŚCICIELA: <kategorie po przecinku> — „<cytat polecenia>” (RRRR-MM-DD)
   Kategorie (bez względu na wielkość liter, także z polskimi znakami): wysylka, publikacja, usuniecie_konta, konto;
   `wszystko` = te cztery. Linia z nieznaną kategorią, bez cytatu albo ze złą datą nie daje żadnej zgody; kilka
   poprawnych linii się sumuje. Baza kanbana tylko do odczytu.
2. Płatność (`platnosc`): tylko kliknięcie właściciela w panelu, zapisane w `<dane>/jarvo/state/zgody-platnosci.json`
   (trasa panelu, razem z wiadomością do agenta): kwota, jeden odbiorca (domena sklepu), jedna płatność, ważna
   WAZNOSC_PLATNOSCI_S, a po pierwszym kliknięciu płatności jeszcze DOKONCZENIE_PLATNOSCI_S.
   Domena wspólnej kasy nie identyfikuje sklepu. Linia w zadaniu nie daje zgody na płatność.
"""
from __future__ import annotations

import hashlib
import json
import os
import re
import secrets
import sqlite3
import sys
import tempfile
import time
import unicodedata
from datetime import date
from pathlib import Path
from urllib.parse import urlsplit

KATEGORIE = ("platnosc", "wysylka", "publikacja", "usuniecie_konta", "konto")
Z_LINII = tuple(k for k in KATEGORIE if k != "platnosc")          # kategorie, które daje linia w karcie
WAZNOSC_PLATNOSCI_S = 30 * 60
DOKONCZENIE_PLATNOSCI_S = 5 * 60     # po pierwszym kliknięciu płatności: czas na dokończenie tej samej (np. 3-D Secure)
PLIK_PLATNOSCI = Path("jarvo") / "state" / "zgody-platnosci.json"
ODBIORCA = re.compile(r"^(?=.{4,253}$)[a-z0-9](?:[a-z0-9-]*[a-z0-9])?(?:\.[a-z0-9](?:[a-z0-9-]*[a-z0-9])?)+$")
# prośba o zgodę na płatność w wiadomości agenta: [[zgoda-platnosc: <kwota z walutą> | <domena sklepu>]]
PROSBA_PLATNOSCI = re.compile(r"\[\[zgoda-platnosc:\s*(?P<kwota>[^|\]\n]{1,120}?)\s*\|\s*(?P<odbiorca>[^|\]\s]{4,253})\s*\]\]")
# U tych pośredników ten sam host obsługuje zamówienia różnych sklepów.
POSREDNICY = ("checkout.stripe.com", "buy.stripe.com", "paypal.com", "pay.google.com", "secure.payu.com", "payu.com",
              "przelewy24.pl", "tpay.com", "paddle.com", "paddle.net", "lemonsqueezy.com", "gumroad.com", "paynow.pl",
              "dotpay.pl", "bluemedia.pl", "autopay.pl", "revolut.com", "klarna.com", "adyen.com", "checkout.com")
ZGODA = re.compile(r"^[ \t>*-]*ZGODA W[ŁL]A[ŚS]CICIELA:[ \t]*(?P<kategorie>[^—–„“\"\n]+?)[ \t]*[—–][ \t]*"
                   r"[„“\"](?P<cytat>[^”“\"\n]+)[”“\"][ \t]*\((?P<data>\d{4}-\d{2}-\d{2})\)[ \t]*$", re.I | re.M)
KARTA = re.compile(r"^[A-Za-z0-9_-]{1,64}$")                       # numer karty Hermesa
TABLICA = re.compile(r"^[a-z0-9][a-z0-9_-]{0,63}$")                # nazwa tablicy Hermesa (kanban_db: slug)
_BEZ_ZNAKOW = str.maketrans("ąćęłńóśźż", "acelnoszz")


def _kategorie(slowo: str) -> tuple[str, ...] | None:
    s = re.sub(r"[\s-]+", "_", unicodedata.normalize("NFKC", slowo).strip().lower().translate(_BEZ_ZNAKOW))
    if s == "wszystko":
        return Z_LINII
    return (s,) if s in KATEGORIE else None


def zgoda_z_tresci(body: str | None) -> frozenset[str]:
    """Kategorie zgody właściciela z treści karty (pusty zbiór bez poprawnej linii ZGODA WŁAŚCICIELA). Płatności
    linia nie daje (`platnosc` w linii jest pomijane, reszta tej linii działa): zgoda na nią to kliknięcie w panelu."""
    if not isinstance(body, str) or not body:
        return frozenset()
    wynik: set[str] = set()
    for m in ZGODA.finditer(body.replace("\r\n", "\n").replace("\r", "\n")):
        try:
            date.fromisoformat(m["data"])
        except ValueError:
            continue
        slowa = [_kategorie(s) for s in m["kategorie"].split(",")]
        if m["cytat"].strip() and slowa and all(slowa):
            wynik.update(k for s in slowa for k in s if k in Z_LINII)
    return frozenset(wynik)


def prosba_platnosci(tekst: str | None) -> dict | None:
    """{kwota, odbiorca} z prośby `[[zgoda-platnosc: …]]` w wiadomości agenta; None bez poprawnej prośby (kwota
    z cyfrą, odbiorca musi być domeną, np. `higgsfield.ai`)."""
    # Decyzja jest przypisana do wiadomości, nie do numeru znacznika w tekście.
    m = PROSBA_PLATNOSCI.search(tekst or "")
    if not m or tekst.count("[[zgoda-platnosc:") != 1:
        return None
    odbiorca = m["odbiorca"].strip().lower().removeprefix("www.")
    kwota = " ".join(m["kwota"].split())
    if not ODBIORCA.match(odbiorca) or not re.search(r"\d", kwota):
        return None
    return {"kwota": kwota, "odbiorca": odbiorca}


_LICZBA = r"[0-9]{1,12}(?:[.,][0-9]{1,2})?"
_WALUTA = r"zł|PLN|USD|EUR|GBP|€|£|\$"
_CENA = re.compile(rf"(?<![\w.,])({_LICZBA})\s*({_WALUTA})(?!\w)"
                   rf"|(?<!\w)({_WALUTA})\s*({_LICZBA})(?![\w.,])", re.I)


_INNA_CENA = re.compile(rf"\d|[€£$]|(?<!\w)(?:{_WALUTA})(?!\w)", re.I)
_SKROTY_WALUT = {"ZŁ": "PLN", "€": "EUR", "£": "GBP", "$": "USD"}


def _cena(m: re.Match) -> tuple[str, int]:
    waluta = (m[2] or m[3]).upper()
    liczba, _, grosze = (m[1] or m[4]).replace(",", ".").partition(".")
    return _SKROTY_WALUT.get(waluta, waluta), int(liczba) * 100 + int(grosze.ljust(2, "0"))


_OKRESY = {
    "miesiac": re.compile(r"\b(?:monthly|per month|every month|miesięcznie|co miesiąc)\b|/\s*(?:mo|month|mies|miesiąc)\b"),
    "rok": re.compile(r"\b(?:yearly|annually|per year|every year|rocznie|co rok)\b|/\s*(?:yr|year|rok)\b"),
}
_NIEZNANY_OKRES = re.compile(r"\b(?:weekly|daily|quarterly|biweekly|bimonthly|semiannual\w*|fortnightly|"
                              r"tygodniowo|dziennie|kwartalnie|półrocznie|every|co|per)\b|/")
_SUBSKRYPCJA = re.compile(r"\b(?:subskry\w*|subscr\w*|odnawi\w*|renew\w*|recurring|cykliczn\w*)\b")


def _okres_platnosci(tekst: str) -> str | None:
    """Pusty wynik: bez oznaczenia cyklu. None: cykl nieznany albo sprzeczny."""
    tekst = " ".join(tekst.lower().split())
    okres = ""
    for nazwa, wzorzec in _OKRESY.items():
        tekst, liczba = wzorzec.subn(" ", tekst)
        if liczba:
            if okres or liczba > 1:
                return None
            okres = nazwa
    if _NIEZNANY_OKRES.search(tekst) or (not okres and _SUBSKRYPCJA.search(tekst)):
        return None
    return okres


def _bez_separatorow_tysiecy(tekst: str) -> str:
    """Usuwaj odstępy tylko z pełnych grup tysięcy, nigdy z dwóch odrębnych liczb."""
    return re.sub(r"(?<![\d.,])\d{1,3}(?:[ \u00a0\u202f]\d{3})+(?!\d)",
                  lambda m: "".join(m[0].split()), tekst)


def niezgodna_platnosc(kwota: str, etykieta: str) -> bool:
    """Kwota bieżącego obciążenia musi zgadzać się co do grosza. Dalej może być opis kredytu."""
    # Przy walucie przed liczbą „USD 1 000” nie może dać zgody na 1 USD.
    kwota = _bez_separatorow_tysiecy(kwota.strip())
    zgoda = _CENA.match(kwota)
    if not zgoda or (zgoda[3] and kwota[zgoda.end():].lstrip()[:1].isdigit()):
        return True
    waluta, uzgodniono = _cena(zgoda)
    # Nie wolno uznać samej końcówki „1 005 zł” za 5 zł ani przeoczyć drugiej, nieczytelnej ceny.
    etykieta = _bez_separatorow_tysiecy(etykieta)
    cena = _CENA.search(etykieta)
    if not cena:
        return True
    w, ile = _cena(cena)
    if w != waluta or ile != uzgodniono:
        return True
    okres = _okres_platnosci(kwota)
    if okres is None or okres != _okres_platnosci(etykieta):
        return True
    # „USD $5” potwierdza walutę, „EUR $5” jej przeczy. Nie pomijaj oznaczenia poza dopasowaną ceną.
    for poczatek, koniec in ((0, cena.start()), (cena.end(), len(etykieta))):
        for znak in _INNA_CENA.finditer(etykieta, poczatek, koniec):
            nazwa = znak[0].upper()
            if _SKROTY_WALUT.get(nazwa, nazwa) != waluta:
                return True
    return False


def _plik_platnosci(dane: str | Path) -> Path:
    return Path(dane) / PLIK_PLATNOSCI


def _blokada(dane: str | Path):
    plik = _plik_platnosci(dane).with_suffix(".lock")
    plik.parent.mkdir(parents=True, exist_ok=True)
    panel = sys.modules.get("jarvo_hq_przenosne")
    if panel is not None:
        return panel.zamek(plik)
    from jarvo.przenosne import Zamek
    return Zamek(plik)


def _czas(t: object) -> bool:
    return type(t) in (int, float) and 0 <= t < 1e12


def _poprawna_zgoda(z: dict) -> bool:
    if not isinstance(z, dict) or not all(isinstance(z.get(k), str) and z[k].strip()
                                          for k in ("id", "zrodlo", "kwota", "odbiorca")):
        return False
    if "adresat" in z and (not isinstance(z["adresat"], str) or not z["adresat"].strip()):
        return False
    start, koniec, uzyta = z.get("utworzona"), z.get("wazna_do"), z.get("uzyta_at")
    if not (_czas(start) and _czas(koniec) and start <= koniec <= round(start + WAZNOSC_PLATNOSCI_S, 3)
            and ODBIORCA.fullmatch(z["odbiorca"]) and len(z["kwota"]) <= 120 and re.search(r"\d", z["kwota"])
            and isinstance(z.get("uzyta_przez"), str) and isinstance(z.get("zlecenie", False), bool)):
        return False
    if "uzyta_at" not in z:
        return False
    if "odmowa_at" in z:
        return (_czas(z["odmowa_at"]) and z["odmowa_at"] >= start and koniec == start and uzyta is None
                and not z["uzyta_przez"] and z.get("zlecenie") is False)
    if koniec == start:
        return False
    if uzyta is None:
        return not z["uzyta_przez"]
    return (_czas(uzyta) and round(start, 3) <= uzyta <= koniec
            and koniec <= uzyta + DOKONCZENIE_PLATNOSCI_S + 0.001)


def jednoznaczny_obiekt(pary: list[tuple[str, object]]) -> dict:
    wynik = dict(pary)
    if len(wynik) != len(pary):
        raise ValueError("Powtórzone pole w rejestrze płatności")
    return wynik


def _zgody_platnosci(dane: str | Path) -> list[dict]:
    try:
        d = json.loads(_plik_platnosci(dane).read_text(encoding="utf-8"), object_pairs_hook=jednoznaczny_obiekt)
    except FileNotFoundError:
        return []
    if not isinstance(d, dict) or type(d.get("wersja")) is not int or d["wersja"] != 1 or not isinstance(d.get("zgody"), list):
        raise ValueError("Niepoprawny rejestr zgód płatności")
    identyfikatory, zrodla = set(), set()
    for z in d["zgody"]:
        if not _poprawna_zgoda(z) or z["id"] in identyfikatory or z["zrodlo"] in zrodla:
            raise ValueError("Niepoprawna lub powtórzona zgoda na płatność")
        identyfikatory.add(z["id"])
        zrodla.add(z["zrodlo"])
    return d["zgody"]


def utrwal_katalog(plik: Path) -> None:
    """Po podmianie pliku decyzji lub próby utrwal również nowy wpis katalogu przed kliknięciem."""
    if os.name == "posix":
        katalog = os.open(plik.parent, os.O_RDONLY | os.O_DIRECTORY)
        try:
            os.fsync(katalog)
        finally:
            os.close(katalog)


def _zapisz_platnosci(dane: str | Path, zgody: list[dict]) -> None:
    plik = _plik_platnosci(dane)
    plik.parent.mkdir(parents=True, exist_ok=True)
    fd, tmp = tempfile.mkstemp(prefix=".zgody-platnosci.", dir=str(plik.parent))
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as f:
            json.dump({"wersja": 1, "zgody": zgody}, f, ensure_ascii=False, indent=1)
            f.flush()
            os.fsync(f.fileno())
        os.replace(tmp, plik)
        utrwal_katalog(plik)
    except OSError:
        Path(tmp).unlink(missing_ok=True)
        raise


class RozstrzygnietaProsba(ValueError):
    """Odmowy nie można zmienić w zgodę, a wykorzystanej zgody nie można już cofnąć."""


class NieaktualnaProsba(ValueError):
    """Przekroczony czas na pierwsze zatwierdzenie prośby."""


def _sklep_obejmuje(sklep: str, odbiorca: str) -> bool:
    return odbiorca == sklep or odbiorca.endswith("." + sklep)


def zapisz_zgode_platnosci(dane: str | Path, kwota: str, odbiorca: str, *, zrodlo: str,
                           teraz: float | None = None, prosba_at: float | None = None, adresat: str = "",
                           odmowa: bool = False) -> dict:
    """Zgoda albo odmowa właściciela od razu w rejestrze (`zrodlo`: rozmowa i wiadomość z prośbą). ValueError, gdy
    odbiorca nie jest domeną."""
    return _decyzja(dane, kwota, odbiorca, zrodlo=zrodlo, teraz=teraz, prosba_at=prosba_at, adresat=adresat,
                    odmowa=odmowa)[0]


def przygotuj_zgode_platnosci(dane: str | Path, kwota: str, odbiorca: str, *, zrodlo: str,
                              teraz: float | None = None, prosba_at: float | None = None,
                              adresat: str = "") -> tuple[dict, bool]:
    """(zgoda, nowa) z kliknięcia w panelu. Nowej jeszcze nie ma w rejestrze: Komputer czyta go sam, więc trafia tam
    przez `dopisz_zgode_platnosci` dopiero razem z wiadomością do agenta."""
    return _decyzja(dane, kwota, odbiorca, zrodlo=zrodlo, teraz=teraz, prosba_at=prosba_at, adresat=adresat, odloz=True)


def dopisz_zgode_platnosci(dane: str | Path, zgoda: dict) -> None:
    """Przygotowana zgoda trafia do rejestru, chyba że od przygotowania zapisano odmowę tej prośby albo tego sklepu."""
    with _blokada(dane):
        zgody = _zgody_platnosci(dane)
        for z in zgody:
            if z["zrodlo"] == zgoda["zrodlo"]:
                raise RozstrzygnietaProsba if "odmowa_at" in z else ValueError("Ta prośba ma już zgodę")
            if z.get("odmowa_at", -1) >= zgoda["utworzona"] and _sklep_obejmuje(z["odbiorca"], zgoda["odbiorca"]):
                raise NieaktualnaProsba("Sklep ma już nowszą odmowę właściciela")
        _zapisz_platnosci(dane, [*zgody, zgoda])


def wycofaj_zgode_platnosci(dane: str | Path, ident: str) -> None:
    """Zgoda, której panel nie przekazał agentowi, znika od razu: Komputer zapłaciłby na jej podstawie bez zlecenia.
    Użyta i odmówiona zostają w historii."""
    with _blokada(dane):
        zgody = _zgody_platnosci(dane)
        zostaja = [z for z in zgody if z["id"] != ident or z["uzyta_at"] is not None or "odmowa_at" in z]
        if len(zostaja) != len(zgody):
            _zapisz_platnosci(dane, zostaja)


def _decyzja(dane: str | Path, kwota: str, odbiorca: str, *, zrodlo: str, teraz: float | None = None,
             prosba_at: float | None = None, adresat: str = "", odmowa: bool = False,
             odloz: bool = False) -> tuple[dict, bool]:
    """(decyzja, nowa). `odloz`: nowej decyzji nie zapisuje w rejestrze."""
    odbiorca = str(odbiorca or "").strip().lower().removeprefix("www.")
    if not ODBIORCA.match(odbiorca):
        raise ValueError("zgoda na płatność: odbiorca nie jest domeną")
    kwota = " ".join(str(kwota or "").split())
    if not zrodlo or not kwota or len(kwota) > 120:
        raise ValueError("Brak źródła lub nieprawidłowa kwota zgody")
    with _blokada(dane):
        zgody = _zgody_platnosci(dane)
        teraz = time.time() if teraz is None else teraz
        nowsza_decyzja = False
        ostatnia_odmowa = None
        for z in reversed(zgody):
            if z["zrodlo"] == zrodlo:
                if nowsza_decyzja:
                    raise NieaktualnaProsba("Sklep ma już nowszą decyzję właściciela")
                if (z["kwota"], z["odbiorca"]) != (kwota, odbiorca):
                    raise ValueError("Zmieniła się kwota lub odbiorca prośby")
                if odmowa == ("odmowa_at" in z):
                    return z, False
                if not odmowa or z["uzyta_at"] is not None:
                    raise RozstrzygnietaProsba
                # Korekta zegara nie może uniemożliwić cofnięcia zgody.
                z.update(odmowa_at=max(z["utworzona"], teraz), wazna_do=z["utworzona"], zlecenie=False)
                _zapisz_platnosci(dane, zgody)
                return z, False
            if _sklep_obejmuje(z["odbiorca"], odbiorca):
                nowsza_decyzja = True
                if "odmowa_at" in z:
                    ostatnia_odmowa = max(ostatnia_odmowa or 0, z["odmowa_at"])
        if prosba_at is not None and not (_czas(prosba_at) and 0 <= teraz - prosba_at < WAZNOSC_PLATNOSCI_S):
            raise NieaktualnaProsba("Prośba o zgodę nie jest już aktualna")
        # Inna wiadomość, której właściciel jeszcze nie kliknął, nie ma wpisu w rejestrze.
        if not odmowa and prosba_at is not None and ostatnia_odmowa is not None and prosba_at <= ostatnia_odmowa:
            raise NieaktualnaProsba("Prośba pochodzi sprzed odmowy płatności")
        zgoda = {"id": "zp_" + secrets.token_hex(8), "kwota": kwota, "odbiorca": odbiorca,
                 "zrodlo": zrodlo, "utworzona": teraz, "zlecenie": True,
                 "wazna_do": round(teraz + WAZNOSC_PLATNOSCI_S, 3), "uzyta_at": None, "uzyta_przez": ""}
        if adresat:
            zgoda["adresat"] = adresat
        if odmowa:
            zgoda.update(odmowa_at=teraz, wazna_do=teraz, zlecenie=False)
        if not _poprawna_zgoda(zgoda):
            raise ValueError("Niepoprawne dane zgody na płatność")
        if not odloz:
            zgody.append(zgoda)
            _zapisz_platnosci(dane, zgody)
        return zgoda, True


def zgody_do_przekazania(dane: str | Path) -> list[dict]:
    """Tylko kliknięcia panelu ze wskazanym odbiorcą zadania, nigdy historyczne zgody bez adresata."""
    return aktywne_zgody(_zgody_platnosci(dane), time.time())


def aktywne_zgody(zgody: list[dict], teraz: float) -> list[dict]:
    """Wspólna ocena jednej migawki rejestru dla odzyskiwania i ostrzeżeń o terminie."""
    nowsze = set()
    do_przekazania = []
    for z in reversed(zgody):
        sklep = z["odbiorca"]
        if sklep in nowsze:
            continue
        nowsze.add(sklep)
        if not (z.get("zlecenie") and z.get("adresat") and z["uzyta_at"] is None
                and z["utworzona"] <= teraz < z["wazna_do"]):
            continue
        # Nowsza decyzja sklepu obejmuje także jego poddomeny, również po restarcie.
        if not posrednik(sklep) and not any(sklep[i + 1:] in nowsze for i, znak in enumerate(sklep) if znak == "."):
            do_przekazania.append(z)
    do_przekazania.reverse()
    return do_przekazania


def zgoda_ze_zrodla(dane: str | Path, zrodlo: str) -> dict | None:
    """Zgoda zapisana już z tej prośby (`zrodlo`), także wygasła: jedna prośba agenta to najwyżej jedna zgoda."""
    return next((z for z in _zgody_platnosci(dane) if zrodlo and z.get("zrodlo") == zrodlo), None)


def _host(strona: str | None) -> str:
    adres = str(strona or "").strip().lower()
    if ODBIORCA.fullmatch(adres):
        return adres.removeprefix("www.")
    try:
        url = urlsplit(adres)
        if url.scheme != "https" or url.username is not None or url.port not in (443, None):
            return ""
        return (url.hostname or "").removeprefix("www.")
    except ValueError:
        return ""


def posrednik(strona: str | None) -> bool:
    host = _host(strona)
    return any(host == d or host.endswith("." + d) for d in POSREDNICY)


def obejmuje(odbiorca: str, strona: str | None) -> bool:
    """Domena sklepu lub jej poddomena. Domena pośrednika nie jest dowodem tożsamości sprzedawcy."""
    host = _host(strona)
    return bool(odbiorca and (host == odbiorca or host.endswith("." + odbiorca)) and not posrednik(host))


def polecenie_rozmowy(dane: Path | None, rozmowa: str | None) -> str | None:
    """Opcjonalne zaufanie do Jarva w bezpośredniej turze właściciela. Nie obejmuje automatyzacji."""
    if not dane or not rozmowa or not (dane / "jarvo/konfig/platnosci-na-polecenie").is_file():
        return None
    baza = dane / "jarvo/state/rozmowy.db"
    try:
        db = sqlite3.connect(baza.resolve().as_uri() + "?mode=ro", uri=True, timeout=0.2)
        try:
            for pid, sid, klucz, wid in db.execute("""
                    SELECT p.id, p.sesja_id, coalesce(w.klucz,''), p.watek_id
                    FROM przebiegi p JOIN wpisy w ON w.id=p.wpis_id AND w.watek_id=p.watek_id
                    WHERE p.stan='pracuje' AND p.agent='jarvo' AND p.rola='rozmowa' AND p.zrodlo='wlasciciel'
                      AND p.lancuch_zrodlo='wpis' AND p.stop_lokalny=0 AND p.odlaczony=0
                      AND w.rodzaj='wlasciciel' AND p.sesja_id IS NOT NULL
                      AND coalesce(w.klucz,'') NOT GLOB 'nie_zp_*'"""):
                if hashlib.sha256(sid.encode()).hexdigest()[:16] != rozmowa:
                    continue
                if klucz.startswith("zp_"):
                    # Kliknięta zgoda jest jednorazowa, a dalsze kroki tej samej tury (3-D Secure, CVV, ponowienie)
                    # idą jak zwykłe polecenie właściciela.
                    z = zgoda_platnosci(dane)
                    if not (z and z["id"] == klucz and z["zrodlo"].startswith(wid + ":")
                            and z.get("adresat") == "jarvo"):
                        return None
                    if z["uzyta_at"] is None:
                        return klucz
                return pid
        finally:
            db.close()
    except (OSError, sqlite3.Error):
        return None
    return None


def wiadomosc_wlasciciela_po(dane: Path | None, rozmowa: str | None, od: float) -> bool:
    """Właściciel napisał do Jarva w tej rozmowie po chwili `od` (czas uniksowy), a Jarvo właśnie na nią pracuje:
    nowa wiadomość właściciela zdejmuje prośbę Jarva o przejęcie okna."""
    if not dane or not rozmowa:
        return False
    try:
        db = sqlite3.connect((dane / "jarvo/state/rozmowy.db").resolve().as_uri() + "?mode=ro", uri=True, timeout=0.2)
        try:
            for sid, wid in db.execute("""
                    SELECT sesja_id, watek_id FROM przebiegi
                    WHERE stan='pracuje' AND agent='jarvo' AND rola='rozmowa' AND zrodlo='wlasciciel'
                      AND stop_lokalny=0 AND sesja_id IS NOT NULL"""):
                if hashlib.sha256(sid.encode()).hexdigest()[:16] == rozmowa:
                    return db.execute("SELECT 1 FROM wpisy WHERE watek_id=? AND rodzaj='wlasciciel' "
                                      "AND utworzony_at>? LIMIT 1", (wid, od)).fetchone() is not None
        finally:
            db.close()
    except (OSError, sqlite3.Error):
        return False
    return False


def zgoda_platnosci(dane: str | Path, strona: str | None = None, *, teraz: float | None = None) -> dict | None:
    """Ważna zgoda właściciela na płatność (najnowsza); z `strona` (adres albo host karty przeglądarki) tylko taka,
    która tę stronę obejmuje. None: brak zgody."""
    teraz = time.time() if teraz is None else teraz
    try:
        zgody = _zgody_platnosci(dane)
    except (OSError, ValueError):
        return None
    for z in reversed(zgody):
        if strona is not None and not obejmuje(z["odbiorca"], strona):
            continue
        # Nowsza decyzja zastępuje wcześniejszą również po upływie czasu na dokończenie.
        return z if z["utworzona"] <= teraz < z["wazna_do"] else None
    return None


def blokada_sejfu(dane: str | Path, adres: str) -> bool:
    """Sejf nie może przywrócić uprawnienia po odmowie, użyciu lub wygaśnięciu decyzji dla sklepu."""
    try:
        zgody = _zgody_platnosci(dane)
    except (OSError, ValueError):
        return True
    for z in reversed(zgody):
        if obejmuje(z["odbiorca"], adres):
            return z["uzyta_at"] is not None or not z["utworzona"] <= time.time() < z["wazna_do"]
    return False


def zuzyj_zgode_platnosci(dane: str | Path, ident: str, *, strona: str | None = None, kto: str = "",
                         teraz: float | None = None) -> bool:
    """Pierwsze kliknięcie płatności za tą zgodą (`kto`: zadanie albo sesja): zgoda gaśnie po DOKONCZENIE_PLATNOSCI_S
    (czas na dokończenie tej samej płatności), następna płatność to nowe kliknięcie właściciela. False: brak zgody
    albo już użyta."""
    with _blokada(dane):
        zgody = _zgody_platnosci(dane)
        teraz = time.time() if teraz is None else teraz
        for z in reversed(zgody):
            if z["id"] != ident:
                continue
            adres = z["odbiorca"] if strona is None else strona
            if not obejmuje(z["odbiorca"], adres):
                return False
            for nowsza in reversed(zgody):
                if nowsza is z:
                    break
                if obejmuje(nowsza["odbiorca"], adres):
                    return False
            if z["uzyta_at"] is None and z["utworzona"] <= teraz < z["wazna_do"]:
                z["uzyta_at"], z["uzyta_przez"] = round(teraz, 3), str(kto or "")[:80]
                z["wazna_do"] = round(min(z["wazna_do"], teraz + DOKONCZENIE_PLATNOSCI_S), 3)
                _zapisz_platnosci(dane, zgody)
                return True
    return False


def sciezka_kanbana(dane: str | Path, tablica: str | None = None) -> Path | None:
    """kanban.db tablicy w `<dane>` (HERMES_HOME Jarva): `default` w `<dane>/kanban.db`, inne
    w `<dane>/kanban/boards/<tablica>/kanban.db` (jak hermes_cli/kanban_db.py); zła nazwa tablicy: None."""
    tablica = (tablica or "default").strip().lower()
    if not TABLICA.match(tablica):
        return None
    dane = Path(dane)
    return dane / "kanban.db" if tablica == "default" else dane / "kanban" / "boards" / tablica / "kanban.db"


def _baza_z_otoczenia() -> Path | None:
    """kanban.db pracownika kanbana z otoczenia Hermesa: HERMES_KANBAN_DB, inaczej tablica HERMES_KANBAN_BOARD
    w korzeniu HERMES_KANBAN_HOME albo HERMES_HOME (HERMES_HOME profilu `<dane>/profiles/<p>`: korzeń `<dane>`)."""
    jawna = os.environ.get("HERMES_KANBAN_DB", "").strip()
    if jawna:
        return Path(jawna).expanduser()
    korzen = os.environ.get("HERMES_KANBAN_HOME", "").strip() or os.environ.get("HERMES_HOME", "").strip()
    if not korzen:
        return None
    k = Path(korzen).expanduser()
    if k.parent.name == "profiles":
        k = k.parent.parent
    return sciezka_kanbana(k, os.environ.get("HERMES_KANBAN_BOARD"))


def tresc_karty(task_id: str, baza: str | Path | None = None) -> str | None:
    """Treść (`tasks.body`) karty `task_id` z kanban.db otwartej tylko do odczytu; `baza` None: z otoczenia
    pracownika Hermesa. None: zły numer, brak bazy, karty albo błąd odczytu."""
    if not isinstance(task_id, str) or not KARTA.match(task_id):
        return None
    sciezka = Path(baza) if baza is not None else _baza_z_otoczenia()
    if sciezka is None or not sciezka.is_file():
        return None
    try:
        con = sqlite3.connect(sciezka.resolve().as_uri() + "?mode=ro", uri=True, timeout=2.0)
    except sqlite3.Error:
        return None
    try:
        wiersz = con.execute("SELECT body FROM tasks WHERE id = ?", (task_id,)).fetchone()
    except sqlite3.Error:
        return None
    finally:
        con.close()
    return wiersz[0] if wiersz and isinstance(wiersz[0], str) else None
