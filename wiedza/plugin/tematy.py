"""Główne tematy. Aktualny stan w Markdown, wcześniejsze wypowiedzi wyłącznie w źródłach."""
from __future__ import annotations

import datetime as dt
import hashlib
import json
import os
import re


SEKCJE = {
    'stan': ('Stan teraz', 'Now'), 'decyzja': ('Decyzje', 'Decisions'),
    'plan': ('Plan', 'Plan'), 'lekcja': ('Lekcje', 'Lessons'), 'otwarte': ('Otwarte pytania', 'Open questions'),
    'linki': ('Powiązane', 'Related'), 'dziennik': ('Dziennik', 'History'),
}
_COFAM = r"(?:cofam|wycofuj[ęe]|odwołuję|odwoluje|anuluj[ęe])"
_COFAM_EN = r"(?:revoke|retract|withdraw|take\s+(?:it|that)\s+back)"
COFNIECIE = re.compile(rf"\b({_COFAM}|{_COFAM_EN}|(?:cancel|undo)\s+that|"
                       r"(?:jednak nie|on second thought,? no)(?=\s*[,!.;]|\s*$))\b", re.I)
_ZAPRZECZENIE_COFNIECIA = re.compile(
    rf"\b(?:nie\s+{_COFAM}|(?:not|never|cannot|dont|\w+n['’]t)\s+(?:(?:(?:want|going)\s+)?to\s+)?(?:{_COFAM_EN}|cancel|undo))\b", re.I)
ZGODA = re.compile(r"(?:tak|zgadzam si[ęe]|rób tak|działaj|ok(?:ej|ay)?|jasne|yes|agreed|let['’]s do it|go ahead|ok go)[.! ]*", re.I)
KOREKTA = re.compile(r'^(?:jednak|zmieniam|od teraz|make it|instead|change of plan|from now on)\b|^\d+\b.{0,60}\b(?:nie|not)\s+\d+\b', re.I)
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
POLACZ = re.compile(r"^(?:połącz|polacz|merge|combine) (?:tematy? |topics? )?(.{1,70}?) (?:z|ze|with|into) (?:tematem |temat |topic )?(.{1,70}?)[.! ]*$", re.I)
PROJEKT_TEKSTU = re.compile(r'^(?:(?:proszę|czy możesz|możesz|please|can you|could you)[, ]+)?(?:napisz|napisać|przetłumacz|zacytuj|write|draft|translate|quote|'
                            r'(?:przygotuj|wyślij|wysłać|przygotować|send|prepare)\s+(?:(?:mi|me|an?|the)\s+)?(?:e-?mail\w*|mail\w*|wiadomość|sms|post|message|text))\b', re.I)
_POLA = ('czas_decyzji', 'cytat_wlasciciela', 'propozycja', 'wycofana', 'zrodlo', 'przedmiot')
_ZRODLO = re.compile(r'zrodla/decyzje/\d{4}-\d\d-\d\d-[\da-f]{20}')
MAX_STRESZCZENIA = 140  # znaki dostępne na treść jednej zwykłej notatki w przypomnieniu
_DAWNIEJ = re.compile(r'(?:^|;\s|(?<=[.!?])\s)[\s*•-]*(?:Dawniej|Wcześniej|Previously)\b', re.I)


def angielski(sk):
    try:
        profil = sk.plik('user/USER').read_text(encoding='utf-8', errors='replace')[:20000]
    except OSError:
        profil = ''
    jezyk = re.search(r'^[ \t]*-?[ \t]*(?:Język|Language):[ \t]*(\w+)', profil.replace('**', ''), re.I | re.M)
    return (jezyk[1] if jezyk else os.environ.get('JARVO_JEZYK', '')).strip().lower() in {'angielski', 'english', 'en'}


def czesci(tekst):
    """Rozdziel wklejki (również kilka w jednej wiadomości) od dopisków właściciela."""
    if re.search(r'^\[Zlecenie od Jarva [\w-]+\]', tekst, re.M):
        return '', tekst
    tekst = re.split(r'^\[Wiadomość właściciela [\w-]+\]\s*$', tekst, flags=re.M)[-1]
    tekst = re.split(r'^\s*(?:\[Panel:|\(Ta sama wiadomość poszła też do:|Załączniki \(pliki na dysku floty\):)', tekst, flags=re.M)[0]
    wlasne, cytaty = [], []
    # Wklejki.dla_agenta oddziela własny znak > jedną spacją i dodaje podpis także przed pierwszym cytatem.
    panel = bool(re.search(r'^> (?:cytat (?:Twojej wiadomości z |wiadomości, którą napisał |z wcześniejszej rozmowy:)|'
                           r'quote (?:of your message from |of a message written by |from an earlier conversation:))', tekst, re.M))
    for linia in tekst.splitlines():
        s = linia.strip()
        if panel and s in ('Właściciel napisał:', 'The owner wrote:', '(właściciel wkleił to bez dopisku)',
                           '(the owner pasted this without a comment)'):
            continue
        if s.startswith('>') and not (panel and linia.startswith(' >')):
            s = s.lstrip('> ').strip()
            if s and not re.match(r'(?:cytat (?:Twojej wiadomości|wiadomości|z )|quote (?:of |from ))', s, re.I):
                cytaty.append(s)
        elif s:
            s = re.sub(r'^(?:Właściciel dopisał|The owner added):\s*', '', s, flags=re.I)
            if s:
                wlasne.append(s)
    return '\n'.join(wlasne), '\n'.join(cytaty)


def stwierdzenie(tekst):
    return bool(tekst and '?' not in tekst and not PROSBA.match(tekst)
                and not re.match(r'^(?:[„“"«>/]|(?:agent|assistant|jarvo|operator)\s*:)', tekst, re.I)
                and not _ZAPRZECZENIE_COFNIECIA.search(tekst))


def rdzenie(lib, tekst):
    return {w if '_' in w else w[:4] for w in re.findall(r'\w+', lib.bez_ogonkow(tekst).lower())
            if len(w) >= 3 and w not in lib.STOPSLOWA and w not in {'what', 'how', 'are', 'did', 'say', 'was', 'this', 'that', 'with', 'about', 'our', 'from'}}


def katalog(marka):
    return f'brands/{marka}/tematy' if marka else 'tematy'


def sciezki(sk, marka):
    for p in sorted((sk.root / katalog(marka)).glob('*.md')):
        if not p.stem.startswith(('_', '.')) and not p.is_symlink() and p.resolve() == p:
            yield sk.rel(p)


def _cel(sk, marka, rel):
    """Przekierowanie zostaje przy starym pliku, razem z oryginalnym dziennikiem."""
    widziane = set()
    while rel not in widziane and rel.rpartition('/')[0] == katalog(marka) and sk.rel(sk.plik(rel)) == rel:
        widziane.add(rel)
        n = sk.wczytaj(rel)
        if n.typ != 'temat' or n.fm.get('marka', '') != marka:
            return ''
        if not n.fm.get('polaczono_z'):
            return rel
        rel = n.fm['polaczono_z']
    return ''


def znajdz(lib, sk, marka, tekst):
    """Nie zgaduj przy dwóch pasujących nazwach ani na podstawie samej liczby."""
    slowa = rdzenie(lib, tekst)
    trafienia = []
    for rel in sciezki(sk, marka):
        nazwa = rel.rsplit('/', 1)[1]
        klucz = rdzenie(lib, nazwa)
        if (klucz and klucz <= slowa) or (not klucz and nazwa.casefold() in tekst.casefold().split()):
            try:
                cel = _cel(sk, marka, rel)
            except (OSError, ValueError):
                continue
            if cel:
                trafienia.append((len(klucz), cel))
    trafienia.sort(reverse=True)
    if trafienia and not any(w == trafienia[0][0] and cel != trafienia[0][1] for w, cel in trafienia[1:]):
        return trafienia[0][1]
    return ''


def temat_powrotu(lib, tekst, poprzednie):
    """Nie awansuj przypadkowych słów. Ta sama nazwana sprawa, dwie różne wypowiedzi właściciela."""
    if not stwierdzenie(tekst):
        return ''
    nazwa = re.match(r'^([\w][\w .-]{2,60}):\s+\S', tekst)
    if nazwa:
        tytul = nazwa[1].strip()
    else:
        projekt = re.match(r'^(?i:(?:w )?projek(?:t|cie)|(?:in )?project)\s+([A-ZŁŻŚŹĆÓĘĄŃ][\w.-]+)\s+\S', tekst)
        if not projekt:
            return ''
        tytul = ('Project ' if 'project' in projekt[0].lower() else 'Projekt ') + projekt[1]
    klucz = rdzenie(lib, tytul)
    # Rodzajnik nie jest drugim rdzeniem ani źródłem wielkiej litery w „The Warehouse”.
    if not klucz or len(klucz) < 2 and not re.search(r'[A-Z].*[A-Z]', re.sub(r'^the\s+', '', tytul, flags=re.I)):
        return ''
    return tytul if any(w != tekst and klucz <= rdzenie(lib, w) for w in poprzednie(tytul)) else ''


def odswiez_jezyk(lib, sk, marka):
    """Tylko wygenerowane sekcje Classic. Oryginały, cytaty i ręczne nagłówki zostają."""
    en = angielski(sk)
    for rel in sciezki(sk, marka):
        try:
            n = sk.wczytaj(rel)
            if n.fm.get('jezyk_tematu') not in ('pl', 'en') or n.fm['jezyk_tematu'] == ('en' if en else 'pl'):
                continue
            with lib.zamek_pliku(sk.stan / 'wiedza-tematy.lock') as wzieta:
                if not wzieta:
                    return
                n = sk.wczytaj(rel)
                if n.typ != 'temat' or n.fm.get('polaczono_z') or n.fm.get('marka', '') != marka:
                    continue
                sekcje = _sekcje(n)
                fm = dict(n.fm, jezyk_tematu='en' if en else 'pl')
                _ustaw_reguly(fm, sekcje, _reguly(n), en)
                sk.zapisz_plik(rel, lib.sklej(fm, _tresc(n.tytul, sekcje, en)))
        except (OSError, ValueError):
            continue


def spis(sk, marka):
    linie = []
    for rel in sciezki(sk, marka):
        try:
            n = sk.wczytaj(rel)
        except (OSError, ValueError):
            continue
        if n.typ == 'temat' and n.fm.get('status') not in ('nieaktualne', 'przestarzala', 'wycofana', 'sprzeczna', 'do-sprawdzenia'):
            linie.append(f'- `{rel}`')
    if not linie:
        return ''
    tytul = 'Main topics (check current decisions before use)' if angielski(sk) else 'Główne tematy właściciela (sprawdź aktualne decyzje)'
    return '\n\n## ' + tytul + '\n' + '\n'.join(linie)


def _sekcje(n):
    sekcje = {k: [] for k in SEKCJE}
    if n:
        nazwy = {nazwa: k for k, nazwy in SEKCJE.items() for nazwa in nazwy}
        nazwy.update({"Current status": "stan", "Czego się nauczyliśmy": "lekcja", "What we learned": "lekcja",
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


def _reguly(n):
    """Jawnie potwierdzone wypowiedzi, nie dowolne wiersze z sekcji decyzji Native."""
    if not n or not n.fm.get('czas_decyzji'):
        return []
    wynik = [{k: n.fm.get(k) for k in _POLA}]
    for zapis in n.fm.get('inne_decyzje', ()):
        czas, zrodlo, wycofana, cytat, propozycja, przedmiot = json.loads(zapis)
        if not _ZRODLO.fullmatch(zrodlo) or not isinstance(wycofana, bool):
            raise ValueError('Nieprawidłowe źródło decyzji')
        wynik.append(dict(czas_decyzji=czas, cytat_wlasciciela=cytat, propozycja=propozycja,
                          wycofana=wycofana, zrodlo=zrodlo, przedmiot=przedmiot))
    return wynik


def _wpis(r, en):
    cytat = r['cytat_wlasciciela']
    s = f'Owner: “{cytat}”' if en else f'Właściciel: „{cytat}”'
    if r['propozycja']:
        s += (' · Agent’s proposal: ' if en else ' · Propozycja agenta: ') + r['propozycja']
    if r['wycofana']:
        if pole := r.get('przedmiot'):
            s = (f'Withdrawn: {pole}. Other decisions unchanged. ' if en else
                 f'Wycofano: {pole}. Pozostałe decyzje bez zmian. ') + s
        else:
            s = ('Withdrawn, no decision in force. ' if en else 'Wycofano, brak obowiązującej decyzji. ') + s
    return s


def _przedmiot(lib, tytul, tekst):
    """Używaj słów właściciela, nie klucza wymyślonego przez model. Sama liczba nie identyfikuje reguły."""
    tekst = NAZWA.sub('', tekst)
    tekst = re.sub(rf'(?<!\w){re.escape(tytul)}(?!\w)', ' ', tekst, flags=re.I)
    # Oddziel orzeczenie o formacie od wartości („faktury wystawiamy w PDF” / „invoices issued as XML”).
    tekst = re.sub(r'\s+(?:w|in|as)\s+[A-Z]{2,8}[.! ]*$', '', tekst)
    # Przeczenie zmienia treść decyzji, nie to, czego ona dotyczy. Cytat zachowuje oryginalną pisownię.
    tekst = re.sub(r"\bisn['’]t\b", 'is', tekst, flags=re.I)
    tekst = re.sub(r"\b(?:(?:do|does|did|wo|ca|should|would|must|could)n['’]t|cannot|(?:do |does |did |will |can |should |would |must |could )?not)\b",
                   ' ', tekst, flags=re.I)
    tekst = re.split(r'\s+(?:to|is|equals)\s+', tekst, maxsplit=1, flags=re.I)[0]
    tekst = DECYZJA.sub('', COFNIECIE.sub('', tekst))
    tekst = re.sub(r'\b(?:wcześniej|minimum|dni|dzień|zamawiamy|godzin\w*|tygodni\w*|days?|hours?|weeks?|'
                   r'notice|in advance|earlier|takes?|orders?|needs?|proponuję|zgoda|suggest|agreed|obowiązuje|'
                   r'jednak|zmie[ńn]|zmieni[ćc]|zmieniam|trwa|zajmuje|rezygnujemy|poprzedni\w*|dotycząc\w*|teraz|reguł\w*|zasad\w*|'
                   r'rule|previous|that|change|changing|drop|propose|set)\b', ' ', tekst, flags=re.I)
    tekst = re.split(r'\s*[:=]\s*|\d+', tekst.strip(' ,.:;!'), maxsplit=1)[0]
    tytulowe = rdzenie(lib, tytul)
    # Nazwa widoczna po cofnięciu zachowuje kolejność i polskie litery. Porównujemy też dawne klucze bez ogonków.
    pole = []
    for slowo in re.findall(r'\w+', tekst.lower()):
        w = lib.bez_ogonkow(slowo)
        if (len(w) > 2 and w not in lib.STOPSLOWA and w[:4] not in tytulowe
                and w not in {'the', 'our', 'from', 'this', 'that', 'about', 'ustalam', 'ciagu'}):
            pole.append(slowo)
    return ' '.join(pole)


def _odmiana(lib, nazwa):
    # Zachowaj pełne nazwy, nie zlewaj „wysyłki krajowej” z „wysyłką zagraniczną” po pierwszych literach.
    return frozenset(re.sub(r'(?<=\w{5})(?:ami|ach|om|ow|em|[aeiyu])$', '', w) for w in lib.bez_ogonkow(nazwa).split())


def _cel_decyzji(lib, pole, reguly, tresc, cofa, ostatnia):
    klucz = _odmiana(lib, pole)
    pasuja = [r for r in reguly if _odmiana(lib, r['przedmiot']) == klucz]
    if klucz and len(pasuja) == 1:
        return pasuja[0]
    if cofa or (reguly and not klucz and KOREKTA.match(tresc)):
        # Dokładny klucz powyżej obejmuje też wycofania (ochrona przed spóźnionym zapisem).
        # Skrót lub korekta bez nazwy mogą wskazać wyłącznie wciąż aktywną decyzję.
        aktywne = [r for r in reguly if not r['wycofana']]
        if cofa and klucz:
            zawarte = [r for r in aktywne if r['przedmiot'] and
                       ((stara := _odmiana(lib, r['przedmiot'])) <= klucz or klucz <= stara)]
            if len(zawarte) == 1:
                return zawarte[0]
        elif ostatnia:
            for r in aktywne:
                if r['zrodlo'] == ostatnia:
                    return r
        elif len(aktywne) == 1:
            return aktywne[0]
        raise ValueError('Wskaż jedną aktualną decyzję / Identify one current decision')
    if len(pasuja) == 1:
        return pasuja[0]
    if pasuja:
        raise ValueError('Niejednoznaczna zmiana / Ambiguous change')
    return None


def _ustaw_reguly(fm, sekcje, reguly, en):
    if not reguly:
        return
    reguly.sort(key=lambda r: (r['czas_decyzji'], r['zrodlo']), reverse=True)
    fm.update(reguly[0])
    fm['inne_decyzje'] = [json.dumps([r['czas_decyzji'], r['zrodlo'], r['wycofana'], r['cytat_wlasciciela'],
                                       r['propozycja'], r['przedmiot']], ensure_ascii=False) for r in reguly[1:]]
    sekcje['decyzja'] = [f"- {r['czas_decyzji']} · {_wpis(r, en)} ([[{r['zrodlo']}|↗]])" for r in reguly]


def _odswiez_stan(sekcje, dzis):
    od = (dt.date.fromisoformat(dzis) - dt.timedelta(days=30)).isoformat()
    stan = []
    for w in sorted(sekcje['stan'], reverse=True):
        if len(stan) < 5 and re.match(r'^- \d{4}-\d\d-\d\d\b', w) and od <= w[2:12] <= dzis:
            stan.append(w)
        elif w not in sekcje['dziennik']:
            sekcje['dziennik'].append(w)
    sekcje['stan'] = stan


def _tresc(tytul, sekcje, en):
    opis = (sekcje['stan'] or sekcje['decyzja'] or [tytul])[0].removeprefix('- ')
    body = [f'# {tytul}', f'**In short: {opis}**' if en else f'**W skrócie: {opis}**']
    for k, nazwy in SEKCJE.items():
        body.append('\n'.join([f'## {nazwy[en]}', *sekcje[k]]))
    if 'inne' in sekcje:
        body.append('\n'.join(sekcje['inne']))
    return '\n\n'.join(body) + '\n'


def zapisz(lib, sk, marka, agent, sid, czas, tytul, tekst, *, sekcja='decyzja', propozycja='', powiazane=(), ostatnia=''):
    """Jedna publikacja na turę. Blokada obejmuje odczyt i podmianę, nie wywołanie modelu."""
    tytul = ' '.join(tytul.split())[:70]
    tekst = tekst.strip()
    if not tytul or not tekst or lib.sekret_pamieci('\n'.join((tytul, tekst, propozycja, *powiazane))):
        raise ValueError('Brak treści tematu albo sekret w źródle')
    if sekcja == 'decyzja' and _ZAPRZECZENIE_COFNIECIA.search(tekst):
        raise ValueError('To nie jest wycofanie decyzji / This does not withdraw a decision')
    rel = f'{katalog(marka)}/{lib.nazwa_pliku(tytul)}'
    if sk.rel(sk.plik(rel)) != rel:
        raise ValueError('Temat poza zakresem')
    en = angielski(sk)
    data = czas[:10]
    with lib.zamek_pliku(sk.stan / 'wiedza-tematy.lock') as wzieta:
        if not wzieta:
            raise TimeoutError('Trwa aktualizacja tematu')
        if sk.istnieje(rel):
            rel = _cel(sk, marka, rel)
            if not rel:
                raise ValueError('Nieprawidłowy temat / Invalid topic')
        klucz = hashlib.sha256(f'{rel}\n{agent}\n{sid}\n{czas}\n{sekcja}\n{tekst}\n{propozycja}'.encode()).hexdigest()[:20]
        zrodlo = f'zrodla/decyzje/{data}-{klucz}'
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
        reguly = _reguly(n)
        for r in reguly:
            if r.get('przedmiot') is None:
                r['przedmiot'] = _przedmiot(lib, tytul, r['propozycja'] or r['cytat_wlasciciela'])
        nowa = dict(czas_decyzji=czas, cytat_wlasciciela=cytat, propozycja=propozycja.replace('\n', ' '),
                    wycofana=cofniecie, zrodlo=zrodlo)
        historia = f'- [[{zrodlo}|{czas}]]'
        if historia in sekcje['dziennik']:
            return {'temat': rel, 'zrodlo': zrodlo}
        if decyzja:
            pole = _przedmiot(lib, tytul, propozycja or tekst)
            cel = _cel_decyzji(lib, pole, reguly, propozycja or tekst, cofniecie, ostatnia)
            if not reguly and sekcje['decyzja']:
                sekcje['dziennik'].extend(sekcje['decyzja'])
            nowa['przedmiot'] = cel['przedmiot'] if cel else pole
            if cel is None or (czas, zrodlo) > (cel['czas_decyzji'], cel['zrodlo']):
                if cel:
                    reguly.remove(cel)
                reguly.append(nowa)
        wpis = _wpis(nowa, en)
        if sk.rel(sk.plik(zrodlo)) != zrodlo:
            raise ValueError('Źródło poza zakresem')
        if not sk.istnieje(zrodlo):
            pola = {'typ': 'zrodlo', 'utworzono': data, 'zmieniono': data, 'status': 'aktualna', 'agent': agent,
                    'marka': marka, 'zrodlo': f'{sid} · {czas}', 'temat': rel, 'sekcja': sekcja}
            sk.zapisz_plik(zrodlo, lib.sklej(pola, f'# {tytul}\n\n{czas} · {wpis}\n\n[[{rel}]]\n'))
        sekcje['dziennik'].insert(0, historia)
        if not decyzja and sekcja != 'dziennik':
            sekcje[sekcja].insert(0, f'- {czas} · {cytat}')
        _ustaw_reguly(fm, sekcje, reguly, en)
        _odswiez_stan(sekcje, lib.dzis())
        fm.setdefault('zrodlo', zrodlo)
        fm['zmieniono'] = lib.dzis()
        fm['jezyk_tematu'] = 'en' if en else 'pl'
        hub = lib.hub_marki(marka) if marka else 'tematy/_hub-tematy'
        for cel in (hub, *powiazane):
            link = f'- [[{cel}]]'
            if cel != rel and link not in sekcje['linki'] and sk.istnieje(cel):
                sekcje['linki'].append(link)
        sk.zapisz_plik(rel, lib.sklej(fm, _tresc(tytul, sekcje, en)))
        szkic = lib.zapisz_szkic(sk, 'temat', tytul, wpis, zrodlo, agent, skad=f'sesja {sid}, {czas}', marka=marka, temat=rel)
    return {'temat': rel, 'szkic': szkic, 'zrodlo': zrodlo}


def polacz(lib, sk, marka, nazwy):
    """Łączymy tylko tematy nazwane przez właściciela. Powtórzenie po przerwaniu jest bezpieczne."""
    with lib.zamek_pliku(sk.stan / 'wiedza-tematy.lock') as wzieta:
        if not wzieta:
            raise TimeoutError('Trwa aktualizacja tematu')
        def adres(s):
            rel = f'{katalog(marka)}/{lib.nazwa_pliku(s)}'
            return _cel(sk, marka, rel) if sk.istnieje(rel) else znajdz(lib, sk, marka, s)
        a, b = map(adres, nazwy)
        if not a or not b:
            raise ValueError('Nie znaleziono obu tematów / Both topics are required')
        if a == b:
            return {'temat': b}
        stary, cel = sk.wczytaj(a), sk.wczytaj(b)
        if any(n.fm.get('status') in lib.NIEPOTWIERDZONE for n in (stary, cel)):
            raise ValueError('Nieaktywny temat / Inactive topic')
        sekcje = _sekcje(cel)
        inne = _sekcje(stary)
        for k, wiersze in inne.items():
            dest = sekcje.setdefault(k, [])
            dest.extend(x for x in wiersze if x not in dest)
        link = f'- [[{a}]]'
        if link not in sekcje['dziennik']:
            sekcje['dziennik'].append(link)
        fm = dict(cel.fm, zmieniono=lib.dzis())
        reguly = {}
        for n in (cel, stary):
            if not n.fm.get('czas_decyzji'):
                for x in _sekcje(n)['decyzja']:
                    if x not in sekcje['dziennik']:
                        sekcje['dziennik'].append(x)
            for r in _reguly(n):
                if r.get('przedmiot') is None:
                    r['przedmiot'] = _przedmiot(lib, n.tytul, r['propozycja'] or r['cytat_wlasciciela'])
                klucz = _odmiana(lib, r['przedmiot'])
                poprzednia = reguly.get(klucz)
                if not poprzednia or (r['czas_decyzji'], r['zrodlo']) > (poprzednia['czas_decyzji'], poprzednia['zrodlo']):
                    reguly[klucz] = r
        en = angielski(sk)
        fm['jezyk_tematu'] = 'en' if en else 'pl'
        _ustaw_reguly(fm, sekcje, list(reguly.values()), en)
        _odswiez_stan(sekcje, lib.dzis())
        sk.zapisz_plik(b, lib.sklej(fm, _tresc(cel.tytul, sekcje, en)))
        sk.zapisz_plik(a, lib.sklej(dict(stary.fm, status='przestarzala', polaczono_z=b), stary.tresc))
        return {'temat': b, 'polaczono': a}


def w_pamieci(lib, sk, marka, pytanie, wyniki, folder=None):
    """Przed odświeżeniem indeksu i po nim czytaj tę samą, aktualną wersję tematu."""
    cel = znajdz(lib, sk, marka, pytanie)
    if folder and not cel.startswith(folder.rstrip('/') + '/'):
        cel = ''
    tematy = [cel] if cel else []
    zwykle = []
    for r in wyniki:
        if r['typ'] != 'temat':
            # Wyszukiwanie zwraca streszczenie z indeksu, także gdy zaczyna się od archiwalnej listy.
            if _DAWNIEJ.search(r['streszczenie']):
                try:
                    n = sk.wczytaj(r['sciezka'].partition('#')[0])
                except (ValueError, OSError):
                    continue
                r = {**r, 'streszczenie': opis(lib, n, pytanie)[1]}
            zwykle.append(r)
            continue
        rel = r['sciezka'].split('#')[0]
        if rel not in tematy:
            tematy.append(rel)
    nowe, decyzje, klucze = [], [], []
    en = angielski(sk) if tematy else False
    for rel in tematy:
        try:
            n = sk.wczytaj(rel)
        except (ValueError, OSError):
            continue
        if n.typ != 'temat' or n.fm.get('status') == 'nieaktualne' or n.fm.get('status') in lib.NIEPOTWIERDZONE or (marka and (
                n.fm.get('marka') != marka or not n.sciezka.startswith(katalog(marka) + '/'))):
            continue
        try:
            streszczenie = opis(lib, n, pytanie, en=en)[1]
        except (ValueError, TypeError):
            continue
        dane = dict(sciezka=rel, tytul=n.tytul, typ=n.typ, streszczenie=streszczenie, zmieniono=n.fm.get('zmieniono'))
        nowe.append(dane)
        if n.fm.get('czas_decyzji'):
            for r in _wg_pytania(lib, n, pytanie):
                decyzje.append({**dane, 'tresc': _wpis(r, en), **r})
            if klucz := rdzenie(lib, n.tytul):
                klucze.append(klucz)
    if klucze:
        # Skompilowane wcześniej rozmowy mogą powtarzać uchylone ustalenie.
        def starsza(r):
            slowa = rdzenie(lib, f"{r['tytul']} {r['streszczenie']}")
            return any(k <= slowa for k in klucze)
        zwykle = [r for r in zwykle if not starsza(r)]
    return nowe + zwykle, decyzje


def _wg_pytania(lib, n, pytanie):
    slowa = rdzenie(lib, pytanie) - rdzenie(lib, n.tytul)
    def trafnosc(r):
        tekst = r['przedmiot'] if r['wycofana'] and r['przedmiot'] else r['propozycja'] or r['cytat_wlasciciela']
        return len(slowa & rdzenie(lib, tekst))
    return sorted(_reguly(n), key=trafnosc, reverse=True)


def opis(lib, n, pytanie, *, en=None):
    """Data źródła i opis najlepiej odpowiadający na pytanie, niezależnie od długości notatki."""
    daty = re.findall(r'\b\d{4}-\d{2}-\d{2}\b', str(n.fm.get('zrodlo') or ''))
    data = max(daty, default=str(n.fm.get('utworzono') or '')[:10])
    if n.typ == 'temat':
        sekcje = _sekcje(n)
        reguly = _wg_pytania(lib, n, pytanie)
        if en is None:
            en = n.fm.get('jezyk_tematu') == 'en' or '## Decisions' in n.tresc.splitlines()
        mial_stan = bool(sekcje['stan'])
        _odswiez_stan(sekcje, lib.dzis())
        tekst = ' · '.join(f"{r['czas_decyzji']} · {_wpis(r, en)} [[{r['zrodlo']}]]" for r in reguly)
        stan = ' · '.join(w.removeprefix('- ') for w in sekcje['stan'][:5])
        tekst = ' · '.join(x for x in (tekst, stan) if x)
        if not tekst:
            tekst = n.tytul if mial_stan or n.fm.get('jezyk_tematu') or _DAWNIEJ.search(n.streszczenie) else n.streszczenie or n.tytul
        for klucz in ('plan', 'lekcja', 'otwarte'):
            if sekcje[klucz] and rdzenie(lib, pytanie) & rdzenie(lib, ' '.join(SEKCJE[klucz])):
                tekst += ' · ' + sekcje[klucz][0].removeprefix('- ')
        return '', tekst
    streszczenie = n.streszczenie
    archiwalne = _DAWNIEJ.search(streszczenie)
    if archiwalne:
        streszczenie = streszczenie[:archiwalne.start()].rstrip()
    slowa = rdzenie(lib, pytanie)
    ocena = len(slowa & rdzenie(lib, streszczenie)) if streszczenie else -1
    if not slowa or ocena == len(slowa):
        return data, streszczenie
    # Szkic starszej rozmowy mógł zostać nadrobiony po korekcie. Przy remisie między
    # dopiskami wygrywa data źródła, a w tym samym dniu późniejszy wiersz.
    dzien_wyboru = None
    for linia in n.tresc.splitlines():
        linia = linia.strip()
        if not linia or linia.startswith(('#', '- [[', '- hub:', '<!--', '```')):
            continue
        # Po znaczniku może być kilka zdań dawnego opisu.
        if m := _DAWNIEJ.search(linia):
            linia = linia[:m.start()]
        if not linia or (linia.startswith('**') and not archiwalne):
            continue
        # W sąsiednich zdaniach mogą być osobno nazwa sprawy i odpowiedź. Wybierz najtrafniejsze
        # zdanie lub parę mieszczącą się w przypomnieniu, również w dłuższym akapicie.
        dzien = linia[:10] if re.match(r'^\d{4}-\d{2}-\d{2}: ', linia) else ''
        nowszy = bool(dzien and dzien_wyboru is not None and dzien >= dzien_wyboru)
        poprzednie, rdzenie_poprzedniego = '', set()
        for fragment in re.split(r'(?<=[.!?])\s+', linia):
            trafienia = slowa & rdzenie(lib, fragment)
            if len(trafienia) > ocena or (nowszy and trafienia and len(trafienia) == ocena):
                ocena, streszczenie = len(trafienia), fragment.strip(' -*')
                dzien_wyboru, nowszy = dzien, False
            if poprzednie and len(poprzednie) + 1 + len(fragment) <= MAX_STRESZCZENIA:
                razem = len(rdzenie_poprzedniego | trafienia)
                if razem > ocena or (nowszy and razem and razem == ocena):
                    ocena, streszczenie = razem, f'{poprzednie} {fragment}'.strip(' -*')
                    dzien_wyboru, nowszy = dzien, False
            if ocena == len(slowa):
                break
            poprzednie, rdzenie_poprzedniego = fragment, trafienia
    return data, streszczenie
