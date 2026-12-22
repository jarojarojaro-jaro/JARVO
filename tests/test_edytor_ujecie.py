"""„Edytuj ujęcie” filmu z kodu: `projekt.py z-kodu --strona` zapisuje źródło ujęć (strona, preset, odcinek osi strony
każdego klipu), `popraw-ujecie` bierze je z projektu, trasa /edit/ujecie zapisuje parametry strony i renderuje tylko
odcinek klipu w tle (zadanie z postępem, atrapa html_wideo.py), front liczy ten sam odcinek co edytor.py, a lista
mediów edytora pomija pliki robocze kontroli."""

from __future__ import annotations


from conftest import REPO


# atrapa html_wideo.py: zielony obraz rozmiaru kadru na --dlugosc, „klatka” na stdout jak prawdziwy przy JARVO_HTML_POSTEP


def test_edytor_ma_przycisk_ujecia_i_trase():
    src = (REPO / "hq" / "web" / "src" / "45-edytor.js").read_text(encoding="utf-8")
    assert src.count("setUjecie(c.id)") == 2                       # pasek klipu na komputerze i na telefonie
    assert "api.editUjecie(path, ujKlip.id, wartosci)" in src and "await saveNow()" in src
