"""Przypadki porównania skryptów narzędzi: natywne.py i zrodla.py.

Każdy przypadek to (etykieta, argv bez nazwy programu, pliki w bieżącym katalogu, stdin).
Bez sieci zewnętrznej i bez prawdziwych zapytań: natywne czyta manifest i lock z repo wyroczni,
zrodla dostaje syntetyczny spis (`--spis`) i lokalne repo git (`file://`) albo paczki (`file://`).
"""

from __future__ import annotations

import hashlib
import io
import json
import os
import shlex
import shutil
import stat
import subprocess
import tarfile
import tempfile
import zipfile
from pathlib import Path

GIT = shutil.which("git") or "/usr/bin/git"


def _sha(dane: bytes) -> str:
    return hashlib.sha256(dane).hexdigest()


def _y(v) -> str:
    if isinstance(v, bool):
        return "true" if v else "false"
    if isinstance(v, (int, float)):
        return str(v)
    return json.dumps(str(v), ensure_ascii=False)


def _spis(entries: dict[str, dict]) -> bytes:
    linie = ["# komentarz zostaje", "version: 1", "", "zrodla:"]
    for nazwa, spec in entries.items():
        linie.append(f"  {nazwa}:")
        for klucz, wartosc in spec.items():
            if isinstance(wartosc, dict):
                linie.append(f"    {klucz}:")
                for k, v in wartosc.items():
                    linie.append(f"      {k}: {_y(v)}")
            else:
                linie.append(f"    {klucz}: {_y(wartosc)}")
    return ("\n".join(linie) + "\n").encode("utf-8")


def _bin_git() -> dict[str, bytes]:
    return {
        "bin/git": f"#!/bin/sh\nexec {shlex.quote(GIT)} \"$@\"\n".encode("utf-8"),
    }


_REPO_CACHE: tuple[dict[str, bytes], dict[str, str]] | None = None


def _repo() -> tuple[dict[str, bytes], dict[str, str]]:
    """Lokalne repo git z historią, gałęzią 8.1 i licencją; pliki do wklejenia w katalog próby."""
    global _REPO_CACHE
    if _REPO_CACHE is not None:
        return _REPO_CACHE
    with tempfile.TemporaryDirectory() as tmp:
        baza = Path(tmp)
        repo = baza / "upstream"
        repo.mkdir()
        env = {
            **os.environ,
            "HOME": str(baza),
            "GIT_CONFIG_NOSYSTEM": "1",
            "GIT_AUTHOR_NAME": "t",
            "GIT_AUTHOR_EMAIL": "t@t",
            "GIT_COMMITTER_NAME": "t",
            "GIT_COMMITTER_EMAIL": "t@t",
        }

        def git(*args: str, data: str | None = None) -> str:
            e = {**env, "GIT_AUTHOR_DATE": data or "2026-01-01T00:00:00+00:00",
                 "GIT_COMMITTER_DATE": data or "2026-01-01T00:00:00+00:00"}
            p = subprocess.run([GIT, *args], cwd=repo, env=e, check=True, capture_output=True)
            return p.stdout.decode("utf-8").strip()

        git("init", "-q")
        git("symbolic-ref", "HEAD", "refs/heads/main")
        git("config", "uploadpack.allowFilter", "true")
        git("config", "uploadpack.allowAnySHA1InWant", "true")

        def commit(pliki: dict[str, bytes | None], tytul: str, data: str) -> str:
            for rel, tresc in pliki.items():
                p = repo / rel
                if tresc is None:
                    p.unlink()
                else:
                    p.parent.mkdir(parents=True, exist_ok=True)
                    p.write_bytes(tresc)
            git("add", "-A", data=data)
            git("commit", "-q", "-m", tytul, data=data)
            return git("rev-parse", "HEAD", data=data)

        a = commit(
            {
                "LICENSE": b"MIT\n",
                "styles/stary/STYLE.md": b"x",
                "skills/a/SKILL.md": b"a",
            },
            "start",
            "2026-01-01T00:00:00+00:00",
        )
        git("branch", "8.1")
        b = commit(
            {
                "styles/nowy/STYLE.md": b"n",
                "styles/nowy/demo/x.html": b"d",
                "skills/b/SKILL.md": b"b",
                "skills/a/SKILL.md": b"a2",
            },
            "Dodaj styl nowy",
            "2026-01-02T00:00:00+00:00",
        )
        c = commit(
            {"LICENSE": b"MIT + CC BY\n", "styles/stary/STYLE.md": None},
            "Licencja",
            "2026-01-03T00:00:00+00:00",
        )
        git("checkout", "-q", "8.1")
        e = commit({"poprawka.md": b"p"}, "8.1: poprawka bezpieczeństwa", "2026-01-04T00:00:00+00:00")
        git("checkout", "-q", "main")
        pliki: dict[str, bytes] = {}
        for p in sorted(repo.rglob("*")):
            if p.is_file():
                pliki["upstream/" + p.relative_to(repo).as_posix()] = p.read_bytes()
        _REPO_CACHE = (pliki, {"a": a, "b": b, "c": c, "e": e})
        return _REPO_CACHE


def _zip_bytes(pliki: dict[str, bytes], dowiazanie: bool = False) -> bytes:
    bufor = io.BytesIO()
    with zipfile.ZipFile(bufor, "w") as zf:
        zf.writestr("platform-tools/", "")
        for rel, dane in pliki.items():
            zf.writestr(f"platform-tools/{rel}", dane)
        if dowiazanie:
            info = zipfile.ZipInfo("platform-tools/lib64/libc++.so.1")
            info.external_attr = (stat.S_IFLNK | 0o777) << 16
            zf.writestr(info, "libc++.so")
    return bufor.getvalue()


def _tar_bytes(pliki: dict[str, bytes]) -> bytes:
    bufor = io.BytesIO()
    with tarfile.open(fileobj=bufor, mode="w:gz") as tar:
        for rel, dane in pliki.items():
            info = tarfile.TarInfo(f"iso-glow/{rel}")
            info.size = len(dane)
            tar.addfile(info, io.BytesIO(dane))
    return bufor.getvalue()


def przypadki(kat: Path):
    # ---------------------------------------------------------------- natywne.py
    yield ("natywne: pomoc", ["--help"], {}, b"")
    yield ("natywne: sprawdz", [], {}, b"")
    yield ("natywne: sprawdz_polecenie", ["sprawdz"], {}, b"")
    yield ("natywne: sprawdz_dodatkowy_argument", ["sprawdz", "dodatkowy"], {}, b"")
    yield ("natywne: nieznane_polecenie", ["nieznane"], {}, b"")
    yield ("natywne: pusty_argument", [""], {}, b"")

    # ---------------------------------------------------------------- zrodla.py: argparse/help/błędy
    yield ("zrodla: pomoc", ["--help"], {}, b"")
    yield ("zrodla: krotka_pomoc", ["-h"], {}, b"")
    yield ("zrodla: brak_polecenia", [], {}, b"")
    yield ("zrodla: nieznane_polecenie", ["nie-ma"], {}, b"")
    yield ("zrodla: lista_pomoc", ["lista", "--help"], {}, b"")
    yield ("zrodla: sprawdz_pomoc", ["sprawdz", "--help"], {}, b"")
    yield ("zrodla: przejrzane_pomoc", ["przejrzane", "--help"], {}, b"")
    yield ("zrodla: status_pomoc", ["status", "--help"], {}, b"")
    yield ("zrodla: sprawdz_zla_opcja", ["sprawdz", "--zly"], {}, b"")
    yield ("zrodla: status_zly_wybor", ["status", "lemo", "zly"], {}, b"")
    yield ("zrodla: przejrzane_brak_nazwy", ["przejrzane"], {}, b"")
    yield ("zrodla: status_brak_statusu", ["status", "lemo"], {}, b"")
    yield ("zrodla: spis_bez_wartosci", ["--spis"], {}, b"")
    yield ("zrodla: brak_spisu", ["--spis", "brak.yaml", "lista"], {}, b"")
    yield ("zrodla: pusty_spis", ["--spis", "pusty.yaml", "lista"], {"pusty.yaml": b""}, b"")
    yield (
        "zrodla: zrodla_nie_mapa",
        ["--spis", "zly.yaml", "lista"],
        {"zly.yaml": b"version: 1\nzrodla: []\n"},
        b"",
    )
    yield (
        "zrodla: zrodla_puste",
        ["--spis", "zly.yaml", "lista"],
        {"zly.yaml": b"version: 1\nzrodla: {}\n"},
        b"",
    )

    # ---------------------------------------------------------------- zrodla.py: syntetyczny rejestr
    spis_baza = (
        "# komentarz zostaje\n"
        "version: 1\n\n"
        "zrodla:\n"
        "  lemo:\n"
        "    repo: https://github.com/lemomo-ai/lemo-wake\n"
        "    status: uzywane   # notatka po wartości\n"
        f"    przejrzane: {'a' * 40}\n"
        "  inne:\n"
        "    repo: https://github.com/example/inne\n"
        "    status: czeka\n"
        f"    przejrzane: {'b' * 40}\n"
        "  pt:\n"
        "    paczka: https://example.com/platform-tools.zip\n"
        "    status: do-wdrozenia\n"
        f"    przejrzane: {'c' * 64}\n"
    ).encode("utf-8")
    yield ("zrodla: lista", ["--spis", "spis.yaml", "lista"], {"spis.yaml": spis_baza}, b"")
    yield (
        "zrodla: lista_paczka",
        ["--spis", "spis.yaml", "lista"],
        {
            "spis.yaml": _spis(
                {
                    "pt": {
                        "paczka": "https://example.com/pt.zip",
                        "status": "uzywane",
                        "przejrzane": "1" * 64,
                    },
                    "bez_statusu": {"repo": "https://github.com/a/b", "przejrzane": "2" * 40},
                }
            )
        },
        b"",
    )
    yield (
        "zrodla: status_zmienia_pole",
        ["--spis", "spis.yaml", "status", "lemo", "do-wdrozenia"],
        {"spis.yaml": spis_baza},
        b"",
    )
    yield (
        "zrodla: status_nie_ma_zrodla",
        ["--spis", "spis.yaml", "status", "brak", "czeka"],
        {"spis.yaml": spis_baza},
        b"",
    )
    yield (
        "zrodla: status_brak_pola",
        ["--spis", "spis.yaml", "status", "lemo", "czeka"],
        {
            "spis.yaml": (
                "version: 1\nzrodla:\n  lemo:\n    repo: https://github.com/a/b\n"
                f"    przejrzane: {'a' * 40}\n"
            ).encode("utf-8")
        },
        b"",
    )
    yield (
        "zrodla: przejrzane_git",
        ["--spis", "spis.yaml", "przejrzane", "lemo", "d" * 40],
        {"spis.yaml": spis_baza},
        b"",
    )
    yield (
        "zrodla: przejrzane_zly_sha",
        ["--spis", "spis.yaml", "przejrzane", "lemo", "abc1234"],
        {"spis.yaml": spis_baza},
        b"",
    )
    yield (
        "zrodla: przejrzane_nie_ma_zrodla",
        ["--spis", "spis.yaml", "przejrzane", "brak"],
        {"spis.yaml": spis_baza},
        b"",
    )
    yield (
        "zrodla: przejrzane_paczka_sha",
        ["--spis", "spis.yaml", "przejrzane", "pt", "e" * 64],
        {"spis.yaml": spis_baza},
        b"",
    )
    yield (
        "zrodla: przejrzane_paczka_zly_sha",
        ["--spis", "spis.yaml", "przejrzane", "pt", "e" * 40],
        {"spis.yaml": spis_baza},
        b"",
    )
    paczka_zip = _zip_bytes({"adb": b"adb", "NOTICE.txt": b"n"})
    yield (
        "zrodla: przejrzane_paczka_z_pliku",
        ["--spis", "spis.yaml", "przejrzane", "pt"],
        {
            "spis.yaml": _spis(
                {
                    "pt": {
                        "paczka": f"file://{kat}/paczka.zip",
                        "status": "uzywane",
                        "przejrzane": "0" * 64,
                    }
                }
            ),
            "paczka.zip": paczka_zip,
        },
        b"",
    )
    # ---------------------------------------------------------------- zrodla.py: syntetyczne repo git
    repo_pliki, sha = _repo()
    git_pliki = {**repo_pliki, **_bin_git()}
    url = f"file://{kat}/upstream"
    spis_zmiany = _spis(
        {
            "lemo": {
                "repo": url,
                "status": "uzywane",
                "przejrzane": sha["a"],
            }
        }
    )
    yield (
        "zrodla: sprawdz_repo_zmiany",
        ["--spis", "spis.yaml", "sprawdz", "lemo"],
        {**git_pliki, "spis.yaml": spis_zmiany},
        b"",
    )
    yield (
        "zrodla: sprawdz_repo_zmiany_json",
        ["--spis", "spis.yaml", "sprawdz", "lemo", "--json"],
        {**git_pliki, "spis.yaml": spis_zmiany},
        b"",
    )
    yield (
        "zrodla: sprawdz_repo_bez_zmian",
        ["--spis", "spis.yaml", "sprawdz", "lemo"],
        {
            **git_pliki,
            "spis.yaml": _spis(
                {"lemo": {"repo": url, "status": "uzywane", "przejrzane": sha["c"]}}
            ),
        },
        b"",
    )
    yield (
        "zrodla: sprawdz_repo_bez_zmian_json",
        ["--spis", "spis.yaml", "sprawdz", "lemo", "--json"],
        {
            **git_pliki,
            "spis.yaml": _spis(
                {"lemo": {"repo": url, "status": "uzywane", "przejrzane": sha["c"]}}
            ),
        },
        b"",
    )
    yield (
        "zrodla: sprawdz_repo_przepisana",
        ["--spis", "spis.yaml", "sprawdz", "lemo", "--json"],
        {
            **git_pliki,
            "spis.yaml": _spis(
                {"lemo": {"repo": url, "status": "uzywane", "przejrzane": "f" * 40}}
            ),
        },
        b"",
    )
    yield (
        "zrodla: sprawdz_repo_galaz",
        ["--spis", "spis.yaml", "sprawdz", "lemo", "--json"],
        {
            **git_pliki,
            "spis.yaml": _spis(
                {
                    "lemo": {
                        "repo": url,
                        "galaz": "8.1",
                        "status": "uzywane",
                        "przejrzane": sha["a"],
                    }
                }
            ),
        },
        b"",
    )
    yield (
        "zrodla: sprawdz_repo_odlozone",
        ["--spis", "spis.yaml", "sprawdz"],
        {
            **git_pliki,
            "spis.yaml": _spis(
                {
                    "lemo": {
                        "repo": url,
                        "status": "odlozone",
                        "przejrzane": sha["a"],
                    },
                    "inne": {
                        "repo": url,
                        "status": "czeka",
                        "przejrzane": sha["c"],
                    },
                }
            ),
        },
        b"",
    )
    yield (
        "zrodla: sprawdz_repo_niedostepne",
        ["--spis", "spis.yaml", "sprawdz", "lemo"],
        {
            **git_pliki,
            "spis.yaml": _spis(
                {
                    "lemo": {
                        "repo": f"file://{kat}/nie-ma",
                        "status": "uzywane",
                        "przejrzane": sha["a"],
                    }
                }
            ),
        },
        b"",
    )
    yield (
        "zrodla: sprawdz_nieznane",
        ["--spis", "spis.yaml", "sprawdz", "brak"],
        {"spis.yaml": spis_zmiany},
        b"",
    )
    yield (
        "zrodla: przejrzane_repo_bez_commita",
        ["--spis", "spis.yaml", "przejrzane", "lemo"],
        {**git_pliki, "spis.yaml": spis_zmiany},
        b"",
    )
    yield (
        "zrodla: przejrzane_repo_bez_commita_blad_galaz",
        ["--spis", "spis.yaml", "przejrzane", "lemo"],
        {
            **git_pliki,
            "spis.yaml": _spis(
                {
                    "lemo": {
                        "repo": url,
                        "galaz": "9.9",
                        "status": "uzywane",
                        "przejrzane": sha["a"],
                    }
                }
            ),
        },
        b"",
    )

    # ---------------------------------------------------------------- zrodla.py: syntetyczne paczki offline
    stare_zip = _zip_bytes(
        {"adb": b"adb", "NOTICE.txt": b"n", "skills/x/SKILL.md": b"x"},
        dowiazanie=True,
    )
    nowe_zip = _zip_bytes(
        {"adb": b"adb 2", "NOTICE.txt": b"n 2", "fastboot": b"f", "skills/x/SKILL.md": b"x2"},
        dowiazanie=True,
    )
    spis_zip = _spis(
        {
            "pt": {
                "paczka": f"file://{kat}/paczka.zip",
                "kopia": f"{kat}/kopia",
                "status": "uzywane",
                "przejrzane": _sha(stare_zip),
            }
        }
    )
    kopia_pliki = {
        "kopia/adb": b"adb",
        "kopia/NOTICE.txt": b"n",
        "kopia/skills/x/SKILL.md": b"x",
    }
    yield (
        "zrodla: sprawdz_paczka_zmiany",
        ["--spis", "spis.yaml", "sprawdz", "pt"],
        {**kopia_pliki, "spis.yaml": spis_zip, "paczka.zip": nowe_zip},
        b"",
    )
    yield (
        "zrodla: sprawdz_paczka_zmiany_json",
        ["--spis", "spis.yaml", "sprawdz", "pt", "--json"],
        {**kopia_pliki, "spis.yaml": spis_zip, "paczka.zip": nowe_zip},
        b"",
    )
    yield (
        "zrodla: sprawdz_paczka_bez_zmian",
        ["--spis", "spis.yaml", "sprawdz", "pt", "--json"],
        {
            **kopia_pliki,
            "spis.yaml": _spis(
                {
                    "pt": {
                        "paczka": f"file://{kat}/paczka.zip",
                        "kopia": f"{kat}/kopia",
                        "status": "uzywane",
                        "przejrzane": _sha(nowe_zip),
                    }
                }
            ),
            "paczka.zip": nowe_zip,
        },
        b"",
    )
    yield (
        "zrodla: sprawdz_paczka_brak_pliku",
        ["--spis", "spis.yaml", "sprawdz", "pt", "--json"],
        {
            "spis.yaml": _spis(
                {
                    "pt": {
                        "paczka": f"file://{kat}/nie-ma.zip",
                        "status": "uzywane",
                        "przejrzane": "0" * 64,
                    }
                }
            )
        },
        b"",
    )
    yield (
        "zrodla: sprawdz_paczka_brak_pliku_raport",
        ["--spis", "spis.yaml", "sprawdz", "pt"],
        {
            "spis.yaml": _spis(
                {
                    "pt": {
                        "paczka": f"file://{kat}/nie-ma.zip",
                        "status": "uzywane",
                        "przejrzane": "0" * 64,
                    }
                }
            )
        },
        b"",
    )
    stary_tar = _tar_bytes(
        {"SKILL.md": b"skill", "LICENSE": b"MIT", "assets/gallery.html": b"<html>"}
    )
    nowy_tar = _tar_bytes(
        {
            "SKILL.md": b"skill v2",
            "LICENSE": b"MIT",
            "assets/gallery.html": b"<html>",
            "assets/examples/lamp.js": b"FIGS.push()",
        }
    )
    spis_tar = _spis(
        {
            "iso-glow": {
                "paczka": f"file://{kat}/iso-glow.tar.gz",
                "kopia": f"{kat}/kopia",
                "nazwy": {"SKILL.md": "ISO-GLOW.md"},
                "status": "uzywane",
                "przejrzane": _sha(stary_tar),
            }
        }
    )
    kopia_tar = {
        "kopia/ISO-GLOW.md": b"skill",
        "kopia/LICENSE": b"MIT",
        "kopia/assets/gallery.html": b"<html>",
    }
    yield (
        "zrodla: sprawdz_paczka_tar",
        ["--spis", "spis.yaml", "sprawdz", "iso-glow"],
        {**kopia_tar, "spis.yaml": spis_tar, "iso-glow.tar.gz": nowy_tar},
        b"",
    )
    yield (
        "zrodla: sprawdz_paczka_tar_json",
        ["--spis", "spis.yaml", "sprawdz", "iso-glow", "--json"],
        {**kopia_tar, "spis.yaml": spis_tar, "iso-glow.tar.gz": nowy_tar},
        b"",
    )
