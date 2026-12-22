//! Dowiązania ścieżek testowych do stałych katalogów sterownika w próbie.

use std::path::{Path, PathBuf};

use super::most::BladProby;

fn usun_dowiazanie(p: &Path) {
    match std::fs::symlink_metadata(p) {
        Ok(meta) if meta.file_type().is_symlink() || meta.is_file() => {
            let _ = std::fs::remove_file(p);
        }
        Ok(meta) if meta.is_dir() => {
            let _ = std::fs::remove_dir(p);
        }
        Ok(_) => {
            let _ = std::fs::remove_file(p);
        }
        Err(_) => {}
    }
}

fn ustaw_dowiazanie(link: &Path, cel: &Path, katalog: bool) -> Result<(), BladProby> {
    usun_dowiazanie(link);
    #[cfg(unix)]
    {
        let _ = katalog;
        std::os::unix::fs::symlink(cel, link)
            .map_err(|e| BladProby::nowy("OSError", e.to_string()))
    }
    #[cfg(windows)]
    {
        let wynik = if katalog {
            std::os::windows::fs::symlink_dir(cel, link)
        } else {
            std::os::windows::fs::symlink_file(cel, link)
        };
        wynik.map_err(|e| BladProby::nowy("OSError", e.to_string()))
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (link, cel, katalog);
        Err(BladProby::nowy(
            "OSError",
            "dowiązania testowe nie są wspierane na tej platformie",
        ))
    }
}

pub(crate) fn utworz_katalog(p: &Path) -> Result<(), BladProby> {
    std::fs::create_dir_all(p).map_err(|e| BladProby::nowy("OSError", e.to_string()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

pub(crate) fn ustaw_katalog(link: &Path, cel: &Path) -> Result<(), BladProby> {
    std::fs::create_dir_all(cel).map_err(|e| BladProby::nowy("OSError", e.to_string()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(cel, std::fs::Permissions::from_mode(0o700));
    }
    ustaw_dowiazanie(link, cel, true)
}

pub(crate) fn ustaw_plik(link: &Path, cel: &Path) -> Result<(), BladProby> {
    ustaw_dowiazanie(link, cel, false)
}

pub(crate) struct SciezkiTestowe {
    pub(crate) katalog: PathBuf,
    pub(crate) sejf_kart: PathBuf,
    pub(crate) sejf_hasel: PathBuf,
    pub(crate) strona_testowa: PathBuf,
    pub(crate) gmail_3ds: PathBuf,
    pub(crate) puste: PathBuf,
}

impl SciezkiTestowe {
    pub(crate) fn nowy(
        root: &Path,
        id: u64,
        sejf_kart: Option<&Path>,
        sejf_hasel: Option<&Path>,
        strona_testowa: Option<&Path>,
    ) -> Result<Self, BladProby> {
        let katalog = root.join(format!("sterownik-{id}"));
        utworz_katalog(&katalog)?;
        let puste = katalog.join("puste");
        utworz_katalog(&puste)?;
        let puste_kart = puste.join("kart");
        let puste_hasel = puste.join("hasla");
        let puste_strona = puste.join("strona");
        utworz_katalog(&puste_kart)?;
        utworz_katalog(&puste_hasel)?;
        utworz_katalog(&puste_strona)?;
        let s = Self {
            katalog: katalog.clone(),
            sejf_kart: katalog.join("sejf_kart"),
            sejf_hasel: katalog.join("sejf_hasel"),
            strona_testowa: katalog.join("strona_testowa"),
            gmail_3ds: katalog.join("gmail-3ds.json"),
            puste,
        };
        s.ustaw("sejf_kart", sejf_kart)?;
        s.ustaw("sejf_hasel", sejf_hasel)?;
        s.ustaw("strona_testowa", strona_testowa)?;
        Ok(s)
    }

    pub(crate) fn ustaw(&self, pole: &str, cel: Option<&Path>) -> Result<(), BladProby> {
        let puste = self.puste.clone();
        match pole {
            "sejf_kart" => {
                let target = match cel {
                    Some(p) => {
                        std::fs::create_dir_all(p)
                            .map_err(|e| BladProby::nowy("OSError", e.to_string()))?;
                        p.to_path_buf()
                    }
                    None => puste.join("kart"),
                };
                ustaw_katalog(&self.sejf_kart, &target)?;
                let gmail = target
                    .parent()
                    .map(|p| p.join("gmail-3ds.json"))
                    .unwrap_or_else(|| puste.join("gmail-3ds.json"));
                let _ = ustaw_plik(&self.gmail_3ds, &gmail);
                Ok(())
            }
            "sejf_hasel" => {
                let target = match cel {
                    Some(p) => p.to_path_buf(),
                    None => puste.join("hasla"),
                };
                ustaw_katalog(&self.sejf_hasel, &target)
            }
            "strona_testowa" => {
                let target = match cel {
                    Some(p) => {
                        std::fs::create_dir_all(p)
                            .map_err(|e| BladProby::nowy("OSError", e.to_string()))?;
                        p.to_path_buf()
                    }
                    None => puste.join("strona"),
                };
                ustaw_katalog(&self.strona_testowa, &target)
            }
            _ => Err(BladProby::nowy("ValueError", format!("nieznane pole ścieżki: {pole}"))),
        }
    }
}
