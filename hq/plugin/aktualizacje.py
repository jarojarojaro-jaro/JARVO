"""Aktualizacje (`#/aktualizacje`, docs/HQ.md): redaktor układa wpisy agentów w krótką listę spraw, a właściciel załatwia
kartę jednym dotknięciem. Sito, prompt i sprawdzanie odpowiedzi: redaktor.py i sedzia.py; brief: brief_dnia.py.

- **Bieg redaktora** (`redaguj`, wątek `petla`): rusza po CISZA_S ciszy od ostatniego wpisu, najpóźniej CZEKA_MAKS_S po
  najstarszym, a także po wiadomości właściciela, która może dotyczyć sprawy z listy. Model układa karty, kod je sprawdza
  i wytyka błędy najwyżej POPRAWEK razy, potem sędzia (osobne pytanie) sprawdza nowe karty i te, które już stoją. Błąd
  modelu odkłada bieg, a dwa nieudane pod rząd zostawiają karty słowami agentów. Blokada bazy nie trwa w czasie modelu, a
  sprawa, którą właściciel zmienił w tym czasie, zostaje tak, jak ją zostawił.
- **Polecenia** (`do_wyslania`): pytanie, które rozstrzyga zasada właściciela, wraca do agenta, najwyżej ZLECEN_DZIENNIE
  wiadomości w dobie i raz na to samo pytanie. O pieniądzach i kasowaniu nie wychodzi nigdy.
- **Odpowiedź z karty**: jedno żądanie niesie wiadomość do rozmowy agenta i zapis na karcie. Ten sam `klucz` ponowiony po
  błędzie nie robi drugiej wiadomości.
- **Trasy**: `GET /aktualizacje` {w_toku, wierzch, dawno, odlozone, zalatwione, zlecone, ulozone_at, dzis, brief,
  nieprzejrzane, na_rano}, `GET /aktualizacje/{id}/wpisy`, `POST /aktualizacje/{id}` {akcja: odpowiedz | odloz | zalatwione |
  przywroc | wycisz, …}, `POST /aktualizacje/obejrzane`, `GET /aktualizacje/brief/{dzien}` (null bez briefu), `POST
  /aktualizacje/brief` {dzien?, krok, koniec?}.
Testy: tests/test_aktualizacje.py, tests/test_redaktor.py, tests/aktualizacje_chromium.py.
"""

import asyncio
import contextlib
import hashlib
import importlib.util
import json
import math
import os
import re
import secrets
import sqlite3
import subprocess
import sys
import threading
import time
from pathlib import Path
from typing import Callable, NamedTuple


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
sedzia = _modul("sedzia")
bd = _modul("brief_dnia")
DZIEN_S, PAMIEC_SPRAW_S = red.DZIEN_S, bd.PAMIEC_SPRAW_S

# Zwykle 10 do 40 sekund; dłużej tylko wtedy, gdy dostawca milczy i pytanie przechodzi do następnego.
CZAS_MODELU_S = 180
TOKENY = 12_000
CISZA_S = 180.0                 # poranne raporty przychodzą seriami
CZEKA_MAKS_S = 1200.0
PONOW_S = 600.0
POPRAWEK = 2
ZLECEN_DZIENNIE = 6
KROK_PETLI_S = 20.0
KLUCZ = re.compile(r"[A-Za-z0-9_-]{8,80}")
POLECENIE = """[Aktualizacje, nie właściciel] W raporcie zapytałeś właściciela o rzeczy, które według jego zasad \
rozstrzygasz sam:
{pytania}

Nie czekaj na niego: zdecyduj, zrób to albo odpuść, i w następnym raporcie napisz wynik zamiast pytania. Jego nowsze \
decyzje są ważniejsze od tej wiadomości. Zapytaj go tylko przy płatności, zakupie, danych o nim albo czymś, czego nie da \
się cofnąć.

Na samym końcu odpowiedzi dopisz po jednej linii na każde pytanie, dokładnie w jednym z tych kształtów:
WYNIK 1: zrobione
WYNIK 1: odpuszczone
WYNIK 1: w toku | co zostało | RRRR-MM-DD GG:MM
WYNIK 1: nie udało się | co i dlaczego | RRRR-MM-DD GG:MM
WYNIK 1: czeka na właściciela | jaki jeden krok jest jego | RRRR-MM-DD GG:MM
Data to termin sprawy w czasie właściciela; bez terminu ją pomiń. Zrobione jest tylko to, co naprawdę zamknąłeś: \
niewysłany formularz to „nie udało się”, a nie „zrobione”. Gdy piszesz po angielsku, te same linie mają kształt \
RESULT 1: done, dropped, in progress, failed albo waiting for owner."""


def zapytaj_model(system: str, tresc: str) -> str:
    """Model zadań w tle Jarva (ten sam co wiedza): `wiedza/pytanie.py` w Pythonie Hermesa, pytanie przez stdin. RuntimeError,
    gdy nie ma odpowiedzi."""
    app = os.environ.get("JARVO_REPO")
    if not app:
        raise RuntimeError("brak JARVO_REPO")
    env = {k: v for k, v in os.environ.items() if k != "HERMES_YOLO_MODE"}
    try:
        r = subprocess.run([sys.executable, "-X", "utf8", str(Path(app) / "wiedza" / "pytanie.py")], env=env,
                           input=json.dumps({"system": system, "tresc": tresc, "tokeny": TOKENY}), stdout=subprocess.PIPE,
                           stderr=subprocess.DEVNULL, encoding="utf-8", timeout=CZAS_MODELU_S,
                           creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
    except (OSError, subprocess.TimeoutExpired) as e:
        raise RuntimeError(f"model nie odpowiedział ({type(e).__name__})") from e
    if r.returncode or not r.stdout.strip():
        raise RuntimeError(f"model bez odpowiedzi (kod {r.returncode})")
    return r.stdout


def _surowa_karta(w: dict, blad: bool, teraz: float) -> dict | None:
    """Karta bez modelu: pytania i sedno raportu słowami agenta, żeby decyzja, awaria albo przypomnienie nie zniknęły z
    wierzchu. `blad`: bieg się nie udał, choćby treść tego nie mówiła."""
    s = raporty.streszczenie(w["tekst"], blad)
    pytania = [wyn.karta_z_pytania(w, p, teraz)["pytania"][0] for p in s["pytania"] if wyn.prosi(p)][:red.PYTAN_MAKS]
    if pytania:
        rodzaj = "decyzja"
    elif s["stan"] == "problem":
        rodzaj = "zepsute"
    elif w["przypomnienie"] and s["stan"] != "decyzja":
        rodzaj = "wiedz"
    else:
        return None
    return red.nowa_karta(rodzaj, tytul={"pl": s["sedno"], "en": s["sedno"]}, pytania=pytania, profil=w["profil"],
                          zrodla=[w["id"]])


def _ten_sam_widok(a: dict, b: dict) -> bool:
    """Bez nowego źródła samo ponowne zredagowanie tych samych zdań nie zmienia widoku."""
    def widok(k):
        return [k[x] for x in ("rodzaj", "profil", "tytul", "link")] + [
            [red.tekst_t(z) for z in k["zdania"]],
            [{x: p[x] for x in ("pl", "en", "termin", "odp", "po_tak", "powod", "dane", "radzi")} for p in k["pytania"]]]
    return widok(a) == widok(b)


def _tylko_pytania_redaktora(s: dict) -> bool:
    """Karta ma otwarte pytanie i żadne z otwartych nie jest krokiem z polecenia."""
    pyta = [p for p in s["karta"]["pytania"] if p["odp"] is None]
    return bool(pyta) and not any(p["od"] == s["od"] and wyn.krok_z_polecenia(p) for p in pyta)


def _temat_wyciszony(k: dict) -> str:
    """Temat z „Nie pokazuj takich spraw” słowami dla modelu."""
    return f"{k['profil']}: {k['tytul']['pl']}"


class InnePytanie(Exception):
    """Karta nie ma już pytania, które właściciel widział: redaktor zmienił je w międzyczasie."""


class WysylkaKarty(NamedTuple):
    profil: str
    znaczniki: tuple[str, ...]
    potwierdzone: frozenset[str]


class NieaktualnaDecyzja(Exception):
    """Termin, adresat lub odpowiedź zmieniły się od wyświetlenia karty."""


def _znacznik(sprawa: dict, pytanie: dict | None) -> str:
    """Jeden identyfikator na pytanie, niezależnie od karty przeglądarki i od grupowania pytań."""
    k = sprawa["karta"]
    czesc = ([pytanie["pl"], pytanie["od"], pytanie["odp_at"], pytanie["odp"]] if pytanie is not None
             else [k["rodzaj"], k["zrodla"]])
    dane = json.dumps([sprawa["id"], sprawa["od"], czesc], ensure_ascii=False).encode()
    return "aktualizacje:" + hashlib.sha256(dane).hexdigest()


class Aktualizacje(bd.BriefDnia):
    # ------------------------------------------------------------------------------------------- bieg redaktora
    def _ulozone_at(self, db) -> float | None:
        """Kiedy redaktor ostatnio ułożył listę."""
        r = db.execute("SELECT wartosc FROM stan WHERE klucz = 'ulozone_at'").fetchone()
        return float(r[0]) if r else None

    def czeka(self) -> tuple[float, float] | None:
        """Najstarszy i najnowszy wpis, którego redaktor jeszcze nie widział, a bez nich wiadomość właściciela po ostatnim
        ułożeniu, która może rozstrzygać sprawę z listy."""
        with self._lock:
            db = self._baza()
            a, b = db.execute("SELECT MIN(ts), MAX(ts) FROM raporty r WHERE NOT EXISTS "
                              "(SELECT 1 FROM losy l WHERE l.raport_id = r.id)").fetchone()
            if a is not None:
                return a, b
            zywe, ulozone = bd.sprawy(db, float("inf")), self._ulozone_at(db) or 0.0
        od = max(ulozone, self.zegar() - PAMIEC_SPRAW_S)
        slowa = [d for d in bd.dopiski(self.rozmowy, od) if d["ts"] > ulozone] if zywe else []
        nowe = red.pasujace_dopiski(slowa, [], zywe)
        return (nowe[0]["ts"], nowe[-1]["ts"]) if nowe else None

    def _nazwy_agentow(self, agenci: set[str]) -> list[str]:
        return [f"{r['cel']} to {r['nazwa']}" for r in raporty.odczytaj(
            self.rozmowy, "SELECT cel, nazwa FROM rozmowcy WHERE usuniety_at IS NULL ORDER BY cel") if r["cel"] in agenci]

    def _skarbiec(self):
        """Biblioteka skarbca (moduł jarvo_wiedza_lib: wtyczka jarvo-wiedza obok albo repo) i skarbiec; None bez nich."""
        katalog = self.plik.parent.parent / "knowledge"
        if not katalog.is_dir():
            return None
        lib, tu = sys.modules.get("jarvo_wiedza_lib"), Path(__file__).resolve().parent
        if lib is None:
            plik = next((p for p in (tu.parents[1] / "jarvo-wiedza" / "wiedza.py", tu.parents[1] / "wiedza" / "wiedza.py")
                         if p.is_file()), None)
            if plik is None:
                return None
            spec = importlib.util.spec_from_file_location("jarvo_wiedza_lib", plik)
            lib = importlib.util.module_from_spec(spec)
            sys.modules["jarvo_wiedza_lib"] = lib
            try:
                spec.loader.exec_module(lib)
            except BaseException:
                sys.modules.pop("jarvo_wiedza_lib", None)
                raise
        return lib, lib.Skarbiec(katalog, self.plik.parent)

    def _zasady(self, agenci: set[str], teraz: float) -> list[str]:
        """Stałe zasady właściciela: orzeczenia całej floty, Jarva i agentów, o których są wpisy albo sprawy."""
        if (para := self._skarbiec()) is None:
            return []
        lib, sk = para
        pliki = dict.fromkeys(f"orzeczenia/{a.removeprefix('jarvo-')}" for a in ("wszyscy", "jarvo", *sorted(agenci)))
        linie, _, _ = lib.orzeczenia_w_mocy(sk, [(rel, 200) for rel in pliki if sk.istnieje(rel)])
        dzis = raporty.dzien_iso(teraz)
        return list(dict.fromkeys(x for x in (y.removeprefix("- ") for y in linie) if x[:10] <= dzis))

    def _imie_wlasciciela(self) -> str:
        try:
            tekst = (self.plik.parent.parent / "knowledge" / "user" / "USER.md").read_text(encoding="utf-8", errors="replace")
        except OSError:
            return ""
        m = re.search(r"^-\s*(?:Imię / jak się zwracać|Name)\b[^:\n]*:[ \t]*(.*)$", tekst, re.M | re.I)
        t = m[1].strip() if m else ""
        if t.startswith("<") or t.lower().startswith(("nie podan", "not provided", "not specified")):
            return ""
        imie = re.sub(r"[^\w \-]", "", re.split(r"[,(]", t)[0]).strip()[:40]
        return imie.capitalize() if imie.isupper() and len(imie) > 1 else imie

    def _zadania(self, teraz: float) -> list[str]:
        """Zadania z tablicy: stan, agent i tytuł."""
        out = []
        kanban = self.dane / "kanban.db"
        for r in raporty.odczytaj(kanban, "SELECT title, COALESCE(assignee, '') AS kto, status, completed_at FROM tasks t "
                                  f"WHERE created_at <= ? AND created_at >= ? AND {raporty.poza_proba(kanban)} "
                                  "ORDER BY created_at DESC LIMIT 400", (teraz, teraz - 3 * PAMIEC_SPRAW_S)):
            koniec = r["completed_at"]
            stan = (f"zrobione {raporty.dzien_iso(koniec)}" if koniec and koniec <= teraz
                    else {"archived": "zarchiwizowane", "scheduled": "odłożone"}.get(r["status"], "w toku"))
            out.append(f"{stan} · {r['kto']} · {r['title']}")
        return out

    def _przesiej(self, teraz: float) -> dict | None:
        """Sito: powtórki i stare wpisy dostają los od razu, reszta wraca jako wejście dla modelu {wpisy, bledy (id wpisów z
        nieudanych biegów), pelne, sprawy, dopiski, wyciszone, tlo, dawne (wpisy zdań i pytań otwartych spraw: sędzia
        sprawdza stare karty razem z nowymi)}. None, gdy nie ma czego układać."""
        wpisy, bledy, pelne = [], set(), {}
        with self._lock, self._baza() as db:
            # pierwszy bieg po wgraniu układa tylko świeże wpisy, starsze idą od razu do Historii
            db.execute("INSERT OR IGNORE INTO losy (raport_id, los, at) SELECT id, 'reszta', ? FROM raporty WHERE ts < ?",
                       (teraz, teraz - raporty.SWIEZE_S))
            for r in db.execute("SELECT * FROM raporty r WHERE r.ts <= ? AND NOT EXISTS "
                                "(SELECT 1 FROM losy l WHERE l.raport_id = r.id) ORDER BY r.ts", (teraz,)).fetchall():
                w = {**{x: r[x] for x in ("id", "profil", "nazwa", "ts")}, "tekst": red.oczysc(r["tekst"]),
                     "przypomnienie": bool(r["jednorazowa"])}
                poprzednie = self._poprzednie(db, r, w)
                if poprzednie is None:
                    bd.zapisz_los(db, w["id"], "powtorka", None, teraz)
                    continue
                pelne[w["id"]] = red.z_data(w["ts"], w["tekst"])
                # brak skrótu nie jest dowodem powtórki: mogło np. zniknąć ostrzeżenie
                w["tekst"] = (red.nowe_linie(w["tekst"], poprzednie) if poprzednie else None) or w["tekst"]
                if r["blad"]:
                    bledy.add(w["id"])
                wpisy.append(w)
            # Kartę z polecenia zdejmuje wynik, więc redaktor nie może dopisać do niej cudzych pytań. Karta, na której po
            # zdjęciu kroku zostało już tylko pytanie redaktora (płatność), jest znowu jego.
            z_polecen = {r[0] for r in db.execute(
                "SELECT sprawa FROM pytania_kart WHERE wpis IN (SELECT klucz FROM zlecenia)")}
            sprawy = [s for s in bd.sprawy(db, teraz - PAMIEC_SPRAW_S)
                      if s["id"] not in z_polecen or _tylko_pytania_redaktora(s)]
            nowe_id, dawne = {w["id"] for w in wpisy}, {}
            for s in sprawy:
                k = s["karta"]
                for id_ in k["zrodla"]:
                    if id_ not in pelne and (r := db.execute("SELECT ts, tekst FROM raporty WHERE id = ?", (id_,)).fetchone()):
                        pelne[id_] = red.z_data(r["ts"], r["tekst"])
                if s["stan"] == "zalatwiona":
                    continue
                grupy = [x["z"] for x in k["zdania"]] + [p["z"] for p in k["pytania"] if p["odp"] is None]
                # Surowa karta może mieć tylko tytuł. Jej źródło nadal określa rodzaj zadania i autora.
                for z in grupy or [k["zrodla"]]:
                    for id_ in z[:-3:-1]:
                        if id_ not in nowe_id and id_ not in dawne and (r := db.execute(
                                "SELECT id, profil, nazwa, ts, jednorazowa FROM raporty WHERE id = ?", (id_,)).fetchone()):
                            dawne[id_] = {**{x: r[x] for x in ("id", "profil", "nazwa", "ts")}, "tekst": pelne.get(id_, ""),
                                          "przypomnienie": bool(r["jednorazowa"])}
            wyciszone = [r[0] for r in db.execute("SELECT tekst FROM wyciszone ORDER BY at DESC LIMIT 30")]
            ulozone = self._ulozone_at(db) or 0.0
        # reszta czyta inne pliki i trwa dłużej: lista w panelu nie czeka na to
        slowa = [d for d in bd.dopiski(self.rozmowy, teraz - PAMIEC_SPRAW_S) if d["ts"] <= teraz]
        if not wpisy and not red.pasujace_dopiski([d for d in slowa if d["ts"] > ulozone], [], sprawy):
            return None
        agenci = {w["profil"] for w in wpisy} | {s["karta"]["profil"] for s in sprawy if s["stan"] != "zalatwiona"}
        nazwy = self._nazwy_agentow(agenci)
        autorzy = dict(n.split(" to ", 1) for n in nazwy)
        for wpis in wpisy:
            wpis["autor"] = autorzy.get(wpis["profil"], "")
        tlo = {"wlasciciel": self._imie_wlasciciela(), "agenci": nazwy,
               "zasady": red.pasujace_zasady(self._zasady(agenci, teraz), wpisy, sprawy),
               "zadania": red.pasujace_zadania(self._zadania(teraz), wpisy, sprawy)}
        return {"wpisy": wpisy, "bledy": bledy, "pelne": pelne, "sprawy": sprawy, "wyciszone": wyciszone, "tlo": tlo,
                "dopiski": red.pasujace_dopiski(slowa, wpisy, sprawy), "dawne": list(dawne.values())}

    @staticmethod
    def _poprzednie(db, r, w: dict) -> list[str] | None:
        """Wcześniejsze wpisy tego źródła do skrócenia długiego raportu; None, gdy ten jest powtórką."""
        if not w["tekst"]:
            return None
        if r["rodzaj"] == "karta":
            zadanie = r["id"].rpartition("/")[0]
            stary = db.execute("SELECT tekst FROM raporty WHERE rodzaj = 'karta' AND ts < ? AND instr(id, ? || '/') = 1 "
                               "ORDER BY ts DESC LIMIT 1", (r["ts"], zadanie)).fetchone()
            return None if stary and red.oczysc(stary[0]) == w["tekst"] else []
        if w["przypomnienie"] or r["rodzaj"] in ("praca", raporty.RODZAJ_GLOWNY):
            return []
        stare = db.execute("SELECT tekst, blad FROM raporty WHERE profil = ? AND rodzaj = ? AND sesja IS ? AND (ts, id) < (?, ?) "
                           "ORDER BY ts DESC, id DESC LIMIT ?",
                           (r["profil"], r["rodzaj"], r["sesja"], r["ts"], r["id"], red.POPRZEDNICH)).fetchall()
        if stare and r["sesja"] is None and stare[0]["blad"] == r["blad"] and raporty.ten_sam_wynik(
                red.oczysc(stare[0]["tekst"]), w["tekst"]):
            return None
        return [red.oczysc(x["tekst"]) for x in stare] if red.za_dlugi_wpis(w["tekst"]) else []

    @staticmethod
    def _uloz(w: dict, teraz: float, pytaj: Callable[[str, str], str]):
        """Karty z nowych wpisów, po sprawdzeniu przez kod i najwyżej POPRAWEK poprawkach modelu."""
        pytanie = red.pytanie(teraz, w["wpisy"], w["sprawy"], w["dopiski"], w["wyciszone"], w["tlo"])

        def przyjmij(o):
            wynik = red.przyjmij(o, teraz, w["wpisy"], w["pelne"], w["sprawy"], w["dopiski"], w["tlo"]["zasady"])
            for _, k in wynik.karty:
                wyn.popraw_jednostki(k, [w["pelne"][z] for z in k["zrodla"] if z in w["pelne"]])
            # Symulowany wynik nie jest zarobkiem. Wcześniejsza symulacja nie wycisza innych raportów agenta.
            wynik.karty = [[nr, k] for nr, k in wynik.karty if k["rodzaj"] not in ("wiedz", "gotowe")
                           or not (red.NA_NIBY.search(red.tekst_karty(k)) or all(
                               red.TRYB_PAPIER.search(w["pelne"].get(z, "")) for z in k["zrodla"]))]
            return wynik, red.uwagi(o, teraz, wynik, w["sprawy"], w["wpisy"])

        def zgubione(x):
            return red.nie_do_pominiecia(x, w["sprawy"], w["wpisy"])

        o = pytaj(red.SYSTEM, pytanie)
        try:
            wynik, uwagi = przyjmij(o)
        except ValueError:                      # zepsuty JSON zdarza się raz na kilkadziesiąt odpowiedzi
            o = pytaj(red.SYSTEM, pytanie)
            wynik, uwagi = przyjmij(o)
        pytane = [(i, p) for i, x in enumerate(w["wpisy"], 1) for p in raporty.bez_pytan(x["tekst"])[1]]
        for runda in range(POPRAWEK):
            do_modelu = [*uwagi, *red.oddane(wynik), *red.juz_podane(wynik, w["dopiski"]),
                         *(zgubione(wynik) if runda else red.pominiete(pytane, wynik, w["sprawy"], w["wpisy"]))]
            if not do_modelu:
                break
            try:
                nowa = pytaj(red.SYSTEM, red.poprawka(pytanie, o, do_modelu))
                lepszy, zostalo = przyjmij(nowa)
            except (RuntimeError, ValueError):
                continue        # bez odpowiedzi albo zepsuty JSON: druga próba, bo bez poprawki ginie na przykład przypomnienie
            # poprawka, która łamie więcej zasad, nie psuje poprzedniej odpowiedzi, ale zgubione pytanie o pieniądze jest
            # gorsze od każdej uwagi do stylu
            if (len(zgubione(lepszy)), len(zostalo)) > (len(zgubione(wynik)), len(uwagi)):
                break
            wynik, uwagi, o = lepszy, zostalo, nowa
        return wynik

    @staticmethod
    def _osadz(w: dict, wynik, teraz: float, pytaj: Callable[[str, str], str] | None) -> list[tuple[int, dict]]:
        """Sędzia nad nowymi kartami i tymi, które już stoją. Zwraca stare karty, z których coś zdjął."""
        def bez_odpuszczonych(k):
            return red.bez_odpuszczonych(k, w["dopiski"], [w["pelne"][z] for z in k["zrodla"] if z in w["pelne"]])

        nowe, pary, wynik.karty = [], wynik.karty, []
        ruszone = {id_ for id_, _ in wynik.zamkniete} | {id_ for id_, _ in pary if id_ is not None}
        stare = []
        for s in w["sprawy"]:
            if s["id"] in ruszone or red.miejsce(s, teraz) not in ("wierzch", "dawno"):
                continue
            k = red.aktualna(s["karta"], teraz)
            if k is None:
                continue
            # zadanie, które po awarii oddało normalny raport, działa: bez pytania modelu
            if red.awaria_minela(k, [x for x in w["dawne"] if x["id"] in k["zrodla"]], w["wpisy"]):
                wynik.zamkniete.append((s["id"], "zalatwiona"))
                continue
            # pytanie, na które już odpowiedział, za chwilę zejdzie z karty, a agent ma dostać tę odpowiedź
            wynik.zlecenia += red.znane_fakty(k, w["dopiski"])
            po = bez_odpuszczonych(k)
            if po is None:       # sprawa, którą właściciel odpuścił po imieniu, nie czeka na zdanie modelu
                wynik.zamkniete.append((s["id"], "zalatwiona"))
            else:
                stare.append((s["id"], k, po))
        for id_, k in pary:
            tytul, k = k["tytul"]["pl"], red.aktualna(k, teraz)
            if k is None:
                wynik.odrzucone.append(f"po terminie: {tytul}")
                continue
            wynik.zlecenia += red.znane_fakty(k, w["dopiski"])
            k = bez_odpuszczonych(k)
            if k is None:
                wynik.odrzucone.append(f"odpuścił to: {tytul}")
                wynik.zamkniete += [(id_, "zalatwiona")] if id_ is not None else []
            else:
                nowe.append((id_, k))
        wynik.zlecenia = [z for z in wynik.zlecenia if not red.odpuszczone(z["pytanie"], w["dopiski"])]
        if pytaj is None:       # bez modelu nadal obowiązują decyzje właściciela
            wynik.karty = nowe
            return [(nr, po) for nr, k, po in stare if po != k]
        if not nowe and not stare:
            return []
        wpisy = [{**x, "tekst": w["pelne"].get(x["id"], "")} for x in w["wpisy"] + w["dawne"]]
        zamowione = {x["id"] for x in wpisy if x["przypomnienie"]}
        karty = [(k, not zamowione.isdisjoint(k["zrodla"])) for k in [*(k for _, k in nowe), *(k for _, _, k in stare)]]
        pytanie = sedzia.pytanie(teraz, karty, wpisy, w["dopiski"], w["tlo"])

        def zastosuj(o, utrzymane=frozenset()):
            return sedzia.zastosuj(o, karty, wpisy, w["dopiski"], w["tlo"], utrzymane)

        def raz():
            for ostatnia in (False, True):
                try:
                    o = pytaj(sedzia.SYSTEM, pytanie)
                    return zastosuj(o), o
                except (RuntimeError, ValueError):
                    if ostatnia:
                        raise

        oceny, odpowiedz = raz()
        # zdjęcie to możliwa zgubiona sprawa, więc schodzi dopiero, gdy drugi sędzia zdejmie to samo
        if any(o["zdjete"] for o in oceny):
            utrzymane = sedzia.niezgodne(oceny, raz()[0])
            if utrzymane:
                wynik.odrzucone.append(f"sędziowie niezgodni, zostaje: {sorted(utrzymane)}")
                oceny = zastosuj(odpowiedz, utrzymane)
        for (id_, _), o in zip(nowe, oceny):
            if o["karta"] is not None:
                wynik.karty.append([id_, o["karta"]])
            elif id_ is not None:
                wynik.zamkniete.append((id_, "zalatwiona"))
        poprawione = []
        for (id_, stara, _), o in zip(stare, oceny[len(nowe):]):
            if o["karta"] is None:
                wynik.zamkniete.append((id_, "zalatwiona"))
            elif o["karta"] != stara:
                poprawione.append((id_, o["karta"]))
        for o in oceny:
            wynik.zlecenia += o["zlecenia"]
            wynik.odrzucone += [f"sędzia: {p}" for p in o["powody"]]
        return poprawione

    def redaguj(self, ostatnia_proba: bool, pytaj: Callable[[str, str], str], log: Callable[[str], None]) -> str | None:
        """Jeden bieg redaktora. `pytaj(system, treść)` woła model i rzuca RuntimeError albo ValueError. Zwraca opis błędu
        modelu: przy pierwszym nic nie zapisuje, przy `ostatnia_proba` karty powstają słowami agentów."""
        teraz = self.zegar()
        w = self._przesiej(teraz)
        if w is None:
            return None
        blad, wynik, poprawione = None, red.nowy_wynik(), []
        surowe = {x["id"]: k for x in w["wpisy"] if (k := _surowa_karta(x, x["id"] in w["bledy"], teraz))}
        zamowione = [x["id"] for x in w["wpisy"] if x["przypomnienie"] and x["id"] in surowe]
        try:
            if w["wpisy"]:
                wynik = self._uloz(w, teraz, pytaj)
            wynik.karty += [[None, surowe[i]] for i in zamowione if not any(i in k["zrodla"] for _, k in wynik.karty)]
            self._zgubione_pytania(w, wynik, teraz)
            poprawione = self._osadz(w, wynik, teraz, pytaj)
        except (RuntimeError, ValueError) as e:
            blad = str(e) or type(e).__name__
            if not ostatnia_proba or not w["wpisy"]:
                return blad
            wynik = red.nowy_wynik()
            for i, karta in surowe.items():
                if i in zamowione:
                    wynik.karty.append([None, karta])
                else:
                    red.dodaj_karte(wynik, karta, None, w["sprawy"], teraz)
            poprawione = self._osadz(w, wynik, teraz, None)
        wynik.zlecenia = [z for z in wynik.zlecenia if red.zlecenie_dozwolone(z, w["pelne"])]
        for o in wynik.odrzucone:
            log(f"jarvo-hq: redaktor odrzucił: {self.utajnij(o)}")
        self._zapisz_wynik(w, wynik, poprawione, teraz, osadzone=blad is None)
        return blad

    def _zgubione_pytania(self, w: dict, wynik, teraz: float) -> None:
        """Chronione pytanie, którego model mimo poprawek nie wziął na żadną kartę, staje na niej słowami agenta. O
        odpuszczonym i po terminie rozstrzyga dalszy bieg."""
        imiona = self.imiona()
        # Jarvo powtarza w głównym briefie pytania agentów, a odpowiedź ma pójść do tego, kto pytał
        for x in sorted(w["wpisy"], key=lambda x: f"/{raporty.RODZAJ_GLOWNY}/" in x["id"]):
            pytania = raporty.bez_pytan(x["tekst"])[1]
            # Zakres reguły sprawdzamy także dla pytań spoza listy decyzji. Przywracamy tylko dosłowne pytanie agenta.
            pytania.extend(q for id_, q in wynik.bez_zasady if id_ == x["id"] and q and q in x["tekst"] and q not in pytania)
            for p in pytania:
                znane = [k for _, k in wynik.karty] + [s["karta"] for s in w["sprawy"]]
                if (wyn.prosi(p) and (red.chronione("", p) or (x["id"], p) in wynik.bez_zasady)
                        and not any(wyn.na_karcie(k, p, imiona) for k in znane)):
                    red.dodaj_karte(wynik, wyn.karta_z_pytania(x, p, teraz), None, w["sprawy"], teraz)

    @staticmethod
    def _te_same_zrodla(db, stara: dict, nowa: dict) -> bool:
        """Nowy identyfikator może być kopią ostatniego źródła z drugiej rutyny, ale nie wystarczy do tego ten sam tytuł
        karty."""
        for id_ in nowa["zrodla"]:
            if id_ in stara["zrodla"]:
                continue
            r = db.execute("SELECT a.tekst, b.tekst FROM raporty a JOIN raporty b ON a.profil = b.profil AND a.sesja IS b.sesja "
                           "AND a.blad = b.blad WHERE a.id = ? AND b.id = ? AND NOT b.jednorazowa",
                           (stara["zrodla"][-1] if stara["zrodla"] else "", id_)).fetchone()
            if r is None or not raporty.ten_sam_wynik(r[0], r[1]):
                return False
        return True

    def _zapisz_wynik(self, w: dict, wynik, poprawione: list[tuple[int, dict]], teraz: float, *, osadzone: bool) -> None:
        """`poprawione`: karty, z których sędzia zdjął część; nie wracają przez to na górę jako nowe."""
        nowe_id = {x["id"] for x in w["wpisy"]}
        nazwy, imiona = [a.partition(" to ")[2] for a in w["tlo"]["agenci"]], self.imiona()
        with self._lock, self._baza() as db:
            for id_ in nowe_id:
                bd.zapisz_los(db, id_, "reszta", None, teraz)
            w_bazie = {s["id"]: s for s in bd.sprawy(db, teraz - PAMIEC_SPRAW_S)}
            # Sprawa, którą właściciel zmienił w czasie pracy modelu (odpowiedział, zlecił naprawę, odłożył, wyciszył): model
            # jej nowego stanu nie widział, więc zostaje tak, jak ją zostawił, a jej wpisy czekają na następny bieg.
            ruszone = {s["id"] for s in w["sprawy"] if s["id"] in w_bazie and any(
                w_bazie[s["id"]][x] != s[x] for x in ("zmieniona", "stan", "karta"))}
            jeszcze_raz = set()
            for nr, karta in wynik.karty:
                if nr in ruszone:
                    jeszcze_raz |= nowe_id & set(karta["zrodla"])
                    continue
                red.wygladz(karta, nazwy)
                s = w_bazie.get(nr)
                if s and _ten_sam_widok(s["karta"], karta) and self._te_same_zrodla(db, s["karta"], karta):
                    db.executemany("UPDATE losy SET los = 'powtorka', sprawa = ? WHERE raport_id = ? AND los = 'reszta'",
                                   [(nr, z) for z in karta["zrodla"] if z in nowe_id])
                    continue
                if s:
                    stan = red.stan_po_karcie(s, karta)
                    wrocila = stan == "otwarta" and s["stan"] != "otwarta"
                    sprawa = {**s, "stan": stan, "karta": karta, "od": teraz if wrocila else s["od"], "zmieniona": teraz}
                else:
                    sprawa = bd.nowa_sprawa(karta, teraz)
                sid = bd.zapisz_sprawe(db, sprawa)
                for z in karta["zrodla"]:
                    if z in nowe_id:
                        bd.zapisz_los(db, z, "sprawa", sid, teraz)
            for sid, karta in poprawione:
                if sid in w_bazie and sid not in ruszone:
                    bd.zapisz_sprawe(db, {**w_bazie[sid], "karta": karta})
            for x in w["wpisy"]:
                if f"/{raporty.RODZAJ_GLOWNY}/" in x["id"]:
                    pelny = db.execute("SELECT id, profil, ts, tekst FROM raporty WHERE id = ?", (x["id"],)).fetchone()
                    bd.przejmij_przeniesione(db, dict(pelny), imiona, teraz)
            for z in wynik.zlecenia:
                # na pytanie z ruszonej sprawy właściciel mógł właśnie odpowiedzieć „Nie”
                if any(not set(z["zrodla"]).isdisjoint(w_bazie[sid]["karta"]["zrodla"]) for sid in ruszone):
                    continue
                self._zapisz_zlecenie(db, w, z, imiona, teraz)
            # na końcu: raport zbiorczy mógł wejść też na inną, nieruszoną kartę
            db.executemany("DELETE FROM losy WHERE raport_id = ?", [(x,) for x in jeszcze_raz])
            db.executemany("UPDATE sprawy SET stan = ?, zmieniona = ?, odlozona_do = NULL WHERE id = ? "
                           "AND (stan = 'otwarta' OR (stan = 'odlozona' AND odlozona_do <= ?))",
                           [(stan, teraz, sid, teraz) for sid, stan in wynik.zamkniete if sid not in ruszone])
            # Surowe karty rozliczają raporty, ale nie dopiski, których sędzia jeszcze nie ocenił.
            if osadzone:
                raporty.zapisz_stan(db, "ulozone_at", repr(teraz))

    @staticmethod
    def _zapisz_zlecenie(db, w: dict, z: dict, imiona: list[str], teraz: float) -> None:
        zasady, slowa = w["tlo"]["zasady"], w["dopiski"]
        if z["slowa"] and z["slowa"] <= len(slowa):
            d = slowa[z["slowa"] - 1]
            zasada = f"Już odpowiedział {raporty.dzien_iso(d['ts'])}: „{d['tekst'][:400].strip()}”"
        elif 1 <= z["zasada"] <= len(zasady):
            zasada = f"Zasada właściciela: „{zasady[z['zasada'] - 1]}”"
        else:
            return
        db.executemany("UPDATE losy SET los = 'zlecenie', at = ? WHERE raport_id = ? AND los = 'reszta'",
                       [(teraz, x) for x in z["zrodla"]])
        dane = [r[0] for r in db.execute("SELECT pytanie FROM zlecenia WHERE profil = ? AND at >= ?",
                                         (z["profil"], teraz - PAMIEC_SPRAW_S))]
        if not wyn.juz_zlecone(z["pytanie"], dane, z["profil"], imiona):
            db.execute("INSERT INTO zlecenia (profil, pytanie, zasada, at, klucz) VALUES (?, ?, ?, ?, ?)",
                       (z["profil"], z["pytanie"], zasada, teraz, f"akt-{secrets.token_hex(16)}"))

    # ------------------------------------------------------------------------------------------- polecenia dla agentów
    def do_wyslania(self) -> list[dict]:
        """Polecenia dla agentów, których panel jeszcze nie wysłał, po jednym na agenta: {agent, tekst, klucz, zlecenia}."""
        od, out = self.zegar() - DZIEN_S, {}
        with self._lock, self._baza() as db:
            dzis = db.execute("SELECT COUNT(DISTINCT klucz) FROM zlecenia WHERE wyslane >= ?", (od,)).fetchone()[0]
            limit = ZLECEN_DZIENNIE - dzis
            if limit <= 0:
                return []
            # Po przerwaniu między rozmową a pokwitowaniem ponawiamy dokładnie tę samą
            # wiadomość. Kolejne pytania tego agenta dostaną osobny klucz i numerację.
            ponow = {}
            for klucz, dane in db.execute("SELECT klucz, wartosc FROM stan WHERE klucz GLOB 'wysylka:*'").fetchall():
                at, p = json.loads(dane)
                if at >= od:
                    ponow[p["agent"]] = p
                else:
                    db.execute("DELETE FROM stan WHERE klucz = ?", (klucz,))
            ostatnie = {}
            for r in db.execute("SELECT id, profil, pytanie, zasada, klucz, at FROM zlecenia WHERE wyslane IS NULL AND at >= ? "
                                "ORDER BY id", (od,)):
                agent = r["profil"]
                if agent not in out and len(out) >= limit:
                    continue
                if agent in ponow:
                    out[agent] = ponow[agent]
                    continue
                p = out.setdefault(agent, {"agent": agent, "tekst": "", "klucz": r["klucz"], "zlecenia": []})
                p["zlecenia"].append(r["id"])
                ostatnie[agent] = r["at"]
                # po tym numerze panel czyta linię „WYNIK n: …”
                p["tekst"] += f"\n{len(p['zlecenia'])}. Pytanie: „{r['pytanie']}”\n   {r['zasada']}"
            for agent, at in ostatnie.items():
                p = out[agent]
                p["tekst"] = POLECENIE.format(pytania=p["tekst"])
                raporty.zapisz_stan(db, "wysylka:" + agent, json.dumps([at, p], ensure_ascii=False))
        return list(out.values())

    def wyslane(self, p: dict) -> None:
        with self._lock, self._baza() as db:
            db.executemany("UPDATE zlecenia SET wyslane = ?, klucz = ? WHERE id = ? AND wyslane IS NULL",
                           [(self.zegar(), p["klucz"], x) for x in p["zlecenia"]])
            db.execute("DELETE FROM stan WHERE klucz = ? AND json_extract(wartosc, '$[1].klucz') = ?",
                       ("wysylka:" + p["agent"], p["klucz"]))

    # ------------------------------------------------------------------------------------------- lista
    def aktualizacje(self) -> dict:
        """Lista dla widoku: sprawy według miejsca, od najważniejszej. Wszystko z jednej migawki, bez zapisu: brief układa
        pętla redaktora i pierwszy krok właściciela."""
        teraz = self.zegar()
        with contextlib.closing(self._do_czytania()) as db:
            brief, nieprzejrzane = self._briefy(db, teraz)
            wszystkie, czeka = self._bez_prac_omp(bd.sprawy(db, teraz - PAMIEC_SPRAW_S)), self._na_rano(db, teraz)
            na_rano = sum(map(czeka, wszystkie))
            grupy = {m: [] for m in ("w_toku", "wierzch", "dawno", "odlozone", "historia")}
            for s in wszystkie:
                if not czeka(s):
                    grupy[red.miejsce(s, teraz)].append(s)
            wynik = {m: red.kolejnosc(l, teraz) for m, l in grupy.items()}
            wynik["zalatwione"] = sorted(wynik.pop("historia"), key=lambda s: -s["zmieniona"])[:30]
            wynik["wierzch"], ponad = red.nadmiar(wynik["wierzch"], teraz)
            wynik["dawno"] = ponad + wynik["dawno"]
            wynik = {m: [self._widok_sprawy(db, s, teraz) for s in l] for m, l in wynik.items()}
            razem, powtorki = db.execute(
                "SELECT COUNT(*), COALESCE(SUM(l.los = 'powtorka'), 0) FROM raporty r LEFT JOIN losy l ON l.raport_id = r.id "
                "WHERE r.ts >= ? AND r.ts <= ? AND NOT (r.rodzaj = 'praca' AND r.profil IN (SELECT value FROM json_each(?)))",
                (raporty.granice_dnia(teraz)[0], teraz, json.dumps(self.profile_omp()))).fetchone()
            return {**wynik, "zlecone": self._zlecone_na_liste(db, teraz), "ulozone_at": self._ulozone_at(db), "brief": brief,
                    "nieprzejrzane": nieprzejrzane, "na_rano": na_rano, "dzis": {"wpisy": razem, "powtorki": powtorki}}

    def _widok_sprawy(self, db, s: dict, teraz: float) -> dict:
        k = dict(s["karta"])
        # numer pytania to jego miejsce w zapisanej karcie, więc widok ukrywa tylko zdania po terminie
        if s["stan"] == "otwarta" and (a := red.aktualna(k, teraz)):
            k["tytul"], k["zdania"] = a["tytul"], a["zdania"]
        zrodla = [r for z in k["zrodla"] if (r := db.execute(
            "SELECT id, profil, rodzaj, nazwa, ts, tekst FROM raporty WHERE id = ?", (z,)).fetchone())]
        teksty = [r["tekst"] for r in zrodla]
        k["pytania"] = [{**p, "link": l} if (l := red.link_pytania(p, teksty)) else p for p in k["pytania"]]
        if not k["odebrana"] and red.pracuje(k, teraz) and red.miejsce(s, teraz) in ("w_toku", "wierzch", "dawno"):
            k["prace"] = [self._praca(db, p["klucz"]) for p in k["praca"]]
        return {**k, **{x: s[x] for x in ("id", "stan", "od", "zmieniona", "odlozona_do")},
                "nowa": s["zmieniona"] > s["obejrzana"], "wraca": red.przywrocona(s, teraz) is not None,
                "wpisy": [{x: r[x] for x in ("id", "profil", "rodzaj", "nazwa", "ts")} for r in zrodla]}

    def _nieprzeczytane(self, db) -> int:
        """Nowe karty na wierzchu, których właściciel jeszcze nie widział."""
        teraz = self.zegar()
        czeka = self._na_rano(db, teraz)
        wierzch, _ = red.nadmiar([s for s in self._bez_prac_omp(bd.sprawy(db, teraz - PAMIEC_SPRAW_S))
                                  if not czeka(s) and red.miejsce(s, teraz) == "wierzch"], teraz)
        return sum(s["zmieniona"] > s["obejrzana"] for s in wierzch)

    def obejrzane(self, karty: list) -> dict:
        """Potwierdzenie dotyczy tylko wersji kart wyświetlonych w przeglądarce, nawet po ponowieniu."""
        with self._lock, self._baza() as db:
            db.executemany("UPDATE sprawy SET obejrzana = zmieniona WHERE id = ? AND zmieniona = ? "
                           "AND obejrzana < zmieniona", karty)
        return self.licznik()

    def wpisy_sprawy(self, id_: int) -> list[dict] | None:
        """Pełne wpisy, z których powstała sprawa, od najnowszego."""
        with self._lock:
            db = self._baza()
            r = db.execute("SELECT karta FROM sprawy WHERE id = ?", (id_,)).fetchone()
            if r is None:
                return None
            return [raporty.do_widoku(w, float("inf")) for z in reversed(red.czytaj_karte(r[0])["zrodla"])
                    for w in self._wiersze(db, f"{raporty.WYBOR} WHERE id = ?", (z,))]

    # ------------------------------------------------------------------------------------------- odpowiedź właściciela
    def _sprawa(self, db, id_: int, zmiana: dict) -> dict:
        """Sprawa, która przyjmie tę zmianę. LookupError bez sprawy, InnePytanie, gdy karta nie ma już takich pytań."""
        s = next((s for s in bd.sprawy(db, 0.0) if s["id"] == id_), None)
        if s is None:
            raise LookupError(id_)
        if self._byla(s, zmiana):
            return s
        k = s["karta"]
        if zmiana["akcja"] == "odpowiedz":
            pytania = {p["pl"]: p for p in k["pytania"]}
            if not set(zmiana["pytanie"]) <= pytania.keys():
                raise InnePytanie
            if zmiana.get("klucz"):
                teraz = self.zegar()
                for i, tekst in enumerate(zmiana["pytanie"]):
                    p = pytania[tekst]
                    if p["termin"] is not None and p["termin"] < teraz:
                        raise NieaktualnaDecyzja
                    if "widziane" in zmiana:
                        if zmiana["widziane"][i] != [p["od"], p["en"], p["termin"], p["odp"], p["odp_at"]]:
                            raise NieaktualnaDecyzja
                    elif p["odp"] is not None:
                        raise NieaktualnaDecyzja
                    if p["odp"] == zmiana["odp"] or (s["stan"] == "zalatwiona" and p["odp"] is None):
                        raise NieaktualnaDecyzja
        elif zmiana.get("klucz") and s["stan"] == "zalatwiona":
            raise NieaktualnaDecyzja
        return s

    @staticmethod
    def _byla(s: dict, zmiana: dict) -> bool:
        """Powtórzone żądanie: odpowiedź z tym kluczem jest już na karcie."""
        klucz = zmiana.get("klucz")
        return klucz is not None and any(p["klucz"] == klucz for p in s["karta"]["praca"])

    def przygotuj_wysylke(self, id_: int, zmiana: dict, angielski: bool) -> tuple[str, WysylkaKarty]:
        """Treść cytatu i adresata ustalamy z tego samego odczytu karty."""
        with self._lock:
            db = self._baza()
            s = self._sprawa(db, id_, zmiana)
            k = s["karta"]
            pytane = [p for p in k["pytania"] if p["pl"] in zmiana.get("pytanie", ())]
            karta = WysylkaKarty(k["profil"], tuple(_znacznik(s, p) for p in pytane or [None]),
                                 frozenset(x["klucz"] for x in k["praca"]))
            return self.cytat_briefu(db, id_, k, zmiana, angielski), karta

    def cytat_briefu(self, db, id_: int, k: dict, zmiana: dict, angielski: bool) -> str:
        """Numer porannego pytania dla tabeli decyzji w skarbcu, bez numeru przy innych kartach."""
        tresci = zmiana.get("pytanie") or []
        pytane = {**k, "zdania": [], "dawne": [], "pytania": [p for p in k["pytania"] if p["pl"] in tresci]}
        if len(tresci) != 1:                 # jedna odpowiedź na kilka pytań nie należy do jednego wiersza tabeli
            return ""
        z_karty = {(r["wpis"], r["pytanie"]) for r in db.execute(
            "SELECT wpis, pytanie FROM pytania_kart WHERE sprawa = ?", (id_,))}
        for z in reversed(k["zrodla"]):
            r = db.execute("SELECT ts, tekst FROM raporty WHERE id = ? AND rodzaj = ? AND profil = 'jarvo'",
                           (z, raporty.RODZAJ_GLOWNY)).fetchone()
            numer = raporty.numer_pytania(r["tekst"], lambda t, z=z: ((z, t) in z_karty and len(k["pytania"]) == 1)
                                          or wyn.na_karcie(pytane, t, []) is not None) if r else None
            if numer:
                return f"> {'Morning' if angielski else 'Poranny'} brief {numer} · {red.chwila(r['ts'])}\n"
        return ""

    def zmien_sprawe(self, id_: int, zmiana: dict) -> None:
        teraz = self.zegar()
        with self._lock, self._baza() as db:
            s = self._sprawa(db, id_, zmiana)
            if self._byla(s, zmiana):
                return
            k, akcja, klucz, s["odlozona_do"] = s["karta"], zmiana["akcja"], zmiana.get("klucz"), None
            if klucz and akcja in ("odpowiedz", "zalatwione"):
                k["praca"].append({"klucz": klucz, "at": teraz})
            if akcja == "odpowiedz":
                for p in k["pytania"]:
                    if p["pl"] in zmiana["pytanie"]:
                        p["odp"], p["odp_at"] = zmiana["odp"], None if zmiana["odp"] is None else teraz
                k["odebrana"] = False
                # pytania po terminie widok nie pokazuje, więc nie czeka na nie też sprawa
                s["stan"] = ("zalatwiona" if any(p["odp"] is not None for p in k["pytania"]) and not red.otwarte(k, teraz)
                             else "otwarta")
            elif akcja == "odloz":
                s["stan"], s["odlozona_do"] = "odlozona", zmiana["do"]
            elif akcja == "przywroc":
                s = red.przywrocona(s, teraz) or s
                db.execute("DELETE FROM wyciszone WHERE tekst = ?", (_temat_wyciszony(k),))
            else:                               # zalatwione i wycisz; z kluczem „Napraw to”: polecenie poszło do agenta
                s["stan"], k["odebrana"] = "zalatwiona", klucz is None
                if akcja == "wycisz":
                    db.execute("INSERT INTO wyciszone (tekst, at) VALUES (?, ?)", (_temat_wyciszony(k), teraz))
            s["zmieniona"] = teraz
            bd.zapisz_sprawe(db, s)
            if akcja == "odpowiedz":
                bd.zapisz_odpowiedzi(db, s, zmiana, teraz)
            db.execute("UPDATE sprawy SET obejrzana = ? WHERE id = ?", (teraz, id_))


def czytaj_zmiane(cialo: bytes) -> dict:
    """Sprawdzone ciało `POST /aktualizacje/{id}`; ValueError, gdy czegoś brakuje. `pytanie`: treść pytań, na które
    odpowiada naraz (miejsce na karcie zmienia się, gdy redaktor ją przepisze), `odp`: null cofa."""
    d = json.loads(cialo or b"{}")
    akcja = d.get("akcja") if isinstance(d, dict) else None
    if akcja not in ("odpowiedz", "odloz", "zalatwione", "przywroc", "wycisz"):
        raise ValueError
    out = {"akcja": akcja}
    if akcja == "odpowiedz":
        pytania, odp = d.get("pytanie"), d.get("odp")
        if not isinstance(pytania, list) or not pytania or not all(isinstance(p, str) for p in pytania):
            raise ValueError
        if odp is not None and (not isinstance(odp, str) or not odp.strip() or len(odp) > 4000):
            raise ValueError
        out.update(pytanie=pytania, odp=odp and odp.strip())
        if "widziane" in d:
            przed = d["widziane"]
            if (not isinstance(przed, list) or len(przed) != len(pytania)
                    or not all(isinstance(p, list) and len(p) == 5 for p in przed)):
                raise ValueError
            out["widziane"] = przed
    elif akcja == "odloz":
        if d.get("do") is not None and (isinstance(d["do"], bool) or not isinstance(d["do"], (int, float))
                                        or not math.isfinite(d["do"])):
            raise ValueError
        out["do"] = d.get("do")
    klucz, w = d.get("klucz"), d.get("wiadomosc")
    if isinstance(klucz, str) and KLUCZ.fullmatch(klucz) and akcja in ("odpowiedz", "zalatwione"):
        out["klucz"] = klucz
    if w is not None:
        if not isinstance(w, dict) or "klucz" not in out or not isinstance(w.get("watek"), str):
            raise ValueError
        tekst = w.get("tekst")
        if akcja == "odpowiedz":
            if odp is None or len(set(pytania)) != len(pytania):
                raise ValueError
            # Tekst wpisany przez właściciela przesyłamy tylko raz. Dopisujemy go po cytacie bez zmiany akapitów.
            if out["odp"] not in ("tak", "nie"):
                cytat = w.get("cytat")
                if ("tekst" in w or not isinstance(cytat, str) or not cytat.endswith("\n\n")
                        or not all(linia.startswith("> ") for linia in cytat[:-2].split("\n"))):
                    raise ValueError
                tekst = cytat + out["odp"]
            else:
                dopuszczalne = ("tak.", "yes.", "zrobione.", "done.") if out["odp"] == "tak" else ("nie.", "no.")
                if "cytat" in w or not isinstance(tekst, str) or tekst.partition("\n\n")[2].lower() not in dopuszczalne:
                    raise ValueError
        if not isinstance(tekst, str) or not 0 < len(tekst) <= 20_000:
            raise ValueError
        out["wiadomosc"] = {"watek": w["watek"], "tekst": tekst}
    elif "klucz" in out:
        raise ValueError                        # praca bez wiadomości nigdy się nie skończy
    return out


def przekaz(sil, wid: str | None, tekst: str, klucz: str, *, agent: str | None = None, wlasne: str | None = None,
            naglowek: str = "", karta: WysylkaKarty | None = None) -> str:
    """Na pętli silnika: wiadomość do rozmowy agenta i zlecenie, raz na klucz. `wid`: rozmowa z karty; bez niej polecenie
    idzie do rozmowy agenta `agent`, a gdy jej nie ma, przez Jarva. `naglowek`: linia nad wiadomością, którą przed
    ponowieniem mógł zmienić nowszy brief. LookupError bez rozmowy."""
    db = sil.db
    if wid is None:
        r = next((r for a in (agent, "jarvo") if (r := db.rozmowca(f"f:{a}")) and r["zaplecze"] == "hermes"
                  and r["watek_id"] and not r["usuniety_at"]), None)
        if r is None:
            raise LookupError(agent)
        wid = r["watek_id"]
        if r["cel"] != agent:
            tekst += f"\n\nTo polecenie dla agenta {agent}: przekaż mu je."
    else:
        r = db.rozmowca_watku(wid)
        if not r or r["usuniety_at"]:
            raise LookupError(wid)
        if karta:
            odbiorca = db.rozmowca(f"f:{karta.profil}") or db.rozmowca(f"s:{karta.profil}")
            if not odbiorca or odbiorca["usuniety_at"] or not odbiorca["watek_id"]:
                odbiorca = db.rozmowca("f:jarvo")
            if not odbiorca or odbiorca["watek_id"] != wid:
                raise NieaktualnaDecyzja
    nowe = []
    with db.zapis_wysylki():
        # Obie bazy nie mają wspólnej transakcji. Pokwitowanie żyje z wpisem i pracą, nigdy przed nimi.
        # Drugi telefon może mieć inny klucz. Po awarii zapisu karty kończy tę samą operację.
        znaczniki = karta.znaczniki if karta else ()
        byla = karta is not None and klucz in karta.potwierdzone
        # Cofnij i Wróć na listę przywracają ten sam znacznik. Jeżeli karta już
        # pokwitowała poprzednią pracę, nowy klucz oznacza nową decyzję.
        klucze = set()
        if not byla:
            for z in znaczniki:
                zapis = db.meta(z)
                klucze.add(None if zapis in karta.potwierdzone else zapis)
        if len(klucze) > 1:
            raise NieaktualnaDecyzja       # tylko część grupy była już wysłana
        poprzedni = next(iter(klucze), None)
        jest = db.wpis_po_kluczu(wid, poprzedni or klucz)
        if jest is not None:
            dane = jest.get("dane") or {}
            if (not dane.get("aktualizacje") or dane.get("wlasne") != wlasne
                    or not (jest["tekst"] == tekst or jest["tekst"].partition("\n")[2] == tekst)):
                if poprzedni and poprzedni != klucz:
                    raise NieaktualnaDecyzja
                raise ValueError("klucz innej wiadomości")
            return poprzedni or klucz
        if poprzedni or byla:
            raise NieaktualnaDecyzja       # nigdy nie odtwarzaj usuniętej lub przeniesionej wiadomości
        for z in znaczniki:
            db.ustaw_meta(z, klucz)
        tekst = naglowek + tekst
        w = db.dodaj_wpis(wid, rodzaj="wlasciciel", tekst=tekst, tresc=tekst, adresaci=[r["cel"]],
                          tryb="jarvo" if r["cel"] == "jarvo" else "bezposrednio",
                          dane={"aktualizacje": True, **({"wlasne": wlasne} if wlasne else {})}, klucz=klucz)
        if r["zaplecze"] != "omp":
            db.zapewnij_czlonka(wid, r["cel"])
        sil.rejestr.zlec(watek_id=wid, wpis_id=w["id"], agent=r["cel"], prosba=tekst, lancuch_id=w["id"], po_zapisie=nowe)
        db.aktywnosc(wid, at=w["utworzony_at"], podglad=f"Ty: {wlasne}" if wlasne else tekst[:200])
    sil.hub.nadaj("watek.wpis", {"watek_id": wid, "wpis": w}, watek_id=wid)
    sil.rejestr.oglos_zlecenia(wid, nowe)
    return klucz


class Petla:
    """Wątek redaktora: krok co KROK_PETLI_S; `gotowe` po każdej zmianie listy, `wyslij(polecenie)` oddaje je agentowi i
    rzuca wyjątek, gdy panel go nie przyjął."""

    def __init__(self, a: Aktualizacje, *, pytaj, wyslij, gotowe, log):
        self.a, self.pytaj, self.wyslij, self.gotowe, self.log = a, pytaj, wyslij, gotowe, log
        self.nowa_lista = self.byl_blad = False
        self.nie_przed = self.prace_at = 0.0
        self.glowny_bledy, self.glowny_od, self.glowny_dzien = 0, 0.0, ""

    def _bezpiecznie(self, co: str, fn, *arg):
        """Wynik `fn`; błąd jednego etapu trafia do dziennika i nie zatrzymuje pozostałych."""
        try:
            return fn(*arg)
        except Exception as e:  # noqa: BLE001 - wątek ma żyć po każdym błędzie bazy, modelu i silnika
            self.log(f"jarvo-hq: {co}: {type(e).__name__}")
            return None

    def _zmiana(self) -> None:
        self.nowa_lista = True
        self._bezpiecznie("licznik aktualizacji", self.gotowe)

    def krok(self) -> None:
        a, teraz = self.a, self.a.zegar()
        if self.nowa_lista or not self._bezpiecznie("brief", a.jest_dzisiejszy_brief):
            zapisany = self._bezpiecznie("brief niezapisany", a.zapisz_brief)
            self.nowa_lista = zapisany is None
            if zapisany:
                self._bezpiecznie("licznik aktualizacji", self.gotowe)
        for p in self._bezpiecznie("polecenia", a.do_wyslania) or []:
            self._bezpiecznie(f"polecenie dla {p['agent']}", lambda p=p: (self.wyslij(p), a.wyslane(p)))
        if teraz - self.prace_at >= CZEKA_MAKS_S:
            self.prace_at = teraz
            self._bezpiecznie("wyniki prac", a.zapisz_prace)
            if self._bezpiecznie("niedokończone sprawy", a.karty_z_wynikow):
                self._zmiana()
        self._glowny(teraz)
        czeka = self._bezpiecznie("redaktor", a.czeka) if teraz >= self.nie_przed else None
        if czeka and (teraz - czeka[1] >= CISZA_S or teraz - czeka[0] >= CZEKA_MAKS_S):
            self._redaguj(teraz)

    def _glowny(self, teraz: float) -> None:
        """Główny brief po błędzie modelu: znowu po 10 minutach, potem coraz rzadziej, a nowego dnia od początku."""
        dzien = raporty.dzien_iso(teraz)
        if dzien != self.glowny_dzien:
            self.glowny_bledy, self.glowny_od, self.glowny_dzien = 0, 0.0, dzien
        if teraz < self.glowny_od:
            return
        wynik = self._bezpiecznie("główny brief", self.a.uloz_glowny, self.pytaj)
        if wynik is None:
            self.glowny_od = teraz + PONOW_S * 2 ** min(self.glowny_bledy, 6)
            self.glowny_bledy += 1
        elif wynik:
            self.glowny_bledy = 0
            self._zmiana()

    def _redaguj(self, teraz: float) -> None:
        try:
            blad = self.a.redaguj(self.byl_blad, self.pytaj, self.log)
        except Exception as e:  # noqa: BLE001 - jw.
            self.log(f"jarvo-hq: redaktor: {type(e).__name__}")
            self.nie_przed = teraz + PONOW_S
            return
        if blad:
            self.log(f"jarvo-hq: redaktor: {blad}")
            self.nie_przed = teraz + PONOW_S
        self.byl_blad = bool(blad) and not self.byl_blad
        self._zmiana()


def dolacz(router, *, archiwum: Aktualizacje, hub=None, log: Callable[[str], None] | None = None, silnik=None,
           redaktor: bool = False) -> None:
    """Trasy Aktualizacji i Historii na routerze wtyczki. `hub`: strumień SSE (licznik i sygnał dla innych urządzeń),
    `redaktor`: uruchom wątek układający listę."""
    # import tutaj (bez `from __future__ import annotations`): adnotacja trasy to klasa FastAPI w chwili rejestracji
    from fastapi import Request

    log = log or (lambda _m: None)
    blad, w_tle = raporty.blad, raporty.w_tle

    def aktywny():
        s = silnik() if silnik else None
        return s if s and s.dziala() else None

    archiwum.silnik = aktywny
    raporty.dolacz(router, archiwum=archiwum, hub=hub, log=log)

    def odswiez() -> None:
        """Licznik i sygnał dla innych urządzeń, żeby pokazały tę samą listę."""
        if hub is not None:
            hub.nadaj("raporty.licznik", {**archiwum.licznik(), "lista": True})

    def po_zmianie(fn, *arg):
        if fn(*arg) is False:
            return None
        odswiez()
        return archiwum.aktualizacje()

    def wyslij(p: dict) -> None:
        sil = aktywny()
        if sil is None:
            raise LookupError("silnik")

        async def oddaj():
            przekaz(sil, None, p["tekst"], p["klucz"], agent=p["agent"])
        asyncio.run_coroutine_threadsafe(oddaj(), sil.loop).result(30)

    def uruchom() -> None:
        """Wątek redaktora, jeden na proces (drugi import wtyczki zostaje przy pierwszym)."""
        if any(w.name == "jarvo-redaktor" for w in threading.enumerate()):
            return
        p = Petla(archiwum, pytaj=zapytaj_model, wyslij=wyslij, gotowe=odswiez, log=log)

        def watek():
            while True:
                time.sleep(KROK_PETLI_S)
                p.krok()

        threading.Thread(target=watek, name="jarvo-redaktor", daemon=True).start()

    if redaktor:
        uruchom()

    @router.get("/aktualizacje")
    async def lista(request: Request):
        return raporty.odmowa_odczytu(request, log) or await w_tle(log, archiwum.aktualizacje)

    @router.get("/aktualizacje/brief/{dzien}")
    async def brief_dnia(dzien: str, request: Request):
        return raporty.odmowa_odczytu(request, log) or await w_tle(log, archiwum.brief_z_dnia, dzien)

    @router.post("/aktualizacje/brief")
    async def krok_briefu(request: Request):
        try:
            c = json.loads(await request.body())
            krok, koniec, dzien = c["krok"], c.get("koniec") is True, c.get("dzien")
            if (type(krok) is not int or not 0 <= krok < 2**63 or type(c.get("koniec", False)) is not bool
                    or not (dzien is None or isinstance(dzien, str))):
                raise ValueError
        except (ValueError, KeyError, TypeError, AttributeError):
            return blad(422, "zle_dane", "Niepoprawne dane (krok).", "Invalid data (krok).")
        wynik = await w_tle(log, po_zmianie, archiwum.krok_briefu, dzien, krok, koniec)
        return wynik if wynik is not None else blad(404, "brak", "Nie ma takiego briefu.", "There is no such brief.")

    @router.post("/aktualizacje/obejrzane")
    async def obejrzane(request: Request):
        try:
            karty = json.loads(await request.body())["karty"]
            if not isinstance(karty, list) or not all(
                isinstance(k, list) and len(k) == 2 and type(k[0]) is int and 0 < k[0] < 2**63
                and type(k[1]) in (int, float) and 0 <= k[1] < 1e11 for k in karty
            ):
                raise ValueError
        except (ValueError, KeyError, TypeError):
            return blad(422, "zle_dane", "Niepoprawna lista kart.", "Invalid list of cards.")
        wynik = await w_tle(log, archiwum.obejrzane, karty)
        if hub is not None and isinstance(wynik, dict):
            hub.nadaj("raporty.licznik", wynik)
        return wynik

    @router.get("/aktualizacje/{id}/wpisy")
    async def wpisy(id: int, request: Request):
        if odmowa := raporty.odmowa_odczytu(request, log):
            return odmowa
        wynik = await w_tle(log, archiwum.wpisy_sprawy, id)
        return blad(404, "brak", "Nie ma takiej sprawy.", "No such item.") if wynik is None else wynik

    @router.post("/aktualizacje/{id}")
    async def zmien(id: int, request: Request):
        try:
            zmiana = czytaj_zmiane(await request.body())
        except (ValueError, TypeError):
            return blad(422, "zle_dane", "Niepoprawne dane (akcja).", "Invalid data (akcja).")
        # osobno od połączenia: zerwane w połowie nie zatrzyma zapisu na karcie po wysłanej wiadomości
        return await asyncio.shield(asyncio.ensure_future(zmien_sprawe(id, zmiana)))

    async def zmien_sprawe(id_: int, zmiana: dict):
        wyslana, w = False, zmiana.pop("wiadomosc", None)
        try:
            if w:
                sil = aktywny()
                if sil is None:
                    return blad(503, "silnik", "Rozmowy chwilowo nie działają. Spróbuj ponownie.",
                                "Conversations are not available right now. Try again.")
                naglowek, karta = await asyncio.to_thread(archiwum.przygotuj_wysylke, id_, zmiana,
                                                          w["tekst"].startswith("> quote "))
                zmiana["klucz"] = await sil.wykonaj_fn(lambda: przekaz(sil, w["watek"], w["tekst"], zmiana["klucz"],
                                                                       wlasne=zmiana.get("odp"), naglowek=naglowek, karta=karta))
                wyslana = True
            return await asyncio.to_thread(po_zmianie, archiwum.zmien_sprawe, id_, zmiana)
        except NieaktualnaDecyzja:
            return blad(409, "nieaktualna_decyzja", "Decyzja jest już w rozmowie albo karta się zmieniła. Sprawdź rozmowę i odśwież kartę.",
                        "The decision is already in the conversation or the card changed. Check the conversation and refresh the card.")
        except InnePytanie:
            if w and not wyslana:                # ponowienie: wiadomość mogła dojść za pierwszym razem
                wyslana = await sil.wykonaj_fn(sil.db.wpis_po_kluczu, w["watek"], zmiana["klucz"]) is not None
            if wyslana:
                return blad(409, "inne_pytanie", "Karta zmieniła się w międzyczasie. Twoja odpowiedź jest w rozmowie z agentem, "
                            "a tutaj czeka już inne pytanie.", "The card changed in the meantime. Your answer is in the "
                            "agent’s conversation, and a different question is waiting here.")
            return blad(409, "inne_pytanie", "Karta zmieniła się w międzyczasie i czeka na niej inne pytanie. Twoja odpowiedź "
                        "nie poszła do agenta.", "The card changed in the meantime and has a different question now. Your "
                        "answer was not sent to the agent.")
        except LookupError:
            return blad(404, "brak", "Nie ma takiej sprawy albo rozmowy.", "No such item or conversation.")
        except ValueError:
            return blad(409, "klucz_zajety", "Pod tym kluczem zapisano inną wiadomość.",
                        "A different message was saved with this key.")
        except (RuntimeError, sqlite3.Error) as e:
            log(f"jarvo-hq: aktualizacje: {type(e).__name__}")
            return blad(503, "archiwum", "Nie potwierdzono zapisu. Spróbuj ponownie.", "Not confirmed. Try again.")
