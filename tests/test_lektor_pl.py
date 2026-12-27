"""Styk polskiego lektora z natywną operacją mowa.normalizuj."""
from conftest import load_script


def test_normalizator_zostawia_angielskie_wstawki_i_zwykly_tekst():
    n = load_script("infra/bin/jarvo_tts_pl.py").normalizuj
    assert n("Dzięki za {feedback}, wrzucę to na {Slack}a.") == "Dzięki za {feedback}, wrzucę to na {Slack}a."
    assert n("Po {PDF}ie 5 zł.") == "Po {PDF}ie pięć złotych."
