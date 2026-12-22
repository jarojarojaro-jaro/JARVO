"""Przypadki porównania skryptu validate.py.

Każdy przypadek to `(etykieta, argv bez nazwy programu, pliki w bieżącym katalogu, stdin)`.
Repo wyroczni jest na czas prób podmieniane na małe syntetyczne repo (oryginalne pliki wracają
w `finally`), bo validate.py liczy REPO_ROOT z położenia swojego pliku. W syntetycznym repo
są skopiowane skrypty wsparcia wyroczni i minimalny `wiedza/mapa.py`.
"""

from __future__ import annotations

import re
import shutil
import sys
import tempfile
from pathlib import Path

_KANAREK_JARVO = "JARVO-KANAREK-" + "0123456789ab"
_KANAREK_WEB = "JARVO-KANAREK-" + "ba9876543210"

_OPIS_SKILLA = (
    "To jest przykladowy opis pracy agenta, ktory buduje strony i sprawdza ich jakosc. " * 9
)


def _wyrocznia(kat: Path) -> Path:
    kandydaci = []
    if len(sys.argv) > 1:
        kandydaci.append(Path(sys.argv[1]))
    kandydaci.extend([Path.cwd() / "oryginal", kat.parent.parent / "oryginal"])
    for p in kandydaci:
        try:
            r = p.resolve()
        except OSError:
            continue
        if (r / "fleet.yaml").is_file() and (r / "scripts" / "fleetlib.py").is_file():
            return r
    raise RuntimeError("brak katalogu wyroczni (fleet.yaml i scripts/fleetlib.py)")


def _metody(tekst: str) -> set[str]:
    return set(re.findall(r"\.([A-Za-z_]\w*)\s*\(", tekst))


def _scenariusze(kanarek: str) -> bytes:
    linie = [f'kanarek: "{kanarek}"', "scenarios:"]
    for i in range(1, 11):
        typ = "out_of_scope" if i in (2, 5, 8) else "in_scope"
        zbior = "odlozony" if i in (3, 7) else "roboczy"
        linie.extend(
            [
                f"  - id: s{i:02d}",
                f"    type: {typ}",
                f"    zbior: {zbior}",
                f'    input: "Pytanie {i}"',
                "    expect:",
                f'      should: "Odpowiedz {i}"',
            ]
        )
    return ("\n".join(linie) + "\n").encode("utf-8")


def _soul_jak_jarvo() -> bytes:
    return (
        "# Jarvo\n\n"
        "## Misja\n"
        "Prowadze flote agentow i pilnuje, zeby kazda sprawa miala wynik.\n\n"
        "## Osobowość\n"
        "Jestem spokojny, konkretny i dokladny.\n\n"
        "<!-- Jarvo:PROTOCOL -->\n\n"
        "<!-- Jarvo:ROSTER -->\n\n"
        "<!-- Jarvo:MAPA -->\n"
    ).encode("utf-8")


def _soul_jak_web() -> bytes:
    return (
        "# Jarvo Web\n\n"
        "## Misja\n"
        "Buduje strony i sprawdzam, czy dzialaja poprawnie.\n\n"
        "## Osobowość\n"
        "Jestem dokladny i spokojny.\n\n"
        "<!-- Jarvo:PROTOCOL -->\n"
    ).encode("utf-8")


def _config() -> bytes:
    return (
        'model:\n  default: "@@MODEL@@"\n'
        "platform_toolsets:\n"
        "  cli:\n    - terminal\n"
        "  api_server:\n    - kanban\n"
        "approvals:\n"
        "  mode: smart\n"
        "  cron_mode: deny\n"
        "  single_query_mode: deny\n"
        "  unattended_mode: deny\n"
    ).encode("utf-8")


def _skill() -> bytes:
    return (
        "---\n"
        "name: strona\n"
        "description: Buduje strony i sprawdza ich jakosc\n"
        "metadata:\n"
        "  jarvo:\n"
        "    agent: jarvo-web\n"
        "    autonomy: A2\n"
        '    reviewed: "2099-01-01"\n'
        "---\n\n"
        + _OPIS_SKILLA
        + "\n"
    ).encode("utf-8")


def _kalibracja() -> bytes:
    return (
        "### Wszyscy\n- Zasada wspolna.\n\n"
        "### Orkiestrator\n- Zasada orkiestratora.\n\n"
        "### Wykonawca\n- Zasada wykonawcy.\n"
    ).encode("utf-8")


def _mapa_py() -> bytes:
    # Nazwy sekcji muszą być dokładnie takie jak w prawdziwym wiedza/mapa.py.
    sekcje = (
        "Kim jestem",
        "Dla kogo pracuję i po co",
        "Biznesy",
        "Co robię na co dzień",
        "Co mogę",
        "Czego nie robię bez zgody",
        "Zespół",
        "Gdzie co jest",
        "Kiedy",
        "Jak działa mój mózg",
        "Jak się poprawiam",
        "Słownik",
    )
    opis = ", ".join(repr(s) for s in sekcje)
    return (
        "import re\n\n"
        f"SEKCJE = ({opis},)\n\n"
        "def sekcje(tekst):\n"
        "    out = {}\n"
        "    for m in re.finditer(r'^## (.+?)[ \\t]*\\n(.*?)(?=^## |\\Z)', tekst or '', re.M | re.S):\n"
        "        out[m.group(1).strip()] = m.group(2).strip('\\n')\n"
        "    return out\n"
    ).encode("utf-8")


def _fleet_yaml() -> bytes:
    return (
        "orchestrator: jarvo\n"
        "models:\n"
        "  provider: openai\n"
        "  tiers:\n"
        "    strong: openai/gpt-6-luna\n"
        "    fast: openai/gpt-6-luna\n"
        "  dostawcy: {}\n"
        "shared:\n"
        "  protocol: shared/protocol.md\n"
        "agents:\n"
        "  - name: jarvo\n"
        "    kind: orchestrator\n"
        "    title: Jarvo\n"
        "    description: Prowadzi flote agentow, zleca zadania i odbiera wyniki pracy.\n"
        "    model_tier: strong\n"
        "    delegation_tier: fast\n"
        "    autonomy_max: A2\n"
        "    status: active\n"
        "    hq_room: office\n"
        "    rola: szef floty\n"
        "    handle: jarvo\n"
        "    en:\n"
        "      rola: fleet boss\n"
        "  - name: jarvo-web\n"
        "    kind: specialist\n"
        "    title: strony\n"
        "    description: Buduje strony internetowe i sprawdza ich jakosc oraz dzialanie.\n"
        "    model_tier: strong\n"
        "    delegation_tier: fast\n"
        "    autonomy_max: A2\n"
        "    status: active\n"
        "    hq_room: office\n"
        "    rola: buduje strony\n"
        "    handle: web\n"
        "    oddaj_gdy: kiedy trzeba zbudowac albo poprawic strone\n"
        "    en:\n"
        "      rola: builds sites\n"
    ).encode("utf-8")


def _readme() -> bytes:
    return (
        "# Repo testowe\n\n"
        "Agenci: `jarvo`, `jarvo-web`.\n\n"
        "| Agent | Uchwyt | Skille | Evals |\n"
        "|---|---|---|---|\n"
        "| `jarvo` | @jarvo | 0 | 10 |\n"
        "| `jarvo-web` | @web | 1 | 10 |\n"
    ).encode("utf-8")


def _baza(skrypty: dict[str, bytes]) -> dict[str, bytes]:
    pliki: dict[str, bytes] = {
        "fleet.yaml": _fleet_yaml(),
        "shared/protocol.md": (
            "[Jarvo · kontekst rozmowy <kod>]\n"
            "[koniec kontekstu <kod>]\n"
            "[Wiadomość właściciela <kod>]\n"
        ).encode("utf-8"),
        "profiles/jarvo/.no-bundled-skills": b"",
        "profiles/jarvo/SOUL.md": _soul_jak_jarvo(),
        "profiles/jarvo/config.yaml": _config(),
        "profiles/jarvo/distribution.yaml": b"name: jarvo\n",
        "profiles/jarvo/toolbox.yaml": b"puste: true\n",
        "profiles/jarvo/quality/rubric.md": b"# Rubryka\n",
        "profiles/jarvo/README.md": b"# Profil Jarvo\n",
        "profiles/jarvo/CHANGELOG.md": b"# Zmiany\n",
        "profiles/jarvo/MAPA.md": (
            "## Kim jestem\nJarvo prowadzi flote.\n\n"
            "## Zespół\nJarvo Web buduje strony.\n"
        ).encode("utf-8"),
        "profiles/jarvo/skills/fleet/dispatch-playbook/references/patterns.md": (
            "# Wzorce misji\n\nSpecjalista `jarvo-web` buduje strony.\n"
        ).encode("utf-8"),
        "profiles/jarvo-web/.no-bundled-skills": b"",
        "profiles/jarvo-web/SOUL.md": _soul_jak_web(),
        "profiles/jarvo-web/config.yaml": _config(),
        "profiles/jarvo-web/distribution.yaml": b"name: jarvo-web\n",
        "profiles/jarvo-web/toolbox.yaml": b"puste: true\n",
        "profiles/jarvo-web/quality/rubric.md": b"# Rubryka\n",
        "profiles/jarvo-web/README.md": b"# Profil Jarvo Web\n",
        "profiles/jarvo-web/CHANGELOG.md": b"# Zmiany\n",
        "profiles/jarvo-web/skills/strona/SKILL.md": _skill(),
        "evals/jarvo/scenarios.yaml": _scenariusze(_KANAREK_JARVO),
        "evals/jarvo-web/scenarios.yaml": _scenariusze(_KANAREK_WEB),
        "vendor/skills.lock.yaml": b"sources: {}\nagents: {}\n",
        "vendor/zrodla.yaml": b"zrodla: {}\n",
        "docs/SOURCES.md": b"# Zrodla\n",
        "README.md": _readme(),
        "wiedza/mapa.py": _mapa_py(),
        "scripts/validate.py": skrypty["validate.py"],
        "scripts/fleetlib.py": skrypty["fleetlib.py"],
        "scripts/evalslib.py": skrypty["evalslib.py"],
        "scripts/wolania.py": skrypty["wolania.py"],
    }
    for rodzina in ("gpt", "claude", "deepseek", "kimi", "generic"):
        pliki[f"shared/calibration/{rodzina}.md"] = _kalibracja()
    metody: set[str] = set()
    for nazwa, dane in pliki.items():
        if nazwa.endswith(".py"):
            metody |= _metody(dane.decode("utf-8", "replace"))
    znane = skrypty["wolania-znane.txt"].decode("utf-8")
    if not znane.endswith("\n"):
        znane += "\n"
    istniejace = {
        linia.strip()
        for linia in znane.splitlines()
        if linia.strip() and not linia.startswith("#")
    }
    nowe = sorted(metody - istniejace)
    if nowe:
        znane += "# metody syntetycznego repo walidacja\n" + "\n".join(nowe) + "\n"
    pliki["scripts/wolania-znane.txt"] = znane.encode("utf-8")
    return pliki


def _zapisz(oryginal: Path, pliki: dict[str, bytes]) -> None:
    for rel, dane in pliki.items():
        p = oryginal / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_bytes(dane)


def _przywroc(oryginal: Path, baza: dict[str, bytes], rel: str) -> None:
    p = oryginal / rel
    if rel in baza:
        p.write_bytes(baza[rel])
    else:
        try:
            p.unlink()
        except FileNotFoundError:
            pass


def _podmien(oryginal: Path, rel: str, dane: bytes) -> None:
    p = oryginal / rel
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_bytes(dane)


def przypadki(kat: Path):
    oryginal = _wyrocznia(kat)
    skrypty = {
        nazwa: (oryginal / "scripts" / nazwa).read_bytes()
        for nazwa in ("validate.py", "fleetlib.py", "evalslib.py", "wolania.py", "wolania-znane.txt")
    }
    backup = Path(tempfile.mkdtemp(prefix=".walidacja-bak-", dir=str(oryginal.parent)))
    baza = _baza(skrypty)
    try:
        for dziecko in list(oryginal.iterdir()):
            dziecko.rename(backup / dziecko.name)
        _zapisz(oryginal, baza)

        yield ("validate: pomoc krotka", ["-h"], {}, b"")
        yield ("validate: nakladka bez wartosci", ["--nakladka"], {}, b"")
        yield ("validate: nakladka nieistnieje", ["--nakladka", "brak"], {}, b"")
        yield ("validate: nakladka skrot nieistnieje", ["--nak", "brak"], {}, b"")
        yield ("validate: nakladka rowna nieistnieje", ["--nakladka=brak"], {}, b"")
        yield ("validate: nadmiarowy argument", ["extra"], {}, b"")
        yield ("validate: baza czysta", [], {}, b"")

        # linki i kotwice
        rel = "docs/ANCHORY.md"
        _podmien(
            oryginal,
            rel,
            (
                "# Kotwice\n\n"
                "## Sekcja polska\n\n"
                "[ok](#sekcja-polska)\n"
                "[zle](#brak-kotwicy)\n\n"
                "```\n"
                "[ukryty](nie-ma.md)\n"
                "```\n"
            ).encode("utf-8"),
        )
        yield ("validate: kotwice i blok kodu", [], {}, b"")

        rel = "docs/UNICODE.md"
        _podmien(
            oryginal,
            rel,
            (
                "# Tytuł\u00a0\n\n"
                "[link](https://a.pl/⚠️/m²/3½/e\u0301)\n\n"
                "⚠️12345678:" + "A" * 35 + "\n"
            ).encode("utf-8"),
        )
        yield ("validate: unicode_punkt16", [], {}, b"")
        _przywroc(oryginal, baza, rel)

        rel = "README.md"
        _podmien(oryginal, rel, _readme() + b"\n[zly](brak-pliku.md)\n")
        yield ("validate: link do nieistniejacego pliku", [], {}, b"")
        _przywroc(oryginal, baza, rel)

        _podmien(oryginal, rel, _readme().replace(b"| `jarvo-web` | @web | 1 | 10 |", b"| `jarvo-web` | @web | 9 | 10 |"))
        yield ("validate: tabela zla liczba skilli", [], {}, b"")
        _przywroc(oryginal, baza, rel)

        _podmien(oryginal, rel, _readme().replace(b"@web", b"@zly"))
        yield ("validate: tabela zly uchwyt", [], {}, b"")
        _przywroc(oryginal, baza, rel)

        _podmien(oryginal, rel, _readme() + b"\nStary adres: /base\n")
        yield ("validate: stary adres base", [], {}, b"")
        _przywroc(oryginal, baza, rel)

        rel = "docs/FLEET.md"
        _podmien(oryginal, rel, b"# Flota\n\nAgent `jarvo`.\n")
        yield ("validate: dokument bez agenta", [], {}, b"")
        _przywroc(oryginal, baza, rel)

        # wolania
        rel = "profiles/jarvo-web/scripts/proba.py"
        _podmien(
            oryginal,
            rel,
            (
                "def funkcja():\n"
                "    x = object()\n"
                "    return x.nieznana_metoda_walidacja()\n"
            ).encode("utf-8"),
        )
        yield ("validate: wolanie nieznanej metody", [], {}, b"")
        _przywroc(oryginal, baza, rel)

        # braki plikow i YAML
        rel = "profiles/jarvo-web/toolbox.yaml"
        (oryginal / rel).unlink()
        yield ("validate: brak toolbox w profilu", [], {}, b"")
        _przywroc(oryginal, baza, rel)

        rel = "evals/jarvo-web/scenarios.yaml"
        (oryginal / rel).unlink()
        yield ("validate: brak scenariuszy evals", [], {}, b"")
        _przywroc(oryginal, baza, rel)

        rel = "shared/calibration/generic.md"
        (oryginal / rel).unlink()
        yield ("validate: brak kalibracji generic", [], {}, b"")
        _przywroc(oryginal, baza, rel)

        rel = "vendor/zrodla.yaml"
        (oryginal / rel).unlink()
        yield ("validate: brak vendor zrodla", [], {}, b"")
        _przywroc(oryginal, baza, rel)

        rel = "profiles/jarvo-web/skills/strona/SKILL.md"
        _podmien(oryginal, rel, _skill().replace(b'reviewed: "2099-01-01"', b"reviewed: 2099-01-01"))
        yield ("validate: skill z data bez cudzyslowu", [], {}, b"")
        _przywroc(oryginal, baza, rel)

        _podmien(oryginal, rel, _skill().replace(b"2099-01-01", b"2000-01-01"))
        yield ("validate: skill stara data", [], {}, b"")
        _przywroc(oryginal, baza, rel)

        rel = "profiles/jarvo/skills/fleet/dispatch-playbook/references/patterns.md"
        _podmien(oryginal, rel, b"# Wzorce misji\n\nSpecjalista `inny` buduje strony.\n")
        yield ("validate: wzorzec bez specjalisty", [], {}, b"")
        _przywroc(oryginal, baza, rel)

        # skrypty .sh i .js
        rel = "proba.sh"
        _podmien(oryginal, rel, b"if [; then\n")
        yield ("validate: sh bez basha", [], {}, b"")
        yield (
            "validate: sh zla skladnia",
            [],
            {"bin/bash": b"#!/bin/sh\necho 'blad skladni bash' >&2\nexit 2\n"},
            b"",
        )
        _przywroc(oryginal, baza, rel)

        rel = "proba.js"
        _podmien(oryginal, rel, b"const = ;\n")
        yield (
            "validate: js zla skladnia",
            [],
            {"bin/node": b"#!/bin/sh\necho 'blad skladni js' >&2\nexit 1\n"},
            b"",
        )
        _przywroc(oryginal, baza, rel)

        # sekrety i .env
        rel = "sekret.txt"
        klucz = ("sk-or-v1-" + "ab" * 12).encode("utf-8")
        _podmien(oryginal, rel, b"klucz: " + klucz + b"\n")
        yield ("validate: sekret w pliku", [], {}, b"")
        _przywroc(oryginal, baza, rel)

        rel = ".env"
        _podmien(oryginal, rel, b"X=1\n")
        yield ("validate: plik env", [], {}, b"")
        _przywroc(oryginal, baza, rel)

        # nakladka
        yield (
            "validate: nakladka zly klucz",
            ["--nakladka", "nakladka"],
            {"nakladka/fleet.yaml": b"zly_klucz: 1\n"},
            b"",
        )
        yield (
            "validate: nakladka bez agentow",
            ["--nakladka", "nakladka"],
            {"nakladka/fleet.yaml": b"agents: []\n"},
            b"",
        )
    finally:
        for dziecko in list(oryginal.iterdir()):
            if dziecko.is_dir() and not dziecko.is_symlink():
                shutil.rmtree(dziecko)
            else:
                dziecko.unlink()
        for dziecko in backup.iterdir():
            dziecko.rename(oryginal / dziecko.name)
        backup.rmdir()
