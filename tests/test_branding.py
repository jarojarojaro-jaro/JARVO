"""Branding dashboardu: nowe nazwy zmienionych plików (cache przeglądarki) i skórka terminala; w instalacji natywnej
łatka kopii dista (--web --natywnie: bez „Update Hermes”, checkout Hermesa czysty) i jej katalog w <program>/web-dist
(jarvo/hermes.py, dist_jarva)."""

from __future__ import annotations

import json
import sys

import yaml

from conftest import REPO

sys.path.insert(0, str(REPO))


# fragmenty dista Hermesa 0.21.5 (index-*.js i SystemPage-*.js) z innymi nazwami zmiennych niż w oryginale: powłoka
# (jak w tests/test_powloka.py) i miejsca aktualizacji Hermesa (H16): 5 × can_update_hermes, 2 × checkHermesUpdate(!1)


def test_skin_and_profiles_use_jarvo_branding():
    skin = yaml.safe_load((REPO / "branding" / "skin-jarvo.yaml").read_text(encoding="utf-8"))
    assert skin["name"] == "jarvo" and skin["branding"]["agent_name"] == "Jarvo"
    for name in ["_host", "jarvo", "jarvo-sherlock", "jarvo-web", "jarvo-studio", "jarvo-wideo"]:
        cfg = yaml.safe_load((REPO / "profiles" / name / "config.yaml").read_text(encoding="utf-8"))
        assert cfg["display"]["skin"] == "jarvo", name
    ico = (REPO / "branding" / "favicon.ico").read_bytes()
    assert ico[:4] == b"\x00\x00\x01\x00"                # prawdziwy plik ICO, nie SVG pod złą nazwą


def test_polish_translation_covers_dashboard_sections():
    import json

    pl = json.loads((REPO / "branding" / "i18n" / "pl.json").read_text(encoding="utf-8"))
    for section in ("common", "app", "status", "sessions", "cron", "config", "env", "kanban", "achievements"):
        assert section in pl
    assert pl["app"]["nav"]["plugin_jarvo-hq"] == "Jarvo"
    # placeholdery zostają jak w oryginale
    assert "{count}" in pl["sessions"]["selectedCount"] and "{what}" in pl["common"]["loadFailed"]


