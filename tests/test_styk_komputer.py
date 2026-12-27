"""Styk zapisu zgody używany przez testy telefonu."""
from porownanie_komputera import zgoda as zgoda_karty


def test_cofniecie_po_korekcie_zegara(tmp_path):
    z = zgoda_karty.zapisz_zgode_platnosci(tmp_path, "5 PLN", "a.pl", zrodlo="w:m", teraz=1000)
    zgoda_karty.zapisz_zgode_platnosci(tmp_path, "5 PLN", "a.pl", zrodlo="w:m", teraz=990, odmowa=True)
    assert not zgoda_karty.zuzyj_zgode_platnosci(tmp_path, z["id"], teraz=1001)
    assert zgoda_karty.blokada_sejfu(tmp_path, "a.pl")
