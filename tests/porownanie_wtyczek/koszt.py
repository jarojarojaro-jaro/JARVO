"""Koszt pełnego styku i samego ABI z tą samą operacją, mikrosekundy na wywołanie."""
import ctypes as c
import statistics
import sys
import timeit
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
from jarvo import wtyczki  # noqa: E402


def koszt(n):
    pliki = [f'src/żółć {i}.py' for i in range(n)]
    args = {'patch': '\n'.join('*** Update File: ' + p for p in pliki)}
    wejscie = wtyczki._json(('sciezki_latki', [args]))
    zwrot = wtyczki._odpowiedz(lambda _: None)

    def surowe():
        adres = wtyczki._hak(wejscie, zwrot)
        if not adres:
            raise RuntimeError('Błąd ABI')
        try:
            return c.string_at(adres)
        finally:
            wtyczki._zwolnij(adres)

    def pelne():
        return wtyczki.wywolaj({}, 'sciezki_latki', args)

    assert pelne() == pliki and surowe() == wtyczki._json(pliki)
    ile = max(10, 2000 // n)
    pary = [(timeit.timeit(surowe, number=ile), timeit.timeit(pelne, number=ile)) for _ in range(9)]
    mnoznik = 1e6 / ile
    print(f'{len(wejscie)} B, ABI z rozbiorem łaty {statistics.median(a for a, _ in pary)*mnoznik:.2f} µs, '
          f'całość {statistics.median(b for _, b in pary)*mnoznik:.2f} µs, '
          f'narzut Pythona {statistics.median(b-a for a, b in pary)*mnoznik:.2f} µs')


if __name__ == '__main__':
    for rozmiar in (1, 128):
        koszt(rozmiar)
