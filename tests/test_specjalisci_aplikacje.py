"""Wiarygodność narzędzi Twórcy aplikacji: przerwanie, awaria programu i literówka nie zostawiają zmienionego telefonu,
hasła konta demo, połowy projektu ani wyniku, który udaje dobry. Bez sieci, bez telefonu i bez sklepów: przerwania
dostaje prawdziwy proces skryptu, a adb, npm, npx i node to atrapy w PATH."""

from __future__ import annotations

import contextlib
import http.server
import json
import os
import shutil
import signal
import subprocess
import sys
import threading
import time
from pathlib import Path

import atrapy
import pytest

from conftest import REPO, load_script

SKRYPTY = REPO / "profiles" / "jarvo-mobile" / "scripts"
sys.path.insert(0, str(SKRYPTY))

import aplikacja as ap  # noqa: E402
import audyt_mobilny as am  # noqa: E402
import bramka  # noqa: E402
import ios_ci  # noqa: E402
import mobile_lib as ml  # noqa: E402
import pakiet  # noqa: E402
import urzadzenie as ur  # noqa: E402
import ze_strony as zs  # noqa: E402

from test_mobile_aplikacja import APLIKACJA  # noqa: E402
from test_mobile_sklep import app, png  # noqa: E402,F401  (fixture aplikacji wzorcowej)
from test_mobile_utrzymanie import GLOWNA, strona  # noqa: E402
from test_mobile_wydanie import gotowa  # noqa: E402,F401

zywo = load_script("tests/live/natywnie_telefon_3d.py", "natywnie_telefon_3d_specjalisci")
posix = pytest.mark.skipif(os.name == "nt", reason="sygnały POSIX")
SYGNALY = [pytest.param(n, marks=posix) for n in ("SIGINT", "SIGTERM", "SIGHUP")]


def czekaj_na(warunek, proces: subprocess.Popen | None = None, s: float = 20) -> None:
    koniec = time.monotonic() + s
    while not warunek():
        assert proces is None or proces.poll() is None, proces.communicate()
        assert time.monotonic() < koniec, "nie doczekałem się"
        time.sleep(0.02)


def skrypt(nazwa: str, *argv, env: dict) -> subprocess.Popen:
    return subprocess.Popen([sys.executable, str(SKRYPTY / nazwa), *map(str, argv)], env={**os.environ, **env},
                            stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, encoding="utf-8")


# ------------------------------------------------------------------ telefon testowy: przerwanie testu

# atrapa telefonu zapisuje stan w miejscu, a test czyta go w trakcie, więc zapis przez plik obok; polecenie z `wolne`
# trwa sekundę, żeby drugi sygnał trafił w środek przywracania
ATRAPA = zywo.ATRAPA_TELEFONU.replace(
    'with open(PLIK, "w", encoding="utf-8") as f:\n        json.dump(s, f, ensure_ascii=False, indent=1)',
    'with open(PLIK + ".nowy", "w", encoding="utf-8") as f:\n        json.dump(s, f, ensure_ascii=False, indent=1)\n'
    '    os.replace(PLIK + ".nowy", PLIK)\n'
    '    if os.environ.get("ATRAPA_POTOMEK") and args[1:2] and args[1].startswith("monkey "):\n'
    '        import fcntl\n'
    '        with open(PLIK + ".blokada", "w") as f:\n'
    '            fcntl.flock(f, fcntl.LOCK_EX)\n'
    '            if os.fork() == 0:\n'
    '                open(PLIK + ".potomek", "w").close()\n'
    '            while not os.path.exists(PLIK + ".koniec"):\n'
    '                time.sleep(0.02)\n'
    '            os._exit(0)').replace(
    's.setdefault("polecenia", []).append(p)',
    's.setdefault("polecenia", []).append(p)\nif p in s.get("wolne", []):\n    open(PLIK + ".przywraca", "w").close()\n'
    '    time.sleep(1)')


@pytest.fixture
def telefon(tmp_path):
    assert ".nowy" in ATRAPA and ".przywraca" in ATRAPA
    plik = tmp_path / "telefon.json"
    plik.write_text(json.dumps({**zywo.TELEFON, "wolne": ["cmd uimode night auto"]}), encoding="utf-8")
    (tmp_path / "dane" / "state").mkdir(parents=True)
    env = {"JARVO_ADB": str(atrapy.program(tmp_path / "bin", "adb", ATRAPA)), "ATRAPA_TELEFON": str(plik),
           "JARVO_ANDROID_ADB": zywo.TELEFON["serial"], "JARVO_ANDROID_CZEKAJ": "60", "JARVO_ROOT": "",
           "JARVO_DATA_DIR": str(tmp_path / "dane")}
    return env, lambda: json.loads(plik.read_text(encoding="utf-8")), tmp_path / "dane/state/android-przywroc.json"


@contextlib.contextmanager
def _ciemny(env, tmp_path):
    p = skrypt("urzadzenie.py", "wrogie", "pl.jarvo.proba", tmp_path / "w", "--tylko", "ciemny", env=env)
    try:
        yield p
    finally:
        if env.get("ATRAPA_POTOMEK"):
            Path(env["ATRAPA_TELEFON"] + ".koniec").touch()
        if p.poll() is None:
            p.kill()
            p.wait()


@pytest.mark.parametrize("sygnal", SYGNALY)
def test_przerwany_test_od_razu_przywraca_telefon(telefon, tmp_path, sygnal):
    env, stan, dziennik = telefon
    with _ciemny(env, tmp_path) as p:
        czekaj_na(lambda: stan()["noc"] == "yes" and any(x.startswith("monkey") for x in stan()["polecenia"]), p)
        assert dziennik.exists()                                            # wartość sprzed zmiany jest już na dysku
        start = time.monotonic()
        p.send_signal(getattr(signal, sygnal))
        czekaj_na(lambda: Path(env["ATRAPA_TELEFON"] + ".przywraca").exists(), p)
        p.send_signal(signal.SIGINT)                                        # zniecierpliwione drugie Ctrl+C
        _, err = p.communicate(timeout=20)
    assert p.returncode == 130 and time.monotonic() - start < 15            # nie czeka na koniec 60 s testu
    assert zywo.roznice_telefonu(zywo.TELEFON, stan()) == [] and not dziennik.exists()
    assert "ustawienia sprzed testu" in err and "Traceback" not in err


@posix
def test_przerwanie_w_trakcie_monkey_zatrzymuje_tez_potomka_adb(telefon, tmp_path):
    import fcntl

    env, stan, dziennik = telefon
    plik = env["ATRAPA_TELEFON"]
    with _ciemny({**env, "ATRAPA_POTOMEK": "1"}, tmp_path) as p:
        czekaj_na(lambda: Path(plik + ".potomek").exists(), p)
        p.send_signal(signal.SIGTERM)
        p.send_signal(signal.SIGHUP)
        czekaj_na(lambda: Path(plik + ".przywraca").exists(), p)
        _, err = p.communicate(timeout=20)
        assert p.returncode == 130 and "Traceback" not in err
        assert stan()["noc"] == "auto" and not dziennik.exists()
        # Obydwa procesy dziedziczą blokadę. Sprawdzamy ich koniec bez wysyłania sygnałów pod zapamiętany PID.
        with open(plik + ".blokada") as f:
            fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)


@posix
def test_przerwany_test_z_odlaczonym_telefonem_mowi_co_zostalo(telefon, tmp_path):
    env, stan, dziennik = telefon
    with _ciemny(env, tmp_path) as p:
        czekaj_na(lambda: any(x.startswith("monkey") for x in stan().get("polecenia", [])), p)
        plik = Path(env["ATRAPA_TELEFON"])
        plik.write_text(json.dumps({**stan(), "podlaczony": False}), encoding="utf-8")
        p.send_signal(signal.SIGTERM)
        _, err = p.communicate(timeout=20)
    assert p.returncode == 130 and "UWAGA" in err and "tryb ciemny (było: auto)" in err and dziennik.exists()
    plik.write_text(json.dumps({**stan(), "podlaczony": True}), encoding="utf-8")
    q = skrypt("urzadzenie.py", "przywroc", env=env)
    assert "Przywrócone: tryb ciemny" in q.communicate(timeout=20)[0] and stan()["noc"] == "auto"


# ------------------------------------------------------------------ telefon testowy: zrzut i nazwa testu

PNG = b"\x89PNG\r\n\x1a\n" + bytes(64) + b"\x00\x00\x00\x00IEND\xaeB`\x82"


@pytest.mark.parametrize(("kod", "dane", "powod"), [
    (0, PNG[:-20], "obraz urwany po"), (0, b"", "pusta odpowiedź"), (0, b"Error: no display", "no display"),
    (1, PNG, "device offline")], ids=["urwany", "pusty", "komunikat", "kod-adb"])
def test_zly_zrzut_to_blad_a_nie_plik(tmp_path, monkeypatch, capsys, kod, dane, powod):
    adb = atrapy.program(tmp_path / "bin", "adb", f"import sys\nif sys.argv[3:4] == ['exec-out']:\n"
                         f"    sys.stdout.buffer.write({dane!r})\n    sys.stderr.write('device offline')\n    sys.exit({kod})\n"
                         "print('device')\n")
    for k, v in {"JARVO_ADB": str(adb), "JARVO_ANDROID_ADB": "S1"}.items():
        monkeypatch.setenv(k, v)
    for k in ("JARVO_ROOT", "JARVO_DATA_DIR"):
        monkeypatch.delenv(k, raising=False)
    cel = tmp_path / "zrzuty" / "ekran.png"
    assert ur.main(["zrzut", str(cel)]) == 1
    assert powod in capsys.readouterr().err and not cel.exists()


def test_literowka_w_nazwie_testu_to_blad_z_lista(telefon, tmp_path, monkeypatch, capsys):
    for k, v in telefon[0].items():
        monkeypatch.setenv(k, v)
    for tylko in ("ciemny,duza-czcionk", "xyz", ","):
        with pytest.raises(SystemExit) as e:
            ur.main(["wrogie", "pl.jarvo.proba", str(tmp_path / "w"), "--tylko", tylko])
        err = capsys.readouterr().err
        assert e.value.code == 2 and "nie ma testu" in err and "duza-czcionka" in err
    assert not (tmp_path / "w").exists() and "polecenia" not in telefon[1]()    # telefon nietknięty


# ------------------------------------------------------------------ nowa aplikacja i podgląd

NPM = """import os, subprocess, sys, time
from pathlib import Path
Path("node_modules").mkdir(exist_ok=True)
Path("node_modules/polowa.js").write_text("x")
if os.environ["NPM_TRYB"] == "blad":
    sys.exit("npm error code ENOTFOUND registry.npmjs.org")
# instalacja w toku: potomek npm przez 20 s bez przerwy dopisuje pliki do projektu
subprocess.Popen([sys.executable, "-c", "import time, pathlib, os\\nfor _ in range(4000):\\n    os.makedirs('node_modules', exist_ok=True)\\n"
                  "    pathlib.Path('node_modules/x').write_text('x')\\n    time.sleep(0.005)"])
Path(os.environ["NPM_RUSZYL"]).touch()
time.sleep(60)
"""


@pytest.fixture
def npm(tmp_path, monkeypatch):
    atrapy.program(tmp_path / "bin", "npm", NPM)
    atrapy.program(tmp_path / "bin", "node", "print('{}')\n")               # ikony.cjs
    monkeypatch.setenv("PATH", atrapy.sciezka(tmp_path / "bin"))
    monkeypatch.setenv("NPM_RUSZYL", str(tmp_path / "ruszyl"))
    monkeypatch.setenv("NPM_TRYB", "blad")
    return tmp_path / "app"


@pytest.mark.parametrize("istnial", [False, True], ids=["nowy-katalog", "pusty-katalog"])
def test_nieudany_npm_install_nie_zostawia_polowy_projektu(npm, istnial):
    if istnial:
        npm.mkdir()
    for _ in range(2):                                                      # druga próba nie trafia na „nie jest pusty”
        with pytest.raises(ap.Blad, match="npm install: npm error code ENOTFOUND"):
            ap.nowa(npm, APLIKACJA, {}, None, instaluj=True)
        assert npm.exists() is istnial and not (istnial and any(npm.iterdir()))
    ap.nowa(npm, APLIKACJA, {}, None, instaluj=False)
    assert (npm / "jarvo.app.json").is_file()


@pytest.mark.parametrize("sygnal", SYGNALY)
def test_przerwany_npm_install_nie_zostawia_polowy_projektu(npm, tmp_path, sygnal):
    (tmp_path / "a.yaml").write_text(json.dumps(APLIKACJA), encoding="utf-8")       # JSON to też YAML
    (tmp_path / "z.yaml").write_text("{}", encoding="utf-8")
    p = skrypt("aplikacja.py", "nowa", npm, "--aplikacja", tmp_path / "a.yaml", "--zgodnosc", tmp_path / "z.yaml",
               env={"NPM_TRYB": "trwa"})
    czekaj_na(lambda: (tmp_path / "ruszyl").exists() and (npm / "node_modules" / "x").exists(), p)
    p.send_signal(getattr(signal, sygnal))
    _, err = p.communicate(timeout=20)
    assert p.returncode == 130 and "Traceback" not in err
    time.sleep(0.2)                                                         # potomek npm już nie dopisuje
    assert not npm.exists()


@posix
def test_drugie_przerwanie_nie_omija_zatrzymania_potomka(tmp_path, monkeypatch):
    # Drugi sygnał dociera po decyzji o zakończeniu, ale jeszcze przed zatrzymaniem grupy.
    zabij = os.killpg
    znacznik = tmp_path / "pozostawiony"
    dziecko = "import time, pathlib; time.sleep(0.65); pathlib.Path('pozostawiony').touch()"
    program = "import sys, subprocess, time; subprocess.Popen([sys.executable, '-c', sys.argv[1]]); time.sleep(1.3)"

    def drugie_przerwanie(pid, sig):
        if sig == signal.SIGKILL:
            signal.raise_signal(signal.SIGINT)
        zabij(pid, sig)

    monkeypatch.setattr(os, "killpg", drugie_przerwanie)
    with pytest.raises(KeyboardInterrupt):
        ml.uruchom([sys.executable, "-c", program, dziecko], tmp_path, os.environ, 0.4)
    time.sleep(0.45)
    assert not znacznik.exists()


@pytest.mark.skipif(os.name != "nt", reason="Windows: narzędzia systemowe poza PATH")
def test_windows_zatrzymanie_drzewek_bez_taskkill_w_path(tmp_path):
    dziecko = "import time, pathlib; time.sleep(2); pathlib.Path('pozostawiony').touch()"
    program = "import sys, subprocess, time; subprocess.Popen([sys.executable, '-c', sys.argv[1]]); time.sleep(5)"
    with pytest.raises(subprocess.TimeoutExpired):
        ml.uruchom([sys.executable, "-c", program, dziecko], tmp_path, {**os.environ, "PATH": str(tmp_path)}, 1)
    time.sleep(1.5)
    assert not (tmp_path / "pozostawiony").exists()


@pytest.mark.parametrize("nazwa", ["ciemnyy", "konsola,zz", ","])
@pytest.mark.skipif(not shutil.which("node"), reason="potrzebny Node do walidacji poleceń web")
def test_bledna_lista_web_nie_wymaga_przegladarki_i_nie_daje_wyniku(tmp_path, nazwa):
    out = tmp_path / "wynik"
    r = subprocess.run(["node", str(SKRYPTY / "wrogie.cjs"), "http://127.0.0.1:1", str(out), "--tylko", nazwa],
                       capture_output=True, encoding="utf-8", timeout=15)
    assert r.returncode == 2 and "Nie ma testu" in r.stderr and "offline" in r.stderr
    assert not out.exists()


def test_awaria_node_nie_oddaje_raportow_poprzedniej_wersji(tmp_path, monkeypatch):
    atrapy.program(tmp_path / "bin", "node", 'import sys; sys.exit("nie działa render")')
    monkeypatch.setenv("PATH", atrapy.sciezka(tmp_path / "bin"))
    ml.zapisz(tmp_path / "dist-web/index.html", "aplikacja")
    out = tmp_path / "out/jakosc/wrogie"
    for plik in [out / "wrogie.json", out / "zrzuty.json"]:
        ml.zapisz(plik, '{"wyniki":[{"status":"ok"}]}')
    with pytest.raises(ap.Blad, match="nie działa render"):
        ap.zrzuty("http://127.0.0.1:1", out, ["/"])
    with pytest.raises(SystemExit, match="nie działa render"):
        bramka.wrogie_web(tmp_path, ["/"])
    assert not (out / "zrzuty.json").exists() and not (out / "wrogie.json").exists()


def test_podglad_nie_oddaje_plikow_spoza_aplikacji(tmp_path):
    dist = tmp_path / "dist-web"
    dist.mkdir()
    (dist / "index.html").write_text("APLIKACJA", encoding="utf-8")
    (tmp_path / "sekret.txt").write_text("SEKRET", encoding="utf-8")
    srv, port = ap.serwer_spa(dist, "/tok")
    import http.client
    try:
        for adres in ("/tok/../sekret.txt", "/tok/%2e%2e/sekret.txt", "/tok/a/..%2F..%2Fsekret.txt"):
            c = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
            c.request("GET", adres)
            assert c.getresponse().read() == b"APLIKACJA", adres
            c.close()
    finally:
        srv.shutdown()


# ------------------------------------------------------------------ karta App Store i hasło konta demo

NPX = """import json, os, subprocess, sys, time
from pathlib import Path
wynik = Path(os.environ["NPX_WYNIK"])
wynik.mkdir(exist_ok=True)
ja = wynik / str(os.getpid())
konf = json.loads(Path("eas.json").read_text(encoding="utf-8"))["submit"]["production"]["ios"].get("metadataPath", "./store.config.json")
karta = subprocess.run(["node", "-e", "console.log(JSON.stringify(require(process.argv[1])))", konf],
                       check=True, capture_output=True, timeout=10).stdout
ja.write_bytes(karta)
(wynik / (ja.name + ".pliki")).write_text(" ".join(sorted(p.name for p in Path(".").iterdir() if p.exists())))
time.sleep(float(os.environ["NPX_TRWA"]))
print("Błędna karta, hasło " + os.environ["JARVO_DEMO_HASLO"], file=sys.stderr)
sys.exit(int(os.environ.get("NPX_KOD", "0")))
"""
HASLO = "Tajne-Haslo-Demo-77"


@pytest.fixture
def karta(gotowa, tmp_path):  # noqa: F811
    """`karta(trwa)` uruchamia prawdziwe `wydanie.py karta` z atrapą EAS, która czyta kartę i czeka."""
    if not shutil.which("node"):
        pytest.skip("dynamiczna konfiguracja Expo wymaga Node")
    sc = gotowa / "store.config.json"
    sc.write_bytes(sc.read_bytes().replace(b'"apple": {', b'"apple":\r\n {', 1) + b"\r\n")     # mieszane końce linii
    atrapy.program(tmp_path / "bin", "npx", NPX)
    (tmp_path / "tmp").mkdir()
    wynik = tmp_path / "wynik"

    def start(trwa: float, kod: int = 0):
        return skrypt("wydanie.py", "karta", gotowa, "--zgoda", "tak, wyślij kartę do App Store", env={
            "PATH": atrapy.sciezka(tmp_path / "bin"), "TMPDIR": str(tmp_path / "tmp"), "TEMP": str(tmp_path / "tmp"),
            "TMP": str(tmp_path / "tmp"), "EXPO_TOKEN": "atrapa", "JARVO_DEMO_HASLO": HASLO, "NPX_WYNIK": str(wynik),
            "NPX_TRWA": str(trwa), "NPX_KOD": str(kod)})

    def karty() -> list[dict]:
        return [json.loads(p.read_text(encoding="utf-8")) for p in wynik.glob("*") if p.suffix == "" and p.stat().st_size] \
            if wynik.is_dir() else []
    return gotowa, sc, sc.read_bytes(), start, karty, wynik


def bez_hasla(kat: Path) -> bool:
    return not any(HASLO.encode() in p.read_bytes() for p in kat.rglob("*") if p.is_file())


def test_dwie_sesje_wysylaja_karte_i_plik_zostaje_co_do_bajtu(karta, tmp_path):
    kat, sc, przed, start, karty, wynik = karta
    a, b = start(1.5), start(1.5)
    czekaj_na(lambda: len(list(wynik.glob("*.pliki"))) == 2)
    assert bez_hasla(kat) and sc.read_bytes() == przed                      # także w trakcie wysyłki
    for p in (a, b):
        out, err = p.communicate(timeout=30)
        assert p.returncode == 0 and "karta wysłana" in out, err
    assert [k["apple"]["review"]["demoPassword"] for k in karty()] == [HASLO] * 2
    zgody = json.loads((kat / "out/wydanie/zgody.json").read_text(encoding="utf-8"))["zgody"]
    assert [z["krok"] for z in zgody] == ["karta", "karta"]
    assert [list(k["apple"]["info"]) for k in karty()] == [["pl"]] * 2 and "pl-PL" in json.loads(przed)["apple"]["info"]
    pliki = next(wynik.glob("*.pliki")).read_text(encoding="utf-8").split()
    assert {"eas.json", "app.config.ts", "package.json", "jarvo.app.json", "store.config.json", "assets"} <= set(pliki)
    assert sc.read_bytes() == przed and bez_hasla(kat) and (kat / "assets" / "icon.png").is_file()
    assert not list((tmp_path / "tmp").glob("jarvo-karta-*"))


@pytest.mark.parametrize("sygnal", [*SYGNALY, pytest.param("SIGKILL", marks=posix)])
def test_przerwana_wysylka_karty_nie_zostawia_hasla(karta, tmp_path, sygnal):
    kat, sc, przed, start, _, wynik = karta
    p = start(60)
    czekaj_na(lambda: list(wynik.glob("*.pliki")), p)
    p.send_signal(getattr(signal, sygnal))
    _, err = p.communicate(timeout=20)
    eas = int(next(wynik.glob("*.pliki")).stem)
    assert sc.read_bytes() == przed and bez_hasla(kat)
    kopie = list((tmp_path / "tmp").glob("jarvo-karta-*"))
    if sygnal != "SIGKILL":
        assert p.returncode == 130 and not kopie and "Przerwane" in err
        with pytest.raises(ProcessLookupError):                             # wysyłka nie trwa dalej w tle
            os.kill(eas, 0)
        return
    # SIGKILL nie daje szans na sprzątanie. Nawet wtedy na dysku nie ma hasła.
    os.kill(eas, signal.SIGKILL)
    assert len(kopie) == 1 and kopie[0].stat().st_mode & 0o077 == 0 and bez_hasla(kopie[0])


def test_wysylka_nie_sprzata_cudzego_katalogu_po_nazwie_i_wieku(karta, tmp_path):
    kat, _, _, start, _, _ = karta
    obcy = tmp_path / "tmp/jarvo-karta-innej-osoby"
    p = ml.zapisz(obcy / "projekt", "nie kasuj")
    os.utime(obcy, (time.time() - 7200,) * 2)
    q = start(0)
    _, err = q.communicate(timeout=20)
    assert q.returncode == 0, err
    assert p.read_text(encoding="utf-8").strip() == "nie kasuj"


def test_blad_wysylki_karty_nie_pokazuje_hasla(karta):
    kat, sc, przed, start, _, _ = karta
    out, err = (p := start(0, 1)).communicate(timeout=20)
    assert p.returncode == 1 and "metadata:push: kod 1" in err and HASLO not in out + err
    assert sc.read_bytes() == przed and bez_hasla(kat)
    dane = json.loads(przed)
    del dane["apple"]["review"]
    sc.write_text(json.dumps(dane), encoding="utf-8")
    p = start(0)
    assert "bez apple.review" in p.communicate(timeout=20)[1] and p.returncode == 1       # nie wysyła karty bez hasła


# ------------------------------------------------------------------ kadry do sklepów

NODE_KADRY = """import json, os, sys
from pathlib import Path
zadania = json.loads(Path(sys.argv[2]).read_text(encoding="utf-8"))
tryb = os.environ["NODE_TRYB"]
for nr, z in enumerate(zadania):
    if tryb == "pada" and nr == 1:
        sys.exit("Error: Cannot find module 'sharp'")
    Path(z["out"]).parent.mkdir(parents=True, exist_ok=True)
    Path(z["out"]).write_bytes(b"nowy")
print(json.dumps([{"out": z["out"], "ok": tryb != "zle-wymiary"} for z in zadania]))
sys.exit(0 if tryb == "ok" else 1)
"""


def _kadry(kat: Path) -> dict[str, bytes]:
    return {p.relative_to(kat / "out/sklep").as_posix(): p.read_bytes() for p in (kat / "out/sklep").rglob("*.png")
            if ".robocze" not in p.parts}


@pytest.fixture
def kadry(app, tmp_path, monkeypatch):  # noqa: F811
    atrapy.program(tmp_path / "bin", "node", NODE_KADRY)
    monkeypatch.setenv("PATH", atrapy.sciezka(tmp_path / "bin"))
    ml.zapisz(app / "out/sklep/zrzuty.yaml", "kadry:\n  - {trasa: /, naglowek: Wizyta}\n  - {trasa: /oferta, naglowek: Oferta}\n")
    for t in ("start", "oferta"):
        png(app / "out/jakosc/ios" / f"jasny-{t}.png", 60, 130)
    return app


def test_kadry_i_grafiki_podmienia_dopiero_udany_render(kadry, monkeypatch, capsys):
    przed, meta = _kadry(kadry), (kadry / "out/sklep/zrzuty.json").read_bytes()
    assert "apple/pl-PL/ios-6.9/03.png" in przed and not (kadry / "out/sklep/.robocze").exists()
    for tryb in ("pada", "zle-wymiary"):
        monkeypatch.setenv("NODE_TRYB", tryb)
        for argv in (["zrzuty", str(kadry), "--zrodlo", "ios"], ["grafiki", str(kadry)]):
            assert pakiet.main(argv) == 1 and "kadry.cjs" in capsys.readouterr().err
            assert _kadry(kadry) == przed and (kadry / "out/sklep/zrzuty.json").read_bytes() == meta
    monkeypatch.setenv("NODE_TRYB", "ok")
    # pierwszy udany przebieg bez katalogu roboczego: `--zrodlo ios` sam go zakłada
    shutil.rmtree(kadry / "out/sklep/.robocze")
    assert pakiet.main(["zrzuty", str(kadry), "--zrodlo", "ios"]) == 0
    assert json.loads(capsys.readouterr().out)["pliki"] == [f"out/sklep/apple/pl-PL/ios-6.9/0{i}.png" for i in (1, 2)]
    po = _kadry(kadry)
    assert po["apple/pl-PL/ios-6.9/01.png"] == b"nowy" and "apple/pl-PL/ios-6.9/03.png" not in po     # bez starego kadru
    assert po["google/pl-PL/images/icon.png"] == przed["google/pl-PL/images/icon.png"]
    assert pakiet.main(["grafiki", str(kadry)]) == 0 and _kadry(kadry)["google/pl-PL/images/icon.png"] == b"nowy"


def test_nieudana_podmiana_oddaje_poprzednie_kadry(tmp_path):
    cel = tmp_path / "ios-6.9"
    cel.mkdir()
    (cel / "01.png").write_bytes(b"gotowy")
    with pytest.raises(OSError):
        pakiet._podmien(tmp_path / "nie-powstal", cel)
    assert (cel / "01.png").read_bytes() == b"gotowy" and [p.name for p in tmp_path.iterdir()] == ["ios-6.9"]


def _node_ma(*paczki: str) -> bool:
    return bool(shutil.which("node")) and subprocess.run(
        ["node", "-e", ";".join(f"require('{p}')" for p in paczki)], capture_output=True, cwd=SKRYPTY).returncode == 0


@pytest.mark.skipif(not _node_ma("sharp", "playwright-core") or not (os.environ.get("CHROME") or os.environ.get("CHROME_PATH")),
                    reason="prawdziwy render: sharp, playwright-core i CHROME")
def test_kadry_z_ios_w_prawdziwej_przegladarce(app, monkeypatch, capsys):  # noqa: F811
    monkeypatch.setenv("CHROME_PATH", os.environ.get("CHROME_PATH") or os.environ["CHROME"])
    ml.zapisz(app / "out/sklep/zrzuty.yaml", "kadry:\n  - {trasa: /, naglowek: Wizyta w 30 sekund}\n  - {trasa: /oferta, naglowek: Oferta}\n")
    # Dwa różne ekrany. Sam rozmiar planszy nie wykrywa zniknięcia lub zamiany obrazków.
    surowe = app / "out/jakosc/ios"
    surowe.mkdir(parents=True, exist_ok=True)
    kolory = [[24, 132, 197], [123, 191, 61]]
    subprocess.run(["node", "-e", """
      const sharp = require('sharp'), path = require('node:path');
      Promise.all(JSON.parse(process.argv[2]).map(([r,g,b], i) =>
        sharp({create:{width:660,height:1434,channels:3,background:{r,g,b}}})
          .png().toFile(path.join(process.argv[1], i ? 'jasny-oferta.png' : 'jasny-start.png'))));
    """, str(surowe), json.dumps(kolory)], check=True, cwd=SKRYPTY)
    assert pakiet.main(["zrzuty", str(app), "--zrodlo", "ios"]) == 0, capsys.readouterr().err
    kadr = app / "out/sklep/apple/pl-PL/ios-6.9/01.png"
    o = ml.obraz(kadr)
    assert (o["typ"], o["szer"], o["wys"], o["alfa"]) == ("png", 1320, 2868, False) and o["bajty"] > 15_000
    assert sorted(p.name for p in kadr.parent.iterdir()) == ["01.png", "02.png"]
    odczyt = subprocess.run(["node", "-e", """
      const sharp = require('sharp');
      Promise.all(process.argv.slice(1).map(async p => [...await sharp(p)
        .extract({left:660,top:1434,width:1,height:1}).removeAlpha().raw().toBuffer()]))
        .then(x => console.log(JSON.stringify(x)));
    """, str(kadr), str(kadr.with_name('02.png'))], cwd=SKRYPTY, capture_output=True, check=True)
    assert json.loads(odczyt.stdout) == kolory
    if os.environ.get("KADR_WYNIK"):
        shutil.copyfile(kadr, os.environ["KADR_WYNIK"])


# ------------------------------------------------------------------ iPhone w GitHub Actions

@pytest.fixture
def repo(tmp_path, monkeypatch):
    pusty = tmp_path / "gitconfig"
    pusty.write_text("", encoding="utf-8")
    for k, v in {"GIT_CONFIG_GLOBAL": str(pusty), "GIT_CONFIG_NOSYSTEM": "1", "GITHUB_TOKEN": "atrapa"}.items():
        monkeypatch.setenv(k, v)
    kat = tmp_path / "app"
    kat.mkdir()
    (kat / "a.js").write_text("1", encoding="utf-8")
    (kat / ".gitignore").write_text("/out/\n", encoding="utf-8")
    return kat


def test_nieudany_zapis_w_git_nie_puszcza_starego_kodu(repo, monkeypatch, capsys):
    wypchniete = []
    prawdziwy = ios_ci._git
    monkeypatch.setattr(ios_ci, "_git", lambda app_, *a, **kw: wypchniete.append(prawdziwy(app_, "rev-parse", "HEAD").stdout.strip())
                        if a[0] == "push" else prawdziwy(app_, *a, **kw))
    argv = ["wypchnij", str(repo), "--repo", "o/r"]
    assert ios_ci.main(argv) == 0 and ios_ci.main(argv) == 0                # drugi raz bez zmian: nie ma czego zatwierdzać
    assert len(wypchniete) == 2 and len(set(wypchniete)) == 1
    (repo / "a.js").write_text("2", encoding="utf-8")
    blokada = repo / ".git" / "index.lock"                                  # inny git trzyma indeks
    blokada.write_text("", encoding="utf-8")
    capsys.readouterr()
    assert ios_ci.main(argv) == 1
    err = capsys.readouterr().err
    assert "git add" in err and "index.lock" in err and len(wypchniete) == 2
    blokada.unlink()
    if os.name != "nt":
        hak = repo / ".git" / "hooks" / "pre-commit"
        hak.parent.mkdir(exist_ok=True)
        hak.write_text("#!/bin/sh\necho 'lint: błąd w a.js' >&2\nexit 1\n", encoding="utf-8")
        hak.chmod(0o755)
        assert ios_ci.main(argv) == 1
        assert "git commit: lint: błąd w a.js" in capsys.readouterr().err and len(wypchniete) == 2
        hak.unlink()
    assert ios_ci.main(argv) == 0 and wypchniete[2] != wypchniete[0]


def test_uruchom_odmawia_gdy_na_galezi_jest_inny_kod(repo, monkeypatch, capsys):
    ios_ci.zatwierdz(repo)
    glowa = ios_ci._git(repo, "rev-parse", "HEAD").stdout.strip()
    zdalny, starty = {"sha": "0" * 40}, []

    def api(metoda, sciezka, dane=None, surowe=False):
        if "/git/ref/" in sciezka:
            return {"object": zdalny}
        if sciezka.endswith("/dispatches"):
            starty.append(dane)
            return {"workflow_run_id": 7}
        return {"artifacts": []} if sciezka.endswith("/artifacts") else {"id": 7, "status": "completed", "conclusion": "failure"}

    monkeypatch.setattr(ios_ci, "api", api)
    argv = ["uruchom", str(repo), "--repo", "o/r"]
    assert ios_ci.main(argv) == 1 and "stary kod" in capsys.readouterr().err and not starty
    zdalny["sha"] = glowa
    (repo / "a.js").write_text("2", encoding="utf-8")
    assert ios_ci.main(argv) == 1 and "a.js" in capsys.readouterr().err and not starty
    (repo / "a.js").write_text("1", encoding="utf-8")
    assert ios_ci.main(argv) == 1 and len(starty) == 1                      # ruszył; kod 1 to nieudany przebieg CI


# ------------------------------------------------------------------ strona firmy

@pytest.mark.parametrize(("pole", "oczekiwane"), [
    (["+48 12 345 67 89", "+48 600 700 800"], ["+48123456789", "+48600700800"]),
    ("+48 12 345 67 89, 600 700 800", ["+48123456789", "600700800"]),
    ("600 700 800 / 600 700 801", ["600700800", "600700801"]), ("22/123 45 67", ["221234567"]),
    ("+48 600 700 800 +48 600 700 801", ["+48600700800", "+48600700801"]),
    (["Pn-Pt 9-17", "biuro w Warszawie: +48 22 123 45 67"], ["+48221234567"]),
    ("600 700 800, godz. 8-16", ["600700800"]),
    ("+1 555 234 5678 +1 555 234 5679", ["+15552345678", "+15552345679"]),
    ("+44 20 7946 0958 ext. 1 +44 20 7946 0959", ["+442079460958", "+442079460959"]),
    ("tel:+48-600-700-800 wew. 12", ["+48600700800"]), (600700800, ["600700800"]), (None, []), ([], [])])
def test_telefony_z_danych_strony_to_osobne_kontakty(pole, oczekiwane):
    assert zs._telefony_z_jsonld(pole) == oczekiwane


def test_lista_kontaktow_firmy_w_planie_aplikacji(monkeypatch):
    html = GLOWNA.replace('"telephone":"+48 12 345 67 89","email":"czesc@pizzerianova.pl"',
                          '"telephone":["+48 12 345 67 89","+48 600 700 800"],"email":["czesc@pizzerianova.pl","biuro@pizzerianova.pl"]')
    assert html != GLOWNA
    strona(monkeypatch, {"https://pizzerianova.pl": html, "https://pizzerianova.pl/kontakt": "<p>Zapraszamy</p>"})
    r = zs.analizuj("https://pizzerianova.pl")
    assert r["firma"]["telefony"] == ["+48123456789", "+48600700800"]
    assert r["firma"]["emaile"] == ["czesc@pizzerianova.pl", "biuro@pizzerianova.pl"]
    yaml = zs.aplikacja_yaml(r)
    assert 'email: "czesc@pizzerianova.pl"' in yaml and 'telefon: "+48123456789"' in yaml


@pytest.mark.parametrize("parametr,kodowanie", [("charset=utf-8", "utf-8"), ("charset=utf8mb4", "utf8mb4"),
                                         ("charset=iso-8859-2", "iso-8859-2"), ('Charset = "iso-8859-2"', "iso-8859-2")])
def test_audyt_mobilny_polskie_litery_w_skrypcie(tmp_path, monkeypatch, parametr, kodowanie):
    tresc = "".join(f"<script>var x = 'zażółć </{z}';</script>" for z in ("ą", "aą", "scripą", "🍕" if kodowanie != "iso-8859-2" else "ź")) \
        + '<title>Żółć</title><a href="/prywatnosc">Polityka prywatności</a><script>var niedomkniety = "</ąść'
    dane = tresc.encode("utf-8" if kodowanie == "utf8mb4" else kodowanie)

    class H(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            self.send_response(200 if self.path == "/" else 404)
            self.send_header("Content-Type", f"text/html; {parametr}")
            self.end_headers()
            self.wfile.write(dane if self.path == "/" else b"")

        def log_message(self, *a):
            pass

    monkeypatch.setattr(ml, "CACHE", tmp_path / "pamiec")
    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), H) as srv:
        threading.Thread(target=srv.serve_forever, daemon=True).start()
        baza = f"http://127.0.0.1:{srv.server_port}"
        s = am.czytaj_strone(baza + "/")
        srv.shutdown()
    assert s["tytul"] == "Żółć" and s["prywatnosc"] == baza + "/prywatnosc" and s["linkow"] == 1


