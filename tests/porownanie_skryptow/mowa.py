"""Przypadki porównania mowy i narzędzi npm: node_floty.py oraz czyste funkcje lektora.

Każdy przypadek w `przypadki(kat)` to `(etykieta, argv bez nazwy programu, pliki w bieżącym katalogu, stdin)`.
Przypadki node_floty pochodzą z `tests/test_natywne_instalacja.py` i obsługi argparse; atrapa npm w `bin/`
działa bez sieci, a katalog `<program>` ma syntetyczny package.json/package-lock.json. Funkcje `test_*`
sprawdzają czyste funkcje `jarvo_tts_pl` i `jarvo_tts_matcha` bez espeak, gdy `infra/bin` jest dostępne.
"""

from __future__ import annotations

import hashlib
import os
import shlex
import sys
from pathlib import Path

_PAKIETY = ("hyperframes", "inspo-mcp", "lighthouse", "playwright-core", "sharp", "three")


def _program_pliki() -> dict[str, bytes]:
    return {
        "program/package.json": b'{"name":"syntetyczny-program"}\n',
        "program/package-lock.json": (
            b'{"name":"syntetyczny-program","lockfileVersion":3,"syntetyczny":true}\n'
        ),
    }


def _atrapa_npm(log: Path, tryb: str = "ok") -> bytes:
    log_s = shlex.quote(str(log))
    naglowek = (
        "#!/bin/sh\n"
        f"log={log_s}\n"
        """{
  printf 'argv:'
  for a in "$@"; do printf ' %s' "$a"; done
  printf '\\n'
  printf 'cwd:%s\\n' "$PWD"
  printf 'cache:%s\\n' "$npm_config_cache"
  printf 'userconfig:%s\\n' "$npm_config_userconfig"
  printf 'globalconfig:%s\\n' "$npm_config_globalconfig"
  printf 'update_notifier:%s\\n' "$npm_config_update_notifier"
  printf 'fund:%s\\n' "$npm_config_fund"
  printf 'audit:%s\\n' "$npm_config_audit"
  printf 'puppeteer:%s\\n' "$PUPPETEER_SKIP_DOWNLOAD"
  printf 'playwright:%s\\n' "$PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD"
  printf 'path:%s\\n' "$PATH"
  if [ -f package.json ] && [ -f package-lock.json ]; then printf 'cwd_pliki:ok\\n'; else printf 'cwd_pliki:brak\\n'; fi
  if [ -f ../../package.json ] && [ -f ../../package-lock.json ]; then printf 'program_pliki:ok\\n'; else printf 'program_pliki:brak\\n'; fi
} >> "$log"
if [ -f ../../package-lock.json ]; then
  while IFS= read -r linia; do
    case "$linia" in
      *syntetyczny*)
        printf 'program_lock:syntetyczny\\n' >> "$log"
        /bin/mkdir -p node_modules/syntetyczny
        printf '{}' > node_modules/syntetyczny/package.json
        break
        ;;
    esac
  done < ../../package-lock.json
fi
"""
    )
    if tryb == "ok":
        akcja = """/bin/mkdir -p node_modules/hyperframes node_modules/inspo-mcp node_modules/lighthouse node_modules/playwright-core node_modules/sharp node_modules/three node_modules/.bin
for p in hyperframes inspo-mcp lighthouse playwright-core sharp three; do printf '{}' > "node_modules/$p/package.json"; done
printf '#!/bin/sh\\n' > node_modules/.bin/hyperframes
printf '#!/bin/sh\\n' > node_modules/.bin/hyperframes-localize-fonts
exit 0
"""
    elif tryb == "brak_paczek":
        akcja = """/bin/mkdir -p node_modules/hyperframes node_modules/inspo-mcp node_modules/lighthouse node_modules/playwright-core node_modules/sharp node_modules/.bin
for p in hyperframes inspo-mcp lighthouse playwright-core sharp; do printf '{}' > "node_modules/$p/package.json"; done
printf '#!/bin/sh\\n' > node_modules/.bin/hyperframes
exit 0
"""
    elif tryb == "blad":
        akcja = """printf 'npm error code E404\\n' >&2
i=1
while [ "$i" -le 10 ]; do printf 'linia bledu %s\\n' "$i" >&2; i=$((i + 1)); done
exit 1
"""
    elif tryb == "blad_stdout":
        akcja = """printf 'npm error code E404\\n'
i=1
while [ "$i" -le 10 ]; do printf 'linia bledu %s\\n' "$i"; i=$((i + 1)); done
exit 1
"""
    else:
        akcja = "exit 3\n"
    return (naglowek + akcja).encode("utf-8")


def _katalog_oracle_node() -> Path | None:
    f = sys._getframe()
    while f is not None:
        skrypty = f.f_locals.get("skrypty")
        if isinstance(skrypty, dict) and "node_floty" in skrypty:
            p = Path(skrypty["node_floty"]).resolve().parent
            if (p / "package-lock.json").is_file():
                return p
        f = f.f_back
    p = Path(__file__).resolve().parents[2] / "infra" / "node"
    if (p / "package-lock.json").is_file():
        return p
    env = os.environ.get("JARVO_REPO")
    if env:
        p = Path(env) / "infra" / "node"
        if (p / "package-lock.json").is_file():
            return p
    return None


def _gotowy_katalog() -> tuple[str, dict[str, bytes]] | None:
    node = _katalog_oracle_node()
    if node is None:
        return None
    suma = hashlib.sha256(
        (node / "package-lock.json").read_bytes().replace(b"\r\n", b"\n")
    ).hexdigest()
    wersja = suma[:12]
    pliki: dict[str, bytes] = {
        f"program/node-floty/{wersja}/.jarvo-lock": (suma + "\n").encode("utf-8"),
    }
    for p in _PAKIETY:
        pliki[f"program/node-floty/{wersja}/node_modules/{p}/package.json"] = b"{}"
    for n in ("hyperframes", "hyperframes-localize-fonts"):
        pliki[f"program/node-floty/{wersja}/node_modules/.bin/{n}"] = b"#!/bin/sh\n"
    return suma, pliki


def przypadki(kat: Path):
    kat = Path(kat)
    program = kat / "program"
    cache = kat / "cache"
    stan = kat / "stan"
    ffmpeg = kat / "ffmpeg-bin"
    npm = kat / "bin" / "npm"
    log = kat / "npm.jsonl"
    baza = _program_pliki()

    def pliki_npm(tryb: str = "ok") -> dict[str, bytes]:
        return {"bin/npm": _atrapa_npm(log, tryb), **baza}

    yield ("node_floty: help", ["--help"], {}, b"")
    yield ("node_floty: krotka_pomoc", ["-h"], {}, b"")
    yield ("node_floty: brak_argumentow", [], {}, b"")
    yield ("node_floty: brak_wymaganych", ["program"], {}, b"")
    yield ("node_floty: zla_opcja", ["program", "--zly"], {}, b"")
    yield (
        "node_floty: zla_opcja_z_wartosciami",
        ["program", "--npm", "n", "--cache", "c", "--zly"],
        {},
        b"",
    )
    yield ("node_floty: niejednoznaczna_opcja", ["program", "--=x"], {}, b"")
    yield ("node_floty: help_z_wartoscia", ["--help=x"], {}, b"")
    yield ("node_floty: podwojny_myslnik", ["--", "program"], {}, b"")
    yield ("node_floty: help_po_programie", ["program", "--help"], {}, b"")
    yield ("node_floty: brak_wartosci_npm", ["program", "--npm"], {}, b"")
    yield (
        "node_floty: brak_wartosci_cache",
        ["program", "--npm", "n", "--cache"],
        {},
        b"",
    )
    yield ("node_floty: nadmiarowy_argument", ["a", "b"], {}, b"")

    yield (
        "node_floty: brak_npm",
        [str(program), "--npm", str(kat / "bin" / "brak-npm"), "--cache", str(cache)],
        baza,
        b"",
    )
    yield (
        "node_floty: npm_niewykonywalny",
        [str(program), "--npm", str(npm), "--cache", str(cache)],
        {"bin/npm": b"x", **baza},
        b"",
    )
    yield (
        "node_floty: instaluje",
        [
            str(program),
            "--npm",
            str(npm),
            "--cache",
            str(cache),
            "--stan",
            str(stan),
            "--ffmpeg",
            str(ffmpeg),
        ],
        {
            **pliki_npm("ok"),
            "ffmpeg-bin/ffmpeg": b"x",
            "ffmpeg-bin/ffprobe": b"x",
        },
        b"",
    )
    yield (
        "node_floty: instaluje_rowne_i_skrot",
        [str(program), "--n", str(npm), "--c=" + str(cache)],
        pliki_npm("ok"),
        b"",
    )
    yield (
        "node_floty: npm_z_path",
        [str(program), "--npm", "npm", "--cache", str(cache)],
        pliki_npm("ok"),
        b"",
    )
    yield (
        "node_floty: pusty_stan",
        [str(program), "--npm", str(npm), "--cache", str(cache), "--stan", ""],
        pliki_npm("ok"),
        b"",
    )
    yield (
        "node_floty: ffmpeg_wiele",
        [
            str(program),
            "--npm",
            str(npm),
            "--cache",
            str(cache),
            "--ffmpeg",
            str(kat / "brak-ffmpeg"),
            "--ffmpeg",
            str(ffmpeg),
        ],
        {
            **pliki_npm("ok"),
            "ffmpeg-bin/ffmpeg": b"x",
            "ffmpeg-bin/ffprobe": b"x",
        },
        b"",
    )
    yield (
        "node_floty: npm_blad",
        [str(program), "--npm", str(npm), "--cache", str(cache)],
        pliki_npm("blad"),
        b"",
    )
    yield (
        "node_floty: npm_blad_stdout",
        [str(program), "--npm", str(npm), "--cache", str(cache)],
        pliki_npm("blad_stdout"),
        b"",
    )
    yield (
        "node_floty: npm_brak_paczek",
        [str(program), "--npm", str(npm), "--cache", str(cache)],
        pliki_npm("brak_paczek"),
        b"",
    )
    gotowe = _gotowy_katalog()
    if gotowe is not None:
        _suma, pliki_gotowe = gotowe
        yield (
            "node_floty: gotowy_katalog",
            [str(program), "--npm", str(npm), "--cache", str(cache), "--stan", str(stan)],
            {
                **pliki_gotowe,
                "bin/npm": _atrapa_npm(log, "log_only"),
                **baza,
            },
            b"",
        )
        yield (
            "node_floty: alias_zwykly_katalog",
            [str(program), "--npm", str(npm), "--cache", str(cache)],
            {
                **pliki_gotowe,
                "program/node-floty/node_modules/plik": b"x",
                "bin/npm": _atrapa_npm(log, "log_only"),
                **baza,
            },
            b"",
        )


def _bin_infra() -> Path | None:
    p = Path(__file__).resolve().parents[2] / "infra" / "bin"
    if p.is_dir():
        return p
    env = os.environ.get("JARVO_REPO")
    if env:
        p = Path(env) / "infra" / "bin"
        if p.is_dir():
            return p
    node = _katalog_oracle_node()
    if node is not None:
        p = node.parent / "bin"
        if p.is_dir():
            return p
    return None


def _zaladuj(nazwa: str):
    import importlib.util

    katalog = _bin_infra()
    if katalog is None:
        return None
    plik = katalog / f"{nazwa}.py"
    if not plik.is_file():
        return None
    spec = importlib.util.spec_from_file_location(nazwa, plik)
    if spec is None or spec.loader is None:
        return None
    modul = importlib.util.module_from_spec(spec)
    sys.modules[nazwa] = modul
    try:
        spec.loader.exec_module(modul)
    except Exception:  # noqa: BLE001
        sys.modules.pop(nazwa, None)
        raise
    return modul


def test_tts_pl_czyste_bez_espeak():
    import pytest

    try:
        pl = _zaladuj("jarvo_tts_pl")
    except Exception as e:  # noqa: BLE001
        pytest.skip(f"brak jarvo_tts_pl: {e}")
    if pl is None:
        pytest.skip("brak infra/bin/jarvo_tts_pl.py")
    assert pl.liczebnik(0) == "zero"
    assert pl.liczebnik(2026) == "dwa tysiące dwadzieścia sześć"
    assert pl.liczebnik(5, dop=True) == "pięciu"
    assert pl.liczebnik(2, rodzaj="z") == "dwie"
    assert pl.porzadkowy(3, "zm") == "trzecia"
    formy = ("złoty", "złote", "złotych")
    assert [pl.odmiana(k, formy) for k in (1, 2, 5, 12, 22)] == [
        "złoty",
        "złote",
        "złotych",
        "złotych",
        "złote",
    ]
    assert (
        pl.normalizuj("Dziś jest 11.10.2026.")
        == "Dziś jest jedenastego października dwa tysiące dwudziestego szóstego roku."
    )
    assert pl.normalizuj("Raport w PDF wyślemy do HQ.") == "Raport w pe de ef wyślemy do ha ku."
    assert (
        pl.normalizuj("Dzięki za {feedback}, wrzucę to na {Slack}a.")
        == "Dzięki za {feedback}, wrzucę to na {Slack}a."
    )


def test_tts_matcha_czyste_bez_espeak():
    import pytest

    try:
        fon = _zaladuj("jarvo_tts_matcha")
    except Exception as e:  # noqa: BLE001
        pytest.skip(f"brak jarvo_tts_matcha: {e}")
    if fon is None:
        pytest.skip("brak infra/bin/jarvo_tts_matcha.py")
    assert len(fon.SYMBOLE) == 179
    assert fon.SYMBOLE[0] == "_" and fon.SYMBOLE[-1] == "̃"
    assert fon.SYMBOL_ID[" "] == 16 and fon.SYMBOL_ID["'"] == 176
    assert fon.na_id("ab") == [0, fon.SYMBOL_ID["a"], 0, fon.SYMBOL_ID["b"], 0]
    assert fon.na_id("a☃b") == fon.na_id("ab")
    if hasattr(fon, "_expand_pl_abbreviations"):
        assert (
            fon._expand_pl_abbreviations("np. w poniedziałek, itd.")
            == "na przykład w poniedziałek, i tak dalej"
        )
        assert fon._expand_pl_abbreviations("2026 r. Piotr.") == "2026 roku Piotr."
        assert fon._normalize_punct("a — b") == "a, b"
        assert fon._collapse_whitespace("  a \t b  ") == "a b"
    elif hasattr(fon, "expand_pl_abbreviations"):
        assert (
            fon.expand_pl_abbreviations("np. w poniedziałek, itd.")
            == "na przykład w poniedziałek, i tak dalej"
        )
        assert fon.normalize_punct("a — b") == "a, b"
        assert fon.collapse_whitespace("  a \t b  ") == "a b"
