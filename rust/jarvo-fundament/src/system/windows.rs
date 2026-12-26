//! Wywołania Win32, z których korzystała biblioteka standardowa Pythona w modułach: krótka nazwa 8.3
//! (`GetShortPathNameW`), małe litery ścieżki (`LCMapStringEx` w `ntpath.normcase`), architektura z rejestru
//! i procesora, katalog bieżący przy szukaniu programu, znacznik dowiązania i junction, usuwanie dowiązania
//! (`os.unlink`), junction (`_winapi.CreateJunction`), podmiana pliku (`os.replace`), blokada pierwszego bajtu pliku
//! (`msvcrt.locking`) i `os.path.realpath`.

use std::ffi::{OsStr, OsString, c_void};
use std::fs::{File, OpenOptions};
use std::io;
use std::mem;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::ptr;

use windows_sys::Win32::Foundation::{ERROR_SUCCESS, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Globalization::{LCMAP_LOWERCASE, LCMapStringEx, LOCALE_NAME_INVARIANT};
use windows_sys::Win32::Storage::FileSystem::{
    DeleteFileW, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_TAG_INFO,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, FileAttributeTagInfo, FindClose, FindFirstFileW, GetFileAttributesExW, GetFileAttributesW,
    GetFileExInfoStandard, GetFileInformationByHandleEx, GetShortPathNameW, INVALID_FILE_ATTRIBUTES,
    LOCKFILE_EXCLUSIVE_LOCK, LOCKFILE_FAIL_IMMEDIATELY, LockFileEx, MOVEFILE_REPLACE_EXISTING, MoveFileExW,
    RemoveDirectoryW, UnlockFileEx, WIN32_FILE_ATTRIBUTE_DATA, WIN32_FIND_DATAW,
};
use windows_sys::Win32::System::Environment::NeedCurrentDirectoryForExePathW;
use windows_sys::Win32::System::IO::{DeviceIoControl, OVERLAPPED};
use windows_sys::Win32::System::Ioctl::FSCTL_SET_REPARSE_POINT;
use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
use windows_sys::Win32::System::SystemInformation::{
    IMAGE_FILE_MACHINE, IMAGE_FILE_MACHINE_AMD64, IMAGE_FILE_MACHINE_ARM64, IMAGE_FILE_MACHINE_ARMNT,
    IMAGE_FILE_MACHINE_I386,
};
use windows_sys::Win32::System::SystemServices::{IO_REPARSE_TAG_MOUNT_POINT, IO_REPARSE_TAG_SYMLINK};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, IsWow64Process2};

use super::{bajty, nt, z_bajtow};

/// Proces powstał w CREATE_SUSPENDED, więc żaden potomek nie może uciec przed przypisaniem do zadania.
pub fn uruchom_w_zadaniu(proces: &std::process::Child) -> io::Result<std::os::windows::io::OwnedHandle> {
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
    };
    use windows_sys::Win32::System::JobObjects::{AssignProcessToJobObject, CreateJobObjectW};
    use windows_sys::Win32::System::Threading::{OpenThread, ResumeThread, THREAD_SUSPEND_RESUME};

    // SAFETY: uchwyty są sprawdzone przed przejęciem własności, wpis ma rozmiar struktury Win32.
    unsafe {
        let job = CreateJobObjectW(ptr::null(), ptr::null());
        if job.is_null() {
            return Err(io::Error::last_os_error());
        }
        let job = OwnedHandle::from_raw_handle(job);
        wynik(AssignProcessToJobObject(job.as_raw_handle(), proces.as_raw_handle()))?;
        let lista = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if lista == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let lista = OwnedHandle::from_raw_handle(lista);
        let mut wpis = THREADENTRY32 {
            dwSize: mem::size_of::<THREADENTRY32>() as u32,
            ..Default::default()
        };
        wynik(Thread32First(lista.as_raw_handle(), &mut wpis))?;
        while wpis.th32OwnerProcessID != proces.id() {
            wpis.dwSize = mem::size_of::<THREADENTRY32>() as u32;
            wynik(Thread32Next(lista.as_raw_handle(), &mut wpis))?;
        }
        let watek = OpenThread(THREAD_SUSPEND_RESUME, 0, wpis.th32ThreadID);
        if watek.is_null() {
            return Err(io::Error::last_os_error());
        }
        let watek = OwnedHandle::from_raw_handle(watek);
        if ResumeThread(watek.as_raw_handle()) == u32::MAX {
            return Err(io::Error::last_os_error());
        }
        Ok(job)
    }
}

/// Chroniona DACL z jedną regułą dla SID bieżącego procesu, niezależnie od zmiennych powłoki.
pub fn chron(p: &Path, katalog: bool) -> io::Result<()> {
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::{
        EXPLICIT_ACCESS_W, SE_FILE_OBJECT, SET_ACCESS, SetEntriesInAclW, SetNamedSecurityInfoW, TRUSTEE_IS_SID,
        TRUSTEE_IS_USER,
    };
    use windows_sys::Win32::Security::{
        DACL_SECURITY_INFORMATION, GetTokenInformation, PROTECTED_DACL_SECURITY_INFORMATION,
        SUB_CONTAINERS_AND_OBJECTS_INHERIT, TOKEN_QUERY, TOKEN_USER, TokenUser,
    };
    use windows_sys::Win32::Storage::FileSystem::FILE_ALL_ACCESS;
    use windows_sys::Win32::System::Threading::OpenProcessToken;

    // SAFETY: token, bufor słów wyrównany dla TOKEN_USER i SID żyją do końca ustawiania ACL.
    unsafe {
        let mut token = ptr::null_mut();
        wynik(OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token))?;
        let token = OwnedHandle::from_raw_handle(token);
        let mut n = 0;
        GetTokenInformation(token.as_raw_handle(), TokenUser, ptr::null_mut(), 0, &mut n);
        let mut bufor = vec![0usize; (n as usize).div_ceil(mem::size_of::<usize>())];
        let dane = bufor.as_mut_ptr().cast();
        wynik(GetTokenInformation(token.as_raw_handle(), TokenUser, dane, n, &mut n))?;
        let mut wpis = EXPLICIT_ACCESS_W {
            grfAccessMode: SET_ACCESS,
            grfAccessPermissions: FILE_ALL_ACCESS,
            grfInheritance: if katalog { SUB_CONTAINERS_AND_OBJECTS_INHERIT } else { 0 },
            ..Default::default()
        };
        wpis.Trustee.TrusteeForm = TRUSTEE_IS_SID;
        wpis.Trustee.TrusteeType = TRUSTEE_IS_USER;
        wpis.Trustee.ptstrName = (*dane.cast::<TOKEN_USER>()).User.Sid.cast();
        let mut acl = ptr::null_mut();
        let kod = SetEntriesInAclW(1, &wpis, ptr::null(), &mut acl);
        if kod != ERROR_SUCCESS {
            return Err(io::Error::from_raw_os_error(kod as i32));
        }
        let kod = SetNamedSecurityInfoW(
            szeroki(p.as_os_str()).as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            ptr::null_mut(),
            ptr::null_mut(),
            acl,
            ptr::null(),
        );
        LocalFree(acl.cast());
        if kod == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(io::Error::from_raw_os_error(kod as i32))
        }
    }
}

/// Odpowiednik os.stat lub os.lstat. Stabilny Rust nie udostępnia jeszcze MetadataExt::file_index.
pub fn informacje_pliku(
    p: &Path,
    podazaj: bool,
) -> io::Result<windows_sys::Win32::Storage::FileSystem::BY_HANDLE_FILE_INFORMATION> {
    use windows_sys::Win32::Storage::FileSystem::{BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle};
    let mut flagi = FILE_FLAG_BACKUP_SEMANTICS;
    if !podazaj {
        flagi |= FILE_FLAG_OPEN_REPARSE_POINT;
    }
    let plik = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .custom_flags(flagi)
        .open(p)?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: uchwyt pozostaje otwarty do końca odczytu, info jest zapisywalną strukturą wyniku.
    wynik(unsafe { GetFileInformationByHandle(plik.as_raw_handle(), &mut info) })?;
    Ok(info)
}

pub fn zloz_u64(hi: u32, lo: u32) -> u64 {
    (u64::from(hi) << 32) | u64::from(lo)
}

/// Zmienia tylko atrybut odczytu na otwartym wpisie, bez ponownego rozwiązywania ścieżki.
pub(crate) fn zdejmij_tylko_odczyt(plik: &File) -> io::Result<()> {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_READONLY, FILE_BASIC_INFO, FileBasicInfo, SetFileInformationByHandle,
    };
    let atrybuty = plik.metadata()?.file_attributes();
    if atrybuty & FILE_ATTRIBUTE_READONLY == 0 {
        return Ok(());
    }
    let pozostale = atrybuty & !FILE_ATTRIBUTE_READONLY;
    // Zero oznaczałoby „nie zmieniaj atrybutów”. Zerowe czasy pozostają bez zmian.
    let info = FILE_BASIC_INFO {
        FileAttributes: if pozostale == 0 {
            FILE_ATTRIBUTE_NORMAL
        } else {
            pozostale
        },
        ..Default::default()
    };
    // SAFETY: otwarty uchwyt, wskaźnik i rozmiar odpowiadają klasie FileBasicInfo.
    wynik(unsafe {
        SetFileInformationByHandle(
            plik.as_raw_handle(),
            FileBasicInfo,
            (&info as *const FILE_BASIC_INFO).cast(),
            mem::size_of::<FILE_BASIC_INFO>() as u32,
        )
    })
}

pub fn ustaw_zapisywalne(p: &Path) -> io::Result<()> {
    use windows_sys::Win32::Storage::FileSystem::FILE_WRITE_ATTRIBUTES;
    let plik = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES | FILE_WRITE_ATTRIBUTES)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(p)?;
    zdejmij_tylko_odczyt(&plik)
}

/// Napis szeroki zakończony zerem.
fn szeroki(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(Some(0)).collect()
}

fn wynik(ok: i32) -> io::Result<()> {
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// Krótka nazwa 8.3 istniejącej ścieżki (`GetShortPathNameW`); `None`, gdy system jej nie podał.
pub(crate) fn krotka_nazwa(p: &Path) -> Option<PathBuf> {
    let w = szeroki(p.as_os_str());
    let mut bufor = vec![0u16; 32768];
    // SAFETY: `w` kończy się zerem, `bufor` ma długość podaną funkcji.
    let n = unsafe { GetShortPathNameW(w.as_ptr(), bufor.as_mut_ptr(), bufor.len() as u32) } as usize;
    (0 < n && n < bufor.len()).then(|| PathBuf::from(OsString::from_wide(&bufor[..n])))
}

/// `ntpath.normcase`: `/` na `\` i małe litery niezależne od języka (`LCMapStringEx`, `LOCALE_NAME_INVARIANT`).
pub(crate) fn normcase(s: &OsStr) -> OsString {
    let zrodlo: Vec<u16> = s
        .encode_wide()
        .map(|z| if z == u16::from(b'/') { u16::from(b'\\') } else { z })
        .collect();
    if zrodlo.is_empty() {
        return OsString::new();
    }
    let mapuj = |cel: *mut u16, dlugosc: i32| {
        // SAFETY: `zrodlo` ma podaną długość, `cel` jest pusty (pytanie o rozmiar) albo ma `dlugosc` miejsc.
        unsafe {
            LCMapStringEx(
                LOCALE_NAME_INVARIANT,
                LCMAP_LOWERCASE,
                zrodlo.as_ptr(),
                zrodlo.len() as i32,
                cel,
                dlugosc,
                ptr::null(),
                ptr::null(),
                0,
            )
        }
    };
    let n = mapuj(ptr::null_mut(), 0);
    let mut cel = vec![0u16; n.max(0) as usize];
    let m = if n > 0 { mapuj(cel.as_mut_ptr(), n) } else { 0 };
    if m <= 0 {
        // LCMapStringEx nie zawodzi dla poprawnych napisów; wtedy chociaż małe litery ASCII
        return OsString::from_wide(
            &zrodlo
                .iter()
                .map(|&z| {
                    if z < 128 {
                        u16::from((z as u8).to_ascii_lowercase())
                    } else {
                        z
                    }
                })
                .collect::<Vec<_>>(),
        );
    }
    cel.truncate(m as usize);
    OsString::from_wide(&cel)
}

/// Wartość `nazwa` z `HKLM\<klucz>` (napis REG_SZ), `None` przy błędzie albo pustej wartości.
pub(crate) fn wartosc_rejestru(klucz: &str, nazwa: &str) -> Option<String> {
    let klucz = szeroki(OsStr::new(klucz));
    let nazwa = szeroki(OsStr::new(nazwa));
    let mut rozmiar: u32 = 0;
    // SAFETY: napisy zakończone zerem; pierwsze wywołanie tylko pyta o rozmiar.
    let kod = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            klucz.as_ptr(),
            nazwa.as_ptr(),
            RRF_RT_REG_SZ,
            ptr::null_mut(),
            ptr::null_mut(),
            &mut rozmiar,
        )
    };
    if kod != ERROR_SUCCESS || rozmiar == 0 {
        return None;
    }
    let mut bufor = vec![0u16; (rozmiar as usize).div_ceil(2)];
    let mut rozmiar = (bufor.len() * 2) as u32;
    // SAFETY: `bufor` ma `rozmiar` bajtów.
    let kod = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            klucz.as_ptr(),
            nazwa.as_ptr(),
            RRF_RT_REG_SZ,
            ptr::null_mut(),
            bufor.as_mut_ptr().cast::<c_void>(),
            &mut rozmiar,
        )
    };
    if kod != ERROR_SUCCESS {
        return None;
    }
    bufor.truncate((rozmiar as usize / 2).min(bufor.len()));
    let tekst = String::from_utf16_lossy(&bufor);
    let tekst = tekst.trim_end_matches('\0');
    (!tekst.is_empty()).then(|| tekst.to_owned())
}

/// Architektura procesora komputera (nie procesu w emulacji), jak `platform.machine()` z zapytania WMI.
pub(crate) fn maszyna_natywna() -> Option<&'static str> {
    let mut proces: IMAGE_FILE_MACHINE = 0;
    let mut natywna: IMAGE_FILE_MACHINE = 0;
    // SAFETY: uchwyt bieżącego procesu i dwa wskaźniki na zmienne lokalne.
    let ok = unsafe { IsWow64Process2(GetCurrentProcess(), &mut proces, &mut natywna) };
    if ok == 0 {
        return None;
    }
    match natywna {
        IMAGE_FILE_MACHINE_AMD64 => Some("AMD64"),
        IMAGE_FILE_MACHINE_ARM64 => Some("ARM64"),
        IMAGE_FILE_MACHINE_I386 => Some("x86"),
        IMAGE_FILE_MACHINE_ARMNT => Some("ARM"),
        _ => None,
    }
}

/// `NeedCurrentDirectoryForExePathW`: czy szukać programu także w katalogu bieżącym (bez zmiennej
/// `NoDefaultCurrentDirectoryInExePath`).
pub(crate) fn szukaj_w_biezacym(program: &OsStr) -> bool {
    let w = szeroki(program);
    // SAFETY: napis zakończony zerem.
    unsafe { NeedCurrentDirectoryForExePathW(w.as_ptr()) != 0 }
}

fn wpis_katalogu(p: &Path) -> io::Result<WIN32_FIND_DATAW> {
    let w = szeroki(p.as_os_str());
    let mut dane = WIN32_FIND_DATAW::default();
    // SAFETY: napis zakończony zerem, `dane` to struktura podana funkcji.
    let uchwyt: HANDLE = unsafe { FindFirstFileW(w.as_ptr(), &mut dane) };
    if uchwyt == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: uchwyt z FindFirstFileW, zamykany raz.
    unsafe { FindClose(uchwyt) };
    Ok(dane)
}

/// Znacznik punktu ponownej analizy samego wpisu (jak `os.lstat(p).st_reparse_tag`): 0 dla zwykłego pliku,
/// `None`, gdy wpisu nie ma.
pub(crate) fn znacznik_reparse(p: &Path) -> Option<u32> {
    let plik = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(p);
    let Ok(plik) = plik else {
        // jak os.lstat: bez dostępu do uchwytu dane z wpisu katalogu
        let dane = wpis_katalogu(p).ok()?;
        return Some(if dane.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            dane.dwReserved0
        } else {
            0
        });
    };
    let mut info = FILE_ATTRIBUTE_TAG_INFO {
        FileAttributes: 0,
        ReparseTag: 0,
    };
    // SAFETY: otwarty uchwyt, struktura o rozmiarze podanym funkcji.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            plik.as_raw_handle(),
            FileAttributeTagInfo,
            (&mut info as *mut FILE_ATTRIBUTE_TAG_INFO).cast::<c_void>(),
            mem::size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
        )
    };
    if ok == 0 {
        return None;
    }
    Some(if info.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        info.ReparseTag
    } else {
        0
    })
}

/// `os.path.islink`: dowiązanie symboliczne (nie junction).
pub fn jest_symlinkiem(p: &Path) -> bool {
    znacznik_reparse(p) == Some(IO_REPARSE_TAG_SYMLINK)
}

/// `os.path.isjunction`.
pub(crate) fn jest_junction(p: &Path) -> bool {
    znacznik_reparse(p) == Some(IO_REPARSE_TAG_MOUNT_POINT)
}

/// `os.unlink` z Pythona: dowiązanie albo junction do katalogu przez `RemoveDirectoryW`, reszta `DeleteFileW`.
pub(crate) fn usun_plik(p: &Path) -> io::Result<()> {
    let w = szeroki(p.as_os_str());
    // SAFETY: zera to poprawna wartość tej struktury z liczb.
    let mut info: WIN32_FILE_ATTRIBUTE_DATA = unsafe { mem::zeroed() };
    // SAFETY: napis zakończony zerem, struktura dla GetFileExInfoStandard.
    let jest = unsafe {
        GetFileAttributesExW(
            w.as_ptr(),
            GetFileExInfoStandard,
            (&mut info as *mut WIN32_FILE_ATTRIBUTE_DATA).cast::<c_void>(),
        )
    } != 0;
    let katalog = info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0;
    let reparse = info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0;
    let dowiazanie_katalogu = jest
        && katalog
        && reparse
        && wpis_katalogu(p)
            .is_ok_and(|d| d.dwReserved0 == IO_REPARSE_TAG_SYMLINK || d.dwReserved0 == IO_REPARSE_TAG_MOUNT_POINT);
    // SAFETY: napis zakończony zerem.
    wynik(unsafe {
        if dowiazanie_katalogu {
            RemoveDirectoryW(w.as_ptr())
        } else {
            DeleteFileW(w.as_ptr())
        }
    })
}

/// `os.replace`: `MoveFileExW` z `MOVEFILE_REPLACE_EXISTING`.
pub fn zamien(z: &Path, na: &Path) -> io::Result<()> {
    let (z, na) = (szeroki(z.as_os_str()), szeroki(na.as_os_str()));
    // SAFETY: napisy zakończone zerem.
    wynik(unsafe { MoveFileExW(z.as_ptr(), na.as_ptr(), MOVEFILE_REPLACE_EXISTING) })
}

/// `_winapi.CreateJunction(cel, link)`: katalog `link` z punktem montowania na pełną ścieżkę `cel`.
pub fn utworz_junction(cel: &Path, link: &Path) -> io::Result<()> {
    let cel_w = szeroki(cel.as_os_str());
    // SAFETY: napis zakończony zerem.
    if unsafe { GetFileAttributesW(cel_w.as_ptr()) } == INVALID_FILE_ATTRIBUTES {
        return Err(io::Error::last_os_error());
    }
    // REPARSE_DATA_BUFFER punktu montowania: znacznik, długość danych, zarezerwowane, potem przesunięcia i długości
    // (w bajtach) nazwy zastępczej `\??\<pełna ścieżka>` i nazwy do wyświetlenia, obie zakończone zerem
    let pelny: Vec<u16> = std::path::absolute(cel)?.as_os_str().encode_wide().collect();
    let zastepczy: Vec<u16> = "\\??\\".encode_utf16().chain(pelny.iter().copied()).collect();
    let bajtow = |znakow: usize| u16::try_from(znakow * 2).map_err(|_| io::Error::from_raw_os_error(206));
    let mut sciezki = zastepczy.clone();
    sciezki.push(0);
    sciezki.extend_from_slice(&pelny);
    sciezki.push(0);
    let pola: [u16; 6] = [
        bajtow(4 + sciezki.len())?,
        0,
        0,
        bajtow(zastepczy.len())?,
        bajtow(zastepczy.len() + 1)?,
        bajtow(pelny.len())?,
    ];
    let mut bufor: Vec<u8> = IO_REPARSE_TAG_MOUNT_POINT.to_le_bytes().to_vec();
    for z in pola.into_iter().chain(sciezki) {
        bufor.extend_from_slice(&z.to_le_bytes());
    }
    std::fs::create_dir(link)?;
    let katalog = OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(link)?;
    let mut zwrocone: u32 = 0;
    // SAFETY: otwarty uchwyt katalogu, bufor REPARSE_DATA_BUFFER o podanej długości, bez bufora wyjścia.
    wynik(unsafe {
        DeviceIoControl(
            katalog.as_raw_handle(),
            FSCTL_SET_REPARSE_POINT,
            bufor.as_ptr().cast::<c_void>(),
            bufor.len() as u32,
            ptr::null_mut(),
            0,
            &mut zwrocone,
            ptr::null_mut(),
        )
    })
}

fn nakladka() -> OVERLAPPED {
    // pierwszy bajt pliku, jak msvcrt.locking po f.seek(0)
    OVERLAPPED::default()
}

/// Próba blokady pierwszego bajtu pliku (jak `msvcrt.locking(fd, LK_NBLCK, 1)` po `seek(0)`).
pub(crate) fn zablokuj(plik: &File) -> io::Result<()> {
    let mut o = nakladka();
    // SAFETY: otwarty uchwyt pliku, struktura OVERLAPPED z przesunięciem 0.
    wynik(unsafe {
        LockFileEx(
            plik.as_raw_handle(),
            LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY,
            0,
            1,
            0,
            &mut o,
        )
    })
}

/// Zwolnienie blokady pierwszego bajtu (`msvcrt.locking(fd, LK_UNLCK, 1)`).
pub(crate) fn odblokuj(plik: &File) -> io::Result<()> {
    let mut o = nakladka();
    // SAFETY: otwarty uchwyt pliku, struktura OVERLAPPED z przesunięciem 0.
    wynik(unsafe { UnlockFileEx(plik.as_raw_handle(), 0, 1, 0, &mut o) })
}

// ---------------------------------------------------------------- os.path.realpath (ntpath, strict=False)

fn kod(e: &io::Error) -> Option<i32> {
    e.raw_os_error()
}

fn z_bajtow_sciezki(b: Vec<u8>) -> PathBuf {
    PathBuf::from(z_bajtow(b))
}

/// `nt._getfinalpathname`: pełna ścieżka po rozwiązaniu dowiązań (`\\?\…`).
fn sciezka_koncowa(p: &[u8]) -> io::Result<Vec<u8>> {
    let p = z_bajtow_sciezki(p.to_vec());
    Ok(bajty(std::fs::canonicalize(&p)?.as_os_str()).to_vec())
}

/// `ntpath._readlink_deep`.
fn czytaj_dowiazania(mut sciezka: Vec<u8>) -> io::Result<Vec<u8>> {
    const DOZWOLONE: [i32; 12] = [1, 2, 3, 5, 21, 32, 50, 67, 87, 4390, 4392, 4393];
    let mut widziane = std::collections::HashSet::new();
    while widziane.insert(bajty(&normcase(&z_bajtow(sciezka.clone()))).to_vec()) {
        let stara = sciezka.clone();
        sciezka = match std::fs::read_link(z_bajtow_sciezki(stara.clone())) {
            Ok(cel) => bajty(cel.as_os_str()).to_vec(),
            // inny punkt ponownej analizy niż dowiązanie (ValueError w Pythonie) albo dozwolony błąd: koniec
            Err(e) if kod(&e).is_none_or(|k| DOZWOLONE.contains(&k)) => break,
            Err(e) => return Err(e),
        };
        if nt::isabs(&sciezka) {
            continue;
        }
        // cel względny: tylko dowiązanie symboliczne wiadomo, wobec czego rozwiązać
        if !jest_symlinkiem(&z_bajtow_sciezki(stara.clone())) {
            sciezka = stara;
            break;
        }
        let mut katalog = nt::split(&stara).0;
        match sciezka_koncowa(&katalog) {
            Ok(k) => katalog = k,
            Err(e) => match kod(&e) {
                Some(k) if DOZWOLONE.contains(&k) => {}
                Some(_) => return Err(e),
                None => break,
            },
        }
        sciezka = nt::normpath(&nt::join(&katalog, &sciezka));
    }
    Ok(sciezka)
}

/// `ntpath._getfinalpathname_nonstrict`: tyle ścieżki, ile da się rozwiązać, i reszta doklejona.
fn sciezka_koncowa_luzna(mut sciezka: Vec<u8>) -> io::Result<Vec<u8>> {
    const DOZWOLONE: [i32; 16] = [1, 2, 3, 5, 21, 32, 50, 53, 65, 67, 87, 123, 161, 1005, 1920, 1921];
    let dolacz = |s: &[u8], ogon: &[u8]| -> Vec<u8> {
        if s.last() == Some(&b'\\') || ogon.is_empty() {
            [s, ogon].concat()
        } else {
            [s, b"\\", ogon].concat()
        }
    };
    let mut ogon: Vec<u8> = Vec::new();
    while !sciezka.is_empty() {
        let blad = match sciezka_koncowa(&sciezka) {
            Ok(k) => return Ok(dolacz(&k, &ogon)),
            Err(e) => e,
        };
        let numer = kod(&blad);
        if !numer.is_some_and(|k| DOZWOLONE.contains(&k)) {
            return Err(blad);
        }
        if let Ok(nowa) = czytaj_dowiazania(sciezka.clone())
            && nowa != sciezka
        {
            return Ok(dolacz(&nowa, &ogon));
        }
        let (glowa, nazwa) = if numer.is_some_and(|k| [1, 5, 32, 50, 87, 1920, 1921].contains(&k)) {
            match wpis_katalogu(&z_bajtow_sciezki(sciezka.clone())) {
                Ok(dane) => {
                    let n = dane
                        .cFileName
                        .iter()
                        .position(|&z| z == 0)
                        .unwrap_or(dane.cFileName.len());
                    let nazwa = bajty(&OsString::from_wide(&dane.cFileName[..n])).to_vec();
                    (nt::split(&sciezka).0, nazwa)
                }
                Err(_) => nt::split(&sciezka),
            }
        } else {
            nt::split(&sciezka)
        };
        if !glowa.is_empty() && nazwa.is_empty() {
            return Ok([glowa, ogon].concat());
        }
        ogon = dolacz(&nazwa, &ogon);
        sciezka = glowa;
    }
    Ok(ogon)
}

/// `os.path.realpath(p)` (strict=False) z `ntpath` Pythona 3.13.
pub(crate) fn realpath(p: &OsStr) -> io::Result<PathBuf> {
    const PREFIKS: &[u8] = b"\\\\?\\";
    const PREFIKS_UNC: &[u8] = b"\\\\?\\UNC\\";
    let mut sciezka = nt::normpath(bajty(p));
    if bajty(&normcase(&z_bajtow(sciezka.clone()))) == b"nul" {
        return Ok(PathBuf::from("\\\\.\\NUL"));
    }
    let mial_prefiks = sciezka.starts_with(PREFIKS);
    if !mial_prefiks && !nt::isabs(&sciezka) {
        sciezka = bajty(super::abspath(&z_bajtow(sciezka))?.as_os_str()).to_vec();
    }
    let (mut sciezka, blad_poczatkowy) = match sciezka_koncowa(&sciezka) {
        Ok(k) => (k, None),
        // znak NUL w ścieżce (ValueError w Pythonie): ścieżka bezwzględna bez zmian
        Err(e) if kod(&e).is_none() => (nt::normpath(&sciezka), None),
        Err(e) => (sciezka_koncowa_luzna(sciezka)?, kod(&e)),
    };
    if !mial_prefiks && sciezka.starts_with(PREFIKS) {
        let krotsza = if sciezka.starts_with(PREFIKS_UNC) {
            Some([&b"\\\\"[..], &sciezka[PREFIKS_UNC.len()..]].concat())
        } else if sciezka.get(PREFIKS.len() + 1..PREFIKS.len() + 3) == Some(&b":\\"[..]) {
            Some(sciezka[PREFIKS.len()..].to_vec())
        } else {
            None
        };
        if let Some(krotsza) = krotsza {
            match sciezka_koncowa(&krotsza) {
                Ok(k) if k == sciezka => sciezka = krotsza,
                Ok(_) => {}
                Err(e) if kod(&e).is_some() && kod(&e) == blad_poczatkowy => sciezka = krotsza,
                Err(_) => {}
            }
        }
    }
    Ok(z_bajtow_sciezki(sciezka))
}
