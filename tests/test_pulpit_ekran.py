"""Narzędzie `pulpit` na prawdziwym ekranie X11: własny Xvfb z menedżerem okien, szyną AT-SPI i programem GTK.

Silnik biegnie Pythonem testów, więc bez pakietu `gi` i Pillow z systemu; `gi` ma tylko program, w który silnik klika
i pisze (Python systemu). Bez Xvfb, xfwm4, D-Bus, GTK albo Pillow testy są pomijane.
"""
from __future__ import annotations

import base64
import importlib.util
import io
import json
import os
import shutil
import signal
import subprocess
import sys
import textwrap
import time
import types

import pytest

from conftest import REPO

PYTHON_GTK = "/usr/bin/python3"


def _gtk() -> bool:
    try:
        return subprocess.run([PYTHON_GTK, "-c", "import gi; gi.require_version('Gtk', '3.0')"], capture_output=True,
                              timeout=30).returncode == 0
    except (OSError, subprocess.TimeoutExpired):
        return False


pytestmark = [pytest.mark.linux_only, pytest.mark.skipif(
    not (sys.platform.startswith("linux") and all(map(shutil.which, ("Xvfb", "xfwm4", "dbus-daemon")))
         and importlib.util.find_spec("PIL") and _gtk()),
    reason="potrzebne Xvfb, xfwm4, dbus-daemon, GTK 3 w Pythonie systemu i Pillow")]

PROGRAM = textwrap.dedent('''
    import json, os, sys
    import gi
    gi.require_version("Gtk", "3.0")
    from gi.repository import Gtk
    plik, stan = sys.argv[1], {"kupione": 0, "zapisane": 0}

    def zapisz(*_):
        stan["notatka"] = bufor.get_text(bufor.get_start_iter(), bufor.get_end_iter(), True)
        stan["pola"] = {n: p.get_text() for n, p in pola.items()}
        with open(plik + ".tmp", "w") as f:
            json.dump(stan, f)
        os.replace(plik + ".tmp", plik)

    def licz(_b, co):
        stan[co] += 1
        zapisz()

    okno = Gtk.Window(title="Próba pulpitu")
    okno.set_default_size(700, 500)
    siatka = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8)
    okno.add(siatka)
    notatka = Gtk.TextView(accepts_tab=True)
    notatka.set_size_request(600, 200)
    notatka.get_accessible().set_name("Notatka")
    bufor = notatka.get_buffer()
    siatka.pack_start(notatka, True, True, 0)
    pola = {}
    for nazwa in ("Imię", "Numer karty"):
        pola[nazwa] = Gtk.Entry()
        pola[nazwa].get_accessible().set_name(nazwa)
        siatka.pack_start(pola[nazwa], False, False, 0)
        pola[nazwa].connect("changed", zapisz)
    for napis, co in (("Zapisz", "zapisane"), ("Kup teraz za 129 zł", "kupione")):
        b = Gtk.Button(label=napis)
        b.connect("clicked", licz, co)
        siatka.pack_start(b, False, False, 0)
    bufor.connect("changed", zapisz)
    okno.connect("destroy", Gtk.main_quit)
    okno.show_all()
    zapisz()
    Gtk.main()
''')


def _czekaj(warunek, sekundy: float = 20.0):
    koniec = time.monotonic() + sekundy
    while time.monotonic() < koniec:
        if wynik := warunek():
            return wynik
        time.sleep(0.05)
    pytest.fail(f"nie doczekałem się po {sekundy:g} s: {warunek()!r}")


@pytest.fixture(scope="module")
def ekran(tmp_path_factory):
    """Zmienne środowiska osobnego ekranu z menedżerem okien i własną szyną sesji."""
    kat = tmp_path_factory.mktemp("ekran")
    (kat / "run").mkdir(mode=0o700)
    procesy = []

    def start(*argv, **kw):
        p = subprocess.Popen(argv, stdin=subprocess.DEVNULL, stderr=subprocess.DEVNULL, **kw)
        procesy.append(p)
        return p

    czyt, pisz = os.pipe()
    start("Xvfb", "-displayfd", str(pisz), "-screen", "0", "1600x900x24", "-nolisten", "tcp", pass_fds=(pisz,),
          stdout=subprocess.DEVNULL)
    os.close(pisz)
    with os.fdopen(czyt) as f:
        numer = f.readline().strip()
    env = {k: v for k, v in os.environ.items() if k not in ("WAYLAND_DISPLAY", "XAUTHORITY", "GDK_BACKEND")}
    env.update(DISPLAY=f":{numer}", XDG_RUNTIME_DIR=str(kat / "run"), HOME=str(kat), LANG="C.UTF-8")
    szyna = start("dbus-daemon", "--session", "--print-address", "--nofork", env=env, stdout=subprocess.PIPE, text=True)
    env["DBUS_SESSION_BUS_ADDRESS"] = szyna.stdout.readline().strip()
    try:
        start("xfwm4", "--compositor=off", env=env, stdout=subprocess.DEVNULL)
        # jak xfdesktop na prawdziwym pulpicie: przy jednym oknie xfwm4 nie podaje kolejności okien
        start(PYTHON_GTK, "-c", "import gi; gi.require_version('Gtk', '3.0'); from gi.repository import Gtk; "
              "Gtk.Window(title='Tło').show_all(); Gtk.main()", env=env, stdout=subprocess.DEVNULL)
        yield env
    finally:
        for p in reversed(procesy):
            p.terminate()
            p.wait(timeout=10)
        szyna.stdout.close()


@pytest.fixture
def pulpit(ekran, tmp_path, monkeypatch):
    """Wtyczka na tym ekranie i program testowy: `p.zrob(akcja, …)`, `p.stan()` = co program naprawdę dostał."""
    for k in ("DISPLAY", "XDG_RUNTIME_DIR", "DBUS_SESSION_BUS_ADDRESS"):
        monkeypatch.setenv(k, ekran[k])
    monkeypatch.setenv("JARVO_ROOT", str(tmp_path / "root"))
    monkeypatch.setenv("HERMES_HOME", str(tmp_path / "hh"))
    for k in ("JARVO_PULPIT_DISPLAY", "JARVO_PULPIT_PYTHON", "WAYLAND_DISPLAY", "HERMES_KANBAN_TASK"):
        monkeypatch.delenv(k, raising=False)
    spec = importlib.util.spec_from_file_location("jarvo_pulpit_ekran", REPO / "pulpit" / "plugin" / "__init__.py")
    w = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(w)
    plik = tmp_path / "stan.json"
    program = subprocess.Popen([PYTHON_GTK, "-c", PROGRAM, str(plik)], env={**ekran, "GTK_IM_MODULE": "gtk-im-context-simple"},
                               stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

    def zrob(akcja, **pola):
        odp = w.obsluz({"akcja": akcja, **pola}, session_id="s1")
        return odp if isinstance(odp, str) else odp["text_summary"]

    def numer(napis):
        """Numer elementu o tej nazwie ze świeżego `zobacz`."""
        linia = _czekaj(lambda: next((x for x in zrob("zobacz").splitlines() if x.startswith("[") and f"„{napis}”" in x),
                                     None))
        return int(linia[1:linia.index("]")])

    try:
        assert "spełnione" in zrob("czekaj", okno="Próba pulpitu", sekundy=30)
        zrob("aktywuj", okno="Próba pulpitu")
        yield types.SimpleNamespace(w=w, zrob=zrob, numer=numer, program=program, plik=plik,
                                    stan=lambda: json.loads(plik.read_text(encoding="utf-8")))
    finally:
        program.kill()
        program.wait(timeout=10)
        w._koniec()


def test_zobacz_daje_zrzut_jpeg_i_elementy(pulpit):
    from PIL import Image
    pulpit.numer("Zapisz")
    odp = pulpit.w.obsluz({"akcja": "zobacz"}, session_id="s1")
    tekst = odp["text_summary"]
    assert all(x in tekst for x in ("aktywne: „Próba pulpitu”", "pole tekstu „Imię”", "przycisk „Kup teraz za 129 zł”"))
    obraz = Image.open(io.BytesIO(base64.b64decode(odp["content"][1]["image_url"]["url"].partition(",")[2])))
    assert obraz.format == "JPEG" and obraz.size == (odp["meta"]["szer"], odp["meta"]["wys"]) == (1280, 720)
    assert len(obraz.convert("RGB").getcolors(1 << 20)) > 20                     # okno, a nie jednolite tło
    assert pulpit.w.dostepny()


def test_wielowierszowy_tekst_z_polskimi_literami(pulpit):
    """Program czyta mapę klawiszy później, niż dostaje klawisze (tu: dopiero po całym tekście)."""
    tekst = "Zażółć gęślą jaźń\n— „ŻÓŁĆ”; może €\r\nłódź\tkoń…"
    pulpit.zrob("klik", numer=pulpit.numer("Notatka"))
    pulpit.program.send_signal(signal.SIGSTOP)
    try:
        # bez drzewa dostępności stojącego programu, więc wprost silnikiem klawiatury
        kod = ("import sys, time, importlib.util as u\n"
               f"s = u.spec_from_file_location('silnik', {str(pulpit.w.SILNIK)!r}); m = u.module_from_spec(s)\n"
               "s.loader.exec_module(m)\n"
               "x = m.X(sys.argv[1])\n"
               "with x.pisanie(sys.argv[2], time.monotonic() + 60) as plan:\n"
               "    m.pisz_czesciami(sys.argv[2], lambda: None, lambda t: x.pisz(t, plan),\n"
               "                     lambda k: (plan.krok(), x.klawisz([], [k])))\n"
               "print(plan.wyszlo, plan.razem)\n")
        r = subprocess.run([sys.executable, "-c", kod, os.environ["DISPLAY"], tekst], capture_output=True, text=True,
                           timeout=60)
        assert r.returncode == 0, r.stderr
        assert r.stdout.split() == [str(len(tekst) - 1)] * 2
    finally:
        pulpit.program.send_signal(signal.SIGCONT)
    _czekaj(lambda: len(pulpit.stan()["notatka"]) >= len(tekst) - 1)
    assert pulpit.stan()["notatka"] == tekst.replace("\r\n", "\n")


def test_pisz_w_pole_zamienia_i_mowi_ile(pulpit):
    pulpit.zrob("pisz", numer=pulpit.numer("Imię"), tekst="stare")
    odp = pulpit.zrob("pisz", numer=pulpit.numer("Imię"), tekst="Świętosława Źdźbło", zamien=True)
    assert "wpisane 18 znaków" in odp and pulpit.stan()["pola"]["Imię"] == "Świętosława Źdźbło"


def test_enter_i_tab_w_tekscie_nie_omijaja_platnosci(pulpit):
    # Tab z pola „Imię” przenosi fokus do „Numer karty”: reszta tekstu tam nie trafia
    odp = pulpit.zrob("pisz", numer=pulpit.numer("Imię"), tekst="Jan\t4111")
    assert odp.startswith("ODMOWA") and "dane karty" in odp and "wpisane 4 z 8 znaków" in odp and "4111" not in odp
    assert pulpit.stan()["pola"] == {"Imię": "Jan", "Numer karty": ""}
    # dwa Taby dalej stoi „Kup teraz”: ani Enter z tekstu, ani osobny klawisz, ani spacja nie wychodzą
    assert "fokus: przycisk „Kup teraz" in pulpit.zrob("klawisz", klawisz="Tab", razy=2)
    for akcja, pola in (("pisz", {"tekst": "\n"}), ("pisz", {"tekst": " "}), ("klawisz", {"klawisz": "Return"})):
        assert pulpit.zrob(akcja, **pola).startswith("ODMOWA: płatność"), (akcja, pola)
    assert pulpit.stan()["kupione"] == 0
    # ten sam Enter na zwykłym przycisku działa
    pulpit.zrob("klawisz", klawisz="shift+Tab")
    pulpit.zrob("pisz", tekst="\n")
    assert _czekaj(lambda: pulpit.stan()["zapisane"]) == 1 and pulpit.stan()["kupione"] == 0


def test_koniec_czasu_mowi_ile_weszlo_a_reszta_dopisuje_sie_bez_powtorzen(pulpit, monkeypatch, tmp_path):
    """Limit akcji skrócony do 3 s w kopii silnika; prawdziwy to 240 s."""
    kopia = tmp_path / "wtyczka"
    shutil.copytree(REPO / "pulpit" / "plugin", kopia)
    shutil.copy2(REPO / "infra" / "komputer" / "zasady.py", kopia / "zasady.py")
    zrodlo = (kopia / "silnik.py").read_text(encoding="utf-8")
    assert zrodlo.count("CZAS_AKCJI = 240.0") == 1
    (kopia / "silnik.py").write_text(zrodlo.replace("CZAS_AKCJI = 240.0", "CZAS_AKCJI = 3.0"), encoding="utf-8")
    pulpit.w._koniec()
    monkeypatch.setitem(pulpit.w._STAN, "silnik", None)
    monkeypatch.setattr(pulpit.w, "SILNIK", kopia / "silnik.py")
    tekst = "ząb " * 400
    pulpit.numer("Notatka")
    odp = pulpit.zrob("pisz", numer=pulpit.numer("Notatka"), tekst=tekst)
    assert odp.startswith("BŁĄD pulpit: pisz: zabrakło czasu, wpisane ") and f" z {len(tekst)} znaków" in odp
    ile = int(odp.split("wpisane ")[1].split()[0])
    _czekaj(lambda: len(pulpit.stan()["notatka"]) >= ile)
    assert 0 < ile < len(tekst) and pulpit.stan()["notatka"] == tekst[:ile]
    monkeypatch.setattr(pulpit.w, "SILNIK", REPO / "pulpit" / "plugin" / "silnik.py")
    pulpit.w._koniec()
    pulpit.w._STAN["silnik"] = None
    assert "wpisane 40 znaków" in pulpit.zrob("pisz", tekst=tekst[ile:ile + 40])
    assert pulpit.stan()["notatka"] == tekst[:ile + 40]


def test_bez_ekranu_i_bez_biblioteki_narzedzie_mowi_czego_brak(pulpit, monkeypatch, tmp_path):
    kopia = tmp_path / "wtyczka"
    shutil.copytree(REPO / "pulpit" / "plugin", kopia)
    shutil.copy2(REPO / "infra" / "komputer" / "zasady.py", kopia / "zasady.py")
    plik = kopia / "biblioteki.py"
    plik.write_text(plik.read_text(encoding="utf-8").replace("libwnck-3.so.0", "libwnck-brak.so.0"), encoding="utf-8")
    pulpit.w._koniec()
    pulpit.w._STAN["silnik"] = None
    monkeypatch.setenv("JARVO_PULPIT_DISPLAY", ":987")
    odp = pulpit.zrob("okna")
    assert odp.startswith("BŁĄD pulpit: pulpit niedostępny: nie ma dostępu do ekranu :987")
    monkeypatch.delenv("JARVO_PULPIT_DISPLAY")
    monkeypatch.setattr(pulpit.w, "SILNIK", kopia / "silnik.py")
    odp = pulpit.zrob("okna")
    assert "brak biblioteki systemowej libwnck-brak.so.0 (missing system library)" in odp
    monkeypatch.setattr(pulpit.w, "SILNIK", REPO / "pulpit" / "plugin" / "silnik.py")
    assert "Próba pulpitu" in pulpit.zrob("okna")                                # po błędzie działa dalej


def test_uruchom_przelacz_okna_i_paczka_krokow(pulpit, monkeypatch, tmp_path):
    program = tmp_path / "bin" / "mousepad"
    program.parent.mkdir()
    program.write_text(f"#!{PYTHON_GTK}\nimport gi\ngi.require_version('Gtk', '3.0')\nfrom gi.repository import Gtk\n"
                       "o = Gtk.Window(title='Notatnik')\no.connect('destroy', Gtk.main_quit)\no.show_all()\nGtk.main()\n",
                       encoding="utf-8")
    program.chmod(0o755)
    monkeypatch.setenv("PATH", f"{program.parent}{os.pathsep}{os.environ['PATH']}")
    pulpit.w._koniec()                                                    # silnik bierze PATH przy starcie
    pulpit.w._STAN["silnik"] = None
    odp = pulpit.zrob("uruchom", program="mousepad")
    assert "nowe okno: „Notatnik”" in odp and "aktywne: „Notatnik”" in odp
    assert "aktywne: „Próba pulpitu”" in pulpit.zrob("aktywuj", okno="próba")
    assert "zamknięte: „Notatnik”" in pulpit.zrob("zamknij", okno="Notatnik")
    assert "Notatnik" not in pulpit.zrob("okna")
    odp = pulpit.zrob("kroki", zobacz_po=True, kroki=[
        {"akcja": "klik", "numer": pulpit.numer("Imię")}, {"akcja": "pisz", "tekst": "Zoё Żak"},
        {"akcja": "czekaj", "tekst": "Zoё Żak"}, {"akcja": "klik", "numer": pulpit.numer("Kup teraz za 129 zł")},
        {"akcja": "pisz", "tekst": "nie"}])
    assert [x.split(" ")[1] for x in odp.split("\n\n")[0].splitlines()] == ["ok", "ok", "spełnione", "ODMOWA"]
    assert pulpit.stan()["pola"]["Imię"] == "Zoё Żak" and pulpit.stan()["kupione"] == 0


def test_podglad_na_zywo_pokazuje_ten_sam_ekran(pulpit):
    """„Na żywo” w panelu: klatka JPEG całego ekranu Pythonem panelu, bez `gi`."""
    import asyncio
    from PIL import Image
    spec = importlib.util.spec_from_file_location("podglad_ekran", REPO / "hq" / "plugin" / "podglad_zywo.py")
    pz = importlib.util.module_from_spec(spec)
    sys.modules["podglad_ekran"] = pz
    spec.loader.exec_module(pz)
    p = pz.Pulpit.z_otoczenia({"DISPLAY": os.environ["DISPLAY"], "HOME": os.environ["HOME"]}, None)

    async def klatka():
        zrodlo = pz.zrodlo_pulpitu(p, klatki=2, maks=800)
        try:
            assert (await anext(zrodlo))[0] == "stan"
            return await asyncio.wait_for(anext(zrodlo), 20)
        finally:
            await zrodlo.aclose()

    rodzaj, dane, opis = asyncio.run(klatka())
    obraz = Image.open(io.BytesIO(dane))
    assert (rodzaj, opis["w_css"], opis["h_css"], obraz.format, obraz.size) == ("jpeg", 1600, 900, "JPEG", (800, 450))
    assert len(obraz.convert("RGB").getcolors(1 << 20)) > 20
