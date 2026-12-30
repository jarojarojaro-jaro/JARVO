"""Ponowne złożenie misji: sprawdzamy to, co faktycznie dostanie odbiorca ZIP-a."""

import errno
import hashlib
import json
import os
import zipfile

import pytest

from conftest import load_script

pack = load_script("profiles/jarvo/scripts/pack.py")


@pytest.fixture
def misja(tmp_path):
    katalog = tmp_path / "misja"
    src = katalog / "rynek/out"
    src.mkdir(parents=True)
    (src / "raport.txt").write_bytes(b"poprzedni")
    out = katalog / "zlozenie/out"
    argv = [str(katalog), "--out", str(out)]
    assert pack.main(argv) == 0
    return src, out, argv


@pytest.mark.parametrize("zmiana", ["usunieta", "skip", "brak_out", "nowe_pliki"])
def test_ponowienie_wysyla_tylko_biezacy_manifest(misja, tmp_path, zmiana):
    src, out, argv = misja
    lokalne = out / "pakiet"
    for nazwa in ("INDEX.md", "INDEX.pdf", "notatki.txt"):
        (lokalne / nazwa).write_bytes(b"lokalne")
    (lokalne / "rynek/szkic.txt").write_bytes(b"praca w toku")
    oczekiwane = {}
    if zmiana == "usunieta":
        src.parent.rename(tmp_path / "poza-misja")
    elif zmiana == "skip":
        argv.extend(["--skip", "rynek"])
    elif zmiana == "brak_out":
        src.rename(tmp_path / "wycofane")
    else:
        (src / "raport.txt").rename(src / "wynik.txt")
        (src / "wynik.txt").write_bytes(b"nowy")
        oczekiwane["rynek/wynik.txt"] = b"nowy"

    assert pack.main(argv) == 0
    with zipfile.ZipFile(out / "pakiet.zip") as z:
        assert sorted(z.namelist()) == sorted(["pakiet/MANIFEST.json", *("pakiet/" + p for p in oczekiwane)])
        manifest = z.read("pakiet/MANIFEST.json")
        assert manifest == (lokalne / "MANIFEST.json").read_bytes()
        role = json.loads(manifest)["roles"]
        assert set(role) == ({"rynek"} if zmiana in ("brak_out", "nowe_pliki") else set())
        for rola in role.values():
            assert rola["missing_out"] == (zmiana == "brak_out")
            assert rola["files"] == [{"path": p, "bytes": len(dane), "sha256": hashlib.sha256(dane).hexdigest()}
                                     for p, dane in oczekiwane.items()]
        for p, dane in oczekiwane.items():
            assert z.read("pakiet/" + p) == (lokalne / p).read_bytes() == dane
    for nazwa in ("INDEX.md", "INDEX.pdf", "notatki.txt"):
        assert (lokalne / nazwa).read_bytes() == b"lokalne"
    assert [p.read_bytes() for p in tmp_path.rglob("szkic.txt")] == [b"praca w toku"]


def test_brak_miejsca_przy_zapisie_zip_zostawia_poprzedni_wynik(misja, monkeypatch):
    src, out, argv = misja
    (src / "raport.txt").write_bytes(b"nowszy")

    def wynik():
        return {p.relative_to(out): p.read_bytes() for p in out.rglob("*") if p.is_file()}

    poprzedni = wynik()
    zapisz = zipfile.ZipFile.write

    def brak_miejsca(self, *args, **kwargs):
        zapisz(self, *args, **kwargs)
        raise OSError(errno.ENOSPC, "No space left on device")

    monkeypatch.setattr(zipfile.ZipFile, "write", brak_miejsca)
    assert pack.main(argv) != 0
    assert wynik() == poprzedni
    with zipfile.ZipFile(out / "pakiet.zip") as z:
        assert z.read("pakiet/rynek/raport.txt") == b"poprzedni"


def test_blad_podmiany_zip_cofa_juz_wymienione_katalogi(misja, monkeypatch):
    src, out, argv = misja
    (src / "raport.txt").write_bytes(b"nowszy")
    manifest = (out / "pakiet/MANIFEST.json").read_bytes()
    zip_przed = (out / "pakiet.zip").read_bytes()
    podmien = os.replace

    def odmowa(stary, nowy):
        if nowy == out / "pakiet.zip":
            raise PermissionError("pakiet.zip")
        return podmien(stary, nowy)

    monkeypatch.setattr(os, "replace", odmowa)
    assert pack.main(argv) != 0
    assert (out / "pakiet.zip").read_bytes() == zip_przed
    assert (out / "pakiet/MANIFEST.json").read_bytes() == manifest
    assert (out / "pakiet/rynek/raport.txt").read_bytes() == b"poprzedni"
    assert set(out.iterdir()) == {out / "pakiet", out / "pakiet.zip"}


def test_lokalnie_zmieniony_raport_nie_ginie_ani_nie_trafia_do_zip(misja):
    src, out, argv = misja
    (out / "pakiet/rynek/raport.txt").write_bytes(b"prywatny dopisek")
    (src / "raport.txt").write_bytes(b"finalny")
    assert pack.main(argv) == 0
    with zipfile.ZipFile(out / "pakiet.zip") as z:
        assert z.read("pakiet/rynek/raport.txt") == b"finalny"
    assert sorted(p.read_bytes() for p in out.rglob("raport.txt")) == [b"finalny", b"prywatny dopisek"]


@pytest.mark.wymaga_symlinku
@pytest.mark.parametrize("miejsce", ["rola", "out", "podkatalog", "plik", "pakiet"])
def test_pakiet_nie_podaza_za_dowiazaniem_poza_misje(misja, tmp_path, miejsce):
    src, out, argv = misja
    obcy = tmp_path / "obcy"
    obcy.mkdir()
    (obcy / "dane.txt").write_bytes(b"nie do wysylki")
    if miejsce == "rola":
        (obcy / "out").mkdir()
        (obcy / "dane.txt").rename(obcy / "out/dane.txt")
        (src.parents[1] / "obca").symlink_to(obcy, target_is_directory=True)
    elif miejsce == "out":
        src.rename(tmp_path / "poprzednie")
        src.symlink_to(obcy, target_is_directory=True)
    elif miejsce == "pakiet":
        (out / "pakiet").rename(tmp_path / "poprzedni")
        (out / "pakiet").symlink_to(obcy, target_is_directory=True)
    elif miejsce == "plik":
        (src / "link").symlink_to(obcy / "dane.txt")
    else:
        (src / "link").symlink_to(obcy, target_is_directory=True)
    poprzedni = (out / "pakiet.zip").read_bytes()
    assert pack.main(argv) != 0
    assert (out / "pakiet.zip").read_bytes() == poprzedni
    assert not (obcy / "MANIFEST.json").exists()
