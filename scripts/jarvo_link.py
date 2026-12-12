#!/usr/bin/env python3
"""Link do obejrzenia wyniku w przeglądarce użytkownika (serwer podglądu Jarvo HQ, port 9120).

    python3 /opt/jarvo/repo/scripts/jarvo_link.py <plik albo katalog> [...]

Dla agentów: flota działa w kontenerze, więc serwer uruchomiony w terminalu (python -m http.server,
npm run dev, localhost:8000…) jest dla użytkownika NIEOSIĄGALNY. Zamiast tego ten skrypt wypisuje adres,
który działa w przeglądarce użytkownika: strona HTML z CSS/JS/obrazkami obok, obraz, PDF, wideo, tekst.
Katalog = jego index.html. Tylko pliki z /opt/data/jarvo/{workspaces,missions,knowledge,inbox}.
Link jest ważny 7 dni; ten sam katalog dostaje ten sam link.

    python3 /opt/jarvo/repo/scripts/jarvo_link.py --android

Link do ekranu telefonu testowego z Androidem (proxy Jarvo HQ, port 9122; profil compose „android”), ważny 12 godzin.
W instalacji natywnej (JARVO_ROOT z program/current.json) podgląd stron słucha na 127.0.0.1 i, gdy panel jest
w sieci Tailscale, także na jego adresie w sieci (wtedy link jest z tego adresu). Ekranu telefonu w HQ natywnie nie
ma (decyzja I24, docs/NATYWNIE.md U05): zamiast linku, który by nie działał, kod 3 i komunikat; ekran telefonu
pokazuje okno scrcpy na komputerze właściciela (`jarvo android ekran`, otwiera je właściciel).
"""

from __future__ import annotations

import importlib.util
import json
import os
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
_spec = importlib.util.spec_from_file_location("jarvo_hq_core_link", HERE.parent / "hq" / "plugin" / "hq_core.py")
core = importlib.util.module_from_spec(_spec)
sys.modules[_spec.name] = core   # dataclass w hq_core potrzebuje modułu w sys.modules
_spec.loader.exec_module(core)


def base_url(env: str = "JARVO_PREVIEW_URL", klucz: str = "url", domyslny: str = "http://localhost:9120") -> str:
    """Adres serwera podglądu, jak widzi go przeglądarka (compose: JARVO_PREVIEW_URL); w instalacji natywnej z panelem
    w sieci Tailscale adres w sieci (`url_siec`), bo 127.0.0.1 nie otworzy się na telefonie właściciela."""
    url = os.environ.get(env)
    if not url:
        try:
            info = json.loads((core.JARVO_DIR / "state" / "preview.json").read_text(encoding="utf-8"))
            url = (klucz == "url" and info.get("url_siec")) or info.get(klucz)
        except (OSError, ValueError, AttributeError):
            url = None
    return (url or domyslny).rstrip("/")


ANDROID_NATYWNIE = ("✗ podgląd ekranu telefonu w HQ (port 9122) jest w instalacji natywnej wyłączony (decyzja I24), "
                    "więc link by nie działał. Ekran telefonu pokazuje okno scrcpy na komputerze właściciela: poproś "
                    "go o `jarvo android ekran` (otwiera je w swoim terminalu).")


def natywnie() -> bool:
    """Instalacja natywna Jarva: JARVO_ROOT procesów floty z `program/current.json` (w kontenerze go nie ma)."""
    k = os.environ.get("JARVO_ROOT")
    return bool(k) and (Path(k) / "program" / "current.json").is_file()


def link_android(now: float) -> str:
    token = core.link_for(core.LINKS_FILE, core.SCREEN_ROOT, now, core.SCREEN_TTL)
    return f"{base_url('JARVO_ANDROID_SCREEN_URL', 'android_url', 'http://localhost:9122')}/{token}/"


def link(raw: str, roots: "core.Roots", now: float) -> str:
    p = Path(raw).expanduser()
    if p.is_dir():
        p = p / "index.html"
    f = core.safe_path(str(p), roots)
    if f is None:
        raise ValueError(f"{raw}: nie istnieje albo leży poza {core.JARVO_DIR}/{{workspaces,missions,knowledge,inbox}}")
    root = core.site_root(f, roots)
    token = core.link_for(core.LINKS_FILE, root, now)
    return f"{base_url()}/{token}/{f.relative_to(root).as_posix()}"


def main(argv: list[str]) -> int:
    if not argv or argv[0] in ("-h", "--help"):
        print(__doc__.strip())
        return 0 if argv else 2
    roots, now, bad = core.Roots(), time.time(), 0
    if argv == ["--android"]:
        if natywnie():
            print(ANDROID_NATYWNIE, file=sys.stderr)
            return 3
        print(link_android(now))
        return 0
    for raw in argv:
        try:
            print(link(raw, roots, now))
        except ValueError as exc:
            print(f"✗ {exc}", file=sys.stderr)
            bad += 1
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
