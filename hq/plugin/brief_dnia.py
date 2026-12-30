"""Sprawy właściciela i poranny brief (docs/HQ.md „Poranny brief”): karty z listy ułożone w ekrany po jednym na agenta, na
końcu główny brief Jarva.

Ułożony brief od razu stoi w tabeli `briefy` (dzień to klucz) i czeka, aż właściciel go przejdzie: nowy dzień dokłada
wiersz, a starego nie rusza. Do „Zaczynamy” dzisiejszy skład idzie za nowymi raportami, potem jest zamrożony razem z treścią
kart. Odpowiedzi właściciela stoją w `briefy_odpowiedzi`, a wyniki prac w `prace`, więc archiwum mówi prawdę o tamtym dniu
także po zamknięciu kart. Karta (`sprawy.karta`, kształt w redaktor.py) powstaje z biegu redaktora (aktualizacje.py), z
pytania raportu, którego redaktor nie zabrał, i z niedokończonego polecenia (`pytania_kart`: wpis albo klucz wiadomości i
pytanie → sprawa, więc nikt nie dostaje bliźniaczki).

Brief w widoku: {dzien, od, krok, koniec, ekrany [{profil, karty, raporty, niepewne}], glowny, cisi, brakuje, odpowiedzi,
sami, archiwum?}. Każde pytanie raportu ma `stan`: karta, agent, otwarte, oddane, zamkniete, termin, notatka albo bez.
"""

import contextlib
import datetime as dt
import importlib.util
import json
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


raporty = _modul("raporty")
red = _modul("redaktor")
wyn = _modul("redaktor_wyniki")
GLOWNY, DZIEN_S = raporty.RODZAJ_GLOWNY, red.DZIEN_S
granice_dnia, dzien_iso, odczytaj = raporty.granice_dnia, raporty.dzien_iso, raporty.odczytaj

PAMIEC_SPRAW_S = 14 * DZIEN_S        # załatwione i wygasłe sprawy pamiętamy tyle, żeby powtórka nie wróciła jako nowa
GOTOWY_O_S = 8 * 3600.0              # najpóźniej o tej godzinie brief rusza, także bez raportów, których brakuje
# Źródło, które w tygodniu oddało od 4 do 8 raportów, jest codzienne; co 15 minut albo raz w tygodniu to nie poranny raport.
CODZIENNIE = range(4, 9)
SKONCZONE_STANY = {"gotowe": "gotowe", "wlaczony": "gotowe", "kolejka": "czeka",
                   **dict.fromkeys(("blad", "przerwane", "zgubione", "zatrzymane", "anulowane"), "blad")}


# ------------------------------------------------------------------------------------------------- sprawy w bazie
def sprawy(db, od: float) -> list[dict]:
    """Sprawy żywe i załatwione od podanej chwili, po numerze."""
    return [{"id": r["id"], "stan": r["stan"] if r["stan"] in ("odlozona", "zalatwiona") else "otwarta",
             "karta": red.czytaj_karte(r["karta"]), "od": r["od"], "zmieniona": r["zmieniona"],
             "odlozona_do": r["odlozona_do"], "obejrzana": r["obejrzana"]}
            for r in db.execute("SELECT * FROM sprawy WHERE stan != 'zalatwiona' OR zmieniona >= ? ORDER BY id", (od,))]


def nowa_sprawa(karta: dict, teraz: float, **pola) -> dict:
    return {"id": None, "stan": "otwarta", "karta": karta, "od": teraz, "zmieniona": teraz, "odlozona_do": None, **pola}


def zapisz_sprawe(db, s: dict) -> int:
    w = db.execute("INSERT INTO sprawy (id, stan, karta, od, zmieniona, odlozona_do) VALUES (?, ?, ?, ?, ?, ?) "
                   "ON CONFLICT(id) DO UPDATE SET stan = excluded.stan, karta = excluded.karta, "
                   "zmieniona = excluded.zmieniona, odlozona_do = excluded.odlozona_do",
                   (s["id"], s["stan"], json.dumps(s["karta"], ensure_ascii=False), s["od"], s["zmieniona"],
                    s["odlozona_do"]))
    return s["id"] or w.lastrowid


def zapisz_los(db, raport_id: str, los: str, sprawa: int | None, at: float) -> None:
    db.execute("INSERT INTO losy (raport_id, los, sprawa, at) VALUES (?, ?, ?, ?) ON CONFLICT(raport_id) DO UPDATE SET "
               "los = excluded.los, sprawa = excluded.sprawa, at = excluded.at", (raport_id, los, sprawa, at))


def stan_json(db, klucz: str):
    r = db.execute("SELECT wartosc FROM stan WHERE klucz = ?", (klucz,)).fetchone()
    try:
        return json.loads(r[0]) if r else None
    except ValueError:
        return None


_MAIL_OD = re.compile(r"^\W*(?:(?:od|nadawca|do|data|temat|from|to|date|subject|sent):|(?:dzień dobry|dzien dobry|szanown\w+|"
                      r"witam|hello|dear|good (?:morning|afternoon))\b)", re.I)
_MAIL_PEWNY = re.compile(r"^\W*(?:(?:od|nadawca|temat|from|subject|sent):|(?:pozdrawiam|pozdrowienia|z poważaniem|"
                         r"z powazaniem|łączę wyrazy|(?:best |kind |warm )?regards|sincerely|best wishes)\b)", re.I)


def jego_slowa(tekst: str) -> str:
    """Same słowa właściciela: cytat pytania nad odpowiedzią „Nie” napisał agent, a wklejony mail ktoś obcy. Decyzję
    przekazaną przez Operatora pisze Operator, pełnymi zdaniami."""
    linie = [x for x in red.linie(tekst) if not x.lstrip().startswith(">")]
    if linie and linie[0].startswith("[Operator"):
        return "\n".join(linie).strip()
    mail = next((i for i, x in enumerate(linie) if _MAIL_OD.search(x)), None)
    if mail is not None and any(_MAIL_PEWNY.search(x) for x in linie[mail:]):
        linie = linie[:mail]
    return "\n".join(linie).strip()


def dopiski(rozmowy: Path, od: float) -> list[dict]:
    """Wiadomości właściciela z rozmów panelu od podanej chwili i jego decyzje, które przekazał Operator (bez wiadomości
    automatów w nawiasie kwadratowym), od najnowszej."""
    wiersze = odczytaj(rozmowy, "SELECT w.utworzony_at, t.koordynator, COALESCE(json_extract(w.dane, '$.wlasne'), w.tekst) "
                       "AS tekst FROM wpisy w JOIN watki t ON t.id = w.watek_id WHERE w.rodzaj = 'wlasciciel' "
                       "AND t.id NOT GLOB ? AND t.rodzaj <> 'test' AND t.czat = 0 AND t.usuniety_at IS NULL "
                       "AND w.utworzony_at >= ? AND (w.tekst NOT LIKE '[%' OR w.tekst LIKE '[Operator%') "
                       "ORDER BY w.utworzony_at DESC LIMIT 4000", (raporty.proba.PREFIKS + "_*", od))
    return [{"ts": r["utworzony_at"], "do_kogo": r["koordynator"] or "", "tekst": t}
            for r in wiersze if (t := jego_slowa(str(r["tekst"] or "")))]


# ------------------------------------------------------------------------------------------------- polecenia
def zlecone(db, od: float, do: float) -> list[dict]:
    """Polecenia, które agent dostał zamiast pytać właściciela. `nr`, `jedyne`: numer pytania w wiadomości do agenta i to,
    czy było w niej jedyne, bo jedna odpowiedź rozlicza kilka pytań."""
    return [{**dict(r), "jedyne": r["razem"] == 1} for r in db.execute(
        "SELECT id, profil, pytanie, zasada, at, klucz, wyslane, "
        "(SELECT COUNT(*) FROM zlecenia x WHERE x.klucz = z.klucz AND x.id <= z.id) AS nr, "
        "(SELECT COUNT(*) FROM zlecenia x WHERE x.klucz = z.klucz) AS razem "
        "FROM zlecenia z WHERE at > ? AND at <= ? AND wyslane IS NOT NULL "
        "AND pytanie NOT LIKE 'Fakty o właścicielu%' ORDER BY id", (od, do))]


def ostatnie(polecenia: list[dict], z: dict, imiona: list[str]) -> dict:
    """Ostatnie polecenie w tej samej sprawie co `z`: jego odpowiedź mówi, jak jest teraz."""
    return next((n for n in reversed(polecenia) if n["profil"] == z["profil"] and n["id"] > z["id"]
                 and n["klucz"] != z["klucz"] and wyn.ta_sama_sprawa(n["pytanie"], z["pytanie"], z["profil"], imiona)), z)


# ------------------------------------------------------------------------------------------------- brief w bazie
def brief_z_bazy(db, najwyzej: str, dokladnie: bool) -> dict | None:
    """Najnowszy brief do dnia `najwyzej`, a przy `dokladnie` tylko z tego dnia. `od`: kiedy został ułożony, a po
    „Zaczynamy” kiedy właściciel go otworzył."""
    r = db.execute("SELECT * FROM briefy WHERE dzien = ?1 OR (dzien < ?1 AND NOT ?2) ORDER BY dzien DESC LIMIT 1",
                   (najwyzej, dokladnie)).fetchone()
    if r is None:
        return None
    b = {"dzien": r["dzien"], "od": r["od"], "krok": r["krok"], "koniec": r["koniec"]}
    for pole, pusty in (("ekrany", []), ("glowny", None), ("cisi", []), ("brakuje", [])):
        try:
            b[pole] = json.loads(r[pole]) or pusty
        except ValueError:
            b[pole] = pusty
    return _bez_pozniejszych(db, b)


def _bez_pozniejszych(db, b: dict) -> dict:
    """Tylko to, co istniało, gdy brief powstał: karta, z której nic nie zostaje, schodzi, a jej raporty stoją."""
    pozne: dict[str, bool] = {}

    def odsiej(ids):
        for i in ids:
            if i not in pozne:
                pozne[i] = db.execute("SELECT 1 FROM raporty WHERE id = ? AND ts > ?", (i, b["od"])).fetchone() is not None
        return [i for i in ids if not pozne[i]]

    for e in b["ekrany"] + b["cisi"]:
        e["raporty"] = odsiej(e.get("raporty") or [])
        if "karty" not in e:
            continue
        zostaja = []
        for k in e["karty"]:
            bylo = jest = 0
            for pole in ("zdania", "pytania"):
                stare, nowe = k.get(pole) or [], []
                for x in stare:
                    z = odsiej(x.get("z") or [])
                    if z or not x.get("z"):
                        nowe.append({**x, "z": z})
                bylo, jest, k[pole] = bylo + len(stare), jest + len(nowe), nowe
            if "zrodla" in k:
                k["zrodla"] = odsiej(k["zrodla"])
            if jest or not bylo:
                zostaja.append(k)
        e["karty"] = zostaja
    return b


def _karty(b: dict) -> list[dict]:
    return [k for e in b["ekrany"] for k in e["karty"]]


def _zapisz_brief(db, b: dict) -> bool:
    """Nowy wiersz albo nowszy skład tego, którego właściciel jeszcze nie zaczął."""
    pola = [json.dumps(b[x], ensure_ascii=False) for x in ("ekrany", "glowny", "cisi", "brakuje")]
    return db.execute(
        "INSERT INTO briefy (dzien, od, ekrany, glowny, cisi, brakuje, krok, koniec) VALUES (?, ?, ?, ?, ?, ?, ?, ?) "
        "ON CONFLICT(dzien) DO UPDATE SET od = excluded.od, ekrany = excluded.ekrany, glowny = excluded.glowny, "
        "cisi = excluded.cisi, brakuje = excluded.brakuje WHERE krok IS NULL",
        (b["dzien"], b["od"], *pola, b["krok"], b["koniec"])).rowcount > 0


def _migawka(s: dict, teraz: float) -> dict:
    """Karta tak, jak wyglądała w chwili `teraz`."""
    k = red.aktualna(s["karta"], teraz) or s["karta"]
    return {"id": s["id"], "od": s["od"], "zmieniona": s["zmieniona"] if s["zmieniona"] <= teraz else s["od"],
            **{x: k[x] for x in ("rodzaj", "tytul", "zdania", "pytania", "link", "profil", "zrodla")}}


def _do_rana(s: dict, od: float, teraz: float) -> bool:
    """Karta z chwili po ostatnim briefie czeka na następny, chyba że do rana będzie za późno."""
    t = red.termin_karty(s["karta"], teraz)
    return (s["od"] > od and s["karta"]["rodzaj"] != "zepsute"
            and (t is None or t >= granice_dnia(teraz)[1] + GOTOWY_O_S))


def _zostaje(s: dict, teraz: float) -> bool:
    """Karta, której nie ma już na wierzchu, zostaje w nieprzejrzanym briefie, gdy właściciel coś z nią zrobił albo dalej
    jest aktualna. Schodzi tylko to, co zamknął redaktor, i pytania po terminie."""
    k = s["karta"]
    return (k["odebrana"] or bool(k["praca"]) or any(p["odp"] is not None for p in k["pytania"])
            or (s["stan"] != "zalatwiona" and red.aktualna(k, teraz) is not None))


def _osobny(rodzaj: str) -> bool:
    """Skończone zadania i prace: każde jest o czym innym, więc nowsze nie zastępuje starszego jak raport z rutyny."""
    return rodzaj in ("karta", "praca")


def _opis(k: dict) -> str:
    return " ".join([k["tytul"]["pl"], *(x["pl"] for x in k["zdania"] + k["pytania"] + k["dawne"])])


def _raporty_agenta(lista: list[dict], profil: str, niepewne: list[dict], karty: list[dict]) -> list[str]:
    """Numery raportów agenta, od najnowszego: ostatni z każdej rutyny, ten, z którego pochodzi zdanie z `niepewne`, i po
    dwa ostatnie wpisy, z których powstały `karty`, więc pełny tekst jest w jednym miejscu. Główny brief ma swój ekran."""
    rutyny, ids, z_niepewnych = set(), [], {n["ts"] for n in niepewne}
    for r in lista:
        if r["profil"] != profil or r["rodzaj"] == GLOWNY:
            continue
        if r["rodzaj"] not in rutyny or _osobny(r["rodzaj"]) or r["ts"] in z_niepewnych:
            ids.append(r["id"])
        rutyny.add(r["rodzaj"])
    ids += [i for k in karty for i in k["zrodla"][:-3:-1] if f"/{GLOWNY}/" not in i]
    return list(dict.fromkeys(ids))


def _dzisiejszy_glowny(db, teraz: float) -> dict | None:
    r = db.execute("SELECT id, profil, nazwa, ts, tekst FROM raporty WHERE rodzaj = ? AND ts >= ? AND ts <= ? "
                   "ORDER BY ts DESC LIMIT 1", (GLOWNY, granice_dnia(teraz)[0], teraz)).fetchone()
    return dict(r) if r else None


def zapisz_pytania(db, nowe: list[dict], od: float, teraz: float) -> int:
    """Zapisuje karty z pytań {wpis, pytanie, tez, karta, z_raportu}; zwraca, ile powstało. Pytanie zapisane już wcześniej
    nie dostaje drugiej. `wpis` karty z odpowiedzi na polecenie to klucz wiadomości, a nie raport."""
    ile = 0
    for n in nowe:
        if not db.execute("INSERT OR IGNORE INTO pytania_kart (wpis, pytanie, sprawa, at) VALUES (?, ?, 0, ?)",
                          (n["wpis"], n["pytanie"], teraz)).rowcount:
            continue
        sid = zapisz_sprawe(db, nowa_sprawa(n["karta"], od))
        db.execute("UPDATE pytania_kart SET sprawa = ? WHERE wpis = ? AND pytanie = ?", (sid, n["wpis"], n["pytanie"]))
        db.executemany("INSERT OR IGNORE INTO pytania_kart (wpis, pytanie, sprawa, at) VALUES (?, ?, ?, ?)",
                       [(n["wpis"], p, sid, teraz) for p in n["tez"]])
        if n["z_raportu"]:
            zapisz_los(db, n["wpis"], "sprawa", sid, teraz)
        ile += 1
    return ile


def przejmij_przeniesione(db, wpis: dict, imiona: list[str], teraz: float) -> None:
    """„Kiedy wysyłka? (z B-2026-12-23/7)” w nowym briefie to dalej tamto pytanie, choćby innymi słowami: karta dostaje jego
    nową treść i źródło, a gdy redaktor zrobił z niego osobne pytanie, stare schodzi. Odpowiedź idzie więc raz, pod nowym
    numerem."""
    for _, dawny, tresc in raporty.pozycje_briefu(wpis["tekst"]):
        if dawny is None:
            continue
        r = db.execute("SELECT id, tekst FROM raporty WHERE rodzaj = ? AND ts < ? AND instr(tekst, ?) > 0 ORDER BY ts DESC LIMIT 1",
                       (GLOWNY, wpis["ts"], dawny.partition("/")[0])).fetchone()
        stara = next((t for numer, _, t in raporty.pozycje_briefu(r["tekst"]) if numer == dawny), None) if r else None
        if stara is None:
            continue
        w_karcie = db.execute("SELECT sprawa FROM pytania_kart WHERE wpis = ? AND pytanie = ?", (r["id"], stara)).fetchone()
        otwarte = [(s, p) for s in sprawy(db, teraz) if s["stan"] != "zalatwiona" for p in s["karta"]["pytania"] if p["odp"] is None]

        def pyta(p, t):
            return wyn.na_karcie(red.nowa_karta("decyzja", pytania=[p]), t, imiona) is not None
        para = next(((s, p) for s, p in otwarte if r["id"] in s["karta"]["zrodla"] and pyta(p, stara)
                     or w_karcie and s["id"] == w_karcie[0] and len(s["karta"]["pytania"]) == 1), None)
        if para is None or pyta(para[1], tresc):
            continue
        s, p = para
        k = s["karta"]
        if any(x is not p and pyta(x, tresc) for _, x in otwarte):
            k["pytania"] = [x for x in k["pytania"] if x is not p]
            if k["rodzaj"] == "decyzja" and not k["pytania"]:
                s["stan"], k["odebrana"] = "zalatwiona", True
        else:
            nowa = wyn.karta_z_pytania(wpis, tresc, p["od"])
            if len(k["pytania"]) == 1:
                k["tytul"] = nowa["tytul"]
            p.update({**nowa["pytania"][0], "z": [*p["z"], wpis["id"]], "termin": nowa["pytania"][0]["termin"] or p["termin"]})
            k["zrodla"] = list(dict.fromkeys([*k["zrodla"], wpis["id"]]))
            db.execute("INSERT OR IGNORE INTO pytania_kart (wpis, pytanie, sprawa, at) VALUES (?, ?, ?, ?)",
                       (wpis["id"], tresc, s["id"], teraz))
            zapisz_los(db, wpis["id"], "sprawa", s["id"], teraz)
        zapisz_sprawe(db, s)


def zapisz_odpowiedzi(db, s: dict, zmiana: dict, teraz: float) -> None:
    """Odpowiedź wiążemy z pytaniem z porannej migawki, nie z dowolnym późniejszym pytaniem tej samej karty."""
    zmienione = [p for p in s["karta"]["pytania"] if p["pl"] in zmiana["pytanie"]]
    for r in db.execute("SELECT dzien, od, ekrany FROM briefy WHERE dzien >= ?", (dzien_iso(teraz - 2 * PAMIEC_SPRAW_S),)):
        karta = next((k for e in json.loads(r["ekrany"]) for k in e.get("karty") or [] if k["id"] == s["id"]), None)
        if not karta:
            continue
        pytania = red.czytaj_karte(karta)["pytania"]
        for p in zmienione:
            if p["od"] > r["od"]:
                continue
            # Przy przeredagowaniu zostaje chwila utworzenia. Nie wystarczy zbieżność nazwy sprawy.
            q = next((x for x in pytania if x["pl"] == p["pl"]), None)
            if q is None and p["od"]:
                kandydaci = [x for x in pytania if x["od"] == p["od"] and red._to_samo(x, p)]
                if len(kandydaci) == 1:
                    q = kandydaci[0]
            if q is None:
                continue
            cel = (r["dzien"], s["id"], q["pl"])
            if p["odp"] is None:
                db.execute("DELETE FROM briefy_odpowiedzi WHERE dzien = ? AND sprawa = ? AND pytanie = ? AND klucz IS NULL", cel)
                continue
            db.execute(
                "INSERT INTO briefy_odpowiedzi (dzien, sprawa, pytanie, tresc, odp, at, klucz) VALUES (?, ?, ?, ?, ?, ?, ?) "
                "ON CONFLICT DO UPDATE SET odp = excluded.odp, at = excluded.at, klucz = excluded.klucz "
                "WHERE briefy_odpowiedzi.klucz IS NULL",
                (*cel, json.dumps(red.tekst_t(q), ensure_ascii=False), p["odp"], teraz, zmiana.get("klucz")))


class BriefDnia(raporty.Archiwum):
    silnik = staticmethod(lambda: None)        # działający silnik rozmów albo None: z niego czytnik odpowiedzi agentów

    # ------------------------------------------------------------------------------------------- przeniesienie
    def _po_otwarciu(self, db, kolumny: set[str]) -> None:
        """Archiwum pierwszej wersji Classic: karty Przeglądu dnia oznaczone przez właściciela nie wracają jako nowe, a jego
        otwarte i załatwione sprawy z tamtego briefu dostają zwykłe karty. Tamte tabele zostają nietknięte."""
        if db.execute("SELECT 1 FROM stan WHERE klucz = 'brief.przeniesiony'").fetchone():
            return
        teraz = self.zegar()
        if "przeglad" in kolumny:
            db.execute("INSERT OR IGNORE INTO losy (raport_id, los, at) SELECT id, 'reszta', ? FROM raporty "
                       "WHERE przeglad IS NOT NULL", (teraz,))
        if db.execute("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'brief_sprawy'").fetchone():
            self._przenies_sprawy(db, teraz)
        raporty.zapisz_stan(db, "brief.przeniesiony", "1")

    def _przenies_sprawy(self, db, teraz: float) -> None:
        imiona = self.imiona()
        znane = {s["id"]: s["karta"] for s in sprawy(db, 0.0)}
        doszly = {r[0] for r in odczytaj(self.rozmowy, "SELECT klucz FROM wpisy WHERE klucz LIKE 'brief-%'")}
        for s in db.execute("SELECT s.id, s.raport, s.pytanie, s.od, s.zamknieta, r.profil, r.ts FROM brief_sprawy s "
                            "JOIN raporty r ON r.id = s.raport ORDER BY s.od DESC, s.id").fetchall():
            wersje = [(s["raport"], s["pytanie"], s["ts"])] + [tuple(r) for r in db.execute(
                "SELECT raport, pytanie, ts FROM brief_numery WHERE sprawa = ? ORDER BY ts", (s["id"],))]
            raport_id, tresc, ts = wersje[-1]
            kroki = [dict(k) for k in db.execute("SELECT * FROM brief_kroki WHERE sprawa = ? ORDER BY nr", (s["id"],))]
            # odpowiedź, która nie doszła do rozmowy agenta, nie jest odpowiedzią: pytanie dalej czeka
            wyslane = [k for k in kroki if k["akcja"] == "wyslij" and (k["przekazano"] or k["klucz"] in doszly)]
            if s["zamknieta"] and not kroki:
                continue
            karta = red.nowa_karta("") if not tresc.strip() else wyn.karta_z_pytania(
                {"id": raport_id, "profil": s["profil"], "ts": ts}, tresc, s["od"])
            if not karta["pytania"]:
                continue
            p = karta["pytania"][0]
            if not kroki:
                stara = s["od"] < teraz - PAMIEC_SPRAW_S and not red.o_pieniadze(p["powod"], tresc)
                sid = next((i for i, k in znane.items() if wyn.na_karcie(k, tresc, imiona)), None)
                if sid is not None:
                    db.executemany("INSERT OR IGNORE INTO pytania_kart (wpis, pytanie, sprawa, at) VALUES (?, ?, ?, ?)",
                                   [(r, t, sid, teraz) for r, t, _ in wersje])
                if stara or sid is not None or not wyn.prosi(tresc) or not red.otwarte(karta, teraz):
                    continue
            nowa = nowa_sprawa(karta, s["od"], zmieniona=max([s["od"], *(k["koniec"] or k["ts"] for k in kroki)]))
            karta["praca"] = [{"klucz": k["klucz"], "at": k["ts"]} for k in wyslane]
            ostatni = kroki[-1] if kroki else None
            if wyslane:
                k = wyslane[-1]
                dana = {**p, "odp": k["tekst"], "odp_at": k["ts"]}
                if k["koniec"] is None or k["stan"] == "gotowe" or s["zamknieta"]:
                    karta["pytania"], nowa["stan"] = [dana], "zalatwiona"
                else:                              # agent odpisał, ale sprawy nie skończył: pyta dalej
                    karta["dawne"], p["od"] = [dana], k["koniec"]
            if ostatni and ostatni["akcja"] == "zamknij":
                nowa["stan"], karta["odebrana"] = "zalatwiona", True
            elif ostatni and ostatni["akcja"] == "jutro":
                nowa["stan"], nowa["odlozona_do"] = "odlozona", granice_dnia(ostatni["ts"])[1] + 7 * 3600
            sid = zapisz_sprawe(db, nowa)
            znane[sid] = karta
            for r, t, _ in wersje:
                db.execute("INSERT OR IGNORE INTO pytania_kart (wpis, pytanie, sprawa, at) VALUES (?, ?, ?, ?)",
                           (r, t, sid, teraz))
                zapisz_los(db, r, "sprawa", sid, teraz)
            for k in wyslane:
                db.execute("INSERT OR REPLACE INTO briefy_odpowiedzi (dzien, sprawa, pytanie, tresc, odp, at, klucz) "
                           "VALUES (?, ?, ?, ?, ?, ?, ?)", (dzien_iso(k["ts"]), sid, p["pl"],
                                                            json.dumps(red.tekst_t(p), ensure_ascii=False), k["tekst"],
                                                            k["ts"], k["klucz"]))
                if k["koniec"]:
                    stan = "gotowe" if k["stan"] in ("gotowe", "niedokonczone") else "blad"
                    db.execute("INSERT OR IGNORE INTO prace (klucz, stan) VALUES (?, ?)", (k["klucz"], json.dumps(
                        {"stan": stan, "kto": s["profil"], "od": k["przekazano"] or k["ts"], "do": k["koniec"],
                         "wynik": k["wynik"] or ""}, ensure_ascii=False)))

    # ------------------------------------------------------------------------------------------- praca agentów
    def imiona(self) -> list[str]:
        """Imiona agentów tej instalacji: rozmówcy panelu i profile na dysku."""
        rozmowcy = odczytaj(self.rozmowy, "SELECT cel, nazwa FROM rozmowcy WHERE zaplecze = 'hermes'")
        profile = (p.name for p in (self.dane / "profiles").glob("*"))
        return wyn.imiona_agentow([*(x for r in rozmowcy for x in r), *profile])

    def _odpowiedz_tury(self, agent: str, sesja: str | None, wiadomosc: int | None) -> str:
        sil = self.silnik()
        if not sil or not sesja or not wiadomosc:
            return ""
        return self.utajnij(sil.czytnik.odpowiedz_tury(agent, [sesja], wiadomosc)).strip()

    def _stany_prac(self, klucze) -> dict[str, dict]:
        """Jeden odczyt bazy rozmów na listę. Dopisek ma własny czas, ale wynik tury, do której trafił."""
        if not klucze:
            return {}
        pola = ', '.join(f'CASE WHEN q.id IS NULL THEN p.{k} ELSE q.{k} END AS {k}'
                         for k in ('stan', 'agent', 'sesja_id', 'user_msg_id', 'zakonczony_at'))
        wiersze = odczytaj(self.rozmowy,
            f"SELECT w.klucz, p.utworzony_at, {pola} FROM wpisy w JOIN przebiegi p ON w.id = p.wpis_id "
            "LEFT JOIN przebiegi q ON q.id = p.dopisany_do "
            f"WHERE w.klucz IN ({','.join('?' * len(klucze))}) ORDER BY p.utworzony_at DESC, p.id DESC", tuple(klucze))
        out = {}
        for p in wiersze:
            if p['klucz'] in out:
                continue
            stan = SKONCZONE_STANY.get(p['stan'], 'pracuje')
            wynik = self._odpowiedz_tury(p['agent'], p['sesja_id'], p['user_msg_id']) if stan == 'gotowe' else ''
            out[p['klucz']] = {'stan': stan, 'kto': p['agent'], 'od': p['utworzony_at'], 'do': p['zakonczony_at'], 'wynik': wynik}
        return out

    def stan_pracy(self, klucz: str) -> dict:
        return self._stany_prac([klucz]).get(klucz, {'stan': 'czeka'})

    def _praca(self, db, klucz: str) -> dict:
        """Stan pracy po wiadomości o tym kluczu: skończona z `prace`, trwająca z rozmów."""
        r = db.execute("SELECT stan FROM prace WHERE klucz = ?", (klucz,)).fetchone()
        return json.loads(r[0]) if r else self.stan_pracy(klucz)

    def zapisz_prace(self) -> None:
        """Wyniki skończonych prac po odpowiedziach z briefów i po poleceniach: sesje agentów kiedyś znikną, archiwum nie."""
        od = self.zegar() - PAMIEC_SPRAW_S
        with self._lock:
            klucze = [r[0] for r in self._baza().execute(
                "SELECT klucz FROM briefy_odpowiedzi WHERE at >= ?1 AND klucz IS NOT NULL "
                "UNION SELECT klucz FROM zlecenia WHERE wyslane >= ?1 EXCEPT SELECT klucz FROM prace", (od,))]
        for klucz in klucze:
            p = self.stan_pracy(klucz)
            if p["stan"] == "blad" or p.get("wynik"):
                with self._lock, self._baza() as db:
                    db.execute("INSERT OR IGNORE INTO prace (klucz, stan) VALUES (?, ?)",
                               (klucz, json.dumps(p, ensure_ascii=False)))

    def _los_polecenia(self, db, z: dict, imiona: list[str], praca=None) -> tuple[dict, dict]:
        """Praca po poleceniu i to, co z niej wyszło dla tego pytania. Stan tury („gotowe”) mówi tylko, że agent skończył
        odpowiadać."""
        praca = {"wynik": "", **(praca if praca is not None else self._praca(db, z["klucz"]))}
        if praca["stan"] == "gotowe":
            los = wyn.los_zlecenia(praca["wynik"], z["nr"], z["jedyne"], z["pytanie"], z["profil"], imiona,
                                   praca.get("do") or praca.get("od") or z["at"])
        else:
            stan = ("nie_wyszlo" if praca["stan"] == "blad" else "robi_dalej" if self.zegar() - z["at"] < DZIEN_S
                    else "bez_wyniku")
            los = {"stan": stan, "co": [], "termin": None}
        praca["wynik"] = wyn.bez_linii_wyniku(praca["wynik"])
        return praca, los

    def _zlecone_na_liste(self, db, teraz: float) -> list[dict]:
        """Lista poleceń z ostatnich dwóch dni, od najnowszego, z tym, co z nich wyszło."""
        imiona, out = self.imiona(), []
        # polecenie wychodzi najpóźniej dobę po ułożeniu, a kolejność idzie za chwilą, którą widać na liście
        polecenia = zlecone(db, teraz - 3 * DZIEN_S, teraz)
        najnowsze = sorted((z for z in polecenia if z["wyslane"] >= teraz - 2 * DZIEN_S), key=lambda z: (-z["at"], -z["id"]))
        if not najnowsze:
            return []
        pary = [(z, ostatnie(polecenia, z, imiona)) for z in najnowsze[:12]]
        klucze = {z['klucz'] for para in pary for z in para}
        prace = {k: json.loads(stan) for k, stan in db.execute(
            f"SELECT klucz, stan FROM prace WHERE klucz IN ({','.join('?' * len(klucze))})", tuple(klucze))}
        prace.update(self._stany_prac(klucze - prace.keys()))
        for z, ost in pary:
            praca, los = self._los_polecenia(db, ost, imiona, prace.get(ost['klucz'], {'stan': 'czeka'}))
            if ost is not z:
                praca = prace.get(z['klucz'], {'stan': 'czeka'})
            # lista pokazuje stan, a odpowiedź agenta stoi w briefie i w rozmowie
            out.append({"profil": z["profil"], "pytanie": z["pytanie"], "at": z["at"], "praca": {**praca, "wynik": ""},
                        "los": los})
        return out

    def karty_z_wynikow(self) -> bool:
        """Sprawa oddana agentowi, której nie skończył, wraca na listę jako karta: krok właściciela z przyciskami, a reszta
        jako „nie działa”. Odległy termin stoi tylko w briefie. Gdy nowsza odpowiedź ją zamknie, karta schodzi. True, gdy
        coś się zmieniło."""
        teraz, imiona = self.zegar(), self.imiona()
        nowe: list[tuple[dict, list[tuple[str, dict]]]] = []        # pytania z jednego polecenia o tej samej sprawie razem
        zamkniete: dict[int, bool] = {}      # karta schodzi dopiero, gdy zamknięte są wszystkie pytania, które na niej stoją
        with contextlib.closing(self._do_czytania()) as db:
            polecenia = zlecone(db, teraz - PAMIEC_SPRAW_S, teraz)
            karty = {(r["wpis"], r["pytanie"]): r["sprawa"] for r in db.execute(
                "SELECT wpis, pytanie, sprawa FROM pytania_kart WHERE at >= ?", (teraz - PAMIEC_SPRAW_S,))}
            znane = {s["id"]: s for s in sprawy(db, teraz - PAMIEC_SPRAW_S)}
            for z in polecenia:
                ost, sid = ostatnie(polecenia, z, imiona), karty.get((z["klucz"], z["pytanie"]))
                if sid is None and ost is not z:
                    continue
                praca, los = self._los_polecenia(db, ost, imiona)
                if sid is not None:
                    if sid in znane and znane[sid]["stan"] != "zalatwiona":
                        zamkniete[sid] = zamkniete.get(sid, True) and los["stan"] == "zamkniete"
                    continue
                t = los["termin"]
                pilne = teraz < t < teraz + 7 * DZIEN_S if t is not None else teraz - z["at"] < 3 * DZIEN_S
                if (los["stan"] not in ("wlasciciel", "nie_wyszlo") or not pilne or praca["stan"] != "gotowe"
                        or self._stoi_na_karcie(z, los, znane, karty, imiona, teraz)):
                    continue
                w = next((dict(r) for r in db.execute("SELECT id, tekst FROM raporty WHERE profil = ? AND ts <= ? "
                                                      "ORDER BY ts DESC LIMIT 6", (z["profil"], z["at"]))
                          if any(wyn.rozstrzyga(z["pytanie"], z["profil"], p, imiona)
                                 for p in raporty.bez_pytan(r["tekst"])[1])), None)
                karta = wyn.karta_z_wyniku(w, praca["wynik"], los, z["pytanie"], z["profil"], imiona, teraz)
                razem = next((lista for n, lista in nowe if n["klucz"] == z["klucz"]
                              and wyn.ta_sama_sprawa(n["pytanie"], z["pytanie"], z["profil"], imiona)), None)
                if razem is None:
                    nowe.append((z, razem := []))
                razem.append((z["pytanie"], karta))
        gotowe = [{"wpis": z["klucz"], "pytanie": lista[0][0], "tez": [p for p, _ in lista[1:]], "z_raportu": False,
                   "karta": wyn.jedna_karta([k for _, k in lista])} for z, lista in nowe]
        do_zamkniecia = [sid for sid, wszystkie in zamkniete.items() if wszystkie]
        if not gotowe and not do_zamkniecia:
            return False
        with self._lock, self._baza() as db:
            zmiana = zapisz_pytania(db, gotowe, teraz, teraz) > 0
            for s in sprawy(db, teraz) if do_zamkniecia else []:
                if s["stan"] == "zalatwiona" or s["id"] not in do_zamkniecia:
                    continue
                k = s["karta"]
                kroki = [p for p in k["pytania"] if p["odp"] is None and p["od"] == s["od"] and wyn.krok_z_polecenia(p)]
                if any(p["odp"] is None and p not in kroki for p in k["pytania"]):
                    if not kroki:
                        continue
                    k["pytania"] = [p for p in k["pytania"] if p not in kroki]     # inne pytania dalej czekają
                else:
                    s["stan"] = "zalatwiona"
                s["zmieniona"] = teraz
                zapisz_sprawe(db, s)
                zmiana = True
        return zmiana

    @staticmethod
    def _stoi_na_karcie(z: dict, los: dict, znane: dict, karty: dict, imiona: list[str], teraz: float) -> bool:
        """O tym kroku mówi już inna karta agenta. Inny krok tego samego polecenia mógł wejść w okno siedmiu dni wcześniej
        i nie zasłania tego."""
        z_polecenia = {sid for (klucz, _), sid in karty.items() if klucz == z["klucz"]}
        rodzaje = ("decyzja", "zepsute") if los["stan"] == "nie_wyszlo" else ("decyzja",)
        return any(s["karta"]["profil"] == z["profil"] and s["karta"]["rodzaj"] in rodzaje and s["id"] not in z_polecenia
                   and (s["zmieniona"] >= z["wyslane"] or red.miejsce(s, teraz) in ("wierzch", "dawno", "odlozone"))
                   and wyn.na_karcie(s["karta"], z["pytanie"], imiona) for s in znane.values())

    # ------------------------------------------------------------------------------------------- układanie
    def _raporty_od(self, db, od: float, teraz: float) -> list[dict]:
        """Raporty od `od` do teraz, od najnowszego, bez źródeł, które piszą co kilkanaście minut."""
        omp = self.profile_omp()
        return [dict(r) for r in db.execute(
            "SELECT id, profil, nazwa, ts, tekst, rodzaj FROM raporty r WHERE ts > ?2 AND ts <= ?1 "
            "AND (rodzaj IN ('karta', 'praca') OR (SELECT COUNT(*) FROM raporty x WHERE x.profil = r.profil "
            "AND x.rodzaj = r.rodzaj AND x.ts > ?1 - 86400 AND x.ts <= ?1) <= 8) ORDER BY ts DESC", (teraz, od))
            if r["rodzaj"] != "praca" or r["profil"] not in omp]

    def _raporty_briefu(self, db, teraz: float) -> list[dict]:
        """Raporty dzisiejszego briefu: od poprzedniego, który właściciel otworzył, ale nie dalej niż doba, więc ten sam
        raport nie wchodzi do dwóch briefów."""
        r = db.execute("SELECT od FROM briefy WHERE krok IS NOT NULL AND dzien < ? ORDER BY dzien DESC LIMIT 1",
                       (dzien_iso(teraz),)).fetchone()
        return self._raporty_od(db, max(r[0] if r else 0.0, teraz - DZIEN_S), teraz)

    def _odpuszcza(self, teraz: float) -> list[dict]:
        """Wiadomości, w których właściciel mógł odpuścić sprawę."""
        return [d for d in dopiski(self.rozmowy, teraz - PAMIEC_SPRAW_S) if red.cos_odpuszcza(d)]

    def _pytania_na_karty(self, db, lista: list[dict], od: float) -> list[dict]:
        """Pytania z raportów, których redaktor nie zabrał na listę, a nikt ich nie rozstrzygnął: każde staje się kartą ze
        zwykłymi przyciskami, więc liczy się na liście i w briefie. `od`: chwila briefu, który je pokazuje."""
        teraz, imiona = self.zegar(), self.imiona()
        znane = [s["karta"] for s in sprawy(db, teraz - PAMIEC_SPRAW_S)]
        # redaktor mógł przepisać kartę własnymi słowami, więc liczy się też pytanie, z którego powstała
        znane += [wyn.karta_z_pytania({"id": r["wpis"], "profil": "", "ts": 0.0}, r["pytanie"], od) for r in db.execute(
            "SELECT wpis, pytanie FROM pytania_kart WHERE at >= ?", (teraz - PAMIEC_SPRAW_S,))]
        polecenia = zlecone(db, teraz - PAMIEC_SPRAW_S, teraz)
        slowa, rutyny, nowe = None, set(), []
        # Jarvo powtarza w głównym briefie pytania agentów, więc jego raport jest ostatni
        for r in sorted(lista, key=lambda r: r["rodzaj"] == GLOWNY):
            # z rutyny liczy się najnowszy raport, a skończone zadania i prace to każde co innego
            starszy = not _osobny(r["rodzaj"]) and (r["profil"], r["rodzaj"]) in rutyny
            rutyny.add((r["profil"], r["rodzaj"]))
            if starszy or not db.execute("SELECT 1 FROM losy WHERE raport_id = ?", (r["id"],)).fetchone():
                continue
            for p in raporty.bez_pytan(r["tekst"])[1]:
                if (not wyn.prosi(p) or any(wyn.na_karcie(k, p, imiona) for k in znane)
                        or any(z["profil"] == r["profil"] and wyn.rozstrzyga(z["pytanie"], z["profil"], p, imiona)
                               for z in polecenia)):
                    continue
                slowa = self._odpuszcza(teraz) if slowa is None else slowa
                karta = wyn.karta_z_pytania(r, p, od)
                # krótkie „Zapłacić 1200 zł?” też jest pytaniem; po terminie albo odpuszczone nie wraca
                if not red.otwarte(karta, teraz) or red.odpuszczone(f"Sprawa {p}", slowa):
                    continue
                znane.append(karta)
                nowe.append({"wpis": r["id"], "pytanie": p, "tez": [], "karta": karta, "z_raportu": True})
        return nowe

    def _brakuje(self, db, teraz: float) -> list[str]:
        """Agenci z codziennym raportem, od których nic nie przyszło w ostatniej dobie. Rutyna rusza co dzień o tej samej
        porze, a pisze kilkanaście minut raz krócej, raz dłużej."""
        return list(dict.fromkeys(r["profil"] for r in db.execute(
            "SELECT profil, COUNT(*) AS ile, MAX(ts) AS ostatni FROM raporty WHERE ts > ?1 - 604800 AND ts <= ?1 "
            f"AND {raporty.BEZ_PRAC} AND (profil != 'jarvo' OR rodzaj = ?2) GROUP BY profil, rodzaj", (teraz, GLOWNY))
            if r["ile"] in CODZIENNIE and r["ostatni"] < teraz - DZIEN_S - 3600))

    def _niepewne(self, db, lista: list[dict], wszystkie: list[dict], teraz: float) -> list[tuple[str, dict]]:
        """Zdania z raportów doby, których nie ma na żadnej karcie ani w poleceniu dla agenta, z profilem agenta."""
        znane = [_opis(s["karta"]) for s in wszystkie] + [r[0] for r in db.execute(
            "SELECT pytanie FROM zlecenia WHERE at >= ?", (teraz - PAMIEC_SPRAW_S,))]
        slowa, out = self._odpuszcza(teraz), []
        for r in lista:
            dawne = [x[0] for x in db.execute("SELECT tekst FROM raporty WHERE profil = ? AND rodzaj = ? AND ts < ? "
                                              "ORDER BY ts DESC LIMIT 6", (r["profil"], r["rodzaj"], r["ts"]))]
            # pytania mają własne karty (`_pytania_na_karty`)
            bez = {**r, "tekst": raporty.bez_pytan(r["tekst"])[0]}
            out += [(r["profil"], {"rodzaj": raporty.grupa_raportu(r["profil"], r["rodzaj"]), "ts": r["ts"], "tekst": t})
                    for t in red.moze_wazne(bez, [], dawne, znane, slowa, teraz)]
        return out

    def _glowny(self, db, w: dict | None) -> dict | None:
        """Główny brief zwykłymi słowami, a gdy modelu jeszcze nie było, sedno słowami Jarva."""
        if w is None:
            return None
        g = stan_json(db, "brief_glowny")
        if g and g.get("wpis") == w["id"]:
            return g
        sedno = raporty.streszczenie(w["tekst"])["sedno"]
        return {"wpis": w["id"], "ts": w["ts"], "zdania": [{"pl": sedno, "en": sedno}] if sedno else [], "plan": []}

    def _uloz_brief(self, db, byl: dict | None, teraz: float) -> dict | None:
        """Skład dzisiejszego briefu; None, gdy jeszcze nie jest gotowy. `byl`: zapisany wcześniej, nierozpoczęty."""
        rano = teraz < granice_dnia(teraz)[0] + GOTOWY_O_S
        glowny = _dzisiejszy_glowny(db, teraz)
        # przed 8:00 bez głównego briefu nie ma czego układać, a pętla pyta co 20 sekund
        if byl is None and glowny is None and rano:
            return None
        wszystkie = self._bez_prac_omp(sprawy(db, teraz - PAMIEC_SPRAW_S))
        lista, brakuje = self._raporty_briefu(db, teraz), self._brakuje(db, teraz)
        nieprzejrzane = {r[0] for r in db.execute(
            "SELECT DISTINCT profil FROM raporty r WHERE ts > ?1 - 86400 AND ts <= ?1 "
            "AND NOT EXISTS (SELECT 1 FROM losy l WHERE l.raport_id = r.id)", (teraz,))}
        komplet = glowny is not None and not brakuje and not nieprzejrzane
        # raz ułożony zostaje, choćby raporty zdążyły się zestarzeć
        if byl is None and (not lista or (rano and not komplet)):
            return None

        def pilna(s):
            t = red.termin_karty(s["karta"], teraz)
            return t is not None and t - teraz <= DZIEN_S
        wierzch = red.kolejnosc([s for s in wszystkie if red.miejsce(s, teraz) == "wierzch"], teraz)
        wierzch.sort(key=lambda s: not pilna(s))         # pilne pytanie prowadzi swojego agenta na początek
        migawki = [_migawka(s, teraz) for s in wierzch]
        na_wierzchu, po_id = {s["id"] for s in wierzch}, {s["id"]: s for s in wszystkie}
        migawki += [k for k in (_karty(byl) if byl else []) if k["id"] not in na_wierzchu
                    and (k["id"] not in po_id or _zostaje(po_id[k["id"]], teraz))]
        niepewne = self._niepewne(db, lista, wszystkie, teraz)
        kolej = list(dict.fromkeys([*(k["profil"] for k in migawki), *(p for p, _ in niepewne)]))
        kolej.sort(key=lambda p: p == "jarvo")           # Jarvo mówi za całość: jego karty stoją tuż przed głównym briefem
        ekrany = []
        for p in kolej:
            karty, np = [k for k in migawki if k["profil"] == p], [v for x, v in niepewne if x == p]
            ekrany.append({"profil": p, "karty": karty, "raporty": _raporty_agenta(lista, p, np, karty), "niepewne": np})
        # „nic ważnego” wolno powiedzieć dopiero o tym, co redaktor przejrzał
        cisi = [p for p in dict.fromkeys(r["profil"] for r in lista)
                if p not in nieprzejrzane and p not in kolej and p != "jarvo"]
        return {"dzien": dzien_iso(teraz), "od": teraz, "ekrany": ekrany, "glowny": self._glowny(db, glowny),
                "cisi": [{"profil": p, "raporty": _raporty_agenta(lista, p, [], [])} for p in cisi], "brakuje": brakuje,
                "krok": None, "koniec": None}

    def _przelicz_brief(self, teraz: float) -> tuple[dict | None, dict | None]:
        """Zapisany dzisiejszy brief i to, jak powinien wyglądać teraz (None, gdy jeszcze nie jest gotowy)."""
        with contextlib.closing(self._do_czytania()) as db:
            byl = brief_z_bazy(db, dzien_iso(teraz), True)
            if byl is None or byl["krok"] is None:
                return byl, self._uloz_brief(db, byl, teraz)
            glowny = self._glowny(db, _dzisiejszy_glowny(db, teraz))
            return byl, {**byl, "glowny": glowny} if glowny else None

    def zapisz_brief(self) -> bool:
        """Układa dzisiejszy brief i od razu go zapisuje. Do „Zaczynamy” skład idzie za nowymi raportami; rozpoczęty jest
        zamrożony i dostaje już tylko główny brief, który może przyjść później. True, gdy coś się zmieniło."""
        teraz = self.zegar()
        byl, nowy = self._przelicz_brief(teraz)
        if nowy and nowy["krok"] is None:
            with contextlib.closing(self._do_czytania()) as db:
                nowe = self._pytania_na_karty(db, self._raporty_briefu(db, teraz), teraz)
            if nowe:
                with self._lock, self._baza() as db:
                    zapisz_pytania(db, nowe, teraz, teraz)
                byl, nowy = self._przelicz_brief(teraz)
        if nowy is None or (byl and json.dumps({**nowy, "od": byl["od"]}) == json.dumps(byl)):
            return False
        with self._lock, self._baza() as db:
            if nowy["krok"] is None:
                return _zapisz_brief(db, nowy)
            db.execute("UPDATE briefy SET glowny = ? WHERE dzien = ?",
                       (json.dumps(nowy["glowny"], ensure_ascii=False), nowy["dzien"]))
            return True

    def jest_dzisiejszy_brief(self) -> bool:
        with self._lock:
            return self._baza().execute("SELECT 1 FROM briefy WHERE dzien = ?",
                                        (dzien_iso(self.zegar()),)).fetchone() is not None

    def _bez_prac_omp(self, wszystkie: list[dict]) -> list[dict]:
        """Bez kart, które powstały z samych końców prac pomocników, zanim te przestały być wpisami."""
        def techniczna(k):
            return bool(k["zrodla"]) and all(z.startswith("praca/") for z in k["zrodla"])
        if not any(techniczna(s["karta"]) for s in wszystkie):
            return wszystkie
        omp = self.profile_omp()
        return [s for s in wszystkie if not (techniczna(s["karta"]) and s["karta"]["profil"] in omp)]

    def _na_rano(self, db, teraz: float):
        """Które sprawy czekają na jutrzejszy brief: przyszły po dzisiejszym i do rana nic im nie grozi. Liczy się tylko
        dzisiejszy, rozpoczęty brief: od północy do nowego na liście i w liczniku stoi wszystko."""
        r = db.execute("SELECT od FROM briefy WHERE dzien = ? AND krok IS NOT NULL", (dzien_iso(teraz),)).fetchone()
        if r is None:
            return lambda s: False
        # Jednorazowe przypomnienie ma dotrzeć o zamówionej porze, także bez własnego terminu w treści.
        przypomnienia = {w[0] for w in db.execute(
            "SELECT id FROM raporty WHERE ts >= ? AND jednorazowa = 1", (granice_dnia(teraz)[0],))}
        return lambda s: (s["stan"] == "otwarta" and _do_rana(s, r[0], teraz)
                          and przypomnienia.isdisjoint(s["karta"]["zrodla"]))

    # ------------------------------------------------------------------------------------------- odczyt briefu
    def _briefy(self, db, teraz: float) -> tuple[dict | None, list[str]]:
        """Briefy dla listy: skrót najnowszego (None, gdy nie było jeszcze żadnego) i dni starszych, których nie przeszedł.
        Lista odświeża się co chwilę, a raporty do czytania i losy pytań daje `brief_z_dnia`, gdy właściciel go otworzy."""
        b = brief_z_bazy(db, dzien_iso(teraz), False)
        if b is None:
            return None, []
        nieprzejrzane = [r[0] for r in db.execute(
            "SELECT dzien FROM briefy WHERE koniec IS NULL AND dzien < ? ORDER BY dzien DESC", (b["dzien"],))]
        ekrany = [{"profil": e["profil"], "karty": [{"id": k["id"], "pytania": k["pytania"]} for k in e["karty"]]}
                  for e in b["ekrany"]]
        return {**{x: b[x] for x in ("dzien", "od", "krok", "koniec", "brakuje")}, "ekrany": ekrany,
                "odpowiedzi": self._odpowiedzi_briefu(db, b["dzien"])}, nieprzejrzane

    def _odpowiedzi_briefu(self, db, dzien: str) -> list[dict]:
        """Co i kiedy właściciel odpowiedział na pytania briefu z tego dnia, z pracą, która po tym ruszyła."""
        return [{"sprawa": r["sprawa"], "pytanie": json.loads(r["tresc"]), "odp": r["odp"], "at": r["at"],
                 "praca": self._praca(db, r["klucz"]) if r["klucz"] else None}
                for r in db.execute("SELECT * FROM briefy_odpowiedzi WHERE dzien = ? ORDER BY at, rowid", (dzien,)).fetchall()]

    def brief_z_dnia(self, dzien: str) -> dict | None:
        """Brief z tego dnia; dzień sprzed zapisywania briefów dostaje go z archiwum raportów. None, gdy nie było żadnego."""
        with self._lock:
            if self._pusto():
                return None
        with contextlib.closing(self._do_czytania()) as db:
            if b := brief_z_bazy(db, dzien, True):
                return self._widok_briefu(db, b)
            b = self._z_archiwum(db, dzien)
            return {**self._widok_briefu(db, b), "archiwum": True} if b else None

    def _z_archiwum(self, db, dzien: str) -> dict | None:
        """To, co zostało po porannym briefie sprzed tabeli `briefy`: główny raport Jarva i raporty rutyn z tego dnia. Kart
        i kroków nikt wtedy nie zapisał, więc ich tu nie ma."""
        try:
            poludnie = red.chwila_lokalna(dt.datetime.fromisoformat(f"{dzien} 12:00"))
        except ValueError:
            return None
        polnoc, koniec = granice_dnia(poludnie)
        w = _dzisiejszy_glowny(db, koniec - 1)
        if w is None:
            return None
        lista = self._raporty_od(db, polnoc, koniec - 1)
        kolej = sorted(dict.fromkeys(r["profil"] for r in lista if r["rodzaj"] != GLOWNY), key=lambda p: p == "jarvo")
        return {"dzien": dzien, "od": koniec - 1, "krok": None, "koniec": None, "cisi": [], "brakuje": [],
                "ekrany": [{"profil": p, "karty": [], "niepewne": [], "raporty": _raporty_agenta(lista, p, [], [])}
                           for p in kolej], "glowny": {"wpis": w["id"], "ts": w["ts"], "zdania": [], "plan": []}}

    def _widok_briefu(self, db, b: dict) -> dict:
        """Brief z raportami do przeczytania, odpowiedziami właściciela i tym, co agenci zrobili po nich albo rozstrzygnęli
        sami."""
        losy = _LosyPytan(self, db, b)
        glowny = losy.raport(b["glowny"]["wpis"]) if b["glowny"] else None
        for e in b["ekrany"] + b["cisi"]:
            e["raporty"] = [r for i in e["raporty"] if (r := losy.raport(i))]
            e.setdefault("niepewne", [])
        if glowny:
            # zdanie o pytaniu, które agent już rozstrzygnął, mówiłoby, że ono dalej czeka
            zamkniete = [p["calosc"] for p in glowny["pytania"] if p["stan"] == "agent"]
            b["glowny"]["zdania"] = [z for z in b["glowny"]["zdania"]
                                     if not any(wyn.zdanie_o_pytaniu(z["pl"], p, losy.imiona) for p in zamkniete)]
            b["glowny"].update(tekst=glowny["tekst"], pytania=glowny["pytania"])
        sami = losy.sami()
        # karta, którą redaktor albo agent zamknął bez odpowiedzi właściciela: przy pytaniu stoi, co wyszło
        for k in _karty(b):
            s = losy.znane.get(k["id"])
            if s and s["stan"] == "zalatwiona" and not any(
                    p["odp"] is not None for p in s["karta"]["pytania"] + s["karta"]["dawne"]):
                k["zamknieta"] = {"at": s["zmieniona"], "wynik": _wynik_karty(s["karta"])}
        z_raportow = [p for e in b["ekrany"] + b["cisi"] for r in e["raporty"] for p in r["pytania"]]
        wszystkie = [*(glowny["pytania"] if glowny else []), *z_raportow]
        pokazane = set()              # odpowiedź agenta na kilka pytań stoi na stronie raz, przy pierwszym z nich
        for p in [*wszystkie, *sami]:
            if p.get("klucz"):
                if p["klucz"] in pokazane:
                    p["praca"] = {**p["praca"], "wynik": ""}
                pokazane.add(p["klucz"])
        # zdanie redaktora „nic nie czeka” obok sprawy, która czeka, jest nieprawdą; surowy tekst Jarva zostaje z dopiskiem
        czeka = any(p["stan"] == "otwarte" for p in wszystkie) or any(losy.czeka_karta(k) for k in _karty(b))
        if czeka and b["glowny"]:
            b["glowny"]["zdania"] = [z for z in b["glowny"]["zdania"]
                                     if not wyn.nic_nie_czeka(z["pl"]) and not wyn.nic_nie_czeka(z["en"])]
            b["glowny"]["mimo_to_czeka"] = wyn.nic_nie_czeka(b["glowny"].get("tekst") or "")
        return {**b, "odpowiedzi": losy.odpowiedzi, "sami": sami}

    # ------------------------------------------------------------------------------------------- przejście
    def krok_briefu(self, dzien: str | None, krok: int, koniec: bool) -> bool:
        """Zapisuje, gdzie właściciel jest w briefie z tego dnia (None: najnowszym); pierwszy krok zamraża skład. Na
        ekranach, które minął, wiadomości bez pytania są przeczytane. False, gdy takiego briefu nie ma."""
        self.zapisz_brief()
        teraz, krok = self.zegar(), max(krok, 0)
        dzis = dzien_iso(teraz)
        with self._lock, self._baza() as db:
            b = brief_z_bazy(db, dzien or dzis, dzien is not None)
            if b is None:
                return False
            if b["koniec"] is not None:
                return True  # spóźniona karta ani ponowienie zapisu nie przesuwają zamkniętego briefu
            # „od” dzisiejszego briefu oddziela to, co właściciel w nim widział, od spraw na jutro
            od = teraz if b["krok"] is None and b["dzien"] == dzis else b["od"]
            db.execute("UPDATE briefy SET krok = ?, od = ?, koniec = COALESCE(koniec, ?) WHERE dzien = ?",
                       (krok, od, teraz if koniec else None, b["dzien"]))
            mijane = b["ekrany"][b["krok"] or 0:len(b["ekrany"]) if koniec else krok]
            minione = {k["id"] for e in mijane for k in e["karty"]}
            for s in sprawy(db, float("inf")):
                k = s["karta"]
                if (s["id"] in minione and s["stan"] == "otwarta" and k["rodzaj"] in ("gotowe", "wiedz")
                        and not k["pytania"]):
                    s["stan"], k["odebrana"], s["zmieniona"] = "zalatwiona", True, teraz
                    zapisz_sprawe(db, s)
                    db.execute("UPDATE sprawy SET obejrzana = ? WHERE id = ?", (teraz, s["id"]))
        return True

    def uloz_glowny(self, pytaj) -> bool:
        """Prosi model o główny brief, gdy dzisiejszy raport Jarva przeszedł już przez redaktora, a jeszcze go nie ma."""
        teraz = self.zegar()
        with self._lock:
            db = self._baza()
            w, gotowy = _dzisiejszy_glowny(db, teraz), stan_json(db, "brief_glowny")
            if (w is None or (gotowy and gotowy.get("wpis") == w["id"])
                    or not db.execute("SELECT 1 FROM losy WHERE raport_id = ?", (w["id"],)).fetchone()):
                return False
            karty = [s["karta"] for s in sprawy(db, teraz) if red.miejsce(s, teraz) == "wierzch"]
        opisy = "\n".join(f"- {k['profil']}: {_opis(k)}" for k in karty)
        tresc = (f"{red.naglowek_dnia(teraz)}\nPORANNY RAPORT JARVA:\n{w['tekst']}\n\n"
                 f"KARTY, KTÓRE JUŻ WIDZIAŁ:\n{opisy}\n")
        agenci = {k["profil"]: "" for k in karty}
        agenci.update((r["cel"], r["nazwa"]) for r in raporty.odczytaj(
            self.rozmowy, "SELECT cel, nazwa FROM rozmowcy WHERE usuniety_at IS NULL"))
        wynik = red.glowny(pytaj(red.SYSTEM_BRIEFU, tresc), f"{w['tekst']}\n{opisy}",
                           dopiski(self.rozmowy, teraz - PAMIEC_SPRAW_S), agenci)
        if wynik is None:
            raise ValueError("główny brief: odpowiedź bez zdań")
        with self._lock, self._baza() as db:
            raporty.zapisz_stan(db, "brief_glowny", json.dumps(
                {"wpis": w["id"], "ts": w["ts"], "zdania": wynik[0], "plan": wynik[1]}, ensure_ascii=False))
        return True


def _wynik_karty(k: dict) -> dict:
    return red.tekst_t(k["zdania"][0]) if k["zdania"] else k["tytul"]


class _LosyPytan:
    """Co się stało z pytaniami z raportów jednego briefu: stoją na karcie, rozstrzygnął je agent, minął termin albo to
    tylko notatka."""

    def __init__(self, archiwum: BriefDnia, db, b: dict):
        self.a, self.db, self.od, self.teraz = archiwum, db, b["od"], archiwum.zegar()
        self.imiona = archiwum.imiona()
        self.znane = {s["id"]: s for s in sprawy(db, 0.0)}
        self.w_briefie = {k["id"]: red.czytaj_karte(k) for k in _karty(b)}
        self.odpowiedzi = archiwum._odpowiedzi_briefu(db, b["dzien"])
        self.zapisane = {(o["sprawa"], o["pytanie"]["pl"]): o for o in self.odpowiedzi}
        self.polecenia = zlecone(db, b["od"] - PAMIEC_SPRAW_S, float("inf"))
        self.karty = {(r["wpis"], r["pytanie"]): r["sprawa"]
                      for r in db.execute("SELECT wpis, pytanie, sprawa FROM pytania_kart")}
        self.uzyte: set[int] = set()                        # polecenia, które stoją już przy pytaniach raportów
        self.przy_raporcie: dict[tuple[str, str], str] = {}

    def raport(self, rid: str) -> dict | None:
        r = self.db.execute("SELECT id, profil, rodzaj, nazwa, ts, tekst, streszczenie, blad FROM raporty WHERE id = ?",
                            (rid,)).fetchone()
        if r is None:
            return None
        try:
            sedno = json.loads(r["streszczenie"] or "{}").get("sedno") or ""
        except ValueError:
            sedno = ""
        bez, tresci = raporty.bez_pytan(r["tekst"])
        wynik = raporty.skrot_wyniku(r["tekst"])
        return {**{x: r[x] for x in ("id", "profil", "rodzaj", "nazwa", "ts")}, "blad": bool(r["blad"]),
                "tekst": raporty.bez_skrotu_wyniku(bez, wynik) if wynik else bez, "sedno": wynik or sedno,
                "pytania": [self._pytanie(rid, r["profil"], r["ts"], t) for t in tresci]}

    def _na_karcie(self, rid: str, tresc: str) -> tuple[int, dict, int | None] | None:
        """(sprawa, karta, numer pytania): karta z tego pytania, choćby redaktor ją potem przepisał, a potem podobna."""
        sid = self.karty.get((rid, tresc))
        if sid is not None and (sid in self.w_briefie or sid in self.znane):
            k = self.w_briefie.get(sid) or self.znane[sid]["karta"]
            return sid, k, wyn.najblizsze(k, tresc)
        return next(((i, k, m[0]) for i, k in self.w_briefie.items() if (m := wyn.na_karcie(k, tresc, self.imiona))), None)

    def _poza_briefem(self, tresc: str):
        return next(((s["id"], s["karta"], m[0]) for s in reversed(self.znane.values())
                     if s["od"] < self.od + PAMIEC_SPRAW_S and s["zmieniona"] > self.od - PAMIEC_SPRAW_S
                     and (m := wyn.na_karcie(s["karta"], tresc, self.imiona))), None)

    def _z_karty(self, sid: int, k: dict, nr: int | None) -> dict | None:
        """Raport i karta muszą pokazać tę samą odpowiedź, także po ponownym otwarciu sprawy."""
        if nr is None:
            return None
        q = (k["pytania"] + k["dawne"])[nr]
        if o := self.zapisane.get((sid, q["pl"])):
            return {**q, "odp": o["odp"], "odp_at": o["at"]}
        if q["odp"] is not None or sid not in self.znane:
            return q
        zywa = self.znane[sid]["karta"]
        return next((x for x in zywa["pytania"] + zywa["dawne"]
                     if x["pl"] == q["pl"] and x["od"] == q["od"] and x["odp"] is not None), q)

    def _pytanie(self, rid: str, profil: str, ts: float, tresc: str) -> dict:
        p = wyn.karta_z_pytania({"id": rid, "profil": profil, "ts": ts}, tresc, ts)["pytania"][0]
        v = {"tresc": red.tekst_t(p), "calosc": tresc, "stan": "bez"}
        if not wyn.prosi(tresc):
            return {**v, "stan": "notatka"}
        na_karcie = self._na_karcie(rid, tresc)
        q = None
        if na_karcie:
            q, sid = self._z_karty(*na_karcie), na_karcie[0]
            zamknieta = sid in self.znane and self.znane[sid]["stan"] == "zalatwiona"
        # z karty bez tego pytania wynika najwyżej, że sprawa jest zamknięta, więc pierwsze jest to, co zrobił agent
        z_pytaniem = q is not None and (q["odp"] is not None or not zamknieta)
        polecenie = next((z for z in reversed(self.polecenia) if z["profil"] == profil
                          and wyn.rozstrzyga(z["pytanie"], profil, tresc, self.imiona)), None)
        oddane = None
        # karta z odpowiedzi na to polecenie już mówi, co wyszło; przy innej karcie polecenie zostaje na swojej liście
        if polecenie and z_pytaniem and self.karty.get((polecenie["klucz"], polecenie["pytanie"])) == na_karcie[0]:
            self.uzyte.add(polecenie["id"])
        elif polecenie and not z_pytaniem:
            self.uzyte.add(polecenie["id"])
            oddane = {**v, **self._z_polecenia(rid, polecenie)}
            if oddane["stan"] != "oddane":
                return oddane
        na_karcie = na_karcie or self._poza_briefem(tresc)
        if na_karcie:
            q, sid = self._z_karty(*na_karcie), na_karcie[0]
            s = self.znane.get(sid)
            if s and s["stan"] == "zalatwiona" and (q is None or q["odp"] is None):
                return {**v, "stan": "zamkniete", "at": s["zmieniona"], "wynik": _wynik_karty(s["karta"])}
            if q is not None:
                return {**v, "stan": "karta", "sprawa": sid, "pytanie": red.tekst_t(q), "odp": q["odp"], "at": q["odp_at"]}
            return oddane or {**v, "stan": "karta", "sprawa": sid}
        if oddane:
            return oddane
        t = wyn.termin_pytania(tresc, ts)
        return {**v, "stan": "termin", "at": t} if t is not None and t < self.teraz else v

    def _z_polecenia(self, rid: str, pierwsze: dict) -> dict:
        z = ostatnie(self.polecenia, pierwsze, self.imiona)
        praca, los = self.a._los_polecenia(self.db, z, self.imiona)
        self.uzyte.add(z["id"])
        klucz = (z["klucz"], z["pytanie"])
        v = {"stan": {"zamkniete": "agent", "bez_wyniku": "oddane"}.get(los["stan"], "otwarte"), "los": los,
             "at": self._czas_rozstrzygniecia(z, praca, los),
             "zasada": z["zasada"], "praca": praca, "klucz": z["klucz"], "sprawa": self.karty.get(klucz)}
        # starszy raport tego agenta pyta o to samo: los stoi przy nowszym
        if self.przy_raporcie.setdefault(klucz, rid) != rid:
            v["powtorka"] = True
        return v

    @staticmethod
    def _czas_rozstrzygniecia(z: dict, praca: dict, los: dict) -> float:
        if los["stan"] == "zamkniete" and praca.get("do"):
            return praca["do"]
        return z["at"]

    def sami(self) -> list[dict]:
        """Polecenia sprzed briefu, których nie ma przy żadnym raporcie. Pytanie zostaje z tamtego dnia, tylko wynik może
        być późniejszy."""
        out = []
        for z in reversed(self.polecenia):
            if not self.od - DZIEN_S < z["at"] <= self.od or z["id"] in self.uzyte:
                continue
            ost = ostatnie(self.polecenia, z, self.imiona)
            if ost["id"] in self.uzyte:
                continue
            self.uzyte.add(ost["id"])
            praca, los = self.a._los_polecenia(self.db, ost, self.imiona)
            out.append({"profil": z["profil"], "pytanie": z["pytanie"], "zasada": z["zasada"],
                        "at": self._czas_rozstrzygniecia(ost, praca, los),
                        "klucz": ost["klucz"], "praca": praca, "los": los})
        return out

    def czeka_karta(self, k: dict) -> bool:
        s = self.znane.get(k["id"])
        if s is None or s["stan"] == "zalatwiona":
            return False
        if k["rodzaj"] == "decyzja":
            return any(p["odp"] is None for p in s["karta"]["pytania"])
        return k["rodzaj"] == "zepsute" and not s["karta"]["odebrana"] and not s["karta"]["praca"]
