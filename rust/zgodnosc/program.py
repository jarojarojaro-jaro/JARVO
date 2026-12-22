"""Przypadki pozostałych modułów, wyłącznie w katalogu próby."""


def przypadki():
    # test_korzen_musi_byc_osobnym_katalogiem: odmowa przed pobraniem instalacji.
    for cmd in (['instaluj'], ['up'], ['instaluj', '--bez-autostartu', '--bez-startu', '--bez-path']):
        yield cmd, {'root/dokument.docx': b'x'}
    # test_cli_update_i_uninstall_nie_sa_juz_w_budowie, test_odinstalowanie_zly_korzen_i_brak_instalacji.
    for cmd in (['update'], ['update', '--json'], ['uninstall', '--yes'],
                ['update', '--sprawdz', '--json', '--ref', 'main'], ['update', '--pomocnik', '--raz'],
                ['update', '--nieznana'], ['uninstall', '--all', '--yes'], ['uninstall', '-y'],
                ['uninstall', '--json', '-y'], ['--korzen', '~', 'uninstall', '--yes']):
        yield cmd, {}
    yield ['--korzen', '~', 'uninstall', '--yes'], {'home/program/current.json': b'{}'}
    for cmd in ('dodatki', 'dodatki --wszystkie', 'agent lista', 'agent lista --json', 'local-ai status',
                'komputer status', 'komputer status --json', 'komputer dziennik', 'komputer dziennik 2 --json',
                'komputer pauza', 'komputer wznow', 'telefon status', 'telefon status --json', 'android status',
                'android status --json', 'sesja brak', 'sesja brak silnik', 'sesja brak stan', 'sesja brak terminal',
                'sesja brak skrzynka', 'sesja brak wiedza', 'sesja brak straz', 'sesja brak napraw',
                'oddaj', 'oddaj Michał G\u0301ęś'):
        yield cmd.split(), {}
    for cmd in (['komputer', 'on'], ['komputer', 'on', '--w-tle'], ['komputer', 'off'], ['komputer', 'nieznane'],
                ['sesja', 'op', 'terminal', '--model', 'opus'], ['telefon', 'spis'], ['android', 'off'],
                ['android', 'ekran'], ['local-ai', 'off'], ['wiedza', 'lint'], ['wiedza', 'indeksuj'],
                ['wiedza', 'napraw-huby'], ['wiedza', 'pamiec'], ['wiedza', 'streszczenie'],
                ['komputer', 'okno', 'off'], ['komputer', 'pauza', 'próba', 'bez', 'usługi'],
                ['telefon', 'on', '--phoneuse', 'nie-ma', '--python', 'brak/python'],
                ['telefon', 'off'], ['telefon', 'przydziel', 'jarvo-sklep', 'fb'],
                ['telefon', 'zabierz', 'jarvo-sklep'], ['telefon', 'przydziel', 'jarvo', 'zly;nazwa'],
                ['telefon'], ['android'], ['flota'], ['wiedza'], ['rutyny'], ['agent'], ['local-ai']):
        yield cmd, {}
    yield ['komputer', 'wyczysc', '--tak'], {'root/dane/jarvo/komputer/profil/plik': b'prywatny profil proby'}
    for cmd in (['wiedza', 'kompiluj', '--na-sucho', '--limit', '3'], ['rutyny', 'off'],
                ['panel', 'klucz', '--waznosc', '30m'], ['panel', 'siec', 'on', '--adres', '192.0.2.1'],
                ['panel', 'siec', 'off'], ['panel', 'siec', 'wyloguj'], ['panel', 'siec', 'https', 'on'],
                ['flota', 'stop', 'nie-numer', 'powód']):
        yield cmd, {}
    for cmd in (['dodatki'], ['dodatki', 'brak'], ['dodatki', 'ocr'], ['dodatki', 'dokumenty'],
                ['dodatki', '--wszystkie']):
        yield cmd, {'root/program/current.json': b'{"app":"app"}'}
