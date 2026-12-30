"""Płatność i zakup narzędziem bez własnej bramki: obca wtyczka MCP albo nowe narzędzie Hermesa.

Rozpoznanie bez modelu: słowa nazwy i czynności, argumenty (kwota, odbiorca, karta, adres API), a gdy one nie
rozstrzygają, opis narzędzia z rejestru Hermesa, po polsku i po angielsku. `opis_zaplaty` oddaje zdanie do prośby
(kwota, odbiorca, tytuł, narzędzie) albo None; o zgodę pyta wtyczka (`_platnosc_narzedziem` w __init__.py).

`wydatek_w_skrypcie` rozpoznaje zakup i usunięcie konta w kodzie przeglądarki (`browser_exec`).

Model zagrożenia: uczciwe narzędzie płatnicze wołane zwykle (nazwa, opis, adres, czynność, argumenty), także przez jedno
narzędzie pośrednie. Złośliwy serwer MCP i wymyślne opakowania są poza zakresem: taki serwer obciąży kartę przy każdym
wywołaniu. Równie ważne: zero pytań przy zwykłej pracy.
"""
import json
import math
import re
from dataclasses import dataclass
from decimal import Decimal
from typing import Any, Callable, Dict, Iterator, List, Optional, Tuple


def _zbior(tekst: str) -> frozenset:
    return frozenset(tekst.split())


# pierwsze słowo odczytu albo obliczenia: takie wywołanie niczego nie kupuje
ODCZYT = _zbior("""get list search find read fetch show view check describe count export download preview quote estimate
    calculate compute convert compare lookup query retrieve verify validate track watch monitor browse simulate explain
    summarize status history is has can pobierz pokaz lista wylistuj szukaj wyszukaj znajdz sprawdz odczytaj czytaj
    historia podglad wycen oblicz policz przelicz porownaj sledz zweryfikuj wyswietl podaj""")
# ostatnie słowo odczytu: `payment_history`, `order_status`, `zamowienia_lista`
ODCZYT_KONIEC = _zbior("""status history historia list lista info detail details szczegoly method methods metody preview
    podglad quote wycena price prices cena ceny report raport summary count schema search get read""")
# zmiany bez wydawania pieniędzy
NIE_PLACI = _zbior("""cancel anuluj delete usun remove update zmien edit edytuj add dodaj remind przypomnij archive
    archiwizuj tag label save zapisz log record zaloguj import importuj sync draft close zamknij reject odrzuc void analyze
    analizuj set ustaw generate wygeneruj wystaw print drukuj parse""")
CZASOWNIKI = _zbior("""pay buy purchase donate topup bid spend remit zaplac placic oplac kup kupic kupuj kupuje wykup
    przelej doladuj zamow zamowic zamawiam wplac wyplac obciaz licytuj""")
# znaczą płatność, chyba że wywołanie mówi o gicie, baterii albo pliku
DWUZNACZNE = _zbior("checkout charge")
INNE_ZNACZENIE = _zbior("git branch ref commit repo repository worktree battery bateria device file")
INNE_KLUCZE = _zbior("git branch commit repo repository worktree battery bateria")
RZECZOWNIKI = _zbior("""payment payout refund order platnosc platnosci przelew przelewy przelewu zakup zakupy zakupu
    zamowienie zamowienia oplata oplate oplaty""")
# znaczą wydatek tylko przy pieniądzach: `transfer_file` i `start_transaction` to nie płatność
RZECZOWNIKI_SLABE = _zbior("""transfer transaction transakcja transakcje subscribe subscription subskrybuj subskrypcja subskrypcje
    tip""")
DZIALANIA = _zbior("""create place submit make new confirm send start execute capture finalize complete approve authorize
    process schedule post do initiate upgrade renew zloz utworz stworz nowe nowy nowa potwierdz wykonaj zrob wyslij zlec
    finalizuj zatwierdz zrealizuj zaplanuj odnow""")
# co się zamawia: samo `order` z takim polem to zakup, a `orders` ze stroną wyników to lista
KLUCZE_TOWARU = tuple("item items product produkt sku cart koszyk quantity ilosc".split())
# `order_pizza` to zakup, a te słowa po `order` tylko nazywają zamówienie albo kolejność
PO_ORDER = _zbior("by book id number line entry tracking")
# pismo o płatności, a nie płatność
PISMA = _zbior("reminder przypomnienie notification powiadomienie receipt paragon")
SRODKI = _zbior("fund funds credit credits money srodki pieniadze kredyty")
KLUCZE_PIENIEDZY = tuple("iban currency waluta price cena card karta cvv cvc payment platnosc bank".split())
KLUCZE_KWOTY = tuple("amount kwota total suma price cena cost koszt".split())
KLUCZE_CENY = _zbior("price cena unit jednostkowa jednostkowy")
KLUCZE_SUMY = _zbior("total subtotal suma razem sum line")
POLA_KWOTY = ("value", "amount", "total", "kwota")
KLUCZE_WALUTY_I_METODY = tuple("currency waluta payment platnosc platnosci card karta".split())
KLUCZE_KONTA = tuple("iban account konto wallet".split())
KLUCZE_ODBIORCY = tuple("""komu odbiorca recipient payee beneficiary merchant seller sprzedawca vendor sklep shop store to
    do dla iban account konto destination address adres wallet domain customer client klient""".split())
KLUCZE_TYTULU = tuple("tytul title item items product produkt sku plan description opis".split())
KLUCZE_CZYNNOSCI = tuple("action akcja operation operacja op command polecenie".split())
KLUCZE_ADRESU = tuple("url uri path endpoint".split())
KLUCZE_NARZEDZIA = tuple("tool tool_name toolName narzedzie function".split())
KLUCZE_ARGUMENTOW = tuple("arguments args params parameters input argumenty".split())
KLUCZE_PRZEKAZU = tuple("body payload data request params parameters arguments args".split())
SLOWA_KARTY = _zbior("card karta karty cardnumber pan cvv cvc")
KLIKNIECIA = _zbior("click tap press kliknij nacisnij dotknij")
WALUTY = {"zl": "zł", "pln": "PLN", "eur": "EUR", "euro": "EUR", "usd": "USD", "gbp": "GBP", "chf": "CHF"}
JEDNOSTKI = {**dict.fromkeys(("cent", "cents", "centy", "centow", "centach"), "(w centach)"),
             **dict.fromkeys(("grosz", "grosze", "groszy", "groszach"), "(w groszach)")}
GLEBOKOSC = 4

# opis (małe litery, bez polskich znaków), którego zdanie zaczyna się od wydania pieniędzy
_OPIS_PLACI = re.compile(
    r"^\W*(?:this tool |to narzedzie |narzedzie |use (?:this )?to |sluzy do )?(?:pays?|charges?|buys?|purchases?|donates?|"
    r"checks? out|tops? up|places? (?:an? |the |your )?(?:\w+ )?orders?|submits? (?:an? |the |your )?(?:\w+ )?"
    r"(?:orders?|payments?)|sends? (?:\w+ )?(?:money|funds|payments?)|transfers? (?:\w+ )?(?:money|funds)|"
    r"makes? (?:an? |the )?(?:\w+ )?(?:payment|purchase)|completes? (?:an? |the |your )?(?:\w+ )?"
    r"(?:purchase|checkout|order|payment)|placi|zaplac|zaplacenia|oplaca|kupuje|kup|kupowania|zamawia|zamow|"
    r"sklada zamowieni[ea]|wykonuje (?:przelew|platnosc)|wysyla (?:przelew|pieniadze)|zleca przelew|przelewa|obciaza|"
    r"doladowuje|finalizuje (?:zakup|zamowienie|platnosc))\b")
_OPIS_OBCIAZA = re.compile(
    r"\bcharges? (?:the |your |an? )(?:\w+ ){0,3}(?:card|account|wallet)\b|\bobciaza (?:\w+ ){0,2}(?:karte|konto)\b|"
    r"\bspends? real money\b|\bprawdziwe pieniadze\b")
_OPIS_BEZPLATNY = re.compile(
    r"\b(?:(?:not|never|doesn't|does not|won't|will not|don't|do not|cannot|can't|nie) "
    r"(?:(?:actually|automatically|yet|automatycznie|jeszcze) )?(?:charg(?:e|es|ing)|pay(?:s|ing)?|buy(?:s|ing)?|"
    r"purchas(?:e|es|ing)|spend(?:s|ing)?|bill(?:s|ing)?|plac\w*|oplac\w*|kup\w*|obciaz\w*|zamaw\w*|"
    r"pobier\w* (?:zadnych )?(?:oplat\w*|pieniedzy|srodkow))|without (?:charging|paying|buying|purchasing|spending|"
    r"billing)|bez (?:obciazania|placenia|oplacania|kupowania|zamawiania|pobierania oplat))\b")
_OPIS_O_PIENIADZACH = re.compile(
    r"\b(?:money|funds?|pay|pays|paid|payments?|purchases?|buys?|bank|currency|prices?|cards?|cart|billing|przelew\w*|"
    r"pieni\w+|plat\w+|zakup\w*|kart[aey]|koszyk\w*|cen[aey])\b")
_OPIS_INNE = re.compile(r"\b(?:git|branch(?:es)?|commit|repo|repository|worktree|battery|bateria|device|file)\b")
_OGONKI = str.maketrans("ąćęłńóśźż", "acelnoszz")

CZYTA, PLACI, INNA_ZMIANA, NIEZNANE = "odczyt", "płaci", "inna zmiana", "nieznane"
Obiekt = Dict[str, Any]


def _uproszczony(tekst: str) -> str:
    return tekst.lower().translate(_OGONKI)


def slowa(tekst: str) -> List[str]:
    """Słowa nazwy: `placeOrder`, `place_order` i `place-order` dają to samo; `check out` = `checkout`."""
    wynik = [_uproszczony(s) for s in re.findall(r"[^\W_]+", re.sub(r"(?<=[^\W\d_A-ZĄĆĘŁŃÓŚŹŻ])(?=[A-ZĄĆĘŁŃÓŚŹŻ])", " ",
                                                                   tekst))]
    for para in (["check", "out"], ["top", "up"]):
        for i in range(len(wynik) - 1):
            if wynik[i:i + 2] == para:
                wynik[i:i + 2] = ["".join(para)]
                break
    return wynik


def _ktores(zbior: Any, s: List[str]) -> bool:
    return any(w in zbior for w in s)


def _rzeczownik(zbior: Any, w: str) -> bool:
    return w in zbior or (w.endswith("s") and w[:-1] in zbior)


def _ktorys_rzeczownik(zbior: Any, s: List[str]) -> bool:
    return any(_rzeczownik(zbior, w) for w in s)


def _pola(args: Any, glebokosc: int = 0) -> Iterator[Tuple[int, str, Any]]:
    """(głębokość, klucz, wartość) argumentów w głąb, z ograniczeniem głębokości."""
    if isinstance(args, dict):
        for k, v in args.items():
            yield glebokosc, str(k), v
        dalej: Any = args.values()
    elif isinstance(args, list):
        dalej = args
    else:
        return
    if glebokosc < GLEBOKOSC:
        for v in dalej:
            yield from _pola(v, glebokosc + 1)


def _pole(args: Any, lista: Tuple[str, ...], dobre: Callable[[Any], bool] = lambda v: True) -> Optional[Tuple[str, Any]]:
    """Pierwsze pole, którego klucz ma słowo z listy; główny poziom ma pierwszeństwo przed zagnieżdżonym."""
    najlepsze: Optional[Tuple[int, int, str, Any]] = None
    for g, k, v in _pola(args):
        w = slowa(k)
        i = next((i for i, x in enumerate(lista) if x in w), None)
        if i is not None and (najlepsze is None or (g, i) < najlepsze[:2]) and dobre(v):
            najlepsze = (g, i, k, v)
    return najlepsze[2:] if najlepsze else None


def _krotki_tekst(v: Any) -> Optional[str]:
    if isinstance(v, str):
        return v.strip() or None
    return str(v) if isinstance(v, (int, float)) and not isinstance(v, bool) else None


def _tekst_kwoty(v: Any) -> Optional[str]:
    """Kwota jako tekst, także z obiektu `{"value": "15.00", "currency": "USD"}` (PayPal, Adyen, Mollie)."""
    if isinstance(v, dict):
        return next((t for k in POLA_KWOTY if (t := _krotki_tekst(v.get(k)))), None)
    return _krotki_tekst(v)


def _ma_cyfre(t: str) -> bool:
    return re.search(r"[0-9]", t) is not None


def _pole_kwoty(args: Any) -> Optional[Tuple[str, Any]]:
    return _pole(args, KLUCZE_KWOTY, lambda v: bool(t := _tekst_kwoty(v)) and len(t) <= 40 and _ma_cyfre(t))


def _liczba_kwoty(tekst: str) -> Optional[float]:
    """Wartość do porównania kwot; None, gdy zapisu nie da się odczytać na pewno (`10,000`, `10k`)."""
    # słowo inne niż waluta może mnożyć albo dzielić kwotę: „10k”, „1,5 mln”, „5000 groszy”
    if any(w not in WALUTY for w in re.findall(r"[^\W\d_]+", _uproszczony(tekst))):
        return None
    czyste = re.sub(r"[^0-9.,]", "", tekst)
    if not czyste:
        return None
    kropka, przecinek = czyste.rfind("."), czyste.rfind(",")
    if kropka >= 0 and przecinek >= 0:
        norm = czyste.replace(".", "").replace(",", ".") if przecinek > kropka else czyste.replace(",", "")
    elif czyste.count(".") + czyste.count(",") > 1:
        norm = re.sub(r"[.,]", "", czyste)
    elif max(kropka, przecinek) >= 0 and len(czyste) - max(kropka, przecinek) == 4:
        return None                           # jeden separator i trzy cyfry: tysiące albo ułamek
    else:
        norm = czyste.replace(",", ".")
    try:
        x = float(norm)
    except ValueError:
        return None
    return x if math.isfinite(x) else None


def _kod_waluty(tekst: str) -> str:
    """Ta sama waluta zapisana różnie („50 zł”, „50 PLN”) daje ten sam kod; pusty, gdy jej nie podano."""
    kod = "".join(z for z in _uproszczony(tekst) if z.isalpha() or z in "$€£")
    return {"zl": "pln", "euro": "eur", "€": "eur", "$": "usd", "£": "gbp"}.get(kod, kod)


def _waluta_z_mapy(mapa: Obiekt) -> Optional[str]:
    v = next((mapa[k] for k in ("currency_code", "currency", "waluta") if k in mapa), None)
    return _krotki_tekst(v) if isinstance(v, str) else None


@dataclass
class _Kwota:
    glebokosc: int
    pozycja: bool
    ilosc: Optional[float]
    tekst: str
    wartosc: float
    waluta: str
    rozbieznosc: bool = False


def _obetnij(tekst: str, limit: int) -> str:
    s = " ".join(tekst.split())
    return s if len(s) <= limit else s[:limit - 1] + "…"


def _sformatuj_kwote(klucz: str, v: Any, waluta: Optional[str], root: Any) -> Optional[Tuple[str, float, str]]:
    """Tekst kwoty z walutą, jej wartość i kod waluty; `waluta` to waluta z obiektu kwoty albo najbliższego nad nim."""
    liczba = _krotki_tekst(v)
    if not liczba or len(liczba) > 40 or not _ma_cyfre(liczba):
        return None
    # nieodczytana idzie na czoło dosłownie i nie chowa pozostałych
    wartosc = _liczba_kwoty(liczba)
    wartosc = math.inf if wartosc is None else wartosc
    if isinstance(v, str) and any(z.isalpha() or z in "$€£" for z in liczba):
        return liczba, wartosc, _kod_waluty(liczba)
    w = slowa(klucz)
    # `price_eur` mówi więcej niż wspólne pole waluty, a `amount_cents` mówi tylko o jednostce
    waluta = next((z for s, z in WALUTY.items() if s in w), None) or waluta
    if not waluta:
        wspolna = _pole(root, ("currency", "waluta"), lambda x: isinstance(x, str))
        waluta = (_krotki_tekst(wspolna[1]) if wspolna else None) or ""
    tekst = _obetnij(f"{liczba} {waluta}", 40)
    jednostka = next((z for s, z in JEDNOSTKI.items() if s in w), None)
    if not jednostka:
        return tekst, wartosc, _kod_waluty(waluta)
    # 5000 centów to 50 dolarów: jednostka stoi w prośbie, a porównania i sumy liczą pełną walutę
    return f"{tekst} {jednostka}", wartosc / 100, _kod_waluty(waluta)


def _json_z_tekstu(v: Any) -> Any:
    """Obiekt albo lista zapisane tekstem JSON; None, gdy to zwykły tekst."""
    if not isinstance(v, str) or v.strip()[:1] not in ("{", "["):
        return None
    try:
        return json.loads(v)
    except (ValueError, RecursionError):
        return None


def _pole_przekazu(klucz: str) -> bool:
    """Pole, którego tekst JSON jest częścią wywołania; treść pliku czy wiadomości nią nie jest."""
    return klucz in KLUCZE_ARGUMENTOW or klucz in KLUCZE_PRZEKAZU


def _przekazy(args: Any) -> List[Any]:
    """Obiekty i listy zapisane tekstem JSON w polach przekazu, na każdej głębokości."""
    return [j for _, k, v in _pola(args) if _pole_przekazu(k) and (j := _json_z_tekstu(v)) is not None]


def _pole_ilosci(mapa: Any) -> Any:
    return next((mapa[k] for k in ("quantity", "ilosc", "ilość") if k in mapa), None) if isinstance(mapa, dict) else None


def _ilosc(v: Any) -> Optional[float]:
    if isinstance(v, (int, float)) and not isinstance(v, bool):
        n: Optional[float] = float(v)
    else:
        t = _krotki_tekst(v) or ""
        n = _liczba_kwoty(t) if re.fullmatch(r"[0-9.,]+", t) else None
    return n if n is not None and math.isfinite(n) and n > 0 else None


def _zbierz_kwoty(v: Any, glebokosc: int, w_tablicy: bool, ilosc: Any, waluta: Optional[str], root: Any,
                  out: List[_Kwota]) -> None:
    """`ilosc`: ilość pozycji, która trzyma cenę w obiekcie niżej (`{"price_data": {"unit_amount": 10}, "quantity": 2}`)."""
    if isinstance(v, list):
        if glebokosc < GLEBOKOSC:
            for x in v:
                _zbierz_kwoty(x, glebokosc + 1, True, None, waluta, root, out)
        return
    if not isinstance(v, dict):
        return
    waluta = _waluta_z_mapy(v) or waluta
    wlasna_ilosc = _pole_ilosci(v)
    ilosc_tu = ilosc if wlasna_ilosc is None else wlasna_ilosc
    czytelne = [w for k, x in v.items() if _ktores(KLUCZE_KWOTY, w := slowa(str(k)))
                and _liczba_kwoty(_tekst_kwoty(x) or "") is not None]
    brutto = None
    if w_tablicy and any(_ktores(("net", "netto"), w) for w in czytelne):
        for klucz, pole in v.items():
            wyrazy = slowa(str(klucz))
            if _ktores(("gross", "brutto"), wyrazy) and _ktores(KLUCZE_KWOTY, wyrazy):
                kod_brutto = _waluta_z_mapy(pole) if isinstance(pole, dict) else None
                brutto = _sformatuj_kwote(str(klucz), _tekst_kwoty(pole), kod_brutto or waluta, root)
                if brutto:
                    break
    ma_cene = any(_ktores(KLUCZE_CENY, w) and not _ktores(KLUCZE_SUMY, w) for w in czytelne)
    ilosc_nizej = ilosc_tu if w_tablicy and not czytelne else None
    cena: Optional[int] = None
    sumy: List[int] = []
    for k, x in v.items():
        w = slowa(str(k))
        przed = len(out)
        if _ktores(KLUCZE_KWOTY, w):
            netto = brutto is not None and _ktores(("net", "netto"), w)
            # „amount” obok ceny jednostkowej i ilości to suma wiersza, także z walutą: `amount_cents`, `kwota_pln`
            sama_kwota = _ktores(("amount", "kwota"), w) and all(
                s in ("amount", "kwota", "in", "w") or s in WALUTY or s in JEDNOSTKI for s in w)
            suma = _ktores(KLUCZE_SUMY, w) or (ma_cene and ilosc_tu is not None and sama_kwota)
            kwoty = [x[p] for p in POLA_KWOTY if p in x] if isinstance(x, dict) else [x]
            for kwota in kwoty:
                opis = _sformatuj_kwote(str(k), kwota, (isinstance(x, dict) and _waluta_z_mapy(x)) or waluta, root)
                if not opis:
                    continue
                tekst, wartosc, kod = opis
                if netto:
                    # To wariant tej samej ceny, nie dodatkowy wydatek. Nie chowaj wyższej lub innej waluty.
                    if kod != brutto[2] or wartosc > brutto[1]:
                        out.append(_Kwota(glebokosc, False, None, tekst, wartosc, kod, rozbieznosc=True))
                    continue
                mnoznik: Optional[float] = None
                if suma:
                    if w_tablicy:
                        sumy.append(len(out))
                elif _ktores(KLUCZE_CENY, w) or (w_tablicy and not ma_cene):
                    # mnożnik ceny jednostkowej z tej samej pozycji; sumy całego koszyka nie mnożymy
                    if ilosc_tu is not None:
                        mnoznik = _ilosc(ilosc_tu)
                        if mnoznik is None:   # zapis niejednoznaczny: pokazujemy go dosłownie, nie zgadujemy wyniku
                            tekst = f"{_obetnij(_krotki_tekst(ilosc_tu) or '?', 20)} × {tekst}"
                            wartosc, mnoznik = math.inf, 1.0
                    if mnoznik is not None or _ktores(("price", "cena"), w):
                        cena = len(out)
                out.append(_Kwota(glebokosc, w_tablicy or mnoznik is not None, mnoznik, tekst, wartosc, kod))
        if glebokosc >= GLEBOKOSC:
            continue
        if len(out) > przed and isinstance(x, dict):
            # Kwota z value nie wyklucza osobnego zestawienia poniżej. Nie licz value drugi raz.
            if any(isinstance(pole, (dict, list)) for pole in x.values()):
                reszta = {k1: v1 for k1, v1 in x.items() if k1 not in POLA_KWOTY or isinstance(v1, (dict, list))}
                _zbierz_kwoty(reszta, glebokosc + 1, False, None, waluta, root, out)
        elif len(out) == przed:
            j = _json_z_tekstu(x)
            if j is not None:
                _zbierz_kwoty(j, glebokosc + 1, False, None, waluta, root, out)
            else:
                _zbierz_kwoty(x, glebokosc + 1, w_tablicy, ilosc_nizej, waluta, root, out)
    if cena is None:
        return
    # suma wiersza nie jest kolejnym obciążeniem: zgodną już widać w działaniu, a rozbieżną pokazujemy osobno, bez
    # dodawania do cen
    razem = out[cena].wartosc * (out[cena].ilosc or 1.0)
    for i in reversed(sumy):
        if out[i].waluta == out[cena].waluta and abs(out[i].wartosc - razem) < 0.005:
            del out[i]
        else:
            out[i].pozycja, out[i].rozbieznosc = False, True


def _liczba(x: float) -> str:
    """Liczba bez zbędnych zer; osiem miejsc dla walut cyfrowych, a mniejszych wartości nie zaokrągla do zera."""
    if 0 < x < 1e-8:
        return format(Decimal(repr(x)), "f")
    return f"{x:.8f}".rstrip("0").rstrip(".")


def _opis_pozycji(ceny: Dict[Tuple[str, float], List[float]], waluta: str, glowna: _Kwota) -> Optional[str]:
    """Pozycje w jednej walucie: `2 × 15 PLN + 4 PLN = 34 PLN`; None, gdy podana suma już je obejmuje. Narzędzie pośrednie
    może powtarzać te same pozycje w źródle i argumentach, więc liczy się większa z obu ilości."""
    suma, wiele, czesci = 0.0, False, []
    for (tekst, cena), ile_razy in sorted(ceny.items()):
        ile = max(ile_razy)
        suma += cena * ile
        wiele = wiele or ile != 1
        czesci.append((f"{_liczba(ile)} × " if ile != 1 else "") + tekst)
    if (not glowna.pozycja and not glowna.rozbieznosc and math.isfinite(glowna.wartosc) and waluta == glowna.waluta and not wiele
            and suma <= glowna.wartosc + 0.005):
        return None
    opis = " + ".join(czesci)
    if math.isfinite(suma) and (wiele or len(ceny) > 1):
        opis += f" = {_liczba(suma) or '0'}" + (f" {waluta.upper()}" if waluta else "")
    return opis


def _opisz_kwote(dane: Any, zrodlo: Any) -> Tuple[str, bool]:
    """(kwota do prośby: największa podana, z pozycjami i kwotami, których nie obejmuje; czy jest w niej już ilość)."""
    kwoty: List[_Kwota] = []
    _zbierz_kwoty(dane, 0, False, None, None, dane, kwoty)
    z_danych = len(kwoty)
    if dane != zrodlo:
        _zbierz_kwoty(zrodlo, 0, False, None, None, zrodlo, kwoty)
    if not kwoty:
        return "kwoty nie podano", False
    glowna = max(reversed(kwoty), key=lambda k: (not k.pozycja, k.wartosc, -k.glebokosc))
    ilosc_zamowienia = _pole_ilosci(dane) is not None
    z_iloscia = False
    pozycje: Dict[str, Dict[Tuple[str, float], List[float]]] = {}
    inne: List[str] = []
    for i, k in enumerate(kwoty):
        if k.pozycja:
            # mnożnik pozycji ani opakowania nie zastępuje ilości całego zamówienia
            z_iloscia = z_iloscia or (k.ilosc is not None and (not ilosc_zamowienia or (i < z_danych and not k.glebokosc)))
            ile = pozycje.setdefault(k.waluta, {}).setdefault((k.tekst, k.wartosc), [0.0, 0.0])
            ile[i >= z_danych] += k.ilosc or 1.0
        elif k.tekst != glowna.tekst and k.tekst not in inne and (
                k.rozbieznosc or k.waluta != glowna.waluta or k.wartosc > glowna.wartosc or math.isinf(glowna.wartosc)):
            inne.append(k.tekst)
    opis = "" if glowna.pozycja else glowna.tekst
    for waluta in sorted(pozycje):
        kwota = _opis_pozycji(pozycje[waluta], waluta, glowna)
        if kwota:
            opis = f"{opis} ({kwota})" if opis else kwota
    return opis + (f" (też: {', '.join(inne)})" if inne else ""), z_iloscia


def _odbiorca_w(dane: Any) -> Optional[str]:
    trafienie = _pole(dane, KLUCZE_ODBIORCY, lambda v: _krotki_tekst(v) is not None)
    if not trafienie:
        return None
    glowny = _obetnij(_krotki_tekst(trafienie[1]), 80)
    if _ktores(KLUCZE_KONTA, slowa(trafienie[0])):
        return glowny
    konto = _pole(dane, KLUCZE_KONTA, lambda v: _krotki_tekst(v) is not None)
    konto = _obetnij(_krotki_tekst(konto[1]), 80) if konto else glowny
    return glowny if konto == glowny else f"{glowny} (też: {konto})"


def _opisz_odbiorce(dane: Any, zrodlo: Any) -> str:
    """Odbiorca z wywołania płatniczego, z jego tekstów JSON, a potem z wywołania zewnętrznego."""
    for v in (dane,) if dane is zrodlo else (dane, zrodlo):
        if odbiorca := _odbiorca_w(v):
            return odbiorca
        for x in _przekazy(v):
            if odbiorca := _odbiorca_w(x):
                return odbiorca
    return "nie podano"


def _luhn(cyfry: str) -> bool:
    suma = 0
    for i, c in enumerate(reversed(cyfry)):
        x = int(c) * (1 + i % 2)
        suma += x - 9 if x > 9 else x
    return suma % 10 == 0


def _cechy_karty(args: Any, glebokosc: int = 0) -> Tuple[bool, bool]:
    """Czy jest liczba wyglądająca na numer karty i czy jest pole nazwane jak dane karty."""
    numer = pole_karty = False
    for _, k, v in _pola(args):
        pole_karty = pole_karty or _ktores(SLOWA_KARTY, slowa(k))
        t = _krotki_tekst(v)
        if t and len(t) <= 23 and re.fullmatch(r"[0-9 -]+", t):
            cyfry = re.sub(r"[ -]", "", t)
            numer = numer or (13 <= len(cyfry) <= 19 and cyfry[0] in "3456" and _luhn(cyfry))
    if glebokosc < GLEBOKOSC:
        for j in _przekazy(args):
            n, p = _cechy_karty(j, glebokosc + 1)
            numer, pole_karty = numer or n, pole_karty or p
    return numer, pole_karty


class _Ocena:
    """Ocena jednego narzędzia; opis z rejestru Hermesa czyta dopiero, gdy jest potrzebny."""

    def __init__(self, narzedzie: str, opis: Callable[[str], str]) -> None:
        self.narzedzie, self._zrodlo = narzedzie, opis
        self._opis: Optional[str] = None

    @property
    def opis(self) -> str:
        if self._opis is None:
            self._opis = _uproszczony(self._zrodlo(self.narzedzie) or "")
        return self._opis

    def o_pieniadzach(self, s: List[str], args: Any) -> bool:
        return (_ktores(SRODKI, s) or "bank" in s or _pole_kwoty(args) is not None
                or _pole(args, KLUCZE_PIENIEDZY) is not None or _OPIS_O_PIENIADZACH.search(self.opis) is not None)

    def slow(self, s: List[str], args: Any) -> str:
        if not s:
            return NIEZNANE
        spojnik = next((i for i, w in enumerate(s) if w in ("and", "i", "then", "or", "lub", "albo")), None)
        if spojnik is not None and PLACI in (self.slow(s[:spojnik], args), self.slow(s[spojnik + 1:], args)):
            return PLACI
        if s[0] in ODCZYT:
            return CZYTA
        if len(s) > 1 and (s[-1] in ODCZYT_KONIEC or (s[-1] in ("link", "url") and s[0] not in CZASOWNIKI)):
            return CZYTA
        if s[0] in NIE_PLACI:
            dodaje = s[0] in ("add", "dodaj") and (_ktores(SRODKI, s[1:])
                                                   or _ktores(("order", "zamowienie", "przelew"), s[1:]))
            return PLACI if dodaje else INNA_ZMIANA
        if _ktores(CZASOWNIKI, s):
            return PLACI
        if _ktorys_rzeczownik(DWUZNACZNE, s):
            return self._dwuznaczne(s, args)
        if _ktores(PISMA, s):
            return INNA_ZMIANA
        if s[0] == "order" and len(s) > 1 and not s[1].endswith("s") and s[1] not in PO_ORDER:
            return PLACI
        if _ktores(("money", "pieniadze"), s) and (_ktores(DZIALANIA, s) or _ktores(RZECZOWNIKI_SLABE, s)):
            return PLACI
        if _ktorys_rzeczownik(RZECZOWNIKI, s) and (_ktores(DZIALANIA, s) or (
                all(_rzeczownik(RZECZOWNIKI, w) for w in s) and (_pole_kwoty(args) or _pole(args, KLUCZE_TOWARU)))):
            return PLACI
        if _ktorys_rzeczownik(RZECZOWNIKI_SLABE, s) and self.o_pieniadzach(s, args):
            return PLACI
        return NIEZNANE

    def _dwuznaczne(self, s: List[str], args: Any) -> str:
        """`checkout` i `charge`: zakup, chyba że wywołanie mówi o gicie, baterii albo pliku."""
        kwota = _pole_kwoty(args)
        ma_pieniadze = bool(kwota or _pole(args, KLUCZE_PIENIEDZY) or _pole(args, KLUCZE_TOWARU))
        # kwota z walutą albo metodą płatności to zakup także obok oddziału sklepu czy pola `commit`
        jawna = kwota is not None and (any(z.isalpha() or z in "$€£" for z in _tekst_kwoty(kwota[1]) or "")
                                       or _pole(args, KLUCZE_WALUTY_I_METODY) is not None)
        inne = (_ktores(INNE_ZNACZENIE, s) or (not jawna and _pole(args, tuple(INNE_KLUCZE)) is not None)
                or (not ma_pieniadze and _pole(args, ("ref", "device", "file")) is not None
                    and _OPIS_INNE.search(self.opis) is not None))
        return NIEZNANE if inne else PLACI

    def adresu(self, adres: str, args: Any) -> str:
        sciezka = adres.split("://", 1)[1].partition("/")[2] if "://" in adres else adres
        s = ["create", *slowa(re.split(r"[?#]", sciezka)[0])]
        return INNA_ZMIANA if _ktores(NIE_PLACI, s) else self.slow(s, args)

    def adres_placi(self, args: Any, v: Any, dziedziczy: bool, g: int, przekazy: int = 0) -> bool:
        """Metoda dotyczy adresu własnego lub adresów w przekazie, nigdy adresu sąsiedniego żądania z listy. Własna metoda
        (także GET) zaczyna nowe żądanie. Tekst JSON w polu przekazu działa tak samo jak obiekt."""
        if isinstance(v, list):
            return g < GLEBOKOSC and any(self.adres_placi(args, x, dziedziczy, g + 1, przekazy) for x in v)
        if not isinstance(v, dict):
            return False
        cel = _adres(v)
        zmienia = _metoda_zmienia(v)
        if zmienia is None:
            zmienia = dziedziczy or _zmiana_w_opcjach(v, g)
        if zmienia and cel is not None and self.adresu(cel, args) == PLACI:
            return True
        if g >= GLEBOKOSC:
            return False
        for k, x in v.items():
            dalej = zmienia and cel is None and k not in ("meta", "metadata", "headers", "file")
            j = _json_z_tekstu(x) if _pole_przekazu(str(k)) and przekazy < GLEBOKOSC else None
            if self.adres_placi(args if j is None else j, x if j is None else j, dalej, g + 1 if j is None else 0,
                                przekazy + (j is not None)):
                return True
        return False

    def opis_placi(self) -> bool:
        return any((_OPIS_PLACI.search(z.strip()) or _OPIS_OBCIAZA.search(z)) and not _OPIS_BEZPLATNY.search(z)
                   for z in re.split(r"[.\n;,]|\s+(?:and|i|then|potem)\s+(?=pays?\b|placi\b|charges?\b|obciaza\b)", self.opis))


def _metoda_zmienia(mapa: Obiekt) -> Optional[bool]:
    """Czy metoda HTTP zapisana wprost w tym obiekcie coś zmienia; None, gdy jej nie ma."""
    metody = [v.lower() for k, v in mapa.items() if str(k).lower() in ("method", "http_method", "httpmethod")
              and isinstance(v, str)]
    return any(m in ("post", "put", "patch", "delete") for m in metody) if metody else None


def _adres(mapa: Obiekt) -> Optional[str]:
    return next((mapa[k] for k in KLUCZE_ADRESU if isinstance(mapa.get(k), str)), None)


def _zmiana_w_opcjach(mapa: Obiekt, g: int) -> bool:
    """Np. fetch(url, {method: "POST"}): metoda w osobnych opcjach bez własnego adresu."""
    if g >= GLEBOKOSC:
        return False
    for m in mapa.values():
        if isinstance(m, dict) and _adres(m) is None:
            zmienia = _metoda_zmienia(m)
            if _zmiana_w_opcjach(m, g + 1) if zmienia is None else zmienia:
                return True
    return False


def _serwer_i_nazwa(narzedzie: str) -> Tuple[Optional[str], str]:
    """Serwer i samo narzędzie z `mcp__serwer__narzedzie`."""
    if narzedzie.startswith("mcp__"):
        serwer, kreski, nazwa = narzedzie[5:].partition("__")
        if kreski:
            return serwer, nazwa
    return None, narzedzie


def _jest_przelew(args: Any) -> bool:
    return (_pole(args, ("amount", "kwota"), lambda v: bool(t := _tekst_kwoty(v)) and _liczba_kwoty(t) != 0) is not None
            and _pole(args, KLUCZE_ODBIORCY, lambda v: _krotki_tekst(v) is not None) is not None)


def _zagniezdzone(w: Any, glebokosc: int, opis: Callable[[str], str]) -> Optional[Tuple[str, Any]]:
    """Płatność w wywołaniu, które to wywołanie niesie: `tool_call`, wykonawcy cudzych narzędzi, tekst JSON."""
    if glebokosc >= GLEBOKOSC:
        return None
    if isinstance(w, list):
        return next((r for x in w if (r := _zagniezdzone(x, glebokosc + 1, opis))), None)
    if not isinstance(w, dict):
        return None
    argumenty = next((w[k] for k in KLUCZE_ARGUMENTOW if k in w), None)
    # `name` i `slug` to zwykłe pola (kanał, plik, etykieta), chyba że obok stoją argumenty
    nazwy = KLUCZE_NARZEDZIA + (("name", "slug") if argumenty is not None else ())
    cel = next((w[k] for k in nazwy if isinstance(w.get(k), str)), None)
    if cel is not None:
        if isinstance(argumenty, str):
            argumenty = _json_z_tekstu(argumenty)
        wynik = _platnosc(cel, argumenty if isinstance(argumenty, dict) else {}, glebokosc + 1, opis)
        if wynik:
            return wynik
    for k, x in w.items():
        if isinstance(x, str):
            x = _json_z_tekstu(x) if _pole_przekazu(str(k)) else None
        wynik = _zagniezdzone(x, glebokosc + 1, opis)
        if wynik:
            return wynik
    return None


def _platnosc(narzedzie: str, args: Obiekt, glebokosc: int, opis: Callable[[str], str]) -> Optional[Tuple[str, Any]]:
    """(narzędzie, argumenty) płatności w tym wywołaniu albo w wywołaniu, które ono niesie."""
    ocena = _Ocena(narzedzie, opis)
    serwer, nazwa = _serwer_i_nazwa(narzedzie)
    s = slowa(nazwa)
    tu = narzedzie, args
    if all(_cechy_karty(args)):
        return tu
    if (serwer and _ktores(INNE_ZNACZENIE, slowa(serwer)) and _ktorys_rzeczownik(DWUZNACZNE, s)
            and not ocena.o_pieniadzach(s, args)):
        z_nazwy = NIEZNANE
    else:
        z_nazwy = ocena.slow(s, args)
    if z_nazwy == PLACI:
        return tu
    for k in KLUCZE_CZYNNOSCI:
        czynnosc = slowa(args[k]) if isinstance(args.get(k), str) else []
        if 0 < len(czynnosc) <= 4:
            razem = ocena.slow(czynnosc + s, args)
            if razem == PLACI:
                return tu
            if razem == CZYTA and z_nazwy == NIEZNANE:
                z_nazwy = CZYTA               # nie kończy oceny, ale sama kwota z odbiorcą to wtedy filtr
    if ocena.adres_placi(args, args, False, 0):
        return tu
    wynik = _zagniezdzone(args, glebokosc, opis)
    if wynik:
        return wynik
    if any(v is True and _ktores(CZASOWNIKI, slowa(str(k))) for k, v in args.items()):
        return tu
    if z_nazwy == NIEZNANE and _ktores(KLIKNIECIA, s):
        teksty = [slowa(v) for v in args.values() if isinstance(v, str)]
        if any(len(w) <= 8 and (not _ktores(DWUZNACZNE, w) or _ktores(("proceed", "przejdz"), w))
               and ocena.slow(w, args) == PLACI for w in teksty):
            return tu
        return tu if ocena.opis_placi() else None
    if _jest_przelew(args) or any(_jest_przelew(j) for k in KLUCZE_PRZEKAZU if (j := _json_z_tekstu(args.get(k)))):
        o_zaplacie = _ktorys_rzeczownik(RZECZOWNIKI, s) or _ktorys_rzeczownik(RZECZOWNIKI_SLABE, s)
        if (z_nazwy == NIEZNANE
                or (o_zaplacie and s[0] in (("verify", "validate", "check", "sprawdz", "zweryfikuj")
                                            if z_nazwy == CZYTA else ("update", "zmien", "edit", "edytuj", "set", "ustaw")))):
            return tu
    return tu if ocena.opis_placi() else None


# ------------------------------------------------------------------------------------------------ skrypt przeglądarki

_ZNAK_JS = re.compile(r"\\(?:u([0-9a-fA-F]{4})|u\{([0-9a-fA-F]{1,6})\}|x([0-9a-fA-F]{2}))")
_ADRES = re.compile(r"https?://[^\s'\"`<>]+")
_NUMER = re.compile(r"[0-9](?:[ -]?[0-9]){12,18}")
_NAPIS = re.compile(r"""(['"`])([^'"`\n]{1,300}?)\1""")
# bez kliknięcia albo wysłania formularza skrypt tylko czyta i wypełnia stronę; Enter liczy się na wskazanym elemencie
_KLIK = re.compile(r"(?i)click|submit|dispatch_?\w*event|\.tap\(|(?:mouse|pointer)_?(?:down|up)")
_ENTER = re.compile(r"(?i)press_?key|key_?press|keyboard")
_WYSLANIE = re.compile(r"(?i)\bmethod['\"]?\s*[:=]\s*['\"](?:post|put|patch|delete)|\.(?:post|put|patch)\(|sendBeacon")
_USUN_KONTO = re.compile(
    r"(?i)(?<!\w)(?:usu[nń](?:[aą][cć])?|usuni[eę]cie|skasuj|zamknij|dezaktywuj|delet(?:e|ing)|clos(?:e|ing)|"
    r"deactivate|terminate)(?:\s+(?:my|your|this|the|moje|swoje|to|na\s+stałe|permanently))*\s+(?:konto|konta|account)"
    r"(?!\w)")
_POLA_KARTY = SLOWA_KARTY | {"cc", "creditcard"}


def bez_numerow_kart(kod: str) -> str:
    return _NUMER.sub("[numer]", kod)


def _numer_karty(ciag: str) -> bool:
    """Za numerem może stać data ważności (`4242424242424242 12/29`), więc liczy się też początek ciągu cyfr."""
    cyfry = re.sub(r"[ -]", "", ciag)
    dlugosci = {"3": (14, 15, 16, 19), "4": (13, 15, 16, 19), "5": (15, 16, 19), "6": (15, 16, 19)}.get(cyfry[0], ())
    return any(len(cyfry) >= ile and _luhn(cyfry[:ile]) for ile in dlugosci)


def wydatek_w_skrypcie(kod: str, platnosc: "re.Pattern[str]") -> Optional[Tuple[str, str]]:
    """(czynność, skąd to wiadomo) dla kodu przeglądarki, który płaci, kupuje albo usuwa konto; None dla reszty.
    `platnosc` to wspólny wzór słów płatności wtyczki. Adres otwieranej strony niczego nie klika, a słowo obok kliknięcia
    wystarcza: skrypt nie zna kwoty ani sklepu, więc rozstrzyga właściciel."""
    zakup, konto = "płatność albo zakup", "usunięcie konta"

    def znak(m: "re.Match[str]") -> str:
        kod_znaku = int(m.group(1) or m.group(2) or m.group(3), 16)
        return chr(kod_znaku) if kod_znaku < 0x110000 else m.group(0)

    kod = _ZNAK_JS.sub(znak, kod)
    if any(_numer_karty(m.group()) for m in _NUMER.finditer(kod)) and _ktores(_POLA_KARTY, slowa(kod)):
        return zakup, "wpisuje numer karty"
    wysyla = _WYSLANIE.search(kod) is not None
    if not wysyla and not _KLIK.search(kod) and not (".focus(" in kod and _ENTER.search(kod)):
        return None
    tresc = _ADRES.sub(" ", kod)
    # `#placeOrder` i `pay_now` to nazwy, więc dzielimy je na słowa
    teksty = [" ".join(slowa(m.group(2))) for m in _NAPIS.finditer(tresc)] + [tresc]
    for wzor, czynnosc in ((_USUN_KONTO, konto), (platnosc, zakup)):
        for t in teksty:
            m = wzor.search(t)
            if m:
                return czynnosc, f"klika albo wysyła obok słów „{' '.join(m.group().split())}”"
    if wysyla:
        adresy = _ADRES.findall(kod) + [m.group(2) for m in _NAPIS.finditer(kod) if m.group(2).startswith("/")]
        for adres in adresy:
            if _platnosc("skrypt", {"method": "POST", "url": adres}, 0, lambda _nazwa: ""):
                return zakup, "wysyła zamówienie pod adres sklepu"
    return None


def opis_zaplaty(narzedzie: str, args: Obiekt, opis: Callable[[str], str]) -> Optional[str]:
    """„zapłata: kwota, odbiorca: …, za: … (narzędzie serwer, nazwa)” dla wywołania, które płaci; None dla reszty.
    `opis` oddaje opis narzędzia z rejestru Hermesa."""
    platnosc = _platnosc(narzedzie, args, 0, opis)
    if not platnosc:
        return None
    cel, dane = platnosc
    ile, z_iloscia = _opisz_kwote(dane, args)
    if not z_iloscia:
        sztuk = _pole(dane, ("quantity", "ilosc"), lambda v: bool(t := _krotki_tekst(v)) and (
            (n := _liczba_kwoty(t)) is None or n > 1))
        if sztuk:
            ile += f", ilość: {_obetnij(_krotki_tekst(sztuk[1]), 20)}"
    tytul = _pole(dane, KLUCZE_TYTULU, lambda v: _krotki_tekst(v) is not None)
    za = f", za: {_obetnij(_krotki_tekst(tytul[1]), 80)}" if tytul else ""
    serwer, nazwa = _serwer_i_nazwa(cel)
    return bez_numerow_kart(f"zapłata: {ile}, odbiorca: {_opisz_odbiorce(dane, args)}{za} "
                            f"(narzędzie {f'{serwer}, {nazwa}' if serwer else nazwa})")
