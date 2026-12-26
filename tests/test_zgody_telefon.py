"""Strażnik zgód: telefon floty prowadzi jedno zadanie naraz i blokada prywatnego numeru właściciela (26.11).

Testy idą przez cienką wtyczkę i prawdziwą skrzynię Rust w osobnym procesie na każdy przypadek (statyki Rusta:
pamięć mapy telefonów, pamięć sondy ciała i lista prywatnego numeru nie mają resetu z Pythona). Środowisko jest
wyłącznie tymczasowe, a jedyne połączenie sieciowe to atrapa ciała PhoneUse na lokalnym 127.0.0.1:18888.
"""
from __future__ import annotations

import hashlib
import importlib.util
import json
import os
import subprocess
import sys
from pathlib import Path

import pytest

REPO = Path(__file__).resolve().parents[1]
IP = {"first": "100.99.0.1", "second": "100.99.0.2", "third": "100.99.0.3"}
NUMER_TESTOWY = "600100200"          # fikcyjny numer tylko dla testu
PORT_CIALA = 18888                    # stała z rust/jarvo-zgody/src/urzadzenia.rs (PORT_CIALA)


def zablokowane(w):
    return bool(w) and w["action"] == "block"


class _Wtyczka:
    """Proces roboczy z prawdziwą wtyczką i skrzynią jarvo-zgody (świeże statyki na każdy test)."""

    def __init__(self, tmp_path: Path):
        self.tmp = tmp_path
        self.root = tmp_path / "dane"
        self.home = self.root / "profiles" / "jarvo"
        self.home.mkdir(parents=True)
        self.projekt = tmp_path / "projekt"
        self.projekt.mkdir()
        self.dom = tmp_path / "dom"
        self.dom.mkdir()
        self.temp = tmp_path / "temp"
        self.temp.mkdir()
        self.here = tmp_path / "wtyczka"
        self.here.mkdir()
        self.err_plik = tmp_path / "wtyczka.err"
        self.err = self.err_plik.open("ab")
        self.proc = None
        self.uruchom()
        self.telefon_json(adresy={n: f"{ip}:5555" for n, ip in IP.items()})

    def _env(self):
        env = {
            "PATH": os.environ.get("PATH", ""),
            "HOME": str(self.dom),
            "USERPROFILE": str(self.dom),
            "HERMES_HOME": str(self.home),
            "TERMINAL_CWD": str(self.projekt),
            "PYTHONUTF8": "1",
            "PYTHONDONTWRITEBYTECODE": "1",
            "PYTHONUNBUFFERED": "1",
            "TZ": "UTC",
            "JARVO_TEST_HERE": str(self.here),
            "TMPDIR": str(self.temp),
            "TEMP": str(self.temp),
            "TMP": str(self.temp),
        }
        for klucz in ("SYSTEMROOT", "COMSPEC"):
            if klucz in os.environ:
                env[klucz] = os.environ[klucz]
        return env

    def uruchom(self):
        self.proc = subprocess.Popen(
            [sys.executable, str(Path(__file__).resolve()), "--wtyczka"],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=self.err,
            cwd=str(self.projekt), env=self._env(), text=True, encoding="utf-8", bufsize=1,
        )

    def _blad(self):
        try:
            self.err.flush()
        except Exception:
            pass
        tresc = self.err_plik.read_text(encoding="utf-8", errors="replace") if self.err_plik.exists() else ""
        return f"proces roboczy wtyczki zakończony: {tresc[-2000:]}"

    def _zapytaj(self, zadanie):
        if self.proc is None or self.proc.poll() is not None:
            raise AssertionError(self._blad())
        self.proc.stdin.write(json.dumps(zadanie, ensure_ascii=False) + "\n")
        self.proc.stdin.flush()
        linia = self.proc.stdout.readline()
        if not linia:
            raise AssertionError(self._blad())
        odpowiedz = json.loads(linia)
        if "blad" in odpowiedz:
            raise AssertionError(odpowiedz["blad"])
        return odpowiedz.get("wynik")

    def hak(self, narzedzie, sesja="s1", home=None, yolo=False, ktos_odpowie=True, task_id="t", **args):
        return self._zapytaj({
            "op": "hak", "tool_name": narzedzie, "args": args, "task_id": task_id, "session_id": sesja,
            "home": str(home) if home is not None else None, "yolo": bool(yolo),
            "ktos_odpowie": bool(ktos_odpowie),
        })

    def zwolnij(self, session_id="", task_id="", home=None):
        return self._zapytaj({
            "op": "zwolnij", "session_id": session_id, "task_id": task_id,
            "home": str(home) if home is not None else None,
        })

    def setenv(self, nazwa, wartosc):
        self._zapytaj({"op": "setenv", "name": nazwa, "value": wartosc})

    def restart(self):
        if self.proc is not None:
            try:
                self.proc.stdin.write(json.dumps({"op": "stop"}) + "\n")
                self.proc.stdin.flush()
            except Exception:
                pass
            try:
                self.proc.stdin.close()
            except Exception:
                pass
            try:
                self.proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait()
        self.uruchom()

    def zamknij(self):
        if self.proc is not None:
            try:
                self.proc.stdin.close()
            except Exception:
                pass
            try:
                self.proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait()
            self.proc = None
        try:
            self.err.close()
        except Exception:
            pass

    def telefon_json(self, adresy=None, wlaczony=None, profile=None, root=None):
        dane = {}
        if adresy is not None:
            dane["adresy"] = adresy
        if wlaczony is not None:
            dane["wlaczony"] = wlaczony
        if profile is not None:
            dane["profile"] = profile
        plik = (root or self.root.parent) / "stan" / "telefon.json"
        plik.parent.mkdir(parents=True, exist_ok=True)
        plik.write_text(json.dumps(dane), encoding="utf-8")

    def profile_numeru(self, profile):
        (self.here / "prywatny-numer.json").write_text(
            json.dumps({"profile": list(profile)}), encoding="utf-8")

    def prywatne_numery(self, hashe):
        plik = self.root / "jarvo" / "konfig" / "prywatne-numery.json"
        plik.parent.mkdir(parents=True, exist_ok=True)
        plik.write_text(json.dumps({"sha256_9": list(hashe)}), encoding="utf-8")

    @property
    def zadania(self):
        return self.root.parent / "stan" / "telefon-zadania.json"

    def przesun_czas(self, sekundy):
        """Przesuwa w tył znaczniki t w telefon-zadania.json (jak przesunięcie zegara w oryginale)."""
        if not self.zadania.exists():
            return
        dane = json.loads(self.zadania.read_text(encoding="utf-8"))
        for v in dane.values():
            if isinstance(v, dict) and "t" in v:
                v["t"] = float(v["t"]) - sekundy
        self.zadania.write_text(json.dumps(dane), encoding="utf-8")


def _praca_wtyczki():
    """Pętla procesu roboczego: wczytuje prawdziwą wtyczkę, podmienia tylko łącznik z Hermesem (jak bez Hermesa)."""
    sys.path.insert(0, str(REPO))
    spec = importlib.util.spec_from_file_location("jarvo_zgody_plugin_telefon", REPO / "zgody" / "plugin" / "__init__.py")
    z = importlib.util.module_from_spec(spec)
    sys.modules["jarvo_zgody_plugin_telefon"] = z
    spec.loader.exec_module(z)
    z._HERE = Path(os.environ["JARVO_TEST_HERE"])
    z._hermes_home = lambda: Path(os.environ["HERMES_HOME"])
    z._yolo = lambda: False
    z._ktos_odpowie = lambda: True
    z._podagent = lambda: bool(os.environ.get("HERMES_DELEGATED_CHILD_CONTEXT", "").strip())
    z._env_sesji = lambda nazwa: os.environ.get(nazwa, "")
    z._hermes_niebezpieczne = lambda polecenie: False
    z._hermes_dozwolone_na_stale = lambda polecenie: False
    z._hermes_pyta_o_instrukcje = lambda sciezka, task_id: False
    z._hermes_odmowi_zapisu = lambda sciezka: False
    z._hermes_pyta_o_zapis = lambda sciezka: False
    z._hermes_pyta_o_kod = lambda: False
    z._hermes_nieczytelne = lambda polecenie: False
    z._hermes_zapyta = lambda narzedzie, tresc: None
    z._smart_werdykt = lambda tresc, opis, klucz, sesja: "brak"
    z._hermes_przepusc = lambda sesja, klucz: None
    z._status_karty = lambda tid, tablica: None
    z._terminal_cwd = lambda: os.environ.get("TERMINAL_CWD", "").strip()
    z._baza = lambda task_id: os.environ.get("TERMINAL_CWD") or os.getcwd()
    z._dom = lambda: os.environ.get("HOME", str(Path.home()))
    z._plik_konfigu = lambda: None
    z._redaguj = lambda tekst: tekst

    def ustaw_home(home):
        if home:
            z._hermes_home = lambda h=home: Path(h)
        else:
            z._hermes_home = lambda: Path(os.environ["HERMES_HOME"])

    for linia in sys.stdin:
        linia = linia.strip()
        if not linia:
            continue
        zadanie = json.loads(linia)
        op = zadanie["op"]
        if op == "stop":
            break
        try:
            if op == "setenv":
                os.environ[str(zadanie["name"])] = str(zadanie["value"])
                wynik = None
            elif op == "delenv":
                os.environ.pop(str(zadanie["name"]), None)
                wynik = None
            elif op == "hak":
                ustaw_home(zadanie.get("home"))
                yolo = bool(zadanie.get("yolo", False))
                ktos = bool(zadanie.get("ktos_odpowie", True))
                z._yolo = lambda v=yolo: v
                z._ktos_odpowie = lambda v=ktos: v
                wynik = z.straznik_zgod(tool_name=zadanie["tool_name"], args=zadanie.get("args") or {},
                                        task_id=zadanie.get("task_id", "t"),
                                        session_id=zadanie.get("session_id", "s1"))
            elif op == "zwolnij":
                ustaw_home(zadanie.get("home"))
                z.zwolnij_po_turze(session_id=zadanie.get("session_id", ""), task_id=zadanie.get("task_id", ""))
                wynik = None
            else:
                raise ValueError(f"nieznana operacja: {op}")
            print(json.dumps({"wynik": wynik}, ensure_ascii=False, separators=(",", ":")), flush=True)
        except BaseException as e:  # noqa: BLE001 - błąd ma wrócić do testu, nie wisieć w potoku
            import traceback
            print(json.dumps({"blad": f"{type(e).__name__}: {e}\n{traceback.format_exc()}"},
                             ensure_ascii=False, separators=(",", ":")), flush=True)
            break


@pytest.fixture
def w(tmp_path):
    wtyczka = _Wtyczka(tmp_path)
    yield wtyczka
    wtyczka.zamknij()


def test_jedno_zadanie_na_kilku_telefonach(w):
    """29.11 właściciel: „na każdym telefonie załóż konto”, a strażnik trzymał zadanie na first i blokował second
    i third. Jedno zadanie działa na każdym telefonie (MCP, przepis, adb, pętla adb po telefonach)."""
    assert w.hak("mcp__phone__act", cmd="tap") is None              # brak phone = first
    assert w.hak("mcp__phone__act", phone="third", cmd="tap") is None
    assert w.hak("mcp__phone__run_recipe", phone="second", name="lista") is None
    assert w.hak("terminal", command=f"adb -s {IP['third']}:5555 shell am start -a android.intent.action.VIEW") is None
    polecenie = f"for N in first:{IP['first']} third:{IP['third']}; do adb -s ${{N#*:}}:5555 shell input keyevent 3; done"
    assert w.hak("terminal", command=polecenie) is None
    assert w.hak("mcp__phone__read_list", phone="third") is None


def test_inne_zadanie_nie_wchodzi_na_zajety_telefon_wielu(w):
    """Zadanie na kilku telefonach zajmuje każdy z nich: inne zadanie nie stuka w żaden, wolny dalej działa."""
    assert w.hak("terminal", command=f"for S in {IP['first']} {IP['second']}; do adb -s $S:5555 shell input tap 1 2; done") is None
    assert zablokowane(w.hak("mcp__phone__act", sesja="s2", phone="second", cmd="tap"))
    assert w.hak("mcp__phone__act", sesja="s2", phone="third", cmd="tap") is None


def test_odczyt_nie_wiaze_i_nie_blokuje(w):
    """27.11: Jarvo sprawdzał, czy na którymś telefonie jest OLX, a strażnik blokował odczyt wszystkich telefonów."""
    assert w.hak("mcp__phone__act", phone="third", cmd="tap") is None
    assert w.hak("mcp__phone__list_phones") is None
    assert w.hak("mcp__phone__ping", phone="second") is None
    assert w.hak("mcp__phone__screen", phone="first") is None
    polecenie = f"for S in {IP['first']} {IP['third']}; do adb -s $S:5555 shell pm list packages | grep olx; done"
    assert w.hak("terminal", command=polecenie) is None
    assert w.hak("terminal", command="ls 100.99.0.1") is None        # bez adb nie dotyczy telefonu


def test_telefon_zajety_przez_inne_zadanie(w):
    """28.11: SMS Jarva w rozmowie i test OLX stukały naraz w first i zgubiły się oba."""
    assert w.hak("mcp__phone__act", phone="first", cmd="tap") is None
    wynik = w.hak("mcp__phone__act", sesja="s2", phone="first", cmd="tap")
    assert zablokowane(wynik) and "Telefon first prowadzi teraz inne zadanie" in wynik["message"]
    assert w.hak("mcp__phone__screen", sesja="s2", phone="first") is None           # odczyt wolny
    assert w.hak("mcp__phone__act", phone="first", cmd="tap") is None               # właściciel działa dalej
    w.przesun_czas(601)
    assert w.hak("mcp__phone__act", sesja="s2", phone="first", cmd="tap") is None   # po 10 min bez kroku przejmuje
    assert zablokowane(w.hak("mcp__phone__act", phone="first", cmd="tap"))


def test_koniec_tury_zwalnia_telefon_po_minucie(w):
    """16.12: po skończonej rozmowie o baterii na second następna rozmowa czekała 10 min („inne zadanie”)."""
    assert w.hak("mcp__phone__act", phone="second", cmd="tap") is None
    assert w.hak("mcp__phone__act", sesja="s9", phone="third", cmd="tap") is None
    w.zwolnij(session_id="s1", task_id="t")
    assert zablokowane(w.hak("mcp__phone__act", sesja="s2", phone="second", cmd="tap"))     # minuta na odpowiedź
    w.przesun_czas(61)
    assert w.hak("mcp__phone__act", sesja="s2", phone="second", cmd="tap") is None          # potem wolny
    assert zablokowane(w.hak("mcp__phone__act", sesja="s2", phone="third", cmd="tap"))      # tura s9 trwa dalej


def test_pulpit_zajety_przez_inne_zadanie(w):
    assert w.hak("pulpit", akcja="klik", x=1, y=2) is None
    assert w.hak("pulpit", sesja="s2", akcja="zobacz") is None                       # odczyt wolny
    wynik = w.hak("pulpit", sesja="s2", kroki=[{"akcja": "okna"}, {"akcja": "pisz", "tekst": "x"}])
    assert zablokowane(wynik) and "Pulpit prowadzi teraz inne zadanie" in wynik["message"]
    assert w.hak("pulpit", akcja="pisz", tekst="y") is None                          # właściciel działa dalej


def test_prywatny_numer_blokowany(w):
    home = w.home.parent / "jarvo-web"
    home.mkdir()
    assert w.hak("mcp__phone__act", home=home, cmd="type", text="+48 600 100 200") is None        # brak pliku = nic
    w.prywatne_numery([hashlib.sha256(NUMER_TESTOWY.encode()).hexdigest()])
    wynik = w.hak("mcp__phone__act", home=home, cmd="type", text="+48 600 100 200")
    assert zablokowane(wynik) and "prywatny numer JARO" in wynik["message"]
    assert zablokowane(w.hak("browser_exec", home=home, code='fill_input("#tel", "0048-600.100(200)")'))
    assert w.hak("mcp__phone__act", sesja="s9", home=home, phone="second", cmd="type", text="+48 600 100 201") is None


@pytest.mark.parametrize("profil,wolno", [("jarvo-konkursy", True), ("jarvo-inny", False)])
def test_prywatny_numer_tylko_agenci_z_pozwoleniem(w, profil, wolno):
    """27.11: prywatny numer wpisuje tylko agent z `prywatny_numer: true` we fleet.yaml (lista z buildu obok wtyczki)."""
    w.profile_numeru(["jarvo-konkursy"])
    home = w.home.parent / profil
    home.mkdir(exist_ok=True)
    w.prywatne_numery([hashlib.sha256(NUMER_TESTOWY.encode()).hexdigest()])
    wynik = w.hak("browser_exec", home=home, code='fill_input("#tel", "+48 600 100 200")')
    assert (wynik is None) if wolno else (zablokowane(wynik) and "fleet/telefony.md" in wynik["message"])


def test_jarvo_w_rozmowie_wpisuje_numer_podany_przez_wlasciciela(w):
    """18.12 właściciel podał swój numer do dostawy i trzy razy kazał go wpisać, a blokada zostawiała pole puste:
    w rozmowie z nim Jarvo wpisuje numer w każdej postaci kroku, w zadaniu z listy bez człowieka dalej nie."""
    w.prywatne_numery([hashlib.sha256(NUMER_TESTOWY.encode()).hexdigest()])
    def wpisz(nazwa="Numer telefonu", tekst=NUMER_TESTOWY, dodatkowe=()):
        return w.hak("komputer", ktos_odpowie=True,
                     akcja="kroki", kroki=[{"type_text": {"name": nazwa, "text": tekst}}, *dodatkowe])
    assert wpisz() is None
    assert wpisz("Telefon odbiorcy", "+48 600 100 200") is None
    assert wpisz(dodatkowe=[{"click": {"text": "Dalej"}}]) is None
    assert w.hak("mcp__phone__act", cmd="type", text="+48 600 100 200") is None
    w.setenv("HERMES_KANBAN_TASK", "t_1")
    assert zablokowane(wpisz())


def test_mapa_z_telefon_json(w):
    home = w.tmp / "root" / "dane" / "profiles" / "jarvo"
    home.mkdir(parents=True)
    stan = w.tmp / "root" / "stan"
    stan.mkdir()
    (stan / "telefon.json").write_text(json.dumps({"adresy": {n: f"{ip}:5555" for n, ip in IP.items()}}),
                                       encoding="utf-8")
    zadania = stan / "telefon-zadania.json"
    for nazwa, ip in IP.items():
        if zadania.exists():
            zadania.unlink()
        assert w.hak("terminal", home=home,
                     command=f"adb -s {ip}:5555 shell input tap 1 2") is None
        assert list(json.loads(zadania.read_text(encoding="utf-8"))) == [nazwa]
    if zadania.exists():
        zadania.unlink()
    assert w.hak("terminal", home=home, command="adb -s 100.99.0.9:5555 shell input tap 1 2") is None
    assert not zadania.exists()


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
def test_adb_niszczace_blokowane(w, polecenie):
    wynik = w.hak("terminal", command=polecenie)
    assert zablokowane(wynik) and "tylko na wyraźne polecenie JARO" in wynik["message"]


@pytest.mark.parametrize("polecenie", [
    '$A -s $S shell "pm list packages"',
    "adb -s 100.99.0.1:5555 shell am start -n com.android.chrome/.Main",
    "adb -s $S shell cmd connectivity airplane-mode disable",
])
def test_adb_odczyt_i_start_przechodza(w, polecenie):
    assert w.hak("terminal", command=polecenie) is None


# ------------------------------------------------------------------- surowe adb ekranu przy działającym ciele PhoneUse

class _Cialo:
    """Atrapa ciała PhoneUse: GET /ping bez tokenu jak Replies.ping (PHONEUSE docs/body-api.md, sekcja 5)."""

    def __init__(self):
        import http.server
        import threading
        cialo = self
        self.pingi = 0
        self.zatrzymany = False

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

        self.serwer = http.server.ThreadingHTTPServer(("127.0.0.1", PORT_CIALA), H)
        self.port = self.serwer.server_address[1]
        threading.Thread(target=self.serwer.serve_forever, kwargs={"poll_interval": 0.02}, daemon=True).start()

    def stop(self):
        if self.zatrzymany:
            return
        self.zatrzymany = True
        self.serwer.shutdown()
        self.serwer.server_close()


LOKALNY = {"third": "127.0.0.1", "first": "127.0.0.2"}


@pytest.fixture
def cialo(w):
    """Prawdziwa sonda Rust na atrapie ciała third (127.0.0.1); first (127.0.0.2) bez ciała."""
    c = _Cialo()
    w.telefon_json(adresy={n: f"{ip}:5555" for n, ip in LOKALNY.items()},
                   wlaczony=True, profile={"jarvo-sklep": "first"})
    yield c, w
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
    _, w = cialo
    wynik = w.hak("terminal", command=polecenie)
    assert zablokowane(wynik) and 'phone="third"' in wynik["message"] and "mcp__phone__screen" in wynik["message"]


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
    _, w = cialo
    assert w.hak("terminal", command=polecenie) is None


@pytest.mark.parametrize("polecenie, telefon", [
    ("cd /home/jaro/dev/PHONEUSE; HOME=/home/jaro PHONEUSE_PHONE=third /x/mcp-venv/bin/python tools/body.py tap 24", "third"),
    ('PHONEUSE_PHONE=third python tools/body.py screen | grep -E "CheckBox|Continue"', "third"),
    ("for p in first second third; do PHONEUSE_PHONE=$p python3 /home/jaro/dev/PHONEUSE/tools/body.py ping; done", "first"),
    ("python3 body.py open https://nexus.fireworks.ai", "first"),      # bez nazwy: pierwszy telefon profilu
])
def test_cialo_phoneuse_z_terminala_blokowane(cialo, polecenie, telefon):
    """21.12 Jarvo w długiej rozmowie sterował telefonem przez `tools/body.py` w terminalu (ponad 76 poleceń),
    choć miał 12 narzędzi `mcp__phone__*`: bez bramki, paragonu i podglądu telefonu w panelu."""
    _, w = cialo
    wynik = w.hak("terminal", command=polecenie)
    assert zablokowane(wynik) and f'phone="{telefon}"' in wynik["message"] and "mcp__phone__task" in wynik["message"]


@pytest.mark.parametrize("polecenie", [
    "sed -n 1,110p /home/jaro/dev/PHONEUSE/tools/body.py",          # czytanie pliku to nie sterowanie
    "grep -n 'def tap' tools/body.py",
    "ls -la tools/body.py && git log --oneline -3 -- tools/body.py",
])
def test_czytanie_pliku_ciala_przechodzi(cialo, polecenie):
    _, w = cialo
    assert w.hak("terminal", command=polecenie) is None


def test_adb_ekranu_w_execute_code_blokowany(cialo):
    _, w = cialo
    kod = 'import subprocess\nsubprocess.run(["adb", "-s", "127.0.0.1:5555", "shell", "input", "tap", "1", "2"])'
    assert zablokowane(w.hak("execute_code", code=kod))


def test_cialo_wylaczone_adb_przechodzi_i_pamiec_odpowiedzi(cialo):
    c, w = cialo
    polecenie = "adb -s 127.0.0.1:5555 shell input tap 1 2"
    assert zablokowane(w.hak("terminal", command=polecenie))
    assert zablokowane(w.hak("terminal", command=polecenie))
    assert c.pingi == 1                                  # druga ocena z pamięci, bez nowego /ping
    c.stop()                                             # ciało wyłączone
    w.restart()                                          # świeży proces zamiast czyszczenia pamięci ciała (TTL 60 s)
    assert w.hak("terminal", command=polecenie) is None


def test_adb_ekranu_tylko_telefony_profilu(cialo):
    _, w = cialo
    sklep = w.home.parent / "jarvo-sklep"
    sklep.mkdir()
    assert w.hak("terminal", home=sklep,
                 command="adb -s 127.0.0.1:5555 shell input tap 1 2") is None    # third: nie jego serwer
    w.telefon_json(adresy={n: f"{ip}:5555" for n, ip in LOKALNY.items()},
                   wlaczony=True, profile={"jarvo-sklep": "third"})
    w.restart()
    assert zablokowane(w.hak("terminal", home=sklep,
                             command="adb -s 127.0.0.1:5555 shell input tap 1 2"))
    w.telefon_json(adresy={n: f"{ip}:5555" for n, ip in LOKALNY.items()},
                   wlaczony=False, profile={"jarvo-sklep": "third"})
    w.restart()
    assert w.hak("terminal", home=w.home,
                 command="adb -s 127.0.0.1:5555 shell input tap 1 2") is None    # jarvo telefon off


def test_sonda_ciala_bez_serwera_falsz(w):
    w.telefon_json(adresy={"third": "127.0.0.1:5555"}, wlaczony=True)
    assert w.hak("terminal", command="adb -s 127.0.0.1:5555 shell input tap 1 2") is None
    # Bezpośrednie cialo_odpowiada("third") i cialo_odpowiada("nieznany") sprawdza rust/jarvo-zgody/src/telefon_testy.rs.


# ------------------------------------------------------------------- narzędzie pulpitu (wtyczka jarvo-pulpit)

def test_pulpit_pod_yolo_zablokowany(w):
    wynik = w.hak("pulpit", yolo=True, akcja="klik", x=10, y=10)
    assert zablokowane(wynik) and "YOLO" in wynik["message"]


def test_pulpit_prywatny_numer_zablokowany(w):
    home = w.home.parent / "jarvo-web"
    home.mkdir()
    w.prywatne_numery([hashlib.sha256(NUMER_TESTOWY.encode()).hexdigest()])
    assert zablokowane(w.hak("pulpit", home=home, akcja="pisz", tekst="+48 600 100 200"))
    assert zablokowane(w.hak("pulpit", home=home, akcja="kroki",
                             kroki=[{"akcja": "klik", "x": 1, "y": 2},
                                    {"akcja": "pisz", "tekst": "600-100-200"}]))
    assert w.hak("pulpit", home=home, akcja="pisz", tekst="+48 600 100 201") is None


if __name__ == "__main__":
    if "--wtyczka" in sys.argv:
        _praca_wtyczki()
