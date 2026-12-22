"""Sprzątanie scope'ów pracowników kart: zatrzymujemy tylko przebiegi zakończone dawniej niż zapas."""

from __future__ import annotations

import sys

from conftest import REPO

sys.path.insert(0, str(REPO))


def test_automat_hermesa_nie_przepisuje_ani_nie_wznawia_zadan():
    """8.12 16:27 auto-decomposer Hermesa przepisał treść odwołanego zadania i puścił je od nowa („specified”,
    „promoted”). Konfiguracja hosta wyłącza go: zadanie „do rozpisania” czeka na Jarva albo właściciela."""
    import yaml
    kanban = yaml.safe_load((REPO / "profiles" / "_host" / "config.yaml").read_text(encoding="utf-8"))["kanban"]
    assert kanban["auto_decompose"] is False
