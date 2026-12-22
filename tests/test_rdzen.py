"""Dostawa modułu natywnego jarvo_rdzen (scripts/rdzen.py, rust/README.md): skrót treści rust/ ten sam z checkoutu
i z archiwum wersji, pobranie z wydania z sumą z SUMY.txt (wydanie udawane serwerem HTTP na 127.0.0.1, bez sieci),
`zapewnij` i jarvo/start.py, który przed importem pakietu kładzie brakujący moduł."""
from __future__ import annotations

import os
import shutil
import subprocess
import sys
import threading
import zipfile
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

import pytest

import rdzen
from conftest import REPO

PLAT = rdzen.platforma()


class _Cichy(SimpleHTTPRequestHandler):
    def log_message(self, *_a):
        pass


@pytest.fixture
def wydania(tmp_path):
    """Katalog wydań pod http://127.0.0.1:<port> (jak https://github.com/<repo>/releases/download)."""
    katalog = tmp_path / "wydania"
    katalog.mkdir()
    httpd = ThreadingHTTPServer(("127.0.0.1", 0), partial(_Cichy, directory=str(katalog)))
    threading.Thread(target=httpd.serve_forever, daemon=True).start()
    yield katalog, {"JARVO_RDZEN_WYDANIA": f"http://127.0.0.1:{httpd.server_address[1]}"}
    httpd.shutdown()


def _drzewo(app: Path, tresc: str = "fn a() {}\n") -> Path:
    """Drzewo aplikacji jak z archiwum wersji: rust/ (z rust/target, które się nie liczy), jarvo/, plik obok."""
    (app / "rust" / "jarvo-rdzen" / "src").mkdir(parents=True)
    (app / "rust" / "Cargo.toml").write_text("[workspace]\n", encoding="utf-8")
    (app / "rust" / "jarvo-rdzen" / "src" / "lib.rs").write_text(tresc, encoding="utf-8")
    (app / "rust" / ".gitignore").write_text("/target/\n", encoding="utf-8")
    (app / "rust" / "target" / "release").mkdir(parents=True)
    (app / "rust" / "target" / "release" / "smiec").write_bytes(b"\x00")
    (app / "jarvo").mkdir()
    (app / "README.md").write_text("Jarvo\n", encoding="utf-8")
    return app


def _wydanie(katalog: Path, skrot: str, dane: bytes, *, suma: str | None = None) -> None:
    w = katalog / rdzen.nazwa_wydania(skrot)
    w.mkdir(parents=True, exist_ok=True)
    paczka = rdzen.nazwa_paczki(PLAT)
    (w / paczka).write_bytes(dane)
    program = rdzen.paczka_komputera(PLAT)
    (w / program).write_bytes(b"komputer")
    (w / rdzen.SUMY).write_text(f"{suma or rdzen.suma(dane)}  {paczka}\n{rdzen.suma(b'komputer')}  {program}\n"
                               f"{'0' * 64}  jarvo-{PLAT}\n", encoding="utf-8")


def _git(kat: Path, *argv: str) -> str:
    return subprocess.run(["git", "-C", str(kat), "-c", "user.name=t", "-c", "user.email=t@example.invalid", *argv],
                          check=True, capture_output=True, text=True).stdout


@pytest.mark.skipif(shutil.which("git") is None, reason="potrzebny git")
def test_skrot_z_checkoutu_i_z_archiwum(tmp_path):
    kod = _drzewo(tmp_path / "kod")
    _git(kod, "init", "-q")
    _git(kod, "add", "-A")
    _git(kod, "commit", "-q", "-m", "a")
    s = rdzen.skrot(kod)
    assert len(s) == 64 and "rust/target/release/smiec" not in rdzen.pliki_rust(kod)
    (kod / "rust" / "nieśledzony.rs").write_text("x\n", encoding="utf-8")        # spoza gita: nie ma go w archiwum
    assert rdzen.skrot(kod) == s
    archiwum = tmp_path / "wersja.zip"
    _git(kod, "archive", "--format=zip", "-o", str(archiwum), "HEAD")
    with zipfile.ZipFile(archiwum) as z:
        z.extractall(tmp_path / "rozpakowane")
    assert rdzen.skrot(tmp_path / "rozpakowane") == s
    (kod / "README.md").write_text("inny\n", encoding="utf-8")                  # zmiana poza rust/: ta sama paczka
    _git(kod, "commit", "-q", "-am", "b")
    assert rdzen.skrot(kod) == s
    (kod / "rust" / "jarvo-rdzen" / "src" / "lib.rs").write_text("fn b() {}\n", encoding="utf-8")
    assert rdzen.skrot(kod) != s


def test_pobierz_suma_dobra_zla_i_brak_wydania(tmp_path, wydania):
    katalog, env = wydania
    app = _drzewo(tmp_path / "app")
    s = rdzen.skrot(app)
    modul = rdzen.plik_modulu(app)
    _wydanie(katalog, s, b"modul-1")
    rdzen.pobierz(app, env=env, log=lambda _t: None)
    assert modul.read_bytes() == b"modul-1" and rdzen.zapisany(app) == (s, PLAT) and rdzen.aktualny(app)
    assert not [p.name for p in (app / "jarvo").iterdir() if p.name.endswith(".tmp")]
    # zła suma w SUMY.txt: stary plik zostaje, błąd z nazwą paczki i wydania
    _wydanie(katalog, s, b"modul-2", suma="0" * 64)
    with pytest.raises(rdzen.BladRdzenia, match=f"suma {rdzen.nazwa_paczki(PLAT)} z wydania rdzen-{s[:12]}"):
        rdzen.pobierz(app, env=env, log=lambda _t: None)
    assert modul.read_bytes() == b"modul-1"
    # inny rust/ = inne wydanie, którego nie ma: błąd z jego nazwą
    (app / "rust" / "Cargo.toml").write_text("[workspace]\nmembers = []\n", encoding="utf-8")
    nowy = rdzen.skrot(app)
    with pytest.raises(rdzen.BrakWydania, match=f"brak wydania rdzen-{nowy[:12]} "):
        rdzen.pobierz(app, env=env, log=lambda _t: None)
    assert modul.read_bytes() == b"modul-1" and not rdzen.aktualny(app)


def test_zapewnij_nic_przy_zgodnym_skrocie_pobiera_przy_innym(tmp_path, wydania, monkeypatch, capsys):
    katalog, env = wydania
    app = _drzewo(tmp_path / "app")
    s = rdzen.skrot(app)
    rdzen.poloz(app, b"zbudowany", s, PLAT, b"komputer")
    assert rdzen.zapewnij(app, env=env, log=lambda _t: None) == "aktualny"       # serwer pusty: nic nie pobiera
    (app / "rust" / "jarvo-rdzen" / "src" / "lib.rs").write_text("fn c() {}\n", encoding="utf-8")
    nowy = rdzen.skrot(app)
    _wydanie(katalog, nowy, b"z-wydania")
    assert rdzen.zapewnij(app, env=env, log=lambda _t: None) == "pobrany"
    assert rdzen.plik_modulu(app).read_bytes() == b"z-wydania" and rdzen.zapisany(app) == (nowy, PLAT)
    # brak wydania i brak cargo: błąd po polsku z nazwą wydania i radą; plik zostaje
    (app / "rust" / "jarvo-rdzen" / "src" / "lib.rs").write_text("fn d() {}\n", encoding="utf-8")
    monkeypatch.setattr(rdzen, "_cargo", lambda: None)
    for k, v in env.items():
        monkeypatch.setenv(k, v)
    assert rdzen.main(["--app", str(app), "zapewnij"]) == 1
    blad = capsys.readouterr().err
    assert f"BŁĄD: brak wydania rdzen-{rdzen.skrot(app)[:12]}" in blad and "Rada: poczekaj" in blad
    assert rdzen.plik_modulu(app).read_bytes() == b"z-wydania"


def test_inna_platforma_tylko_z_wydania(tmp_path, wydania):
    """Serwer z Dockerem: moduł Linuksa kontenera (scripts/deploy.sh --platforma), także na hoście z innym systemem."""
    katalog, env = wydania
    app = _drzewo(tmp_path / "app")
    s = rdzen.skrot(app)
    inna = "linux-arm64" if PLAT != "linux-arm64" else "linux-x64"
    w = katalog / rdzen.nazwa_wydania(s)
    w.mkdir()
    (w / rdzen.nazwa_paczki(inna)).write_bytes(b"linux")
    (w / rdzen.paczka_komputera(inna)).write_bytes(b"program")
    (w / rdzen.SUMY).write_text(f"{rdzen.suma(b'linux')}  {rdzen.nazwa_paczki(inna)}\n"
                               f"{rdzen.suma(b'program')}  {rdzen.paczka_komputera(inna)}\n", encoding="utf-8")
    assert rdzen.zapewnij(app, env=env, log=lambda _t: None, plat=inna) == "pobrany"
    assert rdzen.plik_modulu(app, windows=False).read_bytes() == b"linux" and rdzen.zapisany(app) == (s, inna)
    assert rdzen.aktualny(app, plat=inna) and rdzen.zapewnij(app, env=env, log=lambda _t: None, plat=inna) == "aktualny"


@pytest.mark.parametrize("uszkodzony", ["program", "panel", "modul", "komputer", None])
def test_program_z_wydania_wymaga_sum_wszystkich_plikow_przed_przelaczeniem(tmp_path, wydania, uszkodzony):
    katalog, env = wydania
    app = _drzewo(tmp_path / "app")
    skrot = rdzen.skrot(app)
    w = katalog / rdzen.nazwa_wydania(skrot)
    w.mkdir()
    modul = rdzen.nazwa_paczki(PLAT)
    (w / modul).write_bytes(b"modul")
    sufiks = ".exe" if os.name == "nt" else ""
    program = f"jarvo-{PLAT}{sufiks}"
    panel = rdzen.nazwa_panelu(PLAT)
    (w / program).write_bytes(b"program")
    (w / panel).write_bytes(b"panel")
    komputer = rdzen.paczka_komputera(PLAT)
    (w / komputer).write_bytes(b"komputer")
    pliki = {"program": program, "panel": panel, "modul": modul, "komputer": komputer}
    (w / rdzen.SUMY).write_text("".join(
        f"{'0' * 64 if co == uszkodzony else rdzen.suma(co.encode())}  {nazwa}\n" for co, nazwa in pliki.items()), encoding="utf-8")
    cel = app / "bin" / f"jarvo{sufiks}"
    cel_panelu = app / "bin" / f"jarvo-panel{sufiks}"
    if uszkodzony:
        with pytest.raises(rdzen.BladRdzenia, match="suma .* się nie zgadza"):
            rdzen.program(app, env)
        assert not cel.exists() and not cel_panelu.exists() and not rdzen.plik_modulu(app).exists()
        assert not rdzen.plik_komputera(app, PLAT).exists()
    else:
        assert rdzen.program(app, env) == cel
        assert cel.read_bytes() == b"program" and os.access(cel, os.X_OK)
        assert cel_panelu.read_bytes() == b"panel" and os.access(cel_panelu, os.X_OK)
        assert rdzen.plik_modulu(app).read_bytes() == b"modul" and rdzen.aktualny(app)
        assert rdzen.plik_komputera(app, PLAT).read_bytes() == b"komputer"
        assert rdzen.program(app, {"JARVO_RDZEN_WYDANIA": "http://127.0.0.1:9"}) == cel


def test_pakiet_instalatora_ma_komputer_a_nie_proby(tmp_path, monkeypatch):
    """Paczka instalatora bierze wydany program jarvo-komputer, a nie program prób (proby) ani wstrzykiwanie awarii."""
    import tarfile
    import pakiet_jarva

    repo = tmp_path / "repo"
    (repo / "jarvo").mkdir(parents=True)
    (repo / "jarvo" / "__init__.py").write_text("", encoding="utf-8")
    (repo / "jarvo" / "jarvo-komputer-proby").write_bytes(b"proby")
    subprocess.run(["git", "init", "-q"], cwd=repo, check=True)
    subprocess.run(["git", "add", "."], cwd=repo, check=True)
    subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "x"], cwd=repo, check=True)
    modul = repo / "jarvo" / ("jarvo_rdzen.pyd" if os.name == "nt" else "jarvo_rdzen.abi3.so")
    modul.write_bytes(b"modul")
    skrot = repo / "jarvo" / "jarvo_rdzen.skrot"
    skrot.write_text(f"x\n{PLAT}\n", encoding="utf-8")
    komputer = repo / "jarvo" / ("jarvo-komputer.exe" if os.name == "nt" else "jarvo-komputer")
    komputer.write_bytes(b"komputer")
    monkeypatch.setattr(pakiet_jarva, "ZASOBY", ("jarvo",))
    monkeypatch.setattr(pakiet_jarva.rdzen, "domyslna_aplikacja", lambda: repo)
    monkeypatch.setattr(pakiet_jarva.rdzen, "aktualny", lambda app: True)
    monkeypatch.setattr(pakiet_jarva.rdzen, "plik_modulu", lambda app: modul)
    monkeypatch.setattr(pakiet_jarva.rdzen, "plik_skrotu", lambda app: skrot)
    monkeypatch.setattr(pakiet_jarva.rdzen, "plik_komputera", lambda app, plat: komputer)
    cel = tmp_path / "zasoby.tar.gz"
    panel = tmp_path / ("jarvo-panel.exe" if os.name == "nt" else "jarvo-panel")
    panel.write_bytes(b"panel")
    pakiet_jarva.pakuj(cel, panel)
    with tarfile.open(cel, "r:gz") as tar:
        nazwy = set(tar.getnames())
    assert {f"jarvo/{modul.name}", f"jarvo/{komputer.name}", f"bin/{panel.name}"} <= nazwy
    assert "jarvo/jarvo-komputer-proby" not in nazwy


def _aplikacja_ze_startem(app: Path) -> Path:
    """Drzewo z prawdziwym jarvo/start.py i scripts/rdzen.py, a pakiet jarvo to atrapa polecenia."""
    _drzewo(app)
    (app / "scripts").mkdir()
    shutil.copy2(REPO / "scripts" / "rdzen.py", app / "scripts" / "rdzen.py")
    shutil.copy2(REPO / "jarvo" / "start.py", app / "jarvo" / "start.py")
    (app / "jarvo" / "__init__.py").write_text("", encoding="utf-8")
    (app / "jarvo" / "cli.py").write_text("def main(argv):\n    print('polecenie', *argv)\n    return 0\n",
                                         encoding="utf-8")
    return app


def _start(app: Path, env: dict, tmp_path: Path) -> subprocess.CompletedProcess:
    bez_cargo = {k: v for k, v in os.environ.items() if not k.startswith(("JARVO_", "CARGO", "RUSTUP"))}
    bez_cargo.update(env, PATH=os.path.dirname(sys.executable), CARGO_HOME=str(tmp_path / "bez-cargo"),
                     HOME=str(tmp_path / "dom"), USERPROFILE=str(tmp_path / "dom"))
    return subprocess.run([sys.executable, "-I", "-X", "utf8", str(app / "jarvo" / "start.py"), "version"],
                          env=bez_cargo, capture_output=True, text=True, encoding="utf-8", timeout=120)


def test_start_kladzie_brakujacy_modul_przed_importem_pakietu(tmp_path, wydania):
    """Aktualizacja ze starej wersji uruchamia `<nowa>/jarvo/start.py instaluj` bez wiedzy o module: start.py tej
    wersji pobiera go sam, a bez wydania kończy się kodem 1 przed importem pakietu (nic się nie przełącza)."""
    katalog, env = wydania
    app = _aplikacja_ze_startem(tmp_path / "app")
    r = _start(app, env, tmp_path)
    assert r.returncode == 1 and "polecenie" not in r.stdout, r.stdout + r.stderr
    assert f"BŁĄD: brak wydania rdzen-{rdzen.skrot(app)[:12]}" in r.stderr
    _wydanie(katalog, rdzen.skrot(app), b"modul")
    r = _start(app, env, tmp_path)
    assert r.returncode == 0 and "polecenie version" in r.stdout, r.stdout + r.stderr
    assert rdzen.plik_modulu(app).read_bytes() == b"modul"
    r = _start(app, {"JARVO_RDZEN_WYDANIA": "http://127.0.0.1:9"}, tmp_path)   # moduł jest: bez sieci
    assert r.returncode == 0 and "moduł jarvo_rdzen" not in r.stdout, r.stdout + r.stderr
