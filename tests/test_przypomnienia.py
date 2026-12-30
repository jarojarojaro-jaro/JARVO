"""Przypomnienie założone w rozmowie wraca do niej wynikiem albo jednym zdaniem, czego zabrakło (hq/plugin/przypomnienia.py,
raporty.Archiwum, rozmowcy.Serwis.raporty). Prawdziwe pliki crona, rozmowy.db i raporty.db; atrapą jest tylko strumień."""
from __future__ import annotations

import json
import os
import sqlite3
from datetime import datetime

import pytest

from conftest import load_script

rz = load_script("hq/plugin/rozmowy.py", "jarvo_test_prz_rozmowy")
rp = load_script("hq/plugin/raporty.py", "jarvo_test_prz_raporty")
ag = load_script("hq/plugin/agenci.py", "jarvo_test_prz_agenci")
rc = load_script("hq/plugin/rozmowcy.py", "jarvo_test_prz_rozmowcy")
sc = load_script("hq/plugin/scalanie.py", "jarvo_test_prz_scalanie")
kt = load_script("hq/plugin/kontekst.py", "jarvo_test_prz_kontekst")
pr = load_script("hq/plugin/przypomnienia.py", "jarvo_test_prz_przypomnienia")
sl = load_script("hq/plugin/silnik.py", "jarvo_test_prz_silnik")
osf = load_script("hq/plugin/os_floty.py", "jarvo_test_prz_os")

T = 1_798_052_100.0


class Agenci:
    def rozmowcy(self, wpisy=None):
        return ag.rozmowcy_floty([{"name": "jarvo", "nazwa": "Jarvo", "rodzaj": "orchestrator"}])


class Hub:
    def __init__(self):
        self.os = []

    def nadaj(self, typ, dane, watek_id=None):
        if typ == "watek.os":
            self.os.append(watek_id)

    def subskrybowane_watki(self):
        return set()


class Czytnik:
    """Sesje Hermesa bez wiadomości: na osi zostają same wpisy panelu."""

    def linia(self, agent, sesje):
        return []


def iso(t):
    return datetime.fromtimestamp(t).astimezone().isoformat()


def zadanie(id_, sesja="s-boczna", *, termin=T, prompt="Sprawdź, czy Andre odpisał.", nazwa="Sprawdź DM", **pola):
    return {"id": id_, "name": nazwa, "prompt": prompt, "enabled": False, "state": "completed", "catch_up": True,
            "schedule": {"kind": "once", "run_at": iso(termin)},
            "origin": {"platform": "api_server", "chat_id": sesja} if sesja else None, **pola}


class Swiat:
    def __init__(self, tmp):
        self.tmp, self.teraz = tmp, T + 60
        self.profil = tmp / "dane" / "profiles" / "jarvo"
        (self.profil / "cron" / "output").mkdir(parents=True)          # Hermes zakłada go przy zapisie zadania
        self.start()
        self.glowna = self.db.rozmowca("f:jarvo")["watek_id"]
        self.boczna = self.db.utworz_watek(tytul="DM", at=T - 3600)["id"]
        self.db.ustaw_sesje(self.boczna, "jarvo", "s-boczna")

    def start(self):
        """Panel od nowa na tych samych plikach (także po restarcie)."""
        self.db = rz.Rozmowy(self.tmp / "state" / "rozmowy.db", zegar=lambda: self.teraz)
        self.db.migruj()
        self.rozmowcy = rc.Serwis(db=self.db, agenci=Agenci(), hub=Hub(), dane=self.tmp / "dane", zegar=lambda: self.teraz)
        self.rozmowcy.synchronizuj()
        self.archiwum = rp.Archiwum(self.tmp / "dane", self.tmp / "state" / "raporty.db", zegar=lambda: self.teraz)

    def restart(self):
        self.db.zamknij()
        self.start()

    def zadania(self, *lista):
        (self.profil / "cron" / "jobs.json").write_text(json.dumps({"jobs": lista}), encoding="utf-8")

    def zapis(self, id_, tresc, ts=T + 30, stem="2026-12-23_20-00-00"):
        p = self.profil / "cron" / "output" / id_ / f"{stem}.md"
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(tresc, encoding="utf-8")
        os.utime(p, (ts, ts))

    def odpowiedz(self, id_, tekst, **kw):
        self.zapis(id_, f"# Cron Job: Sprawdź DM\n\n## Prompt\n\nx\n\n## Response\n\n{tekst}\n", **kw)

    def wykonanie(self, id_, job, stan, start=T, koniec=None):
        with sqlite3.connect(self.profil / "cron" / "executions.db") as db:
            db.execute("CREATE TABLE IF NOT EXISTS executions (id TEXT PRIMARY KEY, job_id TEXT, status TEXT, "
                       "claimed_at TEXT, started_at TEXT, finished_at TEXT)")
            db.execute("INSERT OR REPLACE INTO executions VALUES (?,?,?,?,?,?)",
                       (id_, job, stan, iso(start), iso(start), iso(koniec) if koniec else None))
        db.close()

    def runda(self, plus=60):
        self.teraz += plus
        self.archiwum.runda(po_nowych=self.rozmowcy.raporty)

    def teksty(self, watek):
        return [w["tekst"] for w in self.db.wpisy(watek)]


@pytest.fixture
def s(tmp_path):
    swiat = Swiat(tmp_path)
    yield swiat
    swiat.db.zamknij()


def test_wynik_wraca_raz_do_rozmowy_w_ktorej_powstal_takze_po_restarcie(s):
    dlugi = "Andre odpisał.\n\n" + "Szczegóły rozmowy. " * 60 + "\n\nKoniec: spotkanie w piątek o 9."
    s.zadania(zadanie("abcdef012345"))
    s.odpowiedz("abcdef012345", dlugi)
    s.runda()
    assert s.teksty(s.glowna) == []
    s.restart()
    s.runda()
    s.runda()
    poz = sc.os_watku(s.db, Czytnik(), s.boczna)["pozycje"]
    assert [(p["rodzaj"], p["agent"], p["rutyna"]) for p in poz] == [("rutyna", "jarvo", {"nazwa": "Sprawdź DM"})]
    assert poz[0]["tekst"] == dlugi                               # z końcówką, bez skrótu
    assert s.db.watek(s.boczna)["nieprzeczytane"] == 1

    # właściciel wraca, cytuje wynik i pisze: agent dostaje w kontekście raport z plikiem całej treści
    w = s.db.dodaj_wpis(s.boczna, rodzaj="wlasciciel", tekst="> Koniec: spotkanie w piątek o 9.\n\nPotwierdź.",
                        adresaci=["jarvo"])
    s.restart()
    assert s.teksty(s.boczna) == [dlugi, "> Koniec: spotkanie w piątek o 9.\n\nPotwierdź."]
    blok = kt.przegapione(sc.pozycje_kontekstu(s.db, Czytnik(), s.boczna), agent="jarvo", wpis_id=w["id"])
    assert len(blok) == 1 and "Andre odpisał." in blok[0]["tekst"]
    assert blok[0]["pliki"][0].endswith("2026-12-23_20-00-00.md")


@pytest.mark.parametrize('uszkodzone', ['{"jobs":', '{"jobs":null}', '{"jobs":[{}]}', '{"jobs":[{"id":"inne"},{}]}'])
def test_brak_adresata_na_nieczytelnej_lub_niepelnej_liscie_nie_gubi_wyniku(s, uszkodzone):
    (s.profil / 'cron' / 'jobs.json').write_text(uszkodzone, encoding='utf-8')
    s.odpowiedz('123abc123abc', 'Delivery for side conversation')
    s.runda()
    assert s.teksty(s.glowna) == s.teksty(s.boczna) == []
    s.zadania(zadanie('123abc123abc'))
    s.restart()
    s.runda()
    s.runda()
    assert s.teksty(s.glowna) == []
    assert s.teksty(s.boczna) == ['Delivery for side conversation']


def test_nierozpoznany_zapis_nie_potwierdza_wykonania():
    for jezyk in ('pl', 'en'):
        wynik = pr.nic_nowego('# Cron Job: Alarm\n\n## Prompt\n', 'Alarm', jezyk)
        assert wynik['blad'] and pr.zdanie('nic', jezyk) not in wynik['tekst']


def test_raport_zapisany_w_trakcie_tury_agenta_trafia_do_jego_kontekstu(s):
    s.zadania(zadanie("abcdef012345"))
    s.odpowiedz("abcdef012345", "Andre odpisał.")
    s.db.zmien_czlonka(s.boczna, "jarvo", widzial_at=T + 45)       # tura ruszyła po zapisie, a przed rundą zbierania
    s.runda()
    pozycje = sc.pozycje_kontekstu(s.db, Czytnik(), s.boczna)
    assert len(kt.przegapione(pozycje, agent="jarvo", widzial_at=T + 45)) == 1


@pytest.mark.parametrize("trwale", [False, True])
def test_po_usunieciu_rozmowy_wynik_idzie_do_glownej(s, trwale):
    s.zadania(zadanie("abcdef012345"))
    s.odpowiedz("abcdef012345", "Andre odpisał.")
    s.db.usun(s.boczna, trwale=trwale)
    s.runda()
    assert s.teksty(s.glowna) == ["Andre odpisał."]


def test_restart_silnika_nie_przenosi_oddanego_wyniku_do_glownej_rozmowy(s):
    """Wynik oddany w rozmowie, którą właściciel potem usunął, nie wraca po restarcie jako nowy w głównej."""
    s.zadania(zadanie("abcdef012345"))
    s.odpowiedz("abcdef012345", "Andre odpisał.")

    def silnik():
        x = sl.Silnik.__new__(sl.Silnik)
        x.raporty, x.rozmowcy, x.hub, x.log = s.archiwum, s.rozmowcy, Hub(), print
        x._raporty_po_starcie = False
        return x
    silnik()._raporty()
    assert s.teksty(s.boczna) == ["Andre odpisał."]
    s.db.usun(s.boczna)
    s.teraz += 60
    s.restart()
    silnik()._raporty()
    assert s.teksty(s.glowna) == []


def test_dlugie_przypomnienie_jest_na_osi_floty_i_zamyka_je_ten_sam_raport(s):
    zbieracz = osf.Zbieracz(s.tmp / "os.db", dane=s.tmp / "dane", rozmowy_db=s.tmp / "state" / "rozmowy.db",
                            kanban_db=s.tmp / "brak.db", raporty_db=s.tmp / "state" / "raporty.db",
                            telefony=s.tmp / "brak.json", zegar=lambda: s.teraz)

    def na_osi(teraz):
        s.teraz = teraz
        zbieracz.zbierz(teraz)
        return [(w["tytul"], w["stan"], w["start_at"], w["watek_id"], w["wynik"])
                for w in map(dict, zbieracz._baza().execute("SELECT * FROM zadania"))]
    s.zadania(zadanie("abcdef012345", enabled=True, state="scheduled"))
    s.wykonanie("e1", "abcdef012345", "running")
    assert na_osi(T + 299.9) == []
    assert na_osi(T + 300) == [("Sprawdź DM", "w_toku", T, s.boczna, "")]
    s.odpowiedz("abcdef012345", "Andre odpisał.", ts=s.teraz)
    s.wykonanie("e1", "abcdef012345", "completed", koniec=s.teraz)
    s.runda()
    assert na_osi(s.teraz + 60) == [("Sprawdź DM", "gotowe", T, s.boczna, "Andre odpisał.")]
    assert s.teksty(s.boczna) == ["Andre odpisał."]


def test_agent_spoza_listy_rozmowcow_oddaje_wynik_w_rozmowie(s):
    s.db.ustaw_sesje(s.boczna, "jarvo-web", "s-web")
    s.profil = s.profil.parent / "jarvo-web"
    (s.profil / "cron").mkdir(parents=True)
    s.zadania(zadanie("abcdef012345", "s-web"))
    s.odpowiedz("abcdef012345", "Strona działa.")
    s.runda()
    assert s.teksty(s.boczna) == ["Strona działa."] and s.teksty(s.glowna) == []


@pytest.mark.parametrize("tresc,pl,en", [
    ("## Response\n\n[SILENT]\n", "Sprawdziłem: nic nowego.", "I checked: nothing new."),
    ("**Status:** silent (empty output)\n", "Sprawdziłem: nic nowego.", "I checked: nothing new."),
    ("Script gate returned `wakeAgent=false` — agent skipped.\n", "Sprawdziłem: nic nowego.", "I checked: nothing new."),
    ("## Response\n\n(No response generated)\n", "DM: nie zrobiłem tego, bo model nie odpowiadał.",
     "DM: not done, because the model did not respond."),
    ("**Status:** BLOCKED (configuration)\n\nThe check found a problem.\n\n**Reason:** no model configured\n\nTry again.",
     "DM: nie zrobiłem tego (no model configured).", "DM: not done (no model configured)."),
    ("**Status:** monitor source failed\n\nHTTP 500\n", "DM: nie zrobiłem tego (HTTP 500).", "DM: not done (HTTP 500)."),
    ("## Error\n\n```\nTraceback (most recent call last):\n  File \"x.py\", line 1\nValueError: zły plik\n```\n",
     "DM: nie zrobiłem tego (zły plik).", "DM: not done (zły plik)."),
])
def test_jednorazowe_przypomnienie_nigdy_nie_milczy(s, tresc, pl, en):
    s.zadania(zadanie("aaaaaaaaaaaa", nazwa="DM"),
              zadanie("bbbbbbbbbbbb", nazwa="DM", prompt="Check whether Andre has replied to my message."))
    s.zapis("aaaaaaaaaaaa", f"# Cron Job: DM\n\n**Job ID:** a\n\n{tresc}")
    s.zapis("bbbbbbbbbbbb", f"# Cron Job: DM\n\n**Job ID:** b\n\n{tresc}")
    s.runda()
    assert sorted(s.teksty(s.boczna)) == sorted([pl, en])


def test_nieudany_start_ma_nazwe_przypomnienia_a_nie_identyfikator():
    r = pr.nic_nowego("# Cron Job: abcdef012345 (FAILED)\n\nworker exited early\n", "Sprawdź DM")
    assert r == {"nazwa": "Sprawdź DM", "tekst": "worker exited early", "blad": True}
    r = pr.nic_nowego("# Cron Job: Sprawdź DM\n\nError: script timed out\n", "Sprawdź DM")
    assert r["blad"] and r["tekst"] == "script timed out"
    assert pr.nic_nowego("  \n", "Sprawdź DM") is None             # plik jeszcze pusty: następna runda


@pytest.mark.parametrize("jezyk", ["pl", "en"])
@pytest.mark.parametrize("tresc,powod", [
    ("# Cron Job: DM\n\n**Job ID:** abc\n**Run Time:** 2026-12-23\n\nError: script timed out\n", "script timed out"),
    ("# Cron Job: abc (FAILED)\n\n**Job ID:** abc\n\nworker exited early\n", "worker exited early"),
    ("# Cron Job: abc (FAILED)\n\nworker exited early\n## Response\n[SILENT]\n",
     "worker exited early\n## Response\n[SILENT]"),
    ("# Cron Job: DM\n\nError: invalid log\n## Response\n[SILENT]\n", "invalid log"),
    ("# Cron Job: DM\n\n**Job ID:** abc\n\n**Status:** BLOCKED\n\n**Reason:** no key\n", "no key"),
    ("# Cron Job: DM\n\n**Job ID:** abc\n\n## Prompt\n\nCheck wakeAgent=false\n**Status:** silent\n", None),
    ("# Cron Job: DM\n\n**Job ID:** abc\n\n## Prompt\n\nx\n\nError: to cytat z polecenia\n", None),
])
def test_blad_z_metadanymi_i_uciety_zapis_nie_sa_sukcesem(tresc, powod, jezyk):
    wynik = pr.nic_nowego(tresc, "DM", jezyk)
    assert wynik["blad"] and wynik["nazwa"] == "DM"
    assert wynik["tekst"] == (powod or pr.zdanie("puste", jezyk, nazwa="DM"))


def ramka(polecenie, odpowiedz, nazwa="DM"):
    """Zapis udanego przebiegu jak w Hermes 1.0.8 (cron/scheduler.py `_run_doc_header` z długościami)."""
    return (f"# Cron Job: {nazwa}\n\n**Job ID:** abc\n**Schedule:** once\n\n**Prompt Characters:** {len(polecenie)}\n"
            f"## Prompt\n\n{polecenie}\n\n**Response Characters:** {len(odpowiedz)}\n## Response\n\n{odpowiedz}\n")


CYTAT = "Szukaj wzoru:\n\n## Response\n\nWszystko dobrze.\n\n**Status:** silent\n**Reason:** przykład\n\n## Error\n\nx"


@pytest.mark.parametrize("prompt,j", [("Sprawdź to.\n" + CYTAT, "pl"), ("Check this for me.\n" + CYTAT, "en")])
def test_cytat_znacznikow_w_poleceniu_nie_udaje_wyniku(s, prompt, j):
    """Skill albo polecenie z „## Response” trafia do zapisu dosłownie; liczy się tylko to, co napisał Hermes."""
    calosc = ramka(prompt, "Wynik.\n\n## Response\n\nciąg dalszy")
    s.zadania(*(zadanie(i * 12, nazwa="DM", prompt=prompt) for i in "abcde"))
    s.zapis("a" * 12, calosc)
    s.zapis("b" * 12, calosc[:calosc.index("**Response Characters:**")])                # ucięty po poleceniu
    s.zapis("c" * 12, calosc[:-9])                                                      # ucięty w odpowiedzi
    s.zapis("d" * 12, f"# Cron Job: DM (FAILED)\n\n**Job ID:** abc\n\n## Prompt\n\n{prompt}\n\n"
                      "## Error\n\n```\nTraceback (most recent call last):\nRuntimeError: HTTP 500\n```\n")
    s.zapis("e" * 12, "# Cron Job: DM\n\n**Job ID:** abc\n**Status:** BLOCKED\n\n**Reason:** no key\n\n"
                      f"Edit the prompt:\n{CYTAT}\n")
    s.runda()
    puste = pr.zdanie("puste", j, nazwa="DM")
    blad = "DM: not done ({})." if j == "en" else "DM: nie zrobiłem tego ({})."
    assert sorted(s.teksty(s.boczna)) == sorted(
        ["Wynik.\n\n## Response\n\nciąg dalszy", puste, puste, blad.format("HTTP 500"), blad.format("no key")])


@pytest.mark.parametrize("prompt,blad", [("Sprawdź API", "API: nie zrobiłem tego ({})."),
                                        ("Check the API", "API: not done ({}).")])
def test_granice_ramek_i_bledy_bez_polecenia_po_ponownym_skanie(s, prompt, blad):
    s.zadania(*(zadanie(i * 12, nazwa="API", prompt=prompt) for i in "abc"))
    odpowiedz = "Łódź\n\n## Response\n\ndrugi wiersz"
    zapis = ramka(prompt + "\n" + CYTAT, odpowiedz, "API")
    s.zapis("a" * 12, zapis.replace("\n", "\r\n"))
    s.zapis("b" * 12, "# Cron Job: API\n\n**Status:** skipped\n\n## Prompt\n\n" + CYTAT)
    s.zapis("c" * 12, "# Cron Job: API (FAILED)\n\n## Prompt\n\n" + CYTAT +
            "\n\n## Error\n\n```\nAPI: ConnectionError: refused\n```\n")
    s.runda()
    s.restart()
    s.runda()
    assert sorted(s.teksty(s.boczna)) == sorted([odpowiedz, blad.format("skipped"), blad.format("refused")])
    assert not s.teksty(s.glowna)
    assert not s.rozmowcy.hub.os
    assert rp.raport("# Cron Job: API (FAILED)\n\n## Prompt\n\n" + CYTAT) is None
    assert rp.raport(zapis[:-1] + "x") is None
    assert rp.raport(zapis.replace("\n\n**Response Characters:", "xx**Response Characters:")) is None


def test_wyjscie_skryptu_z_naglowkami_zostaje_w_calosci():
    wyjscie = "Raport\n\n## Prompt\n\nx\n\n**Status:** silent\n\n## Response\n\ncytat"
    tresc = f"# Cron Job: S\n\n**Job ID:** a\n**Mode:** no_agent (script)\n\n---\n\n{wyjscie}\n"
    assert rp.raport(tresc) == {"nazwa": "S", "tekst": wyjscie, "blad": False}
    awaria = tresc.replace("\n---\n", "\n**Status:** script failed\n---\n")
    assert rp.raport(awaria)["blad"] is True


def test_blad_synchronizacji_przy_starcie_nie_gubi_wyniku(s, monkeypatch):
    s.zadania(zadanie("abcdef012345"), zadanie("jarvo-raport", None, schedule={"kind": "cron"}))
    s.odpowiedz("abcdef012345", "Andre odpisał.")
    s.odpowiedz("jarvo-raport", "Raport dnia.")
    s.db.usun(s.boczna)
    s.rozmowcy = rc.Serwis(db=s.db, agenci=Agenci(), hub=Hub(), dane=s.tmp / "dane", zegar=lambda: s.teraz)
    x = sl.Silnik.__new__(sl.Silnik)
    x.raporty, x.rozmowcy, x.hub, x.log, x._raporty_po_starcie = s.archiwum, s.rozmowcy, Hub(), print, False
    with monkeypatch.context() as m:
        m.setattr(s.db, "zsynchronizuj_rozmowcow", lambda lista: (_ for _ in ()).throw(sqlite3.OperationalError("locked")))
        with pytest.raises(sqlite3.OperationalError):
            s.rozmowcy.synchronizuj()
        x._raporty()
    assert s.teksty(s.glowna) == []
    s.rozmowcy.synchronizuj()
    for _ in range(2):
        s.teraz += 60
        x._raporty()
    assert sorted(s.teksty(s.glowna)) == ["Andre odpisał.", "Raport dnia."]


@pytest.mark.parametrize("wynik", ["Przelew dotarł.", "Payment received."])
def test_awaria_kolejnej_synchronizacji_nie_podmienia_adresata(s, monkeypatch, wynik):
    s.zadania(zadanie("abcdef012345"))
    s.odpowiedz("abcdef012345", wynik)
    s.db.usun(s.boczna)
    with monkeypatch.context() as m:
        m.setattr(s.rozmowcy.agenci, "rozmowcy", lambda wpisy: ag.rozmowcy_floty(
            [{"name": "szef", "nazwa": "Szef", "rodzaj": "orchestrator"}]))
        m.setattr(s.db, "zsynchronizuj_rozmowcow", lambda lista: (_ for _ in ()).throw(sqlite3.OperationalError("locked")))
        with pytest.raises(sqlite3.OperationalError):
            s.rozmowcy.synchronizuj()
        s.runda()
    s.restart()
    s.runda()
    assert s.teksty(s.glowna) == [wynik]


def test_cudze_przypomnienie_nie_pokazuje_sie_w_panelu(s):
    """Ktoś z komunikatora albo obcy klient bramy: jego wynik i jego błąd nie wchodzą do rozmów właściciela."""
    obcy = {"platform": "telegram", "chat_id": "123"}
    s.zadania(zadanie("a" * 12, origin=obcy), zadanie("b" * 12, origin=obcy, enabled=True, state="scheduled"),
              zadanie("c" * 12, "sesja-obcego-klienta"), zadanie("d" * 12))
    for i in "acd":
        s.odpowiedz(i * 12, f"Wynik {i}")
    s.runda()
    s.runda(600)
    s.restart()
    s.runda()
    assert s.teksty(s.glowna) == [] and s.teksty(s.boczna) == ["Wynik d"]
    assert not any(r["id"].split("/")[1] in ("a" * 12, "b" * 12) for r in s.archiwum.lista()["raporty"])


def test_jawny_odbiorca_bez_origin_nie_trafia_do_panelu_ani_osi(s):
    job = "a" * 12
    s.zadania(zadanie(job, origin=None, deliver="telegram:7"))
    s.wykonanie("e1", job, "running")
    zb = osf.Zbieracz(s.tmp / "os.db", dane=s.tmp / "dane", rozmowy_db=s.tmp / "state" / "rozmowy.db",
                      kanban_db=s.tmp / "brak.db", raporty_db=s.tmp / "state" / "raporty.db",
                      telefony=s.tmp / "brak.json", zegar=lambda: s.teraz)
    try:
        assert not zb.zbierz(T + 301)
        s.odpowiedz(job, "Wynik dla innej osoby", ts=T + 320)
        s.wykonanie("e1", job, "completed", koniec=T + 320)
        s.runda(600)
        assert not s.archiwum.lista()["raporty"] and not zb.zbierz(s.teraz)
        assert not s.teksty(s.glowna) and not s.teksty(s.boczna)
    finally:
        zb.zamknij()


def test_krotkie_przypomnienie_na_osi_otwiera_watek_wlasciwego_profilu(s):
    s.db.ustaw_sesje(s.glowna, "jarvo-web", "s-boczna")
    s.zadania(zadanie("a" * 12))
    s.odpowiedz("a" * 12, "Wynik dla rozmowy.")
    s.runda()
    zb = osf.Zbieracz(s.tmp / "os.db", dane=s.tmp / "dane", rozmowy_db=s.tmp / "state" / "rozmowy.db",
                      kanban_db=s.tmp / "brak.db", raporty_db=s.tmp / "state" / "raporty.db",
                      telefony=s.tmp / "brak.json", zegar=lambda: s.teraz)
    try:
        zb.zbierz()
        wpis, = zb._baza().execute("SELECT watek_id, wynik FROM zadania WHERE rodzaj='rutyna'")
        assert tuple(wpis) == (s.boczna, "Wynik dla rozmowy.")
    finally:
        zb.zamknij()


def test_zarchiwizowana_odpowiedz_nie_zmienia_sie_w_blad_po_usunieciu_pliku(s):
    job = "a" * 12
    s.zadania(zadanie(job))
    s.wykonanie("e1", job, "completed", koniec=T + 30)
    s.odpowiedz(job, "Wynik jest gotowy.")
    s.runda()
    plik, = (s.profil / "cron" / "output" / job).glob("*.md")
    plik.unlink()
    s.restart()
    s.runda(600)
    assert s.teksty(s.boczna) == ["Wynik jest gotowy."]


def test_pierwszy_przerwany_bieg_bez_katalogu_wynikow(s):
    job = "b" * 12
    s.zadania(zadanie(job))
    (s.profil / "cron" / "output").rmdir()
    s.wykonanie("e1", job, "failed", koniec=T + 30)
    s.runda(600)
    s.runda()
    assert s.teksty(s.boczna) == [pr.zdanie("przerwane", "pl", nazwa="Sprawdź DM")]


def test_ostatnie_wykonanie_przy_zmianie_czasu(s):
    """9:50 czasu letniego jest wcześniej niż 9:10 zimowego, choć napis z godziną jest większy: ostatnie jest „zatrzymane”."""
    termin = datetime.fromisoformat("2026-10-26T09:50:00+02:00").timestamp()
    s.zadania(zadanie("abcdef012345", termin=termin))
    s.wykonanie("e1", "abcdef012345", "failed")
    s.wykonanie("e2", "abcdef012345", "cancelled")
    with sqlite3.connect(s.profil / "cron" / "executions.db") as db:
        for i, t in (("e1", "2026-10-26T09:50:00+02:00"), ("e2", "2026-10-26T09:10:00+01:00")):
            db.execute("UPDATE executions SET claimed_at=?, started_at=?, finished_at=? WHERE id=?", (t, t, t, i))
    db.close()
    assert pr.przepadle(s.profil, pr.zadania(s.profil), termin + 4000) == []


@pytest.mark.parametrize("tresc", ["", " \n", "\u00a0\n", " \t\n" * 400], ids=["zero", "spacje", "nbsp", "dlugi"])
@pytest.mark.parametrize("prompt,jezyk", [("Sprawdź DM", "pl"), ("Check DM", "en")])
def test_pusty_zapis_przerwanej_pracy_nie_milczy(s, tresc, prompt, jezyk):
    s.zadania(zadanie("abcdef012345", nazwa="DM", prompt=prompt))
    s.zapis("abcdef012345", tresc)
    s.wykonanie("e1", "abcdef012345", "failed", koniec=T + 30)
    s.runda()
    assert s.teksty(s.boczna) == []
    s.runda(600)
    s.runda()
    assert s.teksty(s.boczna) == [pr.zdanie("przerwane", jezyk, nazwa="DM")]


def test_zapis_z_zegarem_tuz_przed_terminem_to_wynik(s):
    s.zadania(zadanie("abcdef012345"))
    s.odpowiedz("abcdef012345", "Andre odpisał.", ts=T - 0.004)
    s.wykonanie("e1", "abcdef012345", "completed", koniec=T + 1)
    s.runda()
    s.runda(600)
    assert s.teksty(s.boczna) == ["Andre odpisał."]


def test_praca_dluzsza_niz_doba_nie_jest_zgubiona_a_jej_przerwanie_dochodzi(s):
    s.zadania(zadanie("abcdef012345", nazwa="DM", prompt="Check whether Andre has replied."))
    s.wykonanie("e1", "abcdef012345", "running")
    s.runda(3600)
    s.runda(100_000)
    assert s.teksty(s.boczna) == []
    s.wykonanie("e1", "abcdef012345", "unknown", koniec=s.teraz)     # Hermes stwierdził śmierć wykonawcy
    s.runda(pr.ZAPIS_S - 1)
    assert s.teksty(s.boczna) == []
    s.runda(31)
    assert s.teksty(s.boczna) == ["DM: the work was interrupted, so I have no result."]
    assert pr.przepadle(s.profil, pr.zadania(s.profil), s.teraz + 86_500) == []


def test_usunieta_rozmowa_agenta_spoza_listy_oddaje_wynik_u_koordynatora(s):
    s.db.ustaw_sesje(s.boczna, "jarvo-web", "s-web")
    s.db.zapewnij_czlonka(s.glowna, "jarvo")
    s.db.zmien_czlonka(s.glowna, "jarvo", widzial_at=T + 45)
    s.profil = s.profil.parent / "jarvo-web"
    (s.profil / "cron").mkdir(parents=True)
    s.zadania(zadanie("abcdef012345", "s-web"), zadanie("web-raport", None))
    s.odpowiedz("abcdef012345", "Strona działa.")
    s.odpowiedz("web-raport", "Raport z repo.")                    # rutyna bez rozmowy zostaje w Aktualizacjach
    s.db.usun(s.boczna)
    s.runda()
    assert s.teksty(s.glowna) == ["Strona działa."]
    pozycje = sc.pozycje_kontekstu(s.db, Czytnik(), s.glowna)      # Jarvo też go nie przegapi
    assert len(kt.przegapione(pozycje, agent="jarvo", widzial_at=T + 45)) == 1


def test_koordynator_o_innej_nazwie_dostaje_wynik(s):
    s.db.ustaw_sesje(s.boczna, "jarvo-web", "s-web")
    s.db.usun(s.boczna)
    s.rozmowcy.agenci = type("A", (), {"rozmowcy": lambda self, w=None: ag.rozmowcy_floty(
        [{"name": "szef", "nazwa": "Szef", "rodzaj": "orchestrator"}])})()
    s.rozmowcy.synchronizuj()
    s.rozmowcy.raporty([{"id": "jarvo-web/abcdef012345/x", "profil": "jarvo-web", "rodzaj": "abcdef012345",
                         "nazwa": "DM", "ts": T, "tekst": "Strona działa.", "blad": False, "sesja": "s-web"}])
    assert s.teksty(s.db.rozmowca("f:szef")["watek_id"]) == ["Strona działa."]


@pytest.mark.parametrize("jezyk,zdanie", [
    ("en", "Reminder: not done (HTTP 500)."), ("pl", "Przypomnienie: nie zrobiłem tego (HTTP 500).")])
def test_blad_bez_nazwy_w_jezyku_polecenia(jezyk, zdanie):
    assert rc.zdanie_bledu({"tekst": "HTTP 500", "jednorazowa": True, "jezyk": jezyk}) == zdanie


def test_slad_stosu_zaczynajacy_sie_od_nazwy_jest_jednym_zdaniem():
    rap = {"nazwa": "API", "jednorazowa": True, "tekst": 'API: boom\nTraceback:\n  File "x.py"\nValueError: zły klucz'}
    assert rc.zdanie_bledu(rap) == "API: nie zrobiłem tego (zły klucz)."


def test_cykliczna_rutyna_z_rozmowy_milczy_gdy_nic_nowego_a_ten_sam_wynik_oddaje_za_kazdym_razem(s):
    s.zadania(zadanie("abcdef012345", schedule={"kind": "interval", "minutes": 60}, enabled=True))
    s.odpowiedz("abcdef012345", "[SILENT]", stem="1")
    s.runda()
    for stem in "23":
        s.odpowiedz("abcdef012345", "Weź lek.", stem=stem, ts=s.teraz)
        s.runda()
    assert s.teksty(s.boczna) == ["Weź lek.", "Weź lek."]


@pytest.mark.parametrize("prompt,j", [("Sprawdź DM", "pl"), ("Check my messages", "en")])
def test_po_czekaniu_jedno_sprostowanie_i_jedno_zdarzenie_na_wpis(s, prompt, j):
    job = "a" * 12
    s.zadania(zadanie(job, nazwa="DM", prompt=prompt, enabled=True, state="scheduled"))
    s.runda(300)
    s.runda()
    s.wykonanie("e", job, "missed", koniec=s.teraz)
    s.runda()
    s.runda()
    assert s.rozmowcy.hub.os == [s.boczna, s.boczna]
    s.restart()
    s.runda(300)
    assert s.teksty(s.boczna) == [pr.zdanie(k, j, nazwa="DM", godzina=datetime.fromtimestamp(T).strftime("%H:%M"))
                                  for k in ("czeka", "minelo")]
    assert not s.rozmowcy.hub.os


@pytest.mark.parametrize("prompt,j", [("Sprawdź DM", "pl"), ("Check my messages", "en")])
@pytest.mark.parametrize("stan", ["unknown", "failed", "missed"])
def test_cykliczne_bez_pliku_tylko_biezace_wykonanie(s, prompt, j, stan):
    a, b, c, d = (i * 12 for i in "abcd")
    s.zadania(*(zadanie(i, nazwa="DM", prompt=prompt, schedule={"kind": "interval", "minutes": 60},
                        enabled=True, state="scheduled") for i in (a, b, c, d)))
    s.wykonanie("dawne", d, stan, start=T - 90000, koniec=T - 89900)
    s.wykonanie("poprzednie", c, stan, start=T - 3600, koniec=T - 3500)
    s.wykonanie("nowsze", c, "completed", koniec=T + 30)
    s.wykonanie("z-plikiem", b, "failed", koniec=T + 30)
    s.zapis(b, "# Cron Job: DM\n\n## Error\n\nHTTP 500\n")
    s.wykonanie("bez-pliku", a, stan, koniec=T + 30)
    if stan == "missed":
        with sqlite3.connect(s.profil / "cron" / "executions.db") as db:
            db.execute("ALTER TABLE executions ADD COLUMN scheduled_instant TEXT")
            db.execute("UPDATE executions SET scheduled_instant=? WHERE id='bez-pliku'", (iso(T - 3600),))
        db.close()
    s.runda(300)
    (s.profil / "cron" / "output" / b / "2026-12-23_20-00-00.md").unlink()
    s.runda()
    assert s.rozmowcy.hub.os == [s.boczna, s.boczna]
    s.restart()
    s.runda(300)
    assert s.teksty(s.boczna) == [
        "DM: not done (HTTP 500)." if j == "en" else "DM: nie zrobiłem tego (HTTP 500).",
        pr.zdanie("minelo" if stan == "missed" else "przerwane", j, nazwa="DM",
                  godzina=datetime.fromtimestamp(T - 3600).strftime("%H:%M"))]
    assert not s.teksty(s.glowna)
    assert not s.rozmowcy.hub.os


def test_brak_startu_i_przerwana_praca_daja_jedno_zdanie_raz(s):
    s.zadania(zadanie("aaaaaaaaaaaa", nazwa="Czeka", enabled=True, state="scheduled"),
              zadanie("bbbbbbbbbbbb", nazwa="Minęło"), zadanie("cccccccccccc", nazwa="Padło"),
              zadanie("dddddddddddd", nazwa="Puste"), zadanie("eeeeeeeeeeee", nazwa="Trwa", enabled=True),
              zadanie("ffffffffffff", nazwa="Zatrzymane"), zadanie("111111111111", nazwa="Wstrzymane", state="paused"))
    s.wykonanie("e2", "bbbbbbbbbbbb", "missed", koniec=T + 130)
    s.wykonanie("e3", "cccccccccccc", "unknown", koniec=T + 60)
    s.wykonanie("e4", "dddddddddddd", "completed", koniec=T + 60)
    s.wykonanie("e5", "eeeeeeeeeeee", "running")
    s.wykonanie("e6", "ffffffffffff", "cancelled", koniec=T + 60)
    s.runda()
    assert s.teksty(s.boczna) == []                                # harmonogram ma jeszcze czas na start i zapis
    s.runda(600)
    g = datetime.fromtimestamp(T).strftime("%H:%M")
    oczekiwane = sorted([f"Czeka: nie ruszyło o {g}. Zrobię to, gdy tylko harmonogram znów zadziała.",
                         f"Minęło: nie ruszyło o {g}, więc tego nie zrobiłem.",
                         "Padło: praca przerwała się w trakcie, więc nie mam wyniku.",
                         "Puste: praca skończyła się bez odpowiedzi."])
    assert sorted(s.teksty(s.boczna)) == oczekiwane
    s.restart()
    s.runda(600)
    assert sorted(s.teksty(s.boczna)) == oczekiwane
    # brama wróciła i nadrobiła spóźnione przypomnienie: wynik i tak przychodzi
    s.odpowiedz("aaaaaaaaaaaa", "Andre odpisał.", ts=s.teraz)
    s.runda()
    assert s.teksty(s.boczna)[-1] == "Andre odpisał."


def test_po_wspolnym_starcie_brama_ma_czas_nadrobic(s):
    """Komputer był wyłączony o 20:00 i wstał po godzinie: panel nie ogłasza braku startu, zanim ruszy harmonogram."""
    z = pr.zadania(s.profil)
    assert z == {}
    s.zadania(zadanie("abcdef012345", enabled=True, state="scheduled"))
    z = pr.zadania(s.profil)
    assert pr.przepadle(s.profil, z, T + 3630, od=T + 3600) == []
    assert [p["klucz"] for p in pr.przepadle(s.profil, z, T + 3800, od=T + 3600)] == [f"nie-ruszylo-{int(T)}"]
    assert pr.przepadle(s.profil, z, T + 86_500) == []             # dawny termin to historia


def test_przestawione_przypomnienie_nie_bierze_starego_wykonania(s):
    s.zadania(zadanie("abcdef012345", enabled=True, state="scheduled"))
    s.wykonanie("stare", "abcdef012345", "failed", start=T - 7200, koniec=T - 7100)
    assert [p["klucz"] for p in pr.przepadle(s.profil, pr.zadania(s.profil), T + 600)] == [f"nie-ruszylo-{int(T)}"]


def test_nieczytelna_ksiega_wykonan_to_nie_brak_startu(s):
    s.zadania(zadanie("abcdef012345", enabled=True, state="scheduled"))
    (s.profil / "cron" / "executions.db").write_bytes(b"to nie jest baza" * 100)
    with pytest.raises(sqlite3.Error):
        pr.przepadle(s.profil, pr.zadania(s.profil), T + 600)
    s.runda(600)
    assert s.teksty(s.boczna) == []


def test_rutyna_z_repo_i_innego_kanalu_nie_ma_rozmowy(s):
    s.zadania(zadanie("jarvo-patrol", None), zadanie("abcdef012345", origin={"platform": "telegram", "chat_id": "1"}),
              "śmieć", {"name": "bez id"})
    assert {k: v["sesja"] for k, v in pr.zadania(s.profil).items()} == {"jarvo-patrol": None, "abcdef012345": None}


@pytest.mark.parametrize("tekst,jezyk", [
    ("Check whether Andre has replied", "en"), ("Remind me to call mom at 5pm", "en"),
    ("Sprawdź DM", "pl"), ("sprawdz dm na instagramie", "pl"), ("DM", "pl"), ("Take the Żabka order", "en"),
    ("Remind me to call Paweł about the meeting in Kraków", "en"), ("Zadzwoń do Łukasza", "pl"),
    ("Weź lek", "pl"), ("sprawdz to w the New York Times", "pl"), ("Ping Andre on Slack", "en"), ("Book a flight", "en"),
])
def test_jezyk_zdania_z_polecenia(tekst, jezyk):
    assert pr.jezyk(tekst) == jezyk


def test_polska_nazwa_nie_zmienia_jezyka_angielskiego_polecenia(s):
    s.zadania(zadanie("abcdef012345", nazwa="Łukasz", prompt="Follow up on invoice"),
              zadanie("0123456789ab", nazwa="Zadzwoń", prompt="Andre"))
    assert [z["jezyk"] for z in pr.zadania(s.profil).values()] == ["en", "pl"]


def test_krotkie_polecenie_bierze_jezyk_wlasciciela(s, monkeypatch):
    monkeypatch.delenv("JARVO_KNOWLEDGE_DIR", raising=False)
    s.zadania(zadanie("abcdef012345", nazwa="DM", prompt="DM Andre"), zadanie("0123456789ab", prompt="Sprawdź DM"))
    assert pr.zadania(s.profil)["abcdef012345"]["jezyk"] == "pl"
    user = s.tmp / "dane" / "jarvo" / "knowledge" / "user" / "USER.md"
    user.parent.mkdir(parents=True)
    user.write_text("# Owner\n- Language: English\n", encoding="utf-8")
    assert {k: v["jezyk"] for k, v in pr.zadania(s.profil).items()} == {"abcdef012345": "en", "0123456789ab": "pl"}
    inny = s.tmp / "inny-skarbiec"
    monkeypatch.setenv("JARVO_KNOWLEDGE_DIR", str(inny))
    assert pr.zadania(s.profil)["abcdef012345"]["jezyk"] == "pl"
    (inny / "user").mkdir(parents=True)
    (inny / "user" / "USER.md").write_text("- Język: angielski\n", encoding="utf-8")
    assert pr.zadania(s.profil)["abcdef012345"]["jezyk"] == "en"
