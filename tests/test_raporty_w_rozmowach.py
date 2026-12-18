"""Raport rutyny rozmówcy floty w jego wątku (hq/plugin/rozmowcy.py `raporty`, scalanie `_wpisy`): 25.11 poranny raport
specjalisty (skrypt `no_agent`, `attach_to_session`, temat 623) był tylko w Aktualizacjach. Temat bez trasy bramy (nikt
w nim jeszcze nie pisał) nie ma sesji, więc lustro Hermesa `[Cron delivery: …]` przepada; wtedy raport idzie do wątku
rozmówcy jako pozycja `rutyna` raz, cisza nigdy, temat z trasą zostaje lustru (bez dubla), koordynator bez zmian.
Prawdziwe rozmowy.db, archiwum raportów i tematy; brama i przeglądarka to atrapy."""
import json
import os
from pathlib import Path

import pytest

from conftest import load_script

rz = load_script("hq/plugin/rozmowy.py", "jarvo_test_rwr_rozmowy")
rp = load_script("hq/plugin/raporty.py", "jarvo_test_rwr_raporty")
tm = load_script("hq/plugin/tematy.py", "jarvo_test_rwr_tematy")
ag = load_script("hq/plugin/agenci.py", "jarvo_test_rwr_agenci")
rc = load_script("hq/plugin/rozmowcy.py", "jarvo_test_rwr_rozmowcy")
sc = load_script("hq/plugin/scalanie.py", "jarvo_test_rwr_scalanie")

CZAT = "-1004309644955"
FLOTA = [{"name": "jarvo", "nazwa": "Jarvo", "temat_tg": "general"},
         {"name": "jarvo-salon", "nazwa": "Salon", "temat_tg": "salon"},
         {"name": "jarvo-sklep", "nazwa": "Sklep", "temat_tg": "sklep"}]


class Agenci:
    def rozmowcy(self, wpisy=None):
        return ag.rozmowcy_floty([dict(a) for a in FLOTA])


class Hub:
    def __init__(self):
        self.zdarzenia, self.otwarte = [], set()

    def nadaj(self, typ, dane, watek_id=None):
        self.zdarzenia.append((typ, dane))

    def subskrybowane_watki(self):
        return self.otwarte


class Czytnik:                                     # wątki rozmówców bez członków: oś to same wpisy
    def linia(self, agent, sesje):
        raise AssertionError("brak członków, brak sesji do czytania")


def _zapisz(dane, profil, zadanie, stem, tresc, ts):
    p = dane / "profiles" / profil / "cron" / "output" / zadanie / f"{stem}.md"
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(tresc, encoding="utf-8")
    os.utime(p, (ts, ts))
    return p


def _skrypt(nazwa, wyjscie):
    return (f"# Cron Job: {nazwa}\n\n**Job ID:** x\n**Run Time:** 2026-11-25 08:35:30\n"
            f"**Mode:** no_agent (script)\n\n---\n\n{wyjscie}\n")


@pytest.fixture
def swiat(tmp_path):
    dane = tmp_path / "dane"
    grupy = dane / "jarvo" / "state" / "telegram-grupy.json"
    grupy.parent.mkdir(parents=True)
    grupy.write_text(json.dumps({"grupy": {CZAT: {"od": "2026-11-20", "watki": {
        "623": {"nazwa": "SKLEP"}, "624": {"nazwa": "SALON"}}}}}), encoding="utf-8")
    # Salon ma już trasę bramy w temacie 624 (właściciel tam pisał): lustro Hermesa ląduje w jego sesji
    lustro = dane / "profiles" / "jarvo-salon" / "sessions" / "sessions.json"
    lustro.parent.mkdir(parents=True)
    lustro.write_text(json.dumps({f"agent:jarvo-salon:telegram:group:{CZAT}:624": {"session_id": "s_salon"}}),
                      encoding="utf-8")
    zegar = [1_764_000_000.0]
    db = rz.Rozmowy(tmp_path / "state" / "rozmowy.db", zegar=lambda: zegar[0])
    db.migruj()
    hub = Hub()
    s = rc.Serwis(db=db, agenci=Agenci(), hub=hub, dane=dane, tematy=tm, zegar=lambda: zegar[0])
    s.synchronizuj()
    arch = rp.Archiwum(dane, tmp_path / "state" / "raporty.db", zegar=lambda: zegar[0])
    yield {"dane": dane, "db": db, "hub": hub, "s": s, "arch": arch, "zegar": zegar}
    db.zamknij()


def _watek(db, klucz):
    return db.rozmowca(klucz)["watek_id"]


def test_raport_rutyny_bez_sesji_tematu_raz_w_watku_rozmowcy(swiat):
    dane, db, hub, s, arch, zegar = (swiat[k] for k in ("dane", "db", "hub", "s", "arch", "zegar"))
    ts = zegar[0] - 60
    _zapisz(dane, "jarvo-sklep", "sklep-terminy", "2026-11-25_08-35-30",
            _skrypt("Terminy", "📅 Terminy na dziś\n1. VAT do 25.11"), ts)
    _zapisz(dane, "jarvo-sklep", "sklep-terminy", "2026-11-24_08-35-30", _skrypt("Terminy", "[SILENT]"), ts - 86400)
    _zapisz(dane, "jarvo-salon", "salon-patrol", "2026-11-25_08-00-00", _skrypt("Patrol", "🛡 2 nowe CVE"), ts)
    _zapisz(dane, "jarvo", "jarvo-daily-brief", "2026-11-25_07-50-00", _skrypt("Poranny brief", "☀️ Brief"), ts)

    zdarzenie = arch.runda(po_nowych=s.raporty)
    assert len(zdarzenie["nowe"]) == 3                       # Aktualizacje: wszystkie raporty poza ciszą

    sklep = _watek(db, "f:jarvo-sklep")
    poz = sc.os_watku(db, Czytnik(), sklep)["pozycje"]
    assert [(p["rodzaj"], p["agent"], p["rutyna"], p["tekst"]) for p in poz] == [
        ("rutyna", "jarvo-sklep", {"nazwa": "Terminy"}, "📅 Terminy na dziś\n1. VAT do 25.11")]
    assert poz[0]["ts"] == ts
    w = db.watek(sklep)
    assert w["nieprzeczytane"] == 1 and w["podglad"].startswith("Sklep · Terminy: 📅 Terminy na dziś")
    assert ("watek.os", {"watek_id": sklep, "agent": "jarvo-sklep"}) in hub.zdarzenia
    assert [d["watek"]["nieprzeczytane"] for t, d in hub.zdarzenia if t == "watek.zmiana"] == [1]
    # agent nie ma raportu w swojej sesji panelu: blok kontekstu niesie go linią systemu z plikiem raportu
    kontekst = sc.pozycje_kontekstu(db, Czytnik(), sklep)
    assert kontekst[0]["rodzaj"] == "system" and kontekst[0]["tekst"].startswith("raport rutyny „Terminy”: 📅")
    assert Path(kontekst[0]["pliki"][0]).as_posix().endswith(
        "profiles/jarvo-sklep/cron/output/sklep-terminy/2026-11-25_08-35-30.md")

    # temat z trasą bramy (lustro Hermesa już na osi) i koordynator: bez wpisu
    for klucz in ("f:jarvo-salon", "f:jarvo"):
        assert db.wpisy(_watek(db, klucz)) == []

    # raporty z doby po restarcie silnika (te same raporty jeszcze raz): bez dubla i bez nowego sygnału
    przed = len(hub.zdarzenia)
    assert s.raporty(arch.lista(od=ts - 86400)["raporty"]) == 0
    assert len(sc.os_watku(db, Czytnik(), sklep)["pozycje"]) == 1 and len(hub.zdarzenia) == przed


def test_raport_w_otwartym_watku_bez_nieprzeczytanych_i_po_ostatnim_wpisie(swiat):
    dane, db, hub, s, arch, zegar = (swiat[k] for k in ("dane", "db", "hub", "s", "arch", "zegar"))
    sklep = _watek(db, "f:jarvo-sklep")
    db.dodaj_wpis(sklep, rodzaj="wlasciciel", tekst="co nowego?", at=zegar[0])
    hub.otwarte.add(sklep)
    _zapisz(dane, "jarvo-sklep", "sklep-terminy", "a", _skrypt("Terminy", "1. ZUS"), zegar[0] - 30)
    assert s.raporty(arch.zbierz()) == 1
    poz = sc.os_watku(db, Czytnik(), sklep)["pozycje"]
    assert [p["rodzaj"] for p in poz] == ["wlasciciel", "rutyna"]     # czas rośnie z kolejnością wpisów
    assert db.watek(sklep)["nieprzeczytane"] == 0


def test_telegram_wylaczony_w_configu_bramy(tmp_path):
    """30.11 właściciel: „Telegrama ma nie być w obiegu”. Nagłówek „wspólna rozmowa” brał kanał z tematu Telegrama
    rozmówcy; przy `platforms.telegram.enabled: false` rozmówcy nie mają tematu, a bez configu działa jak dotąd."""
    from conftest import load_script
    r = load_script("hq/plugin/rozmowcy.py", "jarvo_test_tg_rozmowcy")
    assert r.telegram_wlaczony(tmp_path)
    (tmp_path / "config.yaml").write_text("platforms:\n  telegram:\n    enabled: false\n", encoding="utf-8")
    assert not r.telegram_wlaczony(tmp_path)
    (tmp_path / "config.yaml").write_text("platforms:\n  telegram:\n    reply_to_mode: first\n", encoding="utf-8")
    assert r.telegram_wlaczony(tmp_path)


def test_awaria_licznika_i_restart_po_zapisie_do_aktualizacji(swiat, monkeypatch):
    import sqlite3
    from concurrent.futures import ThreadPoolExecutor

    dane, db, s, arch, zegar = (swiat[k] for k in ("dane", "db", "s", "arch", "zegar"))
    wid = _watek(db, "f:jarvo-sklep")
    _zapisz(dane, "jarvo-sklep", "limit", "pierwszy", _skrypt("Limit", "Zostało 5%"), zegar[0])

    def awaria(*args, **kwargs):
        raise sqlite3.OperationalError("disk full")

    with ThreadPoolExecutor(max_workers=1) as pula:
        with monkeypatch.context() as m:
            m.setattr(db, "aktywnosc", awaria)
            with pytest.raises(sqlite3.OperationalError):
                pula.submit(arch.runda, s.raporty).result()
        assert not db.wpisy(wid) and db.watek(wid)["nieprzeczytane"] == 0
        assert len(arch.lista()["raporty"]) == 1
        nowy = rp.Archiwum(dane, arch.plik, zegar=lambda: zegar[0])
        assert pula.submit(nowy.runda, s.raporty).result() is None
        assert db.watek(wid)["nieprzeczytane"] == 1
        assert [x["tekst"] for x in db.wpisy(wid)] == ["Zostało 5%"]
        zegar[0] += 60
        pula.submit(nowy.runda, s.raporty).result()
        assert db.watek(wid)["nieprzeczytane"] == 1 and len(db.wpisy(wid)) == 1


def test_bez_telegrama_raport_koordynatora_w_jego_watku(swiat):
    """30.11: po wyłączeniu Telegrama poranny brief Jarva (deliver local) nie miał lustra w temacie General i nie trafił
    do jego wątku w panelu; bez Telegrama raport koordynatora idzie do wątku jak u specjalisty."""
    dane, db, s, arch, zegar = (swiat[k] for k in ("dane", "db", "s", "arch", "zegar"))
    (dane / "config.yaml").write_text("platforms:\n  telegram:\n    enabled: false\n", encoding="utf-8")
    s.synchronizuj()
    _zapisz(dane, "jarvo", "jarvo-daily-brief", "2026-11-30_07-53-09", _skrypt("Poranny brief", "☀️ Brief"), zegar[0] - 60)
    arch.runda(po_nowych=s.raporty)
    poz = sc.os_watku(db, Czytnik(), _watek(db, "f:jarvo"))["pozycje"]
    assert [(p["rodzaj"], p["rutyna"], p["tekst"]) for p in poz] == [("rutyna", {"nazwa": "Poranny brief"}, "☀️ Brief")]


def _odpowiedz(nazwa, tekst):
    return f"# Cron Job: {nazwa}\n\n**Job ID:** jarvo-patrol\n\n## Prompt\n\nx\n\n## Response\n\n{tekst}\n"


def test_patrol_w_aktualizacjach_do_rozmowy_tylko_decyzja(swiat):
    """1.12 (u kolegi bez Telegrama): patrol wpisał do rozmowy z Jarvem listę pięciu zablokowanych zadań z „naruszeniem
    protokołu”. Cały raport zostaje w Aktualizacjach, a do rozmowy idzie samo zdanie z linii „Do decyzji:”."""
    dane, db, s, arch, zegar = (swiat[k] for k in ("dane", "db", "s", "arch", "zegar"))
    (dane / "config.yaml").write_text("platforms:\n  telegram:\n    enabled: false\n", encoding="utf-8")
    s.synchronizuj()
    _zapisz(dane, "jarvo", "jarvo-patrol", "2026-12-01_16-00-00",
            _odpowiedz("Patrol floty", "Pięć zadań stoi, dopisałem komentarze."), zegar[0] - 120)
    _zapisz(dane, "jarvo", "jarvo-patrol", "2026-12-01_16-30-00",
            _odpowiedz("Patrol floty", "Odblokowałem dwa zadania.\n\n**Do decyzji:** Czy film może mieć muzykę z biblioteki "
                       "YouTube? Bez tego montaż stoi."), zegar[0] - 60)
    zdarzenie = arch.runda(po_nowych=s.raporty)
    assert len(zdarzenie["nowe"]) == 2                                    # oba raporty w Aktualizacjach
    assert "Odblokowałem" in arch.lista(rodzaj="jarvo-patrol")["raporty"][0]["tekst"]
    poz = sc.os_watku(db, Czytnik(), _watek(db, "f:jarvo"))["pozycje"]
    assert [(p["rutyna"], p["tekst"]) for p in poz] == [
        ({"nazwa": "Patrol floty"}, "Czy film może mieć muzykę z biblioteki YouTube? Bez tego montaż stoi.")]
    assert rc.do_rozmowy({"rodzaj": "jarvo-patrol", "tekst": "Do decyzji: x", "blad": True}) == ""
    assert rc.do_rozmowy({"rodzaj": "jarvo-daily-brief", "tekst": "☀️ Brief"}) == "☀️ Brief"


def test_blad_rutyny_jednym_zdaniem_bez_sladu_stosu():
    """11.12 Mac właściciela: w rozmowie Jarva stał ślad stosu z cron/scheduler.py; teraz jedno zdanie."""
    slad = ("Traceback (most recent call last):\n  File \"/x/cron/scheduler.py\", line 2530, in run_job\n"
            "    raise RuntimeError(...)\nRuntimeError: Provider has been unresponsive (no response received) for 5\n"
            "consecutive stale attempts. Switch models or start a new session.")
    t = rc.do_rozmowy({"rodzaj": "brief", "nazwa": "Poranny brief", "blad": True, "tekst": slad})
    assert t == "Poranny brief: nie zrobiłem jej, bo model nie odpowiadał. Spróbuję przy następnym terminie."
    inny = rc.do_rozmowy({"rodzaj": "brief", "nazwa": "Brief", "blad": True, "tekst": "ValueError: zły plik"})
    assert inny == "Brief: nie zrobiłem jej (zły plik)." and "Traceback" not in t


def test_zdanie_bledu_bez_myslnikow_i_ucietego_stosu():
    """Przegląd F: błąd rutyny nie przepuszcza myślników ani uciętych linii Traceback/File do rozmowy właściciela."""
    z_myslnikiem = rc.do_rozmowy({"rodzaj": "brief", "nazwa": "Brief", "blad": True,
                                  "tekst": "RuntimeError: Provider failed \u2014 check key"})
    assert "\u2014" not in z_myslnikiem and "\u2013" not in z_myslnikiem and "Provider failed" in z_myslnikiem
    slad_uciety = 'Traceback (most recent call last):\n  File "/x/cron/scheduler.py", line 10, in run'
    uciety = rc.do_rozmowy({"rodzaj": "brief", "nazwa": "Brief", "blad": True, "tekst": slad_uciety})
    assert uciety == "Brief: nie zrobiłem jej." and "File" not in uciety and "Traceback" not in uciety
