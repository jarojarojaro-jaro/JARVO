"""`jarvo skrypt piaskownica` (jarvo/piaskownica.py): żywe dane zostają nietknięte, kopia znika, a polecenie nie ma
drogi do żywych programów. Próby z bubblewrap uruchamiają prawdziwe polecenie na atrapie instalacji."""
from __future__ import annotations

import ast
import collections
import contextlib
import json
import os
import shlex
import shutil
import signal
import socket
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time
import urllib.request
from functools import lru_cache
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path, PurePosixPath

import pytest

from conftest import REPO

sys.path.insert(0, str(REPO))
from jarvo import piaskownica as pk  # noqa: E402
from jarvo import sciezki  # noqa: E402

pytestmark = pytest.mark.linux_only


@lru_cache(maxsize=1)
def bwrap_dziala() -> bool:
    if not shutil.which("bwrap"):
        return False
    return subprocess.run(["bwrap", "--ro-bind", "/", "/", "--unshare-pid", "--unshare-net", "--proc", "/proc", "true"],
                          capture_output=True, timeout=30).returncode == 0


@pytest.fixture(autouse=True)
def po_polsku(monkeypatch):
    monkeypatch.setenv("JARVO_JEZYK", "pl")


# ---------------------------------------------------------------- co trafia do kopii

def test_historia_kolejki_i_poswiadczenia_nie_trafiaja_do_kopii():
    def los(p, katalog=False, historia=False):
        return pk.los(PurePosixPath(p), katalog, historia)
    for p in ("kanban.db", "state.db", "profiles/jarvo/state.db", "jarvo/state/rozmowy.db", "gateway.lock",
              ".env.bak-2", ".env~", "auth.json.bak", "auth.json.1", "jarvo/state/rozmowy.db.bak-v1"):
        assert los(p) == pk.POMIN, p
    assert los("jarvo/state/rozmowy.db", historia=True) == pk.BAZA and los("kanban.db", historia=True) == pk.POMIN
    assert los("jarvo/state/wiedza.db") == pk.BAZA
    for p in ("cron", "profiles/jarvo/cron", "kanban", "profiles/jarvo/home", "jarvo/konfig", "jarvo/state/wiedza-bufor"):
        assert los(p, True) == pk.PUSTY, p
    for p in ("jarvo/knowledge", "jarvo/state", "profiles", "profiles/jarvo/memories", "profiles/jarvo/skills/cache"):
        assert los(p, True) == pk.KOPIUJ, p
    assert los("profiles/.usuniete", True) == pk.POMIN and los("jarvo/models", True) == pk.PODEPNIJ
    for p in (".env", "profiles/jarvo/.env", ".jarvo-shared-keys.json", "jarvo/state/x.token", "jarvo/x/dostawca.env",
              "jarvo/agenci/release.keystore", "jarvo/adbkey"):
        assert los(p) == pk.KLUCZ_RO, p
    assert los("profiles/jarvo/auth.json") == pk.KLUCZ_RW
    for p in ("nadzorca.json", "nadzorca.klucz", "zatrzymany.json", "gateway-locks", "komputer", "flota.lock", "x.token"):
        assert pk.los_stanu(PurePosixPath(p), False) == pk.POMIN, p
    assert pk.los_stanu(PurePosixPath("narzedzia.json"), False) == pk.KOPIUJ


def test_kopia_z_historia_nie_wykona_cudzych_tur(tmp_path):
    z, na = tmp_path / "z", tmp_path / "na"
    stan = z / "jarvo" / "state"
    stan.mkdir(parents=True)
    (z / ".env").write_text("KLUCZ=tajne", encoding="utf-8")
    (z / "duzy.bin").write_bytes(b"")
    os.truncate(z / "duzy.bin", pk.MAKS_PLIK + 1)
    (z / "link").symlink_to(".env")
    with contextlib.closing(sqlite3.connect(stan / "rozmowy.db")) as zywa:
        zywa.executescript("PRAGMA journal_mode=WAL; CREATE TABLE przebiegi (id TEXT, stan TEXT);"
                           "INSERT INTO przebiegi VALUES ('a','gotowe'),('b','pracuje'),('c','kolejka'),('d','wlaczony');")
        k = pk.Kopia()
        pk.kopiuj(z, na, k, lambda r, kat: pk.los(r, kat, True))
        kopia = na / "jarvo" / "state" / "rozmowy.db"
        pk.przerwij_tury(kopia)
        with contextlib.closing(sqlite3.connect(kopia)) as db:
            assert [s for s, in db.execute("SELECT stan FROM przebiegi ORDER BY id")] == [
                "gotowe", "przerwane", "przerwane", "wlaczony"]
        assert [s for s, in zywa.execute("SELECT stan FROM przebiegi ORDER BY id")] == [
            "gotowe", "pracuje", "kolejka", "wlaczony"]
    assert (na / ".env").read_text() == "" and k.podpiecia == [(z / ".env", PurePosixPath(".env"), False)]
    assert os.readlink(na / "link") == ".env" and k.za_duze == ["duzy.bin"] and not (na / "duzy.bin").exists()


def test_stany_koncowe_jak_w_silniku_rozmow():
    """Nowy stan końcowy przebiegu: piaskownica nie może oznaczyć skończonej tury jako przerwanej."""
    kod = ast.parse((REPO / "hq/plugin/przebiegi.py").read_text(encoding="utf-8"))
    silnik = next(ast.literal_eval(w.value) for w in kod.body
                  if isinstance(w, ast.Assign) and w.targets[0].id == "STANY_KONCOWE")
    assert set(pk.STANY_KONCOWE) == set(silnik)


def test_czysta_flota_nie_kasuje_cudzego_katalogu(tmp_path):
    u = sciezki.uklad({"JARVO_ROOT": str(tmp_path / "root")})
    projekt = tmp_path / "projekt"
    for k in ("build", "dane", "stan"):
        (projekt / k).mkdir(parents=True)
        (projekt / k / "wazne.txt").write_text("x", encoding="utf-8")
    przed = sorted(projekt.rglob("*"))
    with pytest.raises(pk.BladPiaskownicy, match="są już inne pliki"):
        pk.czysta_baza(u, projekt)
    assert sorted(projekt.rglob("*")) == przed
    plik = tmp_path / "plik"
    plik.write_text("x", encoding="utf-8")
    with pytest.raises(pk.BladPiaskownicy):
        pk.czysta_baza(u, plik)


def test_sprzatanie_wybiera_tylko_wlasna_zakonczona_kopie(tmp_path, monkeypatch):
    monkeypatch.setattr(pk, "KATALOG", tmp_path)
    cele = []
    monkeypatch.setattr(pk, "_skasuj", cele.append)
    cudzy = tmp_path / (pk.PRZEDROSTEK + "0123456789ab")
    cudzy.mkdir(mode=0o700)
    (cudzy / "projekt").touch()
    stary = tmp_path / (pk.PRZEDROSTEK + "niedokonczony")
    stary.mkdir(mode=0o700)
    (stary / "zamek").touch()
    wzorzec = tmp_path / (pk.PRZEDROSTEK + "staly")
    wzorzec.mkdir(mode=0o700)
    (wzorzec / "gotowe").write_text("1", encoding="utf-8")
    with pk._miejsce() as aktywny:
        (tmp_path / (pk.PRZEDROSTEK + "link")).symlink_to(aktywny, target_is_directory=True)
        shutil.copytree(aktywny, tmp_path / (pk.PRZEDROSTEK + "przeniesiony"))
        pk.posprzataj_porzucone()
        assert not cele and {p.name for p in cudzy.iterdir()} == {"projekt"}
    assert cele == [aktywny]
    cele.clear()  # rejestrator pozostawił oryginał na dysku jak po SIGKILL
    pk.posprzataj_porzucone()
    assert cele == [aktywny]


def test_stary_zamek_nie_upowaznia_do_przebudowy_floty(tmp_path, monkeypatch):
    u = sciezki.uklad({"JARVO_ROOT": str(tmp_path / "root")})
    katalog = tmp_path / "warsztat"
    (katalog / "dane").mkdir(parents=True)
    (katalog / "zamek").touch()
    (katalog / "dane" / "projekt").touch()
    cele = []
    monkeypatch.setattr(pk, "_skasuj", cele.append)
    with pytest.raises(pk.BladPiaskownicy, match="są już inne pliki"):
        pk.czysta_baza(u, katalog)
    assert not cele and {p.name for p in katalog.iterdir()} == {"dane", "zamek"}


def test_czysta_baza_nie_zajmuje_zywego_katalogu_ani_odnosnika_do_niego(tmp_path):
    u = sciezki.uklad({"JARVO_ROOT": str(tmp_path / "root")})
    u.jarvo_dane.mkdir(parents=True)
    (tmp_path / "skrot").symlink_to(u.jarvo_dane)
    for p in (u.jarvo_dane, u.root, tmp_path, tmp_path / "skrot" / "projekt"):
        with pytest.raises(pk.BladPiaskownicy, match="zawiera pliki Jarva"):
            pk.czysta_baza(u, p)
    assert not list(u.jarvo_dane.iterdir())


def test_zapis_nie_odslania_zywych_danych(tmp_path, capsys):
    u = sciezki.uklad({"JARVO_ROOT": str(tmp_path / "root")})
    u.jarvo_dane.mkdir(parents=True)
    (tmp_path / "skrot").symlink_to(u.dane)
    for p in (u.dane, u.jarvo_dane, tmp_path, tmp_path / "skrot", Path("/")):
        assert pk.uruchom(["--zapis", str(p), "--", "true"], u, None) == 2
        assert "zawiera pliki Jarva" in capsys.readouterr().err


# ---------------------------------------------------------------- pośrednik wyjścia

def test_wyjscie_tylko_do_dostawcow_modeli():
    for h in ("api.deepseek.com", "openrouter.ai", "API.OpenAI.com", "example.org", "a.example.org", "z.ai."):
        assert pk.dozwolony(h, ["example.org"]), h
    for h in ("api.telegram.org", "gmail.googleapis.com", "github.com", "evilopenrouter.ai", "openrouter.ai.evil.com", ""):
        assert not pk.dozwolony(h, ["example.org"]), h


@pytest.mark.parametrize("zapytanie,nazwa", [
    ("CONNECT api.telegram.org:443 HTTP/1.1", "api.telegram.org:443"),
    ("CONNECT openrouter.ai:25 HTTP/1.1", "openrouter.ai:25"),
    ("GET http://example.com/x HTTP/1.1\r\nHost: example.com", "example.com")])
def test_posrednik_odmawia_i_zapisuje_nazwe(zapytanie, nazwa):
    klient, serwer = socket.socketpair()
    odmowy = collections.Counter()
    with klient:
        klient.sendall(f"{zapytanie}\r\n\r\n".encode())
        pk.wyjscie(serwer, [], odmowy, threading.Lock())
        assert klient.makefile("rb").read().startswith(b"HTTP/1.1 403 ")
    assert odmowy == {nazwa: 1}


# ---------------------------------------------------------------- prawdziwe uruchomienia

SERWIS = r'''
import json, os, sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
dane = Path(os.environ["JARVO_ROOT"]) / "dane"
if sys.argv[-2:] == ["agent", "wdroz"]:
    p = dane / "profiles" / "jarvo"
    p.mkdir(parents=True)
    (dane / "jarvo" / "knowledge").mkdir(parents=True)
    (dane / ".env").write_text("API_SERVER_KEY=wymyslony\n")
    (dane.parent / "build" / "BUILD.json").write_text("{}")
    (dane / "jarvo" / "budowa.json").write_text(json.dumps(
        {"dom": sorted(os.listdir(os.path.expanduser("~"))), "sekret": os.environ.get("SEKRET_WLASCICIELA")}))
    sys.exit(0)
class S(BaseHTTPRequestHandler):
    def do_GET(self):
        t = ("panel " + (dane / "jarvo" / "knowledge" / "notatka.md").read_text()).encode()
        self.send_response(200 if self.path == "/jarvo" else 404)
        self.send_header("Content-Length", str(len(t)))
        self.end_headers()
        self.wfile.write(t)
    def log_message(self, *a): pass
if os.path.exists(dane.parent / "stan" / "padnij"):
    sys.exit(4)
assert sys.argv[-2:] == ["serwis", "--wznow"], sys.argv
ThreadingHTTPServer(("127.0.0.1", int(os.environ["JARVO_PANEL_PORT"])), S).serve_forever()
'''


class Instalacja:
    def __init__(self, kat: Path):
        self.kat, self.root, self.dom = kat, kat / "jarvo", kat / "dom"
        self.dom.mkdir()
        for rel, tekst in {
                "dane/jarvo/knowledge/notatka.md": "# Żywa notatka\n", "dane/.env": "KLUCZ=tajne-7731\n",
                "dane/auth.json": '{"token": "stary"}', "stan/nadzorca.json": "{}", "stan/zatrzymany.json": "{}",
                "stan/narzedzia.json": "{}", "stan/srodowisko.json": "{}",
                "dane/profiles/jarvo/cron/jobs.json": '{"jobs": [{"id": "r1", "name": "Brief"}]}',
                "program/app/v1/jarvo/start.py": SERWIS, "program/plik.txt": "program\n"}.items():
            p = self.root / rel
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_text(tekst, encoding="utf-8")
        (self.root / "program" / "current.json").write_text(json.dumps({"app": str(self.root / "program/app/v1")}),
                                                            encoding="utf-8")
        self.env = {**os.environ, "JARVO_ROOT": str(self.root), "HOME": str(self.dom), "HERMES_KANBAN_TASK": "t_1",
                    "SEKRET_WLASCICIELA": "x", "TMPDIR": "/tmp"}

    def argv(self, *argv: str) -> list[str]:
        return [sys.executable, "-I", "-X", "utf8", str(REPO / "jarvo" / "start.py"), "skrypt", "piaskownica", *argv]

    def wynik(self, *argv: str) -> subprocess.CompletedProcess:
        return subprocess.run(self.argv(*argv), env=self.env, stdin=subprocess.DEVNULL, capture_output=True, text=True,
                              encoding="utf-8", timeout=90, cwd=self.kat)

    def obok(self, nazwa: str) -> Path:
        p = self.kat / nazwa
        p.mkdir()
        return p


@pytest.fixture
def inst():
    """Dom i instalacja poza /tmp i /var/tmp, bo tam piaskownica ma własne puste katalogi."""
    if not bwrap_dziala():
        pytest.skip("bez bubblewrap albo przestrzeni nazw użytkownika")
    kat = Path(tempfile.mkdtemp(prefix=".proba-piaskownicy-", dir=REPO))
    przed = kopie()
    try:
        yield Instalacja(kat)
        assert not kopie() - przed, "kopia została"
    finally:
        shutil.rmtree(kat, ignore_errors=True)


def kopie() -> set[str]:
    return {p.name for p in Path("/var/tmp").iterdir() if pk.PRZEDROSTEK in p.name}


def drzewo(kat: Path) -> dict[str, bytes]:
    return {str(p.relative_to(kat)): p.read_bytes() for p in kat.rglob("*") if p.is_file()}


def doczekaj(warunek, limit: float = 20) -> bool:
    koniec = time.monotonic() + limit
    while not warunek():
        if time.monotonic() > koniec:
            return False
        time.sleep(0.05)
    return True


def test_polecenie_widzi_kopie_a_zywe_dane_i_dysk_zostaja(inst):
    przed, wyniki, dane = drzewo(inst.root), inst.obok("wyniki"), inst.root / "dane"
    skrypt = f"""
        cat {dane}/jarvo/knowledge/notatka.md {dane}/.env
        echo zmiana > {dane}/jarvo/knowledge/notatka.md; echo nowa > {dane}/jarvo/knowledge/nowa.md
        echo x > {dane}/.env || echo "klucz tylko do odczytu"
        rm -f {inst.root}/program/plik.txt; echo x > {inst.root}/stan/nowy
        ls {dane}/profiles/jarvo/cron | wc -l; echo "karta=${{HERMES_KANBAN_TASK:-brak}}"
        touch "$HOME/slad" || echo "dysk tylko do odczytu"
        kill -0 {os.getpid()} 2>/dev/null || echo "bez zywych procesow"
        curl -sS -m 5 https://api.telegram.org || echo "bez telegrama"
        echo wynik > {wyniki}/w.txt; exit 7"""
    r = inst.wynik("--kontrola", "--zapis", str(wyniki), "--", "bash", "-c", skrypt)
    assert r.returncode == 7, r.stderr
    for napis in ("# Żywa notatka", "KLUCZ=tajne-7731", "klucz tylko do odczytu", "karta=brak", "dysk tylko do odczytu",
                  "bez zywych procesow", "bez telegrama", "+ nowa.md", "~ notatka.md", "PRZYBYŁO: 2"):
        assert napis in r.stdout, f"{napis}\n{r.stdout}\n{r.stderr}"
    assert "\n0\n" in r.stdout                                   # rutyny żywego Jarva nie ruszą w kopii
    # połączenie zatrzymał pośrednik piaskownicy, a nie brak sieci na tym komputerze
    assert "zatrzymane połączenia: api.telegram.org:443 (1×)" in r.stderr
    assert (wyniki / "w.txt").read_text() == "wynik\n" and drzewo(inst.root) == przed and drzewo(inst.dom) == {}


def test_odnowione_logowanie_trafia_do_zywego_magazynu(inst):
    auth = inst.root / "dane" / "auth.json"
    r = inst.wynik("--", "bash", "-c", f"echo nowy > {shlex.quote(str(auth))}")
    assert r.returncode == 0 and auth.read_text() == "nowy\n", r.stderr


def test_zywe_gniazda_i_porty_poza_zasiegiem_a_wskazany_port_dziala(inst):
    class Serwer(BaseHTTPRequestHandler):
        def do_GET(self):
            self.send_response(200)
            self.send_header("Content-Length", "4")
            self.end_headers()
            self.wfile.write(b"most")

        def log_message(self, *_a):
            pass
    serwery = [ThreadingHTTPServer(("127.0.0.1", 0), Serwer) for _ in range(2)]
    gniazdo = socket.socket(socket.AF_UNIX)
    gniazdo.bind(str(inst.dom / "s"))
    gniazdo.listen()
    try:
        for s in serwery:
            threading.Thread(target=s.serve_forever, daemon=True).start()
        otwarty, zamkniety = (s.server_address[1] for s in serwery)
        kod = ("import socket, urllib.request as u\n"
               f"print(u.urlopen('http://127.0.0.1:{otwarty}/').read().decode())\n"
               f"for g, a in ((socket.socket(), ('127.0.0.1', {zamkniety})), (socket.socket(socket.AF_UNIX), {str(inst.dom / 's')!r})):\n"
               "    try: g.connect(a); print('OTWARTE', a)\n"
               "    except OSError: print('zamkniete')\n")
        r = inst.wynik("--port", str(otwarty), "--", sys.executable, "-c", kod)
        assert r.stdout.split() == ["most", "zamkniete", "zamkniete"], r.stdout + r.stderr
    finally:
        gniazdo.close()
        for s in serwery:
            s.shutdown()
            s.server_close()


@pytest.mark.parametrize("sygnal", [signal.SIGINT, signal.SIGTERM, signal.SIGKILL])
def test_przerwana_nie_zostawia_kopii_ani_procesow(inst, sygnal):
    znak, przed = inst.obok("znak"), kopie()
    czas = str(7000 + sygnal) + str(os.getpid())

    def pracuje() -> bool:
        for p in Path("/proc").glob("[0-9]*/cmdline"):
            with contextlib.suppress(OSError):
                if p.read_bytes() == f"sleep\0{czas}\0".encode():
                    return True
        return False
    p = subprocess.Popen(inst.argv("--zapis", str(znak), "--", "bash", "-c", f"touch {znak}/start; sleep {czas}; true"),
                         env=inst.env, stdin=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True)
    try:
        assert doczekaj(lambda: (znak / "start").exists() and pracuje()) and len(kopie() - przed) == 1
        p.send_signal(sygnal)
        assert p.wait(20) == (-9 if sygnal == signal.SIGKILL else 130)
        assert doczekaj(lambda: not pracuje(), 5), "proces piaskownicy przeżył przerwanie"
        if sygnal == signal.SIGKILL:                             # sprząta następne uruchomienie
            assert len(kopie() - przed) == 1 and inst.wynik("--", "true").returncode == 0
    finally:
        if p.poll() is None:
            p.kill()
            p.wait()


def test_caly_jarvo_na_kopii(inst):
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        port = s.getsockname()[1]
    dane = inst.root / "dane"
    kod = f"echo kopia > {dane}/jarvo/knowledge/notatka.md; curl -s http://127.0.0.1:{port}/jarvo; read _"
    p = subprocess.Popen(inst.argv("--serwis", str(port), "--", "bash", "-c", kod), env=inst.env, text=True,
                         stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    try:
        assert p.stdout.readline() == "panel kopia\n"
        # panel z piaskownicy widać z zewnątrz pod tym samym adresem
        assert urllib.request.urlopen(f"http://127.0.0.1:{port}/jarvo", timeout=10).read() == b"panel kopia\n"
        _out, err = p.communicate("koniec\n", timeout=30)
        assert p.returncode == 0 and f"http://127.0.0.1:{port}/jarvo" in err
    finally:
        if p.poll() is None:
            p.kill()
            p.wait()
    assert (dane / "jarvo/knowledge/notatka.md").read_text(encoding="utf-8") == "# Żywa notatka\n"
    (inst.root / "stan" / "padnij").touch()
    r = inst.wynik("--serwis", str(port))
    assert r.returncode == 2 and "zakończyły się przy starcie (kod 4)" in r.stderr


def test_wzorzec_zostaje_a_podmiana_katalogu_zatrzymuje_przebudowe(inst):
    baza = inst.kat / "czysta-trwala"
    args = ("--czysto", str(baza), "--", "true")
    pierwsza = inst.wynik(*args)
    assert pierwsza.returncode == 0, pierwsza.stderr
    plik = baza / "build" / "BUILD.json"
    identyfikator = plik.stat()
    druga = inst.wynik(*args)
    assert druga.returncode == 0 and os.path.samestat(identyfikator, plik.stat()), druga.stderr
    (baza / "gotowe").write_text("stara", encoding="utf-8")
    (baza / "stan").rename(inst.kat / "stan-wzorca")
    projekt = inst.obok("projekt")
    (projekt / "notatka").write_text("Zostaje.", encoding="utf-8")
    (baza / "stan").symlink_to(projekt, target_is_directory=True)
    wynik = inst.wynik(*args)
    assert wynik.returncode == 2 and "są już inne pliki" in wynik.stderr
    assert (projekt / "notatka").read_text(encoding="utf-8") == "Zostaje."
    assert os.path.samestat(identyfikator, plik.stat())


def test_czysta_flota_bez_danych_i_domu_wlasciciela(inst):
    przed, flota = drzewo(inst.root), inst.kat / "czysta"
    (inst.dom / "prywatne.txt").write_text("x", encoding="utf-8")
    dane = inst.root / "dane"
    polecenie = f"cat {dane}/jarvo/budowa.json {dane}/.env; ls {dane}/jarvo/knowledge | wc -l; ls ~ | wc -l"
    for _ in range(2):
        r = inst.wynik("--czysto", str(flota), "--", "bash", "-c", polecenie)
        assert r.returncode == 0, r.stderr
        budowa, _, reszta = r.stdout.partition("}")
        assert "prywatne.txt" not in budowa and '"sekret": null' in budowa
        assert reszta.split() == ["API_SERVER_KEY=wymyslony", "0", "0"]
    assert "buduję" not in r.stderr and drzewo(inst.root) == przed       # drugi raz bez budowy
