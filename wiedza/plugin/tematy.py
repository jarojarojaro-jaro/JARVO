"""Główne tematy. Aktualny stan w Markdown, wcześniejsze wypowiedzi wyłącznie w źródłach."""
from __future__ import annotations

import hashlib
import re


SEKCJE = {
    'stan': ('Stan teraz', 'Current status'), 'decyzja': ('Decyzje', 'Decisions'),
    'plan': ('Plan', 'Plan'), 'lekcja': ('Lekcje', 'Lessons'), 'otwarte': ('Otwarte pytania', 'Open questions'),
    'linki': ('Powiązane', 'Related'), 'dziennik': ('Dziennik', 'History'),
}
COFNIECIE = re.compile(r"\b(cofam|wycofuję|wycofuje|odwołuję|odwoluje|anuluję|anuluje|revoke|retract|withdraw|cancel that|take (?:it|that) back|undo that)\b", re.I)
ZGODA = re.compile(r"(?:tak|zgadzam się|rób tak|działaj|yes|agreed|let['’]s do it|go ahead|ok go)[.! ]*", re.I)
PROPOZYCJA = re.compile(r"\b(proponuję|proponuje|zgoda|może ustalimy|i (?:suggest|propose)|shall we|how about|agreed)\b", re.I)
DECYZJA = re.compile(r"\b(ustalam[y]?|ustalmy|decyzja|postanawiam|od (?:teraz|dziś|dzisiaj)|jednak|zmieniam[y]?|"
                     r"zapamiętaj|obowiązuje|wybieram|i decide|decision|i choose|from now on|as of today|change of plan|"
                     r"make it|we decided|remember that|instead of)\b", re.I)
TERMIN = re.compile(r"\b\d+\s*(?:dni|dzień|tygodni\w*|godzin\w*|days?|weeks?|hours?)\b", re.I)
WARUNEK = re.compile(r"\b(?:wcześniej|wyprzedzeni\w*|najpóźniej|minimum|co najmniej|zamawiamy|obowiązuje|"
                     r"need[s]?|requires?|notice|in advance|at least|ahead)\b", re.I)
PROSBA = re.compile(r"^(?:(?:proszę|please|can you|could you)[, ]+)?(?:napisz|wyślij|przetłumacz|zacytuj|sprawdź|powiedz|przygotuj|czy|"
                    r"write|send|draft|translate|quote|check|tell|what|when|how|do you|is it)\b", re.I)
NAZWA = re.compile(r"^(?:(?:załóż|zróbmy|utwórz) (?:główny )?temat|(?:make|create|start) (?:a )?(?:main )?topic)[: ]+([^,.:;\n]+)", re.I)


def angielski(sk):
    try:
        profil = sk.plik('user/USER').read_text(encoding='utf-8', errors='replace')[:20000]
    except OSError:
        return False
    return bool(re.search(r'^\s*-?\s*(?:Język|Language):\s*(?:angielski|english|en)\b', profil, re.I | re.M))


def czesci(tekst):
    """Rozdziel wklejki (również kilka w jednej wiadomości) od dopisków właściciela."""
    if re.search(r'^\[Zlecenie od Jarva [\w-]+\]', tekst, re.M):
        return '', tekst
    tekst = re.split(r'^\[Wiadomość właściciela [\w-]+\]\s*$', tekst, flags=re.M)[-1]
    tekst = re.split(r'^\s*(?:\[Panel:|\(Ta sama wiadomość poszła też do:|Załączniki \(pliki na dysku floty\):)', tekst, flags=re.M)[0]
    wlasne, cytaty = [], []
    for linia in tekst.splitlines():
        s = linia.strip()
        if s.startswith('>'):
            s = s.lstrip('> ').strip()
            if s and not re.match(r'(?:cytat (?:wiadomości|z )|quote (?:of |from ))', s, re.I):
                cytaty.append(s)
        elif s:
            s = re.sub(r'^(?:Właściciel dopisał|The owner added):\s*', '', s, flags=re.I)
            if s:
                wlasne.append(s)
    return '\n'.join(wlasne), '\n'.join(cytaty)


def stwierdzenie(tekst):
    return bool(tekst and len(tekst) <= 1200 and '?' not in tekst and not PROSBA.match(tekst)
                and not re.match(r'^(?:[„“"«>]|(?:agent|assistant|jarvo|operator)\s*:|(?:nie cofam|do not cancel|don’t cancel)\b)', tekst, re.I))


def rdzenie(lib, tekst):
    return {w if '_' in w else w[:4] for w in re.findall(r'\w+', lib.bez_ogonkow(tekst).lower())
            if len(w) >= 3 and w not in lib.STOPSLOWA and w not in {'what', 'how', 'are', 'did', 'say', 'was', 'this', 'that', 'with', 'about', 'our', 'from'}}


def katalog(marka):
    return f'brands/{marka}/tematy' if marka else 'tematy'


def sciezki(sk, marka):
    for p in sorted((sk.root / katalog(marka)).glob('*.md')):
        if not p.stem.startswith(('_', '.')) and not p.is_symlink() and p.resolve() == p:
            yield sk.rel(p)


def znajdz(lib, sk, marka, tekst):
    """Nie zgaduj przy dwóch pasujących nazwach ani na podstawie samej liczby."""
    slowa = rdzenie(lib, tekst)
    trafienia = []
    for rel in sciezki(sk, marka):
        klucz = rdzenie(lib, rel.rsplit('/', 1)[1])
        if klucz and klucz <= slowa:
            trafienia.append((len(klucz), rel))
    trafienia.sort(reverse=True)
    if trafienia and (len(trafienia) == 1 or trafienia[0][0] > trafienia[1][0]):
        return trafienia[0][1]
    return ''


def spis(sk, marka):
    linie, ile = [], 0
    for rel in sciezki(sk, marka):
        ile += len(rel) + 5
        if ile > 1850:
            break
        linie.append(f'- `{rel}`')
    if not linie:
        return ''
    tytul = 'Main topics (check current decisions before use)' if angielski(sk) else 'Główne tematy właściciela (sprawdź aktualne decyzje)'
    return '\n\n## ' + tytul + '\n' + '\n'.join(linie)


def _sekcje(n):
    sekcje = {k: [] for k in SEKCJE}
    if n:
        nazwy = {nazwa: k for k, nazwy in SEKCJE.items() for nazwa in nazwy}
        nazwy.update({"Now": "stan", "Czego się nauczyliśmy": "lekcja", "What we learned": "lekcja",
                      "Linki i badania": "linki", "Links": "linki", "Log": "dziennik",
                      "Decyzje właściciela": "decyzja"})
        cel = None
        for linia in n.tresc.splitlines():
            if linia.startswith('## '):
                cel = nazwy.get(linia[3:])
                if cel is None:
                    cel = 'inne'
                    sekcje.setdefault(cel, []).append(linia)
            elif cel and linia.strip():
                sekcje[cel].append(linia)
            elif not cel and linia.strip() and not linia.startswith(('# ', '**')):
                sekcje.setdefault('inne', []).append(linia)
    return sekcje


def zapisz(lib, sk, marka, agent, sid, czas, tytul, tekst, *, sekcja='decyzja', propozycja='', powiazane=()):
    """Jedna publikacja na turę. Blokada obejmuje odczyt i podmianę, nie wywołanie modelu."""
    tytul = ' '.join(tytul.split())[:70]
    tekst = tekst.strip()
    if not tytul or not tekst or lib.zawiera_sekret('\n'.join((tytul, tekst, propozycja))):
        raise ValueError('Brak treści tematu albo sekret w źródle')
    rel = f'{katalog(marka)}/{lib.nazwa_pliku(tytul)}'
    if sk.rel(sk.plik(rel)) != rel:
        raise ValueError('Temat poza zakresem')
    en = angielski(sk)
    data = czas[:10]
    klucz = hashlib.sha256(f'{rel}\n{agent}\n{sid}\n{czas}\n{sekcja}\n{tekst}\n{propozycja}'.encode()).hexdigest()[:20]
    zrodlo = f'zrodla/decyzje/{data}-{klucz}'
    with lib.zamek_pliku(sk.stan / 'wiedza-tematy.lock') as wzieta:
        if not wzieta:
            raise TimeoutError('Trwa aktualizacja tematu')
        n = sk.wczytaj(rel) if sk.istnieje(rel) else None
        if n and (n.typ != 'temat' or n.fm.get('marka', '') != marka):
            raise ValueError('Pod tą nazwą istnieje inny rodzaj notatki')
        fm = dict(n.fm) if n else {'typ': 'temat', 'utworzono': data, 'status': 'aktualna', 'marka': marka}
        sekcje = _sekcje(n)
        if n:
            tytul = n.tytul
        cytat = tekst.replace('\n', ' ')
        decyzja = sekcja == 'decyzja'
        cofniecie = decyzja and bool(COFNIECIE.search(tekst))
        kto = 'Owner' if en else 'Właściciel'
        wpis = f'{kto}: “{cytat}”' if en else f'{kto}: „{cytat}”'
        if propozycja:
            wpis += (' · Agent’s proposal: ' if en else ' · Propozycja agenta: ') + propozycja.replace('\n', ' ')
        if cofniecie:
            wpis = ('Withdrawn, no decision in force. ' if en else 'Wycofano, brak obowiązującej decyzji. ') + wpis
        if sk.rel(sk.plik(zrodlo)) != zrodlo:
            raise ValueError('Źródło poza zakresem')
        if not sk.istnieje(zrodlo):
            pola = {'typ': 'zrodlo', 'utworzono': data, 'zmieniono': data, 'status': 'aktualna', 'agent': agent,
                    'marka': marka, 'zrodlo': f'{sid} · {czas}', 'temat': rel, 'sekcja': sekcja}
            sk.zapisz_plik(zrodlo, lib.sklej(pola, f'# {tytul}\n\n{czas} · {wpis}\n\n[[{rel}]]\n'))
        historia = f'- [[{zrodlo}|{czas}]]'
        if historia not in sekcje['dziennik']:
            sekcje['dziennik'].insert(0, historia)
            if decyzja and czas >= str(fm.get('czas_decyzji', '')):
                # Starszy format łączył kilka decyzji w sekcji, bez osobnego źródła na wpis.
                if not fm.get('czas_decyzji') and sekcje['decyzja']:
                    sekcje['dziennik'].extend(sekcje['decyzja'])
                fm.update(czas_decyzji=czas, cytat_wlasciciela=cytat, propozycja=propozycja, wycofana=cofniecie, zrodlo=zrodlo)
                sekcje['decyzja'] = [f'- {czas} · {wpis}']
            elif not decyzja:
                sekcje[sekcja].insert(0, f'- {czas} · {cytat}')
                if sekcja == 'stan':
                    del sekcje[sekcja][5:]
            fm.setdefault('zrodlo', zrodlo)
            fm['zmieniono'] = lib.dzis()
            hub = lib.hub_marki(marka) if marka else 'tematy/_hub-tematy'
            for cel in (hub, *powiazane):
                link = f'- [[{cel}]]'
                if cel != rel and link not in sekcje['linki'] and sk.istnieje(cel):
                    sekcje['linki'].append(link)
            opis = (sekcje['decyzja'] or sekcje['stan'] or [tytul])[0].removeprefix('- ')
            body = [f'# {tytul}', f'**{opis}**']
            for k, nazwy in SEKCJE.items():
                body.append('\n'.join([f'## {nazwy[en]}', *sekcje[k]]))
            if 'inne' in sekcje:
                body.append('\n'.join(sekcje['inne']))
            sk.zapisz_plik(rel, lib.sklej(fm, '\n\n'.join(body) + '\n'))
        szkic = lib.zapisz_szkic(sk, 'temat', tytul, wpis, zrodlo, agent, skad=f'sesja {sid}, {czas}', marka=marka, temat=rel)
    return {'temat': rel, 'szkic': szkic, 'zrodlo': zrodlo}


def w_pamieci(lib, sk, marka, pytanie, wyniki, folder=None):
    """Przed odświeżeniem indeksu i po nim czytaj tę samą, aktualną wersję tematu."""
    cel = znajdz(lib, sk, marka, pytanie)
    if folder and not cel.startswith(folder.rstrip('/') + '/'):
        cel = ''
    tematy = [cel] if cel else []
    zwykle = []
    for r in wyniki:
        if r['typ'] != 'temat':
            zwykle.append(r)
            continue
        rel = r['sciezka'].split('#')[0]
        if rel not in tematy:
            tematy.append(rel)
    nowe, decyzje, klucze = [], [], []
    for rel in tematy:
        try:
            n = sk.wczytaj(rel)
        except (ValueError, OSError):
            continue
        if n.typ != 'temat' or n.fm.get('status') in lib.NIEPOTWIERDZONE or (marka and (
                n.fm.get('marka') != marka or not n.sciezka.startswith(katalog(marka) + '/'))):
            continue
        dane = dict(sciezka=rel, tytul=n.tytul, typ=n.typ, streszczenie=n.streszczenie, zmieniono=n.fm.get('zmieniono'))
        nowe.append(dane)
        if n.fm.get('czas_decyzji'):
            decyzje.append({**dane, 'tresc': opis(lib, n, pytanie)[1], **{k: n.fm.get(k) for k in
                             ('czas_decyzji', 'cytat_wlasciciela', 'propozycja', 'wycofana', 'zrodlo')}})
            if klucz := rdzenie(lib, n.tytul):
                klucze.append(klucz)
    if klucze:
        # Skompilowane wcześniej rozmowy mogą powtarzać uchylone ustalenie.
        def starsza(r):
            slowa = rdzenie(lib, f"{r['tytul']} {r['streszczenie']}")
            return any(k <= slowa for k in klucze)
        zwykle = [r for r in zwykle if not starsza(r)]
    return nowe + zwykle, decyzje


def opis(lib, n, pytanie):
    """Data źródła, nie edycji. Przy długiej notatce wybieramy zdanie z największą liczbą słów pytania."""
    daty = re.findall(r'\b\d{4}-\d{2}-\d{2}\b', str(n.fm.get('zrodlo') or ''))
    data = max(daty, default=str(n.fm.get('utworzono') or '')[:10])
    if n.typ == 'temat':
        sekcje = _sekcje(n)
        aktualna = sekcje['decyzja'] if n.fm.get('czas_decyzji') else sekcje['stan']
        tekst = aktualna[0].removeprefix('- ') if aktualna else n.streszczenie
        for klucz in ('plan', 'lekcja', 'otwarte', 'stan'):
            if sekcje[klucz] and rdzenie(lib, pytanie) & rdzenie(lib, ' '.join(SEKCJE[klucz])):
                tekst += ' · ' + sekcje[klucz][0].removeprefix('- ')
        return '', tekst
    streszczenie = n.streszczenie
    if len(n.tresc) > 300:
        slowa = rdzenie(lib, pytanie)
        ocena = len(slowa & rdzenie(lib, streszczenie))
        for zdanie in re.split(r'(?<=[.!?])\s+|\n+', n.tresc):
            if zdanie.startswith(('#', '- [[', '- hub:', '**', 'Dawniej', 'Wcześniej', 'Previously')):
                continue
            wynik = len(slowa & rdzenie(lib, zdanie))
            if wynik > ocena:
                ocena, streszczenie = wynik, zdanie.strip(' -*')
    return data, streszczenie
