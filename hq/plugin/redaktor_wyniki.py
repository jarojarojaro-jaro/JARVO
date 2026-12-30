"""Pytania z raportów i wyniki poleceń (redaktor Aktualizacji, docs/HQ.md): bez modelu, słowami agenta.

Pytania z sekcji decyzji raportów: karta z pytania, którego redaktor nie zabrał na listę, i to, czy agent rozstrzygnął je
już sam albo właściciel ma je na karcie.

Los polecenia: skończona tura agenta to jeszcze nie załatwiona sprawa, bo formularz mógł nie przejść, a krok właściciela
dalej czekać. Pierwsze jest to, co agent sam zadeklarował w linii „WYNIK n: …” albo „RESULT n: …” (prosi o nią polecenie).
Dopiero bez niej mówi treść odpowiedzi, tylko ta jej część, która jest o tym pytaniu.
Los {stan: bez_wyniku|zamkniete|robi_dalej|nie_wyszlo|wlasciciel, co: [co zostało, słowami agenta], termin}.
"""

import datetime as dt
import importlib.util
import re
import sys
from pathlib import Path


def _modul(nazwa: str):
    klucz = f"jarvo_hq_{nazwa}"
    mod = sys.modules.get(klucz)
    if mod is None:
        spec = importlib.util.spec_from_file_location(klucz, Path(__file__).with_name(f"{nazwa}.py"))
        mod = importlib.util.module_from_spec(spec)
        sys.modules[klucz] = mod
        spec.loader.exec_module(mod)
    return mod


red = _modul("redaktor")

ZDANIE_MAKS = 220
TYTUL_MAKS = 60
TO_SAMO = 0.4                 # tyle słów polecenia musi paść w pytaniu, żeby mówiły o tym samym
ODMIANA_MAKS = 4              # najdłuższa końcówka imienia: „Traderowi”, „Translatorami”

# ------------------------------------------------------------------------------------------------- pytania raportów
RADZI = re.compile(
    r"\b(?:rekomenduj[eę] (?P<pl>tak|nie)\b|recommend(?:ation)?:? (?P<en>yes|no)(?:[,.;:]|\s+(?:because|since|as)\b|"
    r"\s*$))", re.I)
# „A czy B?”: samo „Tak” nie mówi, co wybrał. „Robimy czy odpuszczamy?” to dalej „tak” albo „nie”.
WYBOR = re.compile(r"\S[^?]*\b(?:czy|or)\s", re.I)
ODPUSCIC = re.compile(r"\b(?:czy (?:odpu[sś]|rezygn|zostawia|nie\b)|or (?:drop|skip|pass|leave|not|no)\b)", re.I)
# Pytanie o fakt: odpowiedź się pisze, a nie klika.
O_FAKT = re.compile(
    r"^(?:z |na |w |od |do )?(?:kto|kogo|komu|co|czego|jak\w*|któr\w+|ile|kiedy|gdzie|dokąd|podaj|wskaż|who|what|"
    r"which|when|where|how|(?:(?:please|could you|can you|would you) )?(?:provide|share|enter) (?:your|the))\b", re.I)
KONIEC_PYTANIA = re.compile(r"[.!?](?:\s+|$)")
# „1 mln słów”: model tłumaczył tak tokeny, a to inna wielkość.
SLOWA_Z_LICZBA = re.compile(
    r"(?P<ile>(?P<liczba>\d+(?:[ ,.]\d+)*)(?:\s*(?P<skala>mln|tys\.?|mld|million|thousand|billion|k|"
    r"m))?)\s+(?P<co>słów|słowa|words)\b", re.I)
LICZBA_TOKENOW = re.compile(
    r"(?P<liczba>\d+(?:[ ,.]\d+)*)(?:\s*(?P<skala>mln|tys\.?|mld|million|thousand|billion|k|m))?\s+token", re.I)


def _czyste(tekst: str) -> str:
    return " ".join(tekst.replace("*", "").replace("`", "").lstrip("0123456789 .)•-!").split())


def _naglowek(tekst: str) -> str | None:
    """Nagłówek sprawy: „Brand kit Translatora” z „Brand kit Translatora: zatwierdzić jako wiążący?”."""
    n, _, reszta = tekst.partition(": ")
    return n if len(n) <= TYTUL_MAKS and "?" not in n and reszta.strip() else None


def prosi(tekst: str) -> bool:
    """Wiersz sekcji decyzji naprawdę o coś prosi; reszta to notatki agenta."""
    return bool(red.PROSI.search(tekst)) and not red.NA_NIBY.search(tekst)


def termin_pytania(tekst: str, ts: float) -> float | None:
    return red.termin_wiersza(_czyste(tekst), ts)


def karta_z_pytania(w: dict, tresc: str, teraz: float) -> dict:
    """Karta z jednym pytaniem z raportu słowami agenta: ma te same przyciski co karty redaktora. Tekst w obu językach jest
    ten sam, bo nikt go nie tłumaczył. Z wpisu `w` liczą się id, profil i ts."""
    def sam(t):
        return {"pl": t, "en": t}

    calosc = _czyste(tresc)
    i = calosc.find("?") + 1 or ((m.start() + 1) if (m := KONIEC_PYTANIA.search(calosc)) else len(calosc))
    pytanie, reszta = calosc[:i], calosc[i:]
    # o co chodzi, mówi samo pytanie bez nagłówka („Higgsfield: z jakiego konta publikować?”)
    sedno = pytanie[len(n) + 2:].strip() if (n := _naglowek(pytanie)) else pytanie
    fakt = bool(O_FAKT.search(sedno))
    wybor = not fakt and bool(WYBOR.search(re.sub(r"^(?:[Cc]zy )+", "", sedno))) and not ODPUSCIC.search(sedno)
    zdania, od = [], 0
    for k in [*(m.end() for m in KONIEC_PYTANIA.finditer(reszta)), len(reszta)]:
        z, od = reszta[od:k].strip(), k
        # ścieżki plików są w pełnym raporcie
        if len(z) >= 12 and not red.SCIEZKA_DOMOWA.search(z) and len(zdania) < 2:
            zdania.append({**sam(red.skroc(z, ZDANIE_MAKS)), "z": [w["id"]]})
    powod = ("platnosc" if red.PROSBA_O_PIENIADZE.search(calosc) else "reka" if red.PROSBA_O_REKE.search(calosc)
             else "dane" if fakt else "cel")
    rada = RADZI.search(calosc)
    radzi = None if rada is None else rada["pl"].lower() if rada["pl"] else {"yes": "tak"}.get(rada["en"].lower(), "nie")
    return red.nowa_karta("decyzja", tytul=sam(_naglowek(calosc) or pytanie), zdania=zdania, profil=w["profil"],
                          zrodla=[w["id"]], pytania=[red.nowe_pytanie(
                              sam(pytanie.strip()), z=[w["id"]], radzi=radzi, dane=(fakt or wybor) and powod != "reka",
                              termin=red.termin_wiersza(calosc, w["ts"]), powod=powod, od=teraz)])


def imiona_agentow(nazwy) -> list[str]:
    """Imiona agentów tej instalacji z nazw rozmówców i profili („jarvo-hacker”, „steveJOBS”): rozróżniają sprawy, które poza
    imieniem brzmią tak samo. Jarvo mówi za wszystkich, a krótkie i wielowyrazowe nazwy zlewają się ze zwykłymi słowami."""
    imiona = (red.bez_ogonkow(n.strip()).removeprefix("jarvo-") for n in nazwy)
    return list(dict.fromkeys(n for n in imiona if len(n) >= 4 and n != "jarvo" and n.isalnum()))


def _imie(slowo: str, imiona: list[str]) -> str | None:
    """Imię, którego odmianą jest to słowo: „Traderowi” i „Tradera” to „trader”."""
    slowo = red.bez_ogonkow(slowo)
    return next((i for i in imiona if slowo.startswith(i) and len(slowo) - len(i) <= ODMIANA_MAKS), None)


def _agenci(tekst: str, imiona: list[str]) -> list[str]:
    """Agenci wymienieni w tekście z wielkiej litery („Trader”, „steveJOBS”)."""
    return [i for s in red.SLOWO.findall(tekst) if any(z.isupper() for z in s) and (i := _imie(s, imiona))]


def _nazwy_i_agenci(tekst: str, imiona: list[str]) -> list[str]:
    """Nazwy w pytaniu razem z agentami, których `pelne_nazwy` pomija jako znanych."""
    return [n for n in red.pelne_nazwy(tekst) if _imie(n, imiona) is None] + _agenci(tekst, imiona)


def rozstrzyga(zlecenie: str, agent: str, pytanie: str, imiona: list[str]) -> bool:
    """Polecenie `zlecenie` („Czy Hacker ma zarejestrować się w FrontierOR?”), które agent rozstrzygnął według zasady,
    dotyczy tego pytania z jego raportu. Wszystkie nazwy z polecenia muszą paść w pytaniu: „brand kit Tradera” to nie
    Translatora."""
    if zlecenie.strip() == pytanie.strip():
        return True
    if red.kwoty_i_terminy(pytanie) - red.kwoty_i_terminy(zlecenie):
        return False
    agent = agent.removeprefix("jarvo-")

    def jego(n):
        return n == "jarvo" or red.ta_sama_nazwa(n, agent)

    slowa = {r for r in red.rdzenie(zlecenie)
             if r not in ("czy", "mam", "się", "albo", "lub") and not jego(r) and not agent.startswith(r)}
    # słowa są tanie i odsiewają prawie wszystko, nazwy to kilka wyrażeń regularnych na słowo
    if len(slowa & red.rdzenie(pytanie)) < TO_SAMO * len(slowa):
        return False
    nazwy = [n for n in _nazwy_i_agenci(zlecenie, imiona) if not jego(n)]
    w_pytaniu = _nazwy_i_agenci(f"Sprawa {_czyste(pytanie)}", imiona)
    return bool(nazwy) and all(any(red.ta_sama_nazwa(n, p) for p in w_pytaniu) for n in nazwy)


def zdanie_o_pytaniu(zdanie: str, pytanie: str, imiona: list[str]) -> bool:
    """Zdanie redaktora powtarza treść tego pytania: mówi o tym samym agencie i tymi samymi słowami."""
    w_zdaniu, w_pytaniu = set(_agenci(zdanie, imiona)), set(_agenci(pytanie, imiona))
    return bool(w_zdaniu) and w_zdaniu <= w_pytaniu and len(red.rdzenie(zdanie) & red.rdzenie(pytanie)) >= 4


def najblizsze(k: dict, pytanie: str) -> int | None:
    """Numer pytania karty (`pytania`, potem `dawne`) najbliższego temu z raportu, gdy wiadomo, że to jego karta."""
    slowa, naj, nr = red.rdzenie(pytanie), -1.0, None
    for i, p in enumerate(k["pytania"] + k["dawne"]):
        if (x := red.podobienstwo(slowa, red.rdzenie(p["pl"]))) >= naj:
            naj, nr = x, i
    return nr


def _warunki_na_karcie(tekst: str, p: dict) -> bool:
    """Termin z raportu może stać obok pytania na karcie. Kwota musi być w samym pytaniu."""
    warunki = red.kwoty_i_terminy(tekst)
    if not warunki:
        return True
    zapisane = red.kwoty_i_terminy(p["pl"])
    if warunki <= zapisane:
        return True
    if p["termin"] is None or red.kwoty(tekst)[0] - zapisane:
        return False
    # Tylko jedna wyraźna data z godziną, bez dodatkowego terminu w tym samym pytaniu.
    daty = red.daty(tekst, red.lokalnie(p["od"]).date())
    if len(daty) != 1 or len(red.GODZINA.findall(tekst)) != 1 or red.DZIEN_TERMINU.search(tekst):
        return False
    od, _, godzina = daty[0]
    return (godzina is not None and red.TERMIN_PRZED_DATA.search(tekst[:od]) is not None
            and red.termin_wiersza(tekst, p["od"]) == p["termin"])


def na_karcie(k: dict, pytanie: str, imiona: list[str]) -> tuple[int | None] | None:
    """Które pytanie z karty (`pytania`, potem `dawne`) to to samo pytanie co `pytanie` z raportu: (numer,). Karta bez pytań
    o tej samej sprawie daje (None,), a karta o czym innym None."""
    pytanie = _czyste(pytanie)
    wszystkie = k["pytania"] + k["dawne"]
    for i, p in enumerate(wszystkie):
        if p["pl"] and pytanie.startswith(p["pl"]):
            return (i,)
    opis = " ".join([k["tytul"]["pl"], *(z["pl"] for z in k["zdania"]), *(p["pl"] for p in wszystkie)])
    naglowek = _naglowek(pytanie)
    # „Brand kit Tradera” i „Brand kit Translatora” różni tylko nazwa, a reszta zdania jest ta sama
    czyje = _agenci(naglowek or "", imiona)
    if czyje and not any(n in czyje for n in _agenci(opis, imiona)):
        return None
    nazwy = (red.pelne_nazwy(f"Sprawa {naglowek}") if naglowek else ()) or red.pelne_nazwy(pytanie)
    if not red.Znany(opis).mowi_o(nazwy, red.slowa_od(pytanie, 4), red.fakty_w(pytanie)):
        return None
    # Podobny tytuł ani kwota z innego pytania na tej samej karcie nie są odpowiedzią na nowe warunki.
    nr = najblizsze(k, pytanie)
    tekst = pytanie.partition("?")[0]
    if nr is None:
        if not red.kwoty_i_terminy(tekst) <= red.kwoty_i_terminy(opis):
            return None
    elif not _warunki_na_karcie(tekst, wszystkie[nr]):
        return None
    return (nr,)


def popraw_jednostki(k: dict, zrodla: list[str]) -> None:
    """„1 mln słów” na karcie, gdy raport mówi o 1 mln tokenów: karta ma mówić to, co raport."""
    def wielkosc(c):            # „100 tys.” i „100 000” to ta sama wielkość, a „100” inna
        w = red.wartosc(c["liczba"])
        return None if w is None else round(w * (red.mnoznik(c["skala"]) if c["skala"] else 1.0))

    def wielkosci(wzor):
        return {w for z in zrodla for c in wzor.finditer(z) if (w := wielkosc(c)) is not None}

    # gdy raport podaje tę samą liczbę słów, nie wiadomo, o której mówi karta
    tokeny = wielkosci(LICZBA_TOKENOW) - wielkosci(SLOWA_Z_LICZBA)
    if not tokeny:
        return

    def zamien(c):
        if wielkosc(c) not in tokeny:
            return c[0]
        return f"{c['ile'].rstrip()} {({'words': 'tokens', 'słowa': 'tokeny'}).get(c['co'].lower(), 'tokenów')}"

    for t in [k["tytul"], *k["zdania"]]:
        t["pl"], t["en"] = SLOWA_Z_LICZBA.sub(zamien, t["pl"]), SLOWA_Z_LICZBA.sub(zamien, t["en"])


# ------------------------------------------------------------------------------------------------- los polecenia
# Pytanie o krok właściciela po polsku i po angielsku; sam krok stoi w zdaniu nad nim.
ZROBISZ = {"pl": "zrobisz ten jeden krok sam?", "en": "will you do this one step yourself?"}
SAM = {"pl": "Zrobisz to sam?", "en": "Will you do it yourself?"}
ZAMKNIETE, WLASCICIEL_, NIE_WYSZLO_, ROBI_DALEJ, BEZ_WYNIKU = "zamkniete", "wlasciciel", "nie_wyszlo", "robi_dalej", "bez_wyniku"
OTWARTE = (ROBI_DALEJ, NIE_WYSZLO_, WLASCICIEL_)            # sprawa nie jest skończona

LINIA = re.compile(r"^[ \t>*_`-]*(?:WYNIK|RESULT)(?:[ \t]+(\d+))?[ \t*_]*:[ \t*_]*(.+?)[ \t*_`]*$", re.M | re.I)
WLASCICIEL = re.compile(
    r"wymaga\w* (?:od Ciebie|Twoj)|Twoj\w+ (?:klikni|ręk|krok)|(?:ręcznie|kliknięcie) z innej przeglądarki|(?:zostaje|"
    r"został\w*) (?:Ci|dla Ciebie)\b|musisz (?:sam|klikn|wejść|podać|zalogować)|czeka na w[łl]a[śs]ciciela|(?:needs?|"
    r"requires?) (?:you\b|your (?:click|hand|step))|only you can|waiting (?:for|on) (?:the )?owner", re.I)
NIE_WYSZLO = re.compile(
    r"\bnie (?:zosta[łl]\w* |jest )?(?:jeszcze )?(?:wysłan|przechodzi|przesz[łe]|dało się|dał się|udał[oa]? się|"
    r"reagują|zadziała|renderuje)|niewysłan|captch|turnstile|odrzucon\w* przez|zablokował|zatrzymał|(?:n['’]t|"
    r"\bnot) (?:yet )?(?:been |be )?(?:submit|sen[dt]\b|finish|complete|go through|went through)|\b(?:blocked|"
    r"rejected|stopped) (?:it|by|the)\b|\bfailed\b", re.I)
ROBI = re.compile(
    r"jeszcze nie (?:zrobi|wysła|skończy)|w (?:kolejnym|następnym|najbliższym) (?:kroku|przebiegu|ruchu)|"
    r"próbuję dalej|spróbuję|ponowi[ćę]|dokończę|zostało (?:zrobić|wysłać|oddać)|\bkrok: |\bw toku\b|\bin progress\b|"
    r"\bin the next (?:step|run)|\bI(?:['’]| wi)ll (?:retry|try|finish|continue)|still (?:need|have) to", re.I)
ZROBIONE = re.compile(
    r"wysłan|wysłał|zrobi(?:łe|ła|one)|zdecydował|wybrał|zatwierdz|zamkni|zamkną|odpuszcz|oddał|oddan|nie oddajemy|"
    r"zostawiam|uzupełni|załatwi|zapisał|gotow|\b(?:done|sent|submitted|decided|closed|approved|dropped|finished|"
    r"completed|registered)\b", re.I)
# „Nie wysłałem”, „not done”: to nie dowód, że sprawa jest zamknięta.
ZAPRZECZONE = re.compile(
    r"\bnie (?:zrobi|wysł|zapisa|uzupełni|załatwi|gotow|zatwierdz|zamkn|odpuszcz)\w*|\bnie(?:zrobi|gotow|zamkni)\w*|"
    r"(?:n['’]t|\bnot) (?:yet |been |be )*(?:done|sent|submitted|decided|closed|approved|dropped|finished|completed|"
    r"registered)\b", re.I)
# „27.12 23:59 SGT = 17:59 CET”, „28.12 23:59 PST = 29.12 07:59 czasu PL”: agent przeliczył już termin na czas właściciela.
PO_POLSKU = re.compile(
    r"(?:=|\bczyli|\bi\.e\.,?|\bthat is)\s*([^=\n]{0,24}?\d{1,2}(?::\d{2})?(?: ?[ap]m)?)\s*(?:CET|CEST|czasu P|PL\b)", re.I)
# Uwaga o czymś innym, dopisana do odpowiedzi.
PRZY_OKAZJI = re.compile(r"^\W*(?:przy okazji|poza tym|by the way|also,|unrelated)", re.I)
ADRES = re.compile(r"https://[^\s)>\]„”,]+")
DATA_ISO = re.compile(r"(\d{4})-(\d{2})-(\d{2})(?:[ T](\d{1,2}):(\d{2}))?")
# Numer z bazy agenta („oferta f6f396aecf”): właścicielowi nic nie mówi.
NUMER_Z_BAZY = re.compile(r" \b(?:[0-9a-f]*\d[a-f][0-9a-f]*|[0-9a-f]*[a-f]\d[0-9a-f]*)\b")
KONIEC_ZDANIA = re.compile(r"[.!?](?:\s+|$)|\n")
NAGLOWEK = re.compile(r"^[-•*\s]*([^:(\n]{2,60}?)\s*(?:\([^)\n]*\))?:(?:\s|$)")
NIC_NIE_CZEKA = re.compile(
    r"nic nie (?:stoi|czeka|wymaga)|żadn\w+ (?:\w+ )?(?:nie (?:stoi|czeka|wymaga))|nothing (?:is |"
    r"else is )?(?:blocked|waiting|stuck)|nothing (?:needs|waits)", re.I)
# Całe pole stanu w linii wyniku. Inne słowa („zrobione, ale nie wysłane”) to zwykła treść, a nie deklaracja.
STANY = [(stan, re.compile(f"^(?:{w})[.!]?$", re.I)) for stan, w in (
    (ZAMKNIETE, "zrobione|odpuszczone|done|dropped"),
    (WLASCICIEL_, r"czeka na w[łl]a[śs]ciciela|(?:waiting|waits) (?:for|on) (?:the )?owner"),
    (NIE_WYSZLO_, r"nie ?(?:uda[łl]o si[ęe]|zrobione|wysz[łl]o|wys[łl]ane|przesz[łl]o)|"
                  r"not (?:done|sent|submitted|finished)|undone|failed"),
    (ROBI_DALEJ, r"w toku|jeszcze nie(?: zrobione)?|(?:zrobione )?cz[ęe][śs]ciowo(?: zrobione)?|in progress|"
                 r"not (?:done )?yet|(?:partly|partially)(?: done)?"))]
KROTKA_NAZWA = re.compile(r"\b(?=[^\W\d_])(\w)\w{1,3} (?:Winter|Challenge|Hackathon|Makeathon)\b")
# Słowa z nazw wielu konkursów i miesiące: same nie mówią, o który chodzi.
_NIE_NAZWY = red.WSPOLNE_NAZWY | {"jarvo", "github", "google", "linkedin", "turnstile"}


def krok_z_polecenia(p: dict) -> bool:
    """Krok właściciela z odpowiedzi na polecenie. Starsze karty mogły zawierać też pytania redaktora, bez oznaczenia
    źródła."""
    return p["powod"] == "reka" and any(p["pl"].endswith(k["pl"]) and p["en"].endswith(k["en"]) for k in (ZROBISZ, SAM))


def _stan_z_linii(pole: str) -> str | None:
    """Stan z pola linii wyniku; None, gdy to nie jest żaden z kształtów, o które prosi polecenie."""
    slowo = pole.split("|")[0].strip()
    return next((s for s, wzor in STANY if wzor.search(slowo)), None)


def bez_linii_wyniku(wynik: str) -> str:
    """Odpowiedź agenta bez linii „WYNIK n: …”, które są dla panelu. „Wynik: formularz nie przeszedł” to treść i zostaje."""
    return LINIA.sub(lambda c: "" if _stan_z_linii(c[2]) else c[0], wynik).strip()


def nic_nie_czeka(zdanie: str) -> bool:
    """Zdanie, że nic nie stoi i nie czeka: nieprawda, gdy obok stoi sprawa, która czeka."""
    return bool(NIC_NIE_CZEKA.search(zdanie))


def _data_iso(t: str) -> float | None:
    c = DATA_ISO.search(t)
    try:
        return red.chwila_lokalna(dt.datetime(int(c[1]), int(c[2]), int(c[3]), int(c[4] or 23), int(c[5] or 59)))
    except (TypeError, ValueError):
        return None


def _czas_polski(t: dt.datetime) -> float:
    return red.czas_regionu(t, "CET")


def _najblizsza(chwile, ts: float) -> float | None:
    """Najbliższa przyszła chwila, a gdy wszystkie minęły, późniejsza z nich."""
    chwile = [c for c in chwile if c is not None]
    return min((c for c in chwile if c > ts), default=max(chwile, default=None))


def _dokladny(linia: str, ts: float) -> float | None:
    """Termin z datą i godziną, przy którym stoi strefa albo czas już przeliczony na czas właściciela. Agent myli się przy
    przeliczaniu o godzinę (27.12 23:59 SGT to 16:59 CET, a nie 17:59), więc z dwóch różnych zostaje wcześniejszy.
    „Sprawdziłem 26.12 08:15 UTC = 09:15 CET; rejestracja do 29.12 23:59 EST”: każda część zdania ma swój czas."""
    def czesci():
        for fragment in linia.split(";"):
            od = 0
            for m in PO_POLSKU.finditer(fragment):
                yield fragment[od:m.end()]
                od = m.end()
            if od < len(fragment):
                yield fragment[od:]
    return _najblizsza((_dokladny_w_czesci(c, ts) for c in czesci()), ts)


def _dokladny_w_czesci(linia: str, ts: float) -> float | None:
    dzis = red.lokalnie(ts).date()

    def z_godzina(t):
        return next((dt.datetime.combine(d, g) for _, d, g in reversed(red.daty(t, dzis)) if g), None)

    po_polsku = PO_POLSKU.search(linia)
    tam = linia[:po_polsku.start()] if po_polsku else linia
    w_strefie = _najblizsza(red.daty_w_strefach(tam, dzis), ts)
    przeliczony = None
    if po_polsku:
        cel, tam_ = z_godzina(po_polsku[1]), z_godzina(tam)
        if cel:
            przeliczony = _czas_polski(cel)
        elif tam_ and (g := z_godzina(f"2000-01-01 {po_polsku[1].strip()}")):
            # „28.12 23:59 PST = 07:59 CET”: po prawej nie ma dnia, więc jest ten, przy którym obie chwile są najbliżej
            wzor = w_strefie if w_strefie is not None else _czas_polski(tam_)
            przeliczony = min((_czas_polski(dt.datetime.combine(tam_.date() + dt.timedelta(days=k), g.time()))
                               for k in (-1, 0, 1)), key=lambda x: abs(x - wzor))
    return _najblizsza((w_strefie, przeliczony), ts)


def _termin(linia: str, ts: float) -> float | None:
    """Termin z linii odpowiedzi; ze strefą albo przeliczony przez agenta jest pewniejszy niż sama data."""
    for czytaj in (_dokladny, lambda x, _: _data_iso(x), red.termin_wiersza):
        if (t := czytaj(linia, ts)) is not None:
            return t
    return None


def _sama_data(linia: str, ts: float) -> float | None:
    """Najpóźniejsza data z linii, bez słowa „termin” przy niej: „krok na 4 stycznia 2027”."""
    dzien = max((d for _, d, _ in red.daty(linia, red.lokalnie(ts).date())), default=None)
    return red.chwila_lokalna(dt.datetime.combine(dzien, red.KONIEC_DNIA_G)) if dzien else None


def _los(stan: str, co=(), termin=None) -> dict:
    return {"stan": stan, "co": list(co), "termin": termin}


def _zadeklarowany(wynik: str, nr: int, jedyne: bool, ts: float) -> dict | None:
    c = None
    for m in LINIA.finditer(wynik):
        if (jedyne if m[1] is None else int(m[1]) == nr) and _stan_z_linii(m[2]):
            c = m
    if c is None:
        return None
    stan, pola = _stan_z_linii(c[2]), [p.strip() for p in c[2].split("|")[1:]]
    if stan == ZAMKNIETE:
        return _los(stan)
    # w polu terminu stoi tylko termin, więc także miniony jest terminem
    termin = None
    if len(pola) > 1:
        termin = _termin(f"do {pola[1]}", ts)
        termin = _sama_data(pola[1], ts) if termin is None else termin
    return _los(stan, [red.skroc(pola[0], ZDANIE_MAKS)] if pola and pola[0] else [], termin)


def _nazwy_sprawy(tekst: str, agent: str, imiona: list[str]) -> list[str]:
    agent = agent.removeprefix("jarvo-")
    nazwy = {n for n in _nazwy_i_agenci(tekst, imiona) if not red.ta_sama_nazwa(n, agent) and n not in _NIE_NAZWY}
    # w krótkiej nazwie typu „Zoo Winter” samo pierwsze słowo nie przeszło progu długości
    nazwy |= {m[0].lower() for m in KROTKA_NAZWA.finditer(tekst) if m[1].isupper()}
    return sorted(nazwy)


def _zgodne_nazwy(a: list[str], b: list[str]) -> bool:
    mniej, wiecej = (a, b) if len(a) <= len(b) else (b, a)
    return bool(mniej) and all(any(red.ta_sama_nazwa(n, x) for x in wiecej) for n in mniej)


def _o_pytaniu(wynik: str, pytanie: str, agent: str, imiona: list[str]) -> str | None:
    """Akapity odpowiedzi o tym pytaniu. Jedno polecenie niesie kilka pytań, a odpowiedź ma na każde swój akapit; None, gdy
    żaden nie jest o nim."""
    nazwy, z_nazwa, bez_nazwy = _nazwy_sprawy(pytanie, agent, imiona), [], []
    for a in wynik.split("\n\n"):
        if not a.strip():
            continue
        w = _nazwy_sprawy(f"Sprawa {a}", agent, imiona)
        if _zgodne_nazwy(nazwy, w):
            z_nazwa.append(a)
        elif not nazwy or not w:
            bez_nazwy.append(a)
    if z_nazwa:
        return "\n\n".join(z_nazwa)
    slowa, naj, najblizszy = red.rdzenie(pytanie), 3, None
    for a in bez_nazwy:
        if (n := len(red.rdzenie(a) & slowa)) >= naj:
            naj, najblizszy = n, a
    return najblizszy


def _zdania(tekst: str) -> list[str]:
    out, od = [], 0
    for k in [*(m.end() for m in KONIEC_ZDANIA.finditer(tekst)), len(tekst)]:
        z, od = re.sub(r"^[\s•*-]+|[\s•*-]+$", "", tekst[od:k]), k
        if z:
            out.append(z)
    return out


def los_zlecenia(wynik: str, nr: int, jedyne: bool, pytanie: str, agent: str, imiona: list[str], ts: float) -> dict:
    """Los pytania numer `nr` z polecenia, na które agent odpisał `wynik` o `ts`; `jedyne`: polecenie miało jedno pytanie."""
    z_pytania = termin_pytania(pytanie, ts)
    z_pytania = z_pytania if z_pytania is not None and z_pytania > ts else None
    if los := _zadeklarowany(wynik, nr, jedyne, ts):
        if los["stan"] in OTWARTE and los["termin"] is None:
            los["termin"] = z_pytania
        return los
    tresc = "\n\n".join(a for a in bez_linii_wyniku(wynik).split("\n\n") if not PRZY_OKAZJI.search(a))
    if not jedyne:
        # linia z numerem pytania i własnymi słowami agenta mówi tylko o tym pytaniu
        swoje, reszta = "", tresc
        for c in LINIA.finditer(tresc):
            if c[1] is not None:
                if int(c[1]) == nr:
                    swoje = f"\n\n{c[2]}"
                reszta = reszta.replace(c[0], "", 1)
        tresc = (_o_pytaniu(reszta, pytanie, agent, imiona) or "") + swoje
    zdania = _zdania(tresc)

    def pierwsze(wzor):
        return next((z for z in zdania if wzor.search(z)), None)

    wlasciciel, nie_wyszlo, robi = pierwsze(WLASCICIEL), pierwsze(NIE_WYSZLO), pierwsze(ROBI)
    if not (wlasciciel or nie_wyszlo or robi):
        gotowe = any(ZROBIONE.search(ZAPRZECZONE.sub("", z)) for z in zdania)
        return _los(ZAMKNIETE if gotowe else BEZ_WYNIKU)
    stan = WLASCICIEL_ if wlasciciel else NIE_WYSZLO_ if nie_wyszlo else ROBI_DALEJ
    co = list(dict.fromkeys(z for z in (nie_wyszlo, wlasciciel, robi) if z))[:2]
    co = [red.skroc(NUMER_Z_BAZY.sub(lambda c: "" if len(c[0]) > 8 else c[0], z), ZDANIE_MAKS) for z in co]

    def chwile(czytaj):
        return [t for x in red.linie(tresc) if (t := czytaj(x, ts)) is not None]

    def najblizszy(czytaj):
        return min((t for t in chwile(czytaj) if t > ts), default=None)

    if z_pytania is not None:
        # pytanie powtarza godzinę, którą policzył agent; ta sama chwila podana ze strefą jest dokładna
        ze_strefa = najblizszy(_dokladny)
        termin = ze_strefa if ze_strefa is not None and z_pytania - 86400 < ze_strefa < z_pytania else z_pytania
    else:
        termin = najblizszy(_termin)
        termin = najblizszy(_sama_data) if termin is None else termin
        if termin is None:       # termin, który minął, gdy agent odpisał: karty już nie będzie, a brief powie, kiedy minął
            termin = max(chwile(_dokladny), default=None)
    return _los(stan, co, termin)


def ta_sama_sprawa(a: str, b: str, agent: str, imiona: list[str]) -> bool:
    """Dwa polecenia dla tego samego agenta o tej samej rzeczy z nazwy („AI4Life”): nowsza odpowiedź mówi, jak jest teraz."""
    return _zgodne_nazwy(_nazwy_sprawy(a, agent, imiona), _nazwy_sprawy(b, agent, imiona))


def juz_zlecone(pytanie: str, wczesniejsze: list[str], agent: str, imiona: list[str]) -> bool:
    """Czy agent dostał już takie polecenie. „Zapisać nas na Sarvam?” i „Zapisać nas na Fireworks?” różni tylko nazwa."""
    nazwy, slowa = _nazwy_sprawy(pytanie, agent, imiona), red.rdzenie(pytanie)
    return any(red.podobienstwo(slowa, red.rdzenie(w)) >= red.TA_SAMA_SPRAWA
               and (not nazwy or not (inne := _nazwy_sprawy(w, agent, imiona)) or _zgodne_nazwy(nazwy, inne))
               for w in wczesniejsze)


def _nazwa_sprawy(wynik: str, pytanie: str, agent: str, imiona: list[str]) -> str:
    """Nazwa sprawy na karcie: nagłówek akapitu agenta („Hugging Face Wild Card: …”), gdy ma nazwę z pytania, a inaczej samo
    pytanie. „Termin 27.12: …” i „Decyzja: …” nie mówią, o co chodzi."""
    tresc = bez_linii_wyniku(wynik)
    c = NAGLOWEK.search((_o_pytaniu(tresc, pytanie, agent, imiona) or tresc).strip())
    n = c[1].strip() if c else ""
    if n and len(n.split()) <= 6 and ta_sama_sprawa(f"Sprawa {n}", pytanie, agent, imiona):
        return n
    return red.skroc(pytanie.rstrip("?"), 60)


def karta_z_wyniku(w: dict | None, wynik: str, los: dict, pytanie: str, agent: str, imiona: list[str], teraz: float) -> dict:
    """Karta ze sprawy, której agent nie skończył: krok właściciela to pytanie z przyciskami, a reszta stoi jako „nie działa”.
    `w`: raport, z którego pochodzi pytanie; bez niego karta nie ma źródła ani adresu."""
    nazwa, zrodla = _nazwa_sprawy(wynik, pytanie, agent, imiona), [w["id"]] if w else []
    wlasciciel = los["stan"] == WLASCICIEL_
    zdania = [{"pl": z, "en": z, "z": list(zrodla)} for z in los["co"]]
    # lista pokazuje dwa zdania, więc termin stoi zaraz po tym, co się stało
    if los["termin"] is not None and not wlasciciel:
        d = f"{red.lokalnie(los['termin']):%d.%m %H:%M}"
        zdania.insert(min(len(zdania), 1), {"pl": f"Termin: do {d}.", "en": f"Deadline: by {d}.", "z": list(zrodla)})
    # adres z pytania agenta: tam właściciel zrobi ten krok
    link = next((m[0].rstrip(".;:") for x in (red.linie(w["tekst"]) if w else []) if nazwa in x and (m := ADRES.search(x))),
                None)
    return red.nowa_karta(
        "decyzja" if wlasciciel else "zepsute", zdania=zdania, link=link, profil=agent, zrodla=zrodla,
        tytul={"pl": f"{nazwa}: jeszcze nieskończone", "en": f"{nazwa}: not finished yet"},
        pytania=[red.nowe_pytanie({j: f"{nazwa}: {ZROBISZ[j]}" for j in ("pl", "en")}, z=list(zrodla), termin=los["termin"],
                                  powod="reka", od=teraz)] if wlasciciel else [])


def jedna_karta(karty: list[dict]) -> dict:
    """Karty z odpowiedzi na jedno polecenie o tej samej sprawie w jednej. Różne kroki właściciela to osobne pytania z
    własnymi przyciskami, każde ze swoim krokiem w treści; ten sam krok jest jednym pytaniem."""
    z_krokiem = [k for k in karty if k["pytania"] and k["zdania"]]
    if len({k["zdania"][-1]["pl"] for k in z_krokiem}) > 1:
        for k in z_krokiem:
            krok = k["zdania"].pop()
            for p in k["pytania"]:
                for j in ("pl", "en"):
                    p[j] = f"{p[j].removesuffix(ZROBISZ[j])}{krok[j].rstrip('.; ')}. {SAM[j]}"
    # karta z krokiem właściciela ma przyciski, więc to jej rodzaj i tytuł zostają
    glowna = next((k for k in karty if k["pytania"]), karty[0])
    for k in karty:
        if k is glowna:
            continue
        glowna["zdania"] += [z for z in k["zdania"] if z not in glowna["zdania"]]
        glowna["pytania"] += [p for p in k["pytania"]
                              if all(red.tekst_t(x) != red.tekst_t(p) for x in glowna["pytania"])]
        glowna["zrodla"] += [z for z in k["zrodla"] if z not in glowna["zrodla"]]
        glowna["link"] = glowna["link"] or k["link"]
    return glowna
