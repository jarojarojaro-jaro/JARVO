//! Usuwanie drzewa z możliwością przerwania i bez przechodzenia przez dowiązania.

use std::fs::{self, File};
use std::io;
use std::path::Path;

use crate::{Blad, system};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Prawa {
    Zachowaj,
    /// Archiwa narzędzi na Windows zawierają pliki z atrybutem tylko do odczytu.
    Archiwum,
}

/// Jak `shutil.rmtree`: odmawia dla symlinku podanego jako korzeń. Wewnątrz usuwa sam wpis.
pub fn usun_drzewo<E: From<Blad>>(
    p: &Path,
    prawa: Prawa,
    przerwanie: &mut dyn FnMut() -> Result<(), E>,
) -> Result<(), E> {
    let p = system::pathlib(p.as_os_str());
    usun(&p, None, prawa, przerwanie)
}

fn usun<E: From<Blad>>(
    p: &Path,
    rodzic: Option<&File>,
    prawa: Prawa,
    przerwanie: &mut dyn FnMut() -> Result<(), E>,
) -> Result<(), E> {
    przerwanie()?;
    let blad = |e| Blad::systemu(e, p);
    let meta = fs::symlink_metadata(p).map_err(blad)?;
    let wpis = os::Wpis::nowy(rodzic, p).map_err(blad)?;
    if os::dowiazanie(&meta) {
        #[cfg(windows)]
        let symlink = system::windows::jest_symlinkiem(p);
        #[cfg(unix)]
        let symlink = true;
        if rodzic.is_none() && symlink {
            let e = io::Error::other("Cannot call rmtree on a symbolic link");
            return Err(Blad::bez_sciezki(e).into());
        }
        wpis.odlacz(&meta, Prawa::Zachowaj).map_err(blad)?;
        return Ok(());
    }
    if meta.is_dir() {
        let katalog = wpis.otworz_katalog().map_err(blad)?;
        for dziecko in fs::read_dir(p).map_err(blad)? {
            let dziecko = dziecko.map_err(blad)?;
            usun(&dziecko.path(), Some(&katalog), prawa, przerwanie)?;
        }
        przerwanie()?;
    } else if rodzic.is_none() {
        // Zachowaj systemowy błąd scandir dla pliku podanego jako korzeń.
        return fs::read_dir(p).map(drop).map_err(blad).map_err(E::from);
    }
    wpis.odlacz(&meta, prawa).map_err(blad)?;
    Ok(())
}

#[cfg(unix)]
mod os {
    use super::*;
    use std::ffi::CString;
    use std::os::fd::{AsRawFd, FromRawFd, RawFd};
    use std::os::unix::ffi::OsStrExt;

    pub(super) fn dowiazanie(meta: &fs::Metadata) -> bool {
        meta.is_symlink()
    }

    // W trakcie obsługi sygnału ktoś może podmienić katalog na link. Otwieranie i usuwanie
    // dzieci odbywa się względem uchwytu rodzica, nigdy przez ponowne rozwiązanie jego ścieżki.
    pub(super) struct Wpis {
        fd: RawFd,
        nazwa: CString,
    }

    impl Wpis {
        pub(super) fn nowy(rodzic: Option<&File>, p: &Path) -> io::Result<Self> {
            let (fd, nazwa) = match rodzic {
                Some(k) => (k.as_raw_fd(), p.file_name().expect("wpis read_dir")),
                None => (libc::AT_FDCWD, p.as_os_str()),
            };
            Ok(Self {
                fd,
                nazwa: CString::new(nazwa.as_bytes())?,
            })
        }

        pub(super) fn otworz_katalog(&self) -> io::Result<File> {
            let flagi = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
            // SAFETY: nazwa zakończona zerem, bez O_CREAT, rodzic żyje przez cały obchód.
            let fd = unsafe { libc::openat(self.fd, self.nazwa.as_ptr(), flagi) };
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: openat przekazał nam własny otwarty deskryptor.
            Ok(unsafe { File::from_raw_fd(fd) })
        }

        pub(super) fn odlacz(&self, meta: &fs::Metadata, _: Prawa) -> io::Result<()> {
            let flagi = if meta.is_dir() { libc::AT_REMOVEDIR } else { 0 };
            // SAFETY: nazwa zakończona zerem, deskryptor pożyczony od otwartego rodzica.
            if unsafe { libc::unlinkat(self.fd, self.nazwa.as_ptr(), flagi) } == 0 {
                Ok(())
            } else {
                Err(io::Error::last_os_error())
            }
        }
    }
}

#[cfg(windows)]
mod os {
    use super::*;
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_WRITE_ATTRIBUTES,
    };

    pub(super) fn dowiazanie(meta: &fs::Metadata) -> bool {
        meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }

    pub(super) struct Wpis<'a>(&'a Path);

    impl<'a> Wpis<'a> {
        pub(super) fn nowy(_: Option<&File>, p: &'a Path) -> io::Result<Self> {
            Ok(Self(p))
        }

        fn otworz(&self, dostep: u32) -> io::Result<File> {
            // Bez FILE_SHARE_DELETE katalog nie może zostać podmieniony w trakcie obchodzenia dzieci.
            let plik = fs::OpenOptions::new()
                .access_mode(dostep)
                .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
                .open(self.0)?;
            if dowiazanie(&plik.metadata()?) {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            Ok(plik)
        }

        pub(super) fn otworz_katalog(&self) -> io::Result<File> {
            self.otworz(FILE_READ_ATTRIBUTES)
        }

        pub(super) fn odlacz(&self, meta: &fs::Metadata, prawa: Prawa) -> io::Result<()> {
            // Atrybut katalogu ma też junction i zerwany symlink katalogowy.
            let usun = || {
                if meta.file_attributes() & FILE_ATTRIBUTE_DIRECTORY != 0 {
                    fs::remove_dir(self.0)
                } else {
                    fs::remove_file(self.0)
                }
            };
            let Err(e) = usun() else {
                return Ok(());
            };
            let chroniony = meta.permissions().readonly() && e.kind() == io::ErrorKind::PermissionDenied;
            if prawa != Prawa::Archiwum || !chroniony {
                return Err(e);
            }
            let plik = self.otworz(FILE_READ_ATTRIBUTES | FILE_WRITE_ATTRIBUTES)?;
            crate::system::windows::zdejmij_tylko_odczyt(&plik)?;
            drop(plik);
            usun()
        }
    }
}

#[cfg(test)]
mod testy {
    use super::*;
    use crate::testowe::Katalog;

    #[test]
    fn usuwanie_pomija_cel_dowiazania_katalogu_lub_junction() {
        let t = Katalog::nowy();
        let cel = t.sciezka().join("cel");
        let drzewo = t.sciezka().join("drzewo");
        fs::create_dir(&cel).unwrap();
        fs::write(cel.join("dane"), b"poza").unwrap();
        fs::create_dir(&drzewo).unwrap();
        crate::przenosne::ustaw_dowiazanie(&drzewo.join("link"), &cel).unwrap();
        usun_drzewo::<Blad>(&drzewo, Prawa::Archiwum, &mut || Ok(())).unwrap();
        assert!(!drzewo.exists());
        assert_eq!(fs::read(cel.join("dane")).unwrap(), b"poza");
    }

    #[cfg(windows)]
    #[test]
    fn archiwum_usuwa_katalog_i_plik_tylko_do_odczytu() {
        let t = Katalog::nowy();
        let drzewo = t.sciezka().join("drzewo");
        let katalog = drzewo.join("katalog");
        fs::create_dir_all(&katalog).unwrap();
        fs::write(katalog.join("plik"), b"x").unwrap();
        for p in [katalog.join("plik"), katalog.clone()] {
            let mut prawa = fs::metadata(&p).unwrap().permissions();
            prawa.set_readonly(true);
            fs::set_permissions(&p, prawa).unwrap();
        }
        usun_drzewo::<Blad>(&drzewo, Prawa::Archiwum, &mut || Ok(())).unwrap();
        assert!(!drzewo.exists());
    }

    #[cfg(unix)]
    #[test]
    fn podmiana_otwartego_katalogu_nie_przekierowuje_usuwania() {
        let t = Katalog::nowy();
        let cel = t.sciezka().join("cel");
        let drzewo = t.sciezka().join("drzewo");
        let stary = t.sciezka().join("stary");
        for katalog in [&cel, &drzewo] {
            fs::create_dir(katalog).unwrap();
            fs::write(katalog.join("dane"), b"x").unwrap();
        }
        let mut krok = 0;
        let wynik = usun_drzewo::<Blad>(&drzewo, Prawa::Archiwum, &mut || {
            krok += 1;
            if krok == 2 {
                fs::rename(&drzewo, &stary).unwrap();
                std::os::unix::fs::symlink(&cel, &drzewo).unwrap();
            }
            Ok(())
        });
        assert!(wynik.is_err());
        assert!(drzewo.is_symlink());
        assert_eq!(fs::read(cel.join("dane")).unwrap(), b"x");
    }
}
