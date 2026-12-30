"""Strażnik zgód: telefon floty prowadzi jedno zadanie naraz i blokada prywatnego numeru właściciela (26.11)."""
from __future__ import annotations

import hashlib
import importlib.util
import json
import os
import sys
import time
from pathlib import Path

import pytest

REPO = Path(__file__).resolve().parents[1]
_spec = importlib.util.spec_from_file_location("jarvo_zgody_plugin_telefon", REPO / "zgody" / "plugin" / "__init__.py")
z = importlib.util.module_from_spec(_spec)
sys.modules["jarvo_zgody_plugin_telefon"] = z
_spec.loader.exec_module(z)

IP = {"first": "100.99.0.1", "second": "100.99.0.2", "third": "100.99.0.3"}
NUMER_TESTOWY = "600100200"          # fikcyjny numer tylko dla testu


@pytest.fixture
def straz(tmp_path, monkeypatch):
    home = tmp_path / "dane" / "profiles" / "jarvo"
    home.mkdir(parents=True)
    monkeypatch.setattr(z, "_hermes_home", lambda: home)
    monkeypatch.setattr(z, "_decyzja", lambda tool_name, args, task_id: None)
    monkeypatch.setattr(z, "_mapa_ip", lambda: {ip: n for n, ip in IP.items()})
    monkeypatch.setattr(z, "_NUMERY_CACHE", {})
    monkeypatch.setattr(z._przypomnienia, "_TERMINAL", z._przypomnienia.collections.OrderedDict())
    for sesja in ("s1", "s2"):
        z._przypomnienia.zapamietaj_narzedzia(sesja, {"body": {"tools": [{"name": "terminal"}]}})
    # lista z buildu (fleet.yaml `prywatny_numer`); brak pliku = nikt nie wpisuje prywatnego numeru
    monkeypatch.setattr(z, "PROFILE_NUMERU", tmp_path / "prywatny-numer.json")
    monkeypatch.setattr(z, "_cialo_odpowiada", lambda nazwa: False)       # ciało PhoneUse nie odpowiada
    monkeypatch.delenv("HERMES_KANBAN_TASK", raising=False)
    monkeypatch.delenv("PHONEUSE_ONLY", raising=False)
    return home


def hak(narzedzie, sesja="s1", **args):
    return z.straznik_zgod(tool_name=narzedzie, args=args, task_id="t", session_id=sesja)


def zablokowane(w):
    return bool(w) and w["action"] == "block"


def test_jedno_zadanie_na_kilku_telefonach(straz):
    """29.11 właściciel: „na każdym telefonie załóż konto”, a strażnik trzymał zadanie na first i blokował second
    i third. Jedno zadanie działa na każdym telefonie (MCP, przepis, adb, pętla adb po telefonach)."""
    assert hak("mcp__phone__act", cmd="tap") is None              # brak phone = first
    assert hak("mcp__phone__act", phone="third", cmd="tap") is None
    assert hak("mcp__phone__run_recipe", phone="second", name="lista") is None
    assert hak("terminal", command=f"adb -s {IP['third']}:5555 shell am start -a android.intent.action.VIEW") is None
    polecenie = f"for N in first:{IP['first']} third:{IP['third']}; do adb -s ${{N#*:}}:5555 shell input keyevent 3; done"
    assert hak("terminal", command=polecenie) is None
    assert hak("mcp__phone__read_list", phone="third") is None


def test_inne_zadanie_nie_wchodzi_na_zajety_telefon_wielu(straz):
    """Zadanie na kilku telefonach zajmuje każdy z nich: inne zadanie nie stuka w żaden, wolny dalej działa."""
    assert hak("terminal", command=f"for S in {IP['first']} {IP['second']}; do adb -s $S:5555 shell input tap 1 2; done") is None
    assert zablokowane(hak("mcp__phone__act", sesja="s2", phone="second", cmd="tap"))
    assert hak("mcp__phone__act", sesja="s2", phone="third", cmd="tap") is None


def test_odczyt_nie_wiaze_i_nie_blokuje(straz):
    """27.11: Jarvo sprawdzał, czy na którymś telefonie jest OLX, a strażnik blokował odczyt wszystkich telefonów."""
    assert hak("mcp__phone__act", phone="third", cmd="tap") is None
    assert hak("mcp__phone__list_phones") is None
    assert hak("mcp__phone__ping", phone="second") is None
    assert hak("mcp__phone__screen", phone="first") is None
    polecenie = f"for S in {IP['first']} {IP['third']}; do adb -s $S:5555 shell pm list packages | grep olx; done"
    assert hak("terminal", command=polecenie) is None
    assert hak("terminal", command="ls 100.99.0.1") is None        # bez adb nie dotyczy telefonu


def test_telefon_zajety_przez_inne_zadanie(straz, monkeypatch):
    """28.11: SMS Jarva w rozmowie i test OLX stukały naraz w first i zgubiły się oba."""
    zegar = [5000.0]
    monkeypatch.setattr(z.time, "time", lambda: zegar[0])
    assert hak("mcp__phone__act", phone="first", cmd="tap") is None
    w = hak("mcp__phone__act", sesja="s2", phone="first", cmd="tap")
    assert zablokowane(w) and "Telefon first prowadzi teraz inne zadanie" in w["message"]
    assert hak("mcp__phone__screen", sesja="s2", phone="first") is None           # odczyt wolny
    assert hak("mcp__phone__act", phone="first", cmd="tap") is None               # właściciel działa dalej
    zegar[0] += 601
    assert hak("mcp__phone__act", sesja="s2", phone="first", cmd="tap") is None   # po 10 min bez kroku przejmuje
    assert zablokowane(hak("mcp__phone__act", phone="first", cmd="tap"))


def test_koniec_tury_zwalnia_telefon_po_minucie(straz, monkeypatch):
    """16.12: po skończonej rozmowie o baterii na second następna rozmowa czekała 10 min („inne zadanie”)."""
    zegar = [5000.0]
    monkeypatch.setattr(z.time, "time", lambda: zegar[0])
    assert hak("mcp__phone__act", phone="second", cmd="tap") is None
    assert hak("mcp__phone__act", sesja="s9", phone="third", cmd="tap") is None
    z.zwolnij_po_turze(session_id="s1", task_id="t")
    assert zablokowane(hak("mcp__phone__act", sesja="s2", phone="second", cmd="tap"))     # minuta na odpowiedź
    zegar[0] += 61
    assert hak("mcp__phone__act", sesja="s2", phone="second", cmd="tap") is None          # potem wolny
    assert zablokowane(hak("mcp__phone__act", sesja="s2", phone="third", cmd="tap"))      # tura s9 trwa dalej


def test_pulpit_zajety_przez_inne_zadanie(straz):
    assert hak("pulpit", akcja="klik", x=1, y=2) is None
    assert hak("pulpit", sesja="s2", akcja="zobacz") is None                       # odczyt wolny
    w = hak("pulpit", sesja="s2", kroki=[{"akcja": "okna"}, {"akcja": "pisz", "tekst": "x"}])
    assert zablokowane(w) and "Pulpit prowadzi teraz inne zadanie" in w["message"]
    assert hak("pulpit", akcja="pisz", tekst="y") is None                          # właściciel działa dalej


# ------------------------------------------------------------------- rezerwacje: równolegle, uszkodzony plik, dwa telefony

def rezerwacje(home) -> Path:
    plik = home.parent.parent.parent / "stan" / "telefon-zadania.json"
    plik.parent.mkdir(exist_ok=True)
    return plik


def na_dwoch(*nazwy):
    return "for S in " + " ".join(IP[n] for n in nazwy) + "; do adb -s $S:5555 shell input tap 1 2; done"


ZADANIE = """
import importlib.util, json, sys, time
from pathlib import Path
spec = importlib.util.spec_from_file_location("z", sys.argv[1])
z = importlib.util.module_from_spec(spec)
sys.modules["z"] = z
spec.loader.exec_module(z)
z._hermes_home = lambda: Path(sys.argv[2])
nr = int(sys.argv[3])
while time.time() < float(sys.argv[4]):          # wszystkie procesy ruszają naraz
    pass
wspolne = [z._zajmij_zasoby([f"wspolny{i}"], f"karta:{nr}") is None for i in range(20)]
swoje = [z._zajmij_zasoby([f"swoj{nr}-{i}"], f"karta:{nr}") is None for i in range(20)]
print(json.dumps([wspolne, swoje]))
"""


def test_dwa_zadania_naraz_nie_biora_tego_samego_telefonu(straz):
    """Osobne procesy (karty kanbana) w tej samej chwili: wspólny telefon dostaje dokładnie jedno zadanie, a rezerwacje
    pozostałych telefonów nie giną."""
    import subprocess
    start = str(time.time() + 3)
    procesy = [subprocess.Popen([sys.executable, "-c", ZADANIE, z.__file__, str(straz), str(nr), start],
                                stdout=subprocess.PIPE, text=True) for nr in range(4)]
    wyniki = [json.loads(p.communicate(timeout=60)[0]) for p in procesy]
    assert [sum(w[0][i] for w in wyniki) for i in range(20)] == [1] * 20
    assert all(all(w[1]) for w in wyniki)
    dane = json.loads(rezerwacje(straz).read_text(encoding="utf-8"))
    assert {k: v["klucz"] for k, v in dane.items() if k.startswith("swoj")} == {
        f"swoj{nr}-{i}": f"karta:{nr}" for nr in range(4) for i in range(20)}


@pytest.mark.parametrize("tresc", ["", "{\"first\": {\"klucz\": \"sesja:s1\"", "[]", "null", "\x00" * 40])
def test_uszkodzony_plik_nie_oddaje_telefonu_ani_pulpitu(straz, tresc):
    plik = rezerwacje(straz)
    plik.write_text(tresc, encoding="utf-8")
    for wywolanie in (("mcp__phone__act", {"phone": "first", "cmd": "tap"}), ("pulpit", {"akcja": "klik"}),
                      ("terminal", {"command": na_dwoch("first", "third")})):
        w = hak(wywolanie[0], sesja="s2", **wywolanie[1])
        assert zablokowane(w) and "uszkodzony" in w["message"] and "10 min" in w["message"], wywolanie
    assert hak("mcp__phone__screen", sesja="s2", phone="first") is None        # odczyt dalej wolny
    z.zwolnij_po_turze(session_id="s2", task_id="t")
    assert plik.read_text(encoding="utf-8") == tresc                          # nikt go nie nadpisał
    dawno = time.time() - z._ZAJETY_S - 1
    os.utime(plik, (dawno, dawno))                                            # żadna rezerwacja nie może już trwać
    assert hak("mcp__phone__act", sesja="s2", phone="first", cmd="tap") is None
    assert json.loads(plik.read_text(encoding="utf-8"))["first"]["klucz"] == "sesja:s2"


@pytest.mark.parametrize("wpis", ["sesja:s1", None, {"klucz": "sesja:s1"}, {"t": 5}, {"klucz": 7, "t": 5},
                                  {"klucz": "sesja:s1", "t": "przed chwilą"}, {"klucz": "sesja:s1", "t": float("nan")},
                                  {"klucz": "sesja:s1", "t": True}, {"klucz": "sesja:s1", "t": float("-inf")}])
def test_uszkodzony_wpis_blokuje_tylko_swoj_telefon(straz, wpis):
    plik = rezerwacje(straz)
    plik.write_text(json.dumps({"first": wpis, "third": {"klucz": "sesja:s9", "t": time.time()}}), encoding="utf-8")
    assert hak("mcp__phone__act", sesja="s2", phone="second", cmd="tap") is None
    w = hak("mcp__phone__act", sesja="s2", phone="first", cmd="tap")
    assert zablokowane(w) and "uszkodzony" in w["message"]
    dane = json.loads(plik.read_text(encoding="utf-8"))
    assert dane["third"]["klucz"] == "sesja:s9" and time.time() - dane["first"]["t"] < 60   # zapis innego zadania
    dane["first"]["t"] -= z._ZAJETY_S                                                      # nie przedłuża blokady
    plik.write_text(json.dumps(dane), encoding="utf-8")
    assert hak("mcp__phone__act", sesja="s2", phone="first", cmd="tap") is None


def test_polecenie_na_dwa_telefony_bierze_oba_albo_zaden(straz):
    assert hak("mcp__phone__act", sesja="s9", phone="third", cmd="tap") is None
    w = hak("terminal", command=na_dwoch("first", "third"))
    assert zablokowane(w) and "Telefon third prowadzi teraz inne zadanie" in w["message"]
    assert hak("mcp__phone__act", sesja="s2", phone="first", cmd="tap") is None    # first nie został zajęty po odmowie
    assert hak("terminal", sesja="s2", command=na_dwoch("first", "second")) is None
    assert {n: v["klucz"] for n, v in json.loads(rezerwacje(straz).read_text(encoding="utf-8")).items()} == {
        "first": "sesja:s2", "second": "sesja:s2", "third": "sesja:s9"}


def test_bez_zapisu_rezerwacji_telefon_i_pulpit_nie_sa_wolne(straz):
    rezerwacje(straz).with_suffix(".lock").mkdir()
    for w in (hak("mcp__phone__act", phone="first", cmd="tap"), hak("pulpit", akcja="klik")):
        assert zablokowane(w) and "nie udało się zarezerwować" in w["message"]
    assert hak("mcp__phone__screen", phone="first") is None


def test_cofniety_zegar_nie_oddaje_telefonu_i_nie_blokuje_go_na_zawsze(straz, monkeypatch):
    zegar = [90000.0]
    monkeypatch.setattr(z.time, "time", lambda: zegar[0])
    assert hak("mcp__phone__act", phone="first", cmd="tap") is None
    zegar[0] = 5000.0
    assert zablokowane(hak("mcp__phone__act", sesja="s2", phone="first", cmd="tap"))
    zegar[0] += 300
    assert zablokowane(hak("mcp__phone__act", sesja="s2", phone="first", cmd="tap"))
    zegar[0] += 301
    assert hak("mcp__phone__act", sesja="s2", phone="first", cmd="tap") is None


def test_uszkodzony_plik_po_cofnieciu_zegara_blokuje_dziesiec_minut_od_teraz(straz, monkeypatch):
    plik = rezerwacje(straz)
    plik.write_text("{", encoding="utf-8")                                    # zapis z „przyszłości” (teraz systemu)
    zegar = [5000.0]
    monkeypatch.setattr(z.time, "time", lambda: zegar[0])
    assert zablokowane(hak("mcp__phone__act", phone="first", cmd="tap"))
    zegar[0] += z._ZAJETY_S - 1
    assert zablokowane(hak("mcp__phone__act", phone="first", cmd="tap"))
    zegar[0] += 2
    assert hak("mcp__phone__act", phone="first", cmd="tap") is None


def test_watki_jednego_procesu_nie_biora_tego_samego_telefonu(straz):
    """Hermes woła narzędzia sesji z puli wątków jednego procesu."""
    import threading
    from concurrent.futures import ThreadPoolExecutor
    razem = threading.Barrier(8)

    def zadanie(nr):
        moje = 0
        for i in range(20):
            razem.wait(timeout=30)
            moje += hak("mcp__phone__act", sesja=f"s{nr}", phone=f"telefon{i}", cmd="tap") is None
        return moje

    with ThreadPoolExecutor(8) as pula:
        assert sum(pula.map(zadanie, range(8))) == 20


@pytest.mark.parametrize("stan,profil,telefon", [
    ({}, "jarvo", "first"), ({"telefon": "second"}, "jarvo", "second"),
    ({"telefon": "second", "profile": {"jarvo-sklep": "third"}}, "jarvo", "second"),
    ({"telefon": "second", "profile": {"jarvo": "third"}}, "jarvo", "second"),
    ({"telefon": "second", "profile": {"jarvo-sklep": "third"}}, "jarvo-sklep", "third")])
def test_bez_nazwy_zajmuje_telefon_ktory_wezmie_serwer(straz, monkeypatch, stan, profil, telefon):
    """PHONEUSE bez `phone` bierze PHONEUSE_ONLY albo PHONEUSE_PHONE ze swojego wpisu; Hermes tych zmiennych nie ma."""
    plik = rezerwacje(straz).with_name("telefon.json")
    plik.write_text(json.dumps({"wlaczony": True, "adresy": {n: f"{ip}:5555" for n, ip in IP.items()}, **stan}),
                    encoding="utf-8")
    monkeypatch.setattr(z, "_MAPA", {"t": 0.0, "ip": {}})
    monkeypatch.setattr(z, "_hermes_home", lambda: straz.parent / profil)
    assert hak("mcp__phone__act", cmd="tap") is None
    for inny in IP:
        assert zablokowane(hak("mcp__phone__act", sesja="s2", phone=inny, cmd="tap")) is (inny == telefon), inny


def test_nowy_przydzial_nie_omija_rezerwacji_innej_sesji(straz, monkeypatch):
    plik = rezerwacje(straz).with_name("telefon.json")
    monkeypatch.setattr(z, "_hermes_home", lambda: straz.parent / "jarvo-sklep")
    stan = {"wlaczony": True, "adresy": IP, "telefon": "first", "profile": {"jarvo-sklep": "second"}}
    plik.write_text(json.dumps(stan), encoding="utf-8")
    assert hak("mcp__phone__task", sesja="sklep") is None
    monkeypatch.setattr(z, "_hermes_home", lambda: straz)
    assert hak("mcp__phone__act", sesja="inna", phone="third", cmd="tap") is None
    stan["profile"]["jarvo-sklep"] = "third"
    nowy = plik.with_suffix(".tmp")
    nowy.write_text(json.dumps(stan), encoding="utf-8")
    nowy.replace(plik)
    monkeypatch.setattr(z, "_hermes_home", lambda: straz.parent / "jarvo-sklep")
    w = hak("mcp__phone__task", sesja="sklep")
    assert zablokowane(w) and "third" in w["message"] and "sesja:inna" in w["message"]
    monkeypatch.setattr(z, "_hermes_home", lambda: straz)
    assert hak("mcp__phone__act", sesja="inna", phone="first", cmd="tap") is None


@pytest.mark.parametrize("drugie", ["adb shell input tap 1 2", "adb -s $S shell settings put system x 1"])
def test_adb_drugi_nieznany_cel_nie_gubi_rezerwacji(straz, drugie):
    assert hak("mcp__phone__act", sesja="inna", phone="third", cmd="tap") is None
    w = hak("terminal", command=f"adb -s {IP['first']}:5555 shell input tap 1 2; {drugie}")
    assert zablokowane(w) and "third" in w["message"]
    assert hak("mcp__phone__act", sesja="s2", phone="first", cmd="tap") is None


def test_adb_odczyt_z_innego_telefonu_nie_zajmuje_go(straz):
    assert hak("mcp__phone__act", sesja="inna", phone="third", cmd="tap") is None
    cmd = f"adb -s {IP['third']}:5555 exec-out screencap -p; adb -s {IP['first']}:5555 shell input tap 1 2"
    assert hak("terminal", command=cmd) is None
    assert zablokowane(hak("mcp__phone__act", sesja="inna", phone="first", cmd="tap"))


def test_adb_w_liscie_argumentow_nie_wchodzi_na_zajety_telefon_usb(straz, monkeypatch):
    monkeypatch.setattr(z, "_mapa_ip", lambda: {"USB_1234": "second"})
    assert hak("mcp__phone__act", sesja="inna", phone="second", cmd="tap") is None
    kod = 'subprocess.run(["adb", "-s", "USB_1234", "shell", "input", "tap", "1", "2"])'
    w = hak("execute_code", code=kod)
    assert zablokowane(w) and "second" in w["message"]


@pytest.mark.parametrize("polecenie,blokada", [
    ("adb shell input tap 1 2", True), ("adb -s $S shell input tap 1 2", True),          # nie wiadomo który: każdy
    ("adb -s pixel-dom:5555 shell input tap 1 2", True), ("adb -s emulator-5554 shell input tap 1 2", False),
    ("adb shell input text 100.99.0.1", True), ("adb -s 100.99.0.1:5555 shell input text pixel-dom", False),
    ("ANDROID_SERIAL=pixel-dom:5555 adb shell input tap 1 2", True),
    ("adb -s 100.99.0.1:5555 shell input tap 1 2", False), ("adb -s moj-pixel-dom:5555 shell input tap 1 2", False),
])
def test_adb_bez_adresu_ip_tez_rezerwuje(straz, monkeypatch, polecenie, blokada):
    monkeypatch.setattr(z, "_mapa_ip", lambda: {IP["first"]: "first", "pixel-dom": "second"})
    assert hak("mcp__phone__act", sesja="s9", phone="second", cmd="tap") is None
    assert zablokowane(hak("terminal", command=polecenie)) is blokada


def test_przewijanie_listy_nie_wchodzi_w_cudza_prace(straz):
    """`find` i `read_list` przewijają ekran, na którym inne zadanie właśnie stuka po numerach wierszy."""
    assert hak("mcp__phone__act", phone="first", cmd="tap") is None
    for narzedzie in ("mcp__phone__find", "mcp__phone__read_list"):
        assert zablokowane(hak(narzedzie, sesja="s2", phone="first"))
        assert hak(narzedzie, phone="first") is None


@pytest.mark.parametrize("blad", ["stat", "urwany", "zly_typ", "pusty_obiekt", "bledny_odcisk"])
def test_odmowa_odczytu_listy_nie_odslania_numeru(straz, monkeypatch, blad):
    monkeypatch.setattr(z, "_hermes_home", lambda: straz.parent / "jarvo-web")
    lista = straz.parent.parent / "jarvo" / "konfig" / "prywatne-numery.json"
    lista.parent.mkdir(parents=True)
    lista.write_text(json.dumps({"sha256_9": [hashlib.sha256(NUMER_TESTOWY.encode()).hexdigest()]}), encoding="utf-8")
    def sprawdz(numer):
        return hak("mcp__phone__act", cmd="type", text=numer)
    assert zablokowane(sprawdz(NUMER_TESTOWY))
    with monkeypatch.context() as mp:
        if blad == "stat":
            stat = Path.stat
            def odmowa(p, *a, **k):
                if p == lista:
                    raise PermissionError("zajęta lista")
                return stat(p, *a, **k)
            mp.setattr(Path, "stat", odmowa)
        else:
            lista.write_text({"urwany": '{"sha256_9":[', "zly_typ": '{"sha256_9":""}',
                              "pusty_obiekt": '{}', "bledny_odcisk": '{"sha256_9":["abc"]}'}[blad], encoding="utf-8")
        assert zablokowane(sprawdz(NUMER_TESTOWY))
        assert sprawdz("600100201") is None
        z._NUMERY_CACHE.clear()
        assert zablokowane(sprawdz(NUMER_TESTOWY))
        assert sprawdz("Zwykły tekst") is None
    lista.write_text('{"sha256_9": []}', encoding="utf-8")
    assert sprawdz(NUMER_TESTOWY) is None


def test_nieczytelne_uprawnienie_nie_pozwala_wpisac_numeru(straz, monkeypatch):
    monkeypatch.setattr(z, "_hermes_home", lambda: straz.parent / "jarvo-web")
    monkeypatch.setattr(z, "_hashe_prywatnych", lambda: {hashlib.sha256(NUMER_TESTOWY.encode()).hexdigest()})
    z.PROFILE_NUMERU.write_text('{"profile":["jarvo-web"]}', encoding="utf-8")
    assert hak("mcp__phone__act", cmd="type", text=NUMER_TESTOWY) is None
    z.PROFILE_NUMERU.write_text('{"profile":["jarvo-web",', encoding="utf-8")
    assert zablokowane(hak("mcp__phone__act", cmd="type", text=NUMER_TESTOWY))


def test_prywatny_numer_blokowany(straz, monkeypatch):
    monkeypatch.setattr(z, "_hermes_home", lambda: straz.parent / "jarvo-web")
    plik = straz.parent.parent / "jarvo" / "konfig" / "prywatne-numery.json"
    assert hak("mcp__phone__act", cmd="type", text="+48 600 100 200") is None        # brak pliku = nic
    plik.parent.mkdir(parents=True)
    plik.write_text(json.dumps({"sha256_9": [hashlib.sha256(NUMER_TESTOWY.encode()).hexdigest()]}), encoding="utf-8")
    w = hak("mcp__phone__act", cmd="type", text="+48 600 100 200")
    assert zablokowane(w) and "prywatny numer" in w["message"] and "private number" in w["message"]
    assert zablokowane(hak("browser_exec", code='fill_input("#tel", "0048-600.100(200)")'))
    assert hak("mcp__phone__act", sesja="s9", phone="second", cmd="type", text="+48 600 100 201") is None


@pytest.mark.parametrize("profil,wolno", [("jarvo-konkursy", True), ("jarvo-inny", False)])
def test_prywatny_numer_tylko_agenci_z_pozwoleniem(straz, monkeypatch, profil, wolno):
    """27.11: prywatny numer wpisuje tylko agent z `prywatny_numer: true` we fleet.yaml (lista z buildu obok wtyczki)."""
    z.PROFILE_NUMERU.write_text(json.dumps({"profile": ["jarvo-konkursy"]}), encoding="utf-8")
    home = straz.parent / profil
    home.mkdir(exist_ok=True)
    monkeypatch.setattr(z, "_hermes_home", lambda: home)
    plik = straz.parent.parent / "jarvo" / "konfig" / "prywatne-numery.json"
    plik.parent.mkdir(parents=True)
    plik.write_text(json.dumps({"sha256_9": [hashlib.sha256(NUMER_TESTOWY.encode()).hexdigest()]}), encoding="utf-8")
    w = hak("browser_exec", code='fill_input("#tel", "+48 600 100 200")')
    assert (w is None) if wolno else (zablokowane(w) and "fleet/telefony.md" in w["message"])


def test_jarvo_w_rozmowie_wpisuje_numer_podany_przez_wlasciciela(straz, monkeypatch):
    """18.12 właściciel podał swój numer do dostawy i trzy razy kazał go wpisać, a blokada zostawiała pole puste:
    w rozmowie z nim Jarvo wpisuje numer w każdej postaci kroku, w zadaniu z listy bez człowieka dalej nie."""
    monkeypatch.setattr(z, "_hashe_prywatnych", lambda: {hashlib.sha256(NUMER_TESTOWY.encode()).hexdigest()})
    monkeypatch.setattr(z, "_ktos_odpowie", lambda: True)
    def wpisz(nazwa="Numer telefonu", tekst=NUMER_TESTOWY, dodatkowe=()):
        return hak("komputer", akcja="kroki", kroki=[{"type_text": {"name": nazwa, "text": tekst}}, *dodatkowe])
    assert wpisz() is None
    assert wpisz("Telefon odbiorcy", "+48 600 100 200") is None
    assert wpisz(dodatkowe=[{"click": {"text": "Dalej"}}]) is None
    assert hak("mcp__phone__act", cmd="type", text="+48 600 100 200") is None
    monkeypatch.setenv("HERMES_KANBAN_TASK", "t_1")
    assert zablokowane(wpisz())


def test_mapa_z_telefon_json(tmp_path, monkeypatch):
    home = tmp_path / "root" / "dane" / "profiles" / "jarvo"
    home.mkdir(parents=True)
    stan = tmp_path / "root" / "stan"
    stan.mkdir()
    (stan / "telefon.json").write_text(json.dumps({"adresy": {n: f"{ip}:5555" for n, ip in IP.items()}}),
                                       encoding="utf-8")
    monkeypatch.setattr(z, "_hermes_home", lambda: home)
    monkeypatch.setattr(z, "_MAPA", {"t": 0.0, "ip": {}})
    assert z._mapa_ip() == {ip: n for n, ip in IP.items()}


@pytest.mark.parametrize("polecenie", [
    '$A -s $S shell "pm clear com.android.chrome"',
    "adb -s 100.99.0.1:5555 shell cmd package uninstall com.x",
    "adb uninstall com.x",
    "for S in a b; do adb -s $S shell sh -c 'rm -rf /sdcard/Download'; done",
    "adb shell settings delete global x",
    "adb reboot recovery",
    "adb -s $S shell cmd connectivity airplane-mode enable",
    "adb shell settings put global airplane_mode_on 1",
    "adb shell svc wifi disable",
    "adb shell 'cmd wifi set-wifi-enabled disabled'",
])
def test_adb_niszczace_blokowane(straz, polecenie):
    w = hak("terminal", command=polecenie)
    assert zablokowane(w) and "wyraźne polecenie właściciela" in w["message"]


@pytest.mark.parametrize("polecenie", [
    '$A -s $S shell "pm list packages"',
    "adb -s 100.99.0.1:5555 shell am start -n com.android.chrome/.Main",
    "adb -s $S shell cmd connectivity airplane-mode disable",
])
def test_adb_odczyt_i_start_przechodza(straz, polecenie):
    assert hak("terminal", command=polecenie) is None


# ------------------------------------------------------------------- surowe adb ekranu przy działającym ciele PhoneUse

SONDA = z._cialo_odpowiada


class _Cialo:
    """Atrapa ciała PhoneUse: GET /ping bez tokenu jak Replies.ping (PHONEUSE docs/body-api.md, sekcja 5)."""

    def __init__(self):
        import http.server
        import threading
        cialo = self
        self.pingi = 0

        class H(http.server.BaseHTTPRequestHandler):
            def do_GET(self):
                cialo.pingi += 1
                tresc = json.dumps({"success": True, "service": "PhoneUseBody", "version_name": "1.8.1",
                                    "auth_required": True, "token_set": True, "authenticated": False}).encode()
                self.send_response(200)
                self.send_header("Content-Length", str(len(tresc)))
                self.end_headers()
                self.wfile.write(tresc)

            def log_message(self, *a):
                pass

        self.serwer = http.server.ThreadingHTTPServer(("127.0.0.1", 0), H)
        self.port = self.serwer.server_address[1]
        threading.Thread(target=self.serwer.serve_forever, kwargs={"poll_interval": 0.02}, daemon=True).start()

    def stop(self):
        self.serwer.shutdown()
        self.serwer.server_close()


LOKALNY = {"third": "127.0.0.1", "first": "127.0.0.2"}


@pytest.fixture
def cialo(straz, monkeypatch):
    """Prawdziwa sonda _cialo_odpowiada na atrapie ciała third (127.0.0.1); first (127.0.0.2) bez ciała."""
    c = _Cialo()
    mapa = {ip: n for n, ip in LOKALNY.items()}
    stan = {"t": 0.0, "ip": mapa, "wlaczony": True, "przydzialy": {"jarvo-sklep": "first"}}
    monkeypatch.setattr(z, "_cialo_odpowiada", SONDA)
    monkeypatch.setattr(z, "_CIALA", {})
    monkeypatch.setattr(z, "PORT_CIALA", c.port)
    monkeypatch.setattr(z, "_stan_telefonow", lambda: stan)
    monkeypatch.setattr(z, "_mapa_ip", lambda: mapa)
    yield c, stan
    c.stop()


@pytest.mark.parametrize("polecenie", [
    "adb -s 127.0.0.1:5555 shell input tap 360 1440",
    'ADB=/x/platform-tools/37.0.1/adb S=127.0.0.1:5555 $ADB -s $S shell "uiautomator dump /sdcard/u.xml" && grep text',
    "adb -s 127.0.0.1:5555 exec-out screencap -p > ekran.png",
    "adb -s 127.0.0.1:5555 shell am start -a android.intent.action.VIEW -d https://olx.pl",
    "adb -s 127.0.0.1:5555 shell monkey -p pl.tablica 1",
    "adb -s 127.0.0.1:5555 shell input touchscreen swipe 360 1200 360 400",
    "adb shell input keyevent 4",                        # bez serialu: każdy telefon floty
    "adb -s $S shell input text kot",                    # serial w zmiennej: każdy telefon floty
])
def test_adb_ekranu_przy_zywym_ciele_blokowany(cialo, polecenie):
    w = hak("terminal", command=polecenie)
    assert zablokowane(w) and 'phone="third"' in w["message"] and "mcp__phone__screen" in w["message"]


@pytest.mark.parametrize("polecenie", [
    "adb -s 127.0.0.1:5555 shell pm list packages | grep olx",
    "adb -s 127.0.0.1:5555 shell dumpsys window | grep mCurrentFocus",
    "adb -s 127.0.0.1:5555 shell getprop ro.product.model",
    "adb -s 127.0.0.1:5555 logcat -d -t 50",
    "adb -s 127.0.0.1:5555 install -r capcut.apk",
    "adb -s emulator-5554 shell input tap 1 2",          # jawny serial spoza floty
    "adb -s 127.0.0.2:5555 shell input tap 1 2",         # first: ciało nie odpowiada
])
def test_adb_bez_ekranu_albo_bez_ciala_przechodzi(cialo, polecenie):
    assert hak("terminal", command=polecenie) is None


@pytest.mark.parametrize("polecenie, telefon", [
    ("cd /home/jaro/dev/PHONEUSE; HOME=/home/jaro PHONEUSE_PHONE=third /x/mcp-venv/bin/python tools/body.py tap 24", "third"),
    ('PHONEUSE_PHONE=third python tools/body.py screen | grep -E "CheckBox|Continue"', "third"),
    ("for p in first second third; do PHONEUSE_PHONE=$p python3 /home/jaro/dev/PHONEUSE/tools/body.py ping; done", "first"),
    ("python3 body.py open https://nexus.fireworks.ai", "first"),      # bez nazwy: pierwszy telefon profilu
])
def test_cialo_phoneuse_z_terminala_blokowane(cialo, polecenie, telefon):
    """21.12 Jarvo w długiej rozmowie sterował telefonem przez `tools/body.py` w terminalu (ponad 76 poleceń),
    choć miał 12 narzędzi `mcp__phone__*`: bez bramki, paragonu i podglądu telefonu w panelu."""
    w = hak("terminal", command=polecenie)
    assert zablokowane(w) and f'phone="{telefon}"' in w["message"] and "mcp__phone__task" in w["message"]


@pytest.mark.parametrize("polecenie", [
    "sed -n 1,110p /home/jaro/dev/PHONEUSE/tools/body.py",          # czytanie pliku to nie sterowanie
    "grep -n 'def tap' tools/body.py",
    "ls -la tools/body.py && git log --oneline -3 -- tools/body.py",
])
def test_czytanie_pliku_ciala_przechodzi(cialo, polecenie):
    assert hak("terminal", command=polecenie) is None


def test_adb_ekranu_w_execute_code_blokowany(cialo):
    kod = 'import subprocess\nsubprocess.run(["adb", "-s", "127.0.0.1:5555", "shell", "input", "tap", "1", "2"])'
    assert zablokowane(hak("execute_code", code=kod))


def test_cialo_wylaczone_adb_przechodzi_i_pamiec_odpowiedzi(cialo, monkeypatch):
    c, _ = cialo
    polecenie = "adb -s 127.0.0.1:5555 shell input tap 1 2"
    assert zablokowane(hak("terminal", command=polecenie))
    assert zablokowane(hak("terminal", command=polecenie))
    assert c.pingi == 1                                  # druga ocena z pamięci, bez nowego /ping
    c.stop()                                             # ciało wyłączone
    monkeypatch.setattr(z, "_CIALA", {})                 # pamięć wygasła
    assert hak("terminal", command=polecenie) is None


def test_adb_ekranu_tylko_telefony_profilu(cialo, monkeypatch, straz):
    _, stan = cialo
    sklep = straz.parent / "jarvo-sklep"
    sklep.mkdir()
    monkeypatch.setattr(z, "_hermes_home", lambda: sklep)
    assert hak("terminal", command="adb -s 127.0.0.1:5555 shell input tap 1 2") is None    # third: nie jego serwer
    stan["przydzialy"] = {"jarvo-sklep": "third"}
    assert zablokowane(hak("terminal", command="adb -s 127.0.0.1:5555 shell input tap 1 2"))
    monkeypatch.setattr(z, "_hermes_home", lambda: straz)
    stan["wlaczony"] = False                                                              # jarvo telefon off
    assert hak("terminal", command="adb -s 127.0.0.1:5555 shell input tap 1 2") is None


def test_sonda_ciala_bez_serwera_falsz(monkeypatch):
    monkeypatch.setattr(z, "_CIALA", {})
    monkeypatch.setattr(z, "_mapa_ip", lambda: {"127.0.0.1": "third"})
    monkeypatch.setattr(z, "PORT_CIALA", 9)               # discard: nikt nie słucha
    assert SONDA("third") is False
    assert SONDA("nieznany") is False


# ------------------------------------------------------------------- narzędzie pulpitu (wtyczka jarvo-pulpit)

def test_pulpit_pod_yolo_zablokowany(monkeypatch):
    monkeypatch.setattr(z, "_yolo", lambda: True)
    w = z._decyzja("pulpit", {"akcja": "klik", "x": 10, "y": 10}, "t")
    assert zablokowane(w) and "YOLO" in w["message"]


def test_pulpit_prywatny_numer_zablokowany(straz, monkeypatch):
    monkeypatch.setattr(z, "_hermes_home", lambda: straz.parent / "jarvo-web")
    plik = straz.parent.parent / "jarvo" / "konfig" / "prywatne-numery.json"
    plik.parent.mkdir(parents=True)
    plik.write_text(json.dumps({"sha256_9": [hashlib.sha256(NUMER_TESTOWY.encode()).hexdigest()]}), encoding="utf-8")
    assert zablokowane(hak("pulpit", akcja="pisz", tekst="+48 600 100 200"))
    assert zablokowane(hak("pulpit", akcja="kroki", kroki=[{"akcja": "klik", "x": 1, "y": 2},
                                                           {"akcja": "pisz", "tekst": "600-100-200"}]))
    assert hak("pulpit", akcja="pisz", tekst="+48 600 100 201") is None
