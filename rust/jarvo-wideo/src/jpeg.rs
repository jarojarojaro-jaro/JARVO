//! Kodowanie JPEG zgodne z Pillow (`save(quality=...)`): tymczasowo przez ffmpeg (do zamiany na libjpeg).

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use jarvo_rdzen::Blad;

use crate::bledy::{BladSkryptu, traceback};
use crate::edytor;
use crate::wideo_lib as wl;

pub(crate) fn zapisz_jpeg(
    rgb: &[u8],
    w: usize,
    h: usize,
    out: &Path,
    jakosc: i64,
) -> Result<(), BladSkryptu> {
    let mut cmd: Vec<String> = vec![
        "ffmpeg".to_owned(),
        "-y".to_owned(),
        "-f".to_owned(),
        "rawvideo".to_owned(),
        "-pix_fmt".to_owned(),
        "rgb24".to_owned(),
        "-s".to_owned(),
        format!("{w}x{h}"),
        "-i".to_owned(),
        "pipe:0".to_owned(),
        "-frames:v".to_owned(),
        "1".to_owned(),
        "-q:v".to_owned(),
        format!("{}", (100 - jakosc).clamp(2, 31)),
        edytor::tekst_sciezki(out),
    ];
    let _ = wl::need("ffmpeg");
    let mut dziecko = Command::new(&cmd[0])
        .args(&cmd[1..])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new("ffmpeg"))))?;
    if let Some(mut stdin) = dziecko.stdin.take() {
        let _ = stdin.write_all(rgb);
    }
    let wyjscie = dziecko
        .wait_with_output()
        .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new("ffmpeg"))))?;
    if !wyjscie.status.success() {
        return Err(traceback(
            "wideo_lib.FFError",
            format!(
                "ffmpeg zakończył się błędem ({}):\n{}",
                wyjscie.status.code().unwrap_or(1),
                String::from_utf8_lossy(&wyjscie.stderr)
            ),
        ));
    }
    cmd.clear();
    Ok(())
}
