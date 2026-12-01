//! Journal technique gardé sur la carte SD : avertissements et erreurs seulement.
//!
//! Le journal du système (journald) est en mémoire pour ménager la carte : il disparaît au
//! redémarrage, justement quand on voudrait savoir ce qui s'est passé. Heim garde donc ses
//! propres avertissements dans `heim.log` (512 Ko au plus, l'ancien dans `heim.log.1`), et les
//! plantages s'y écrivent aussi. Réglages → Système permet de le télécharger.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub const FILE: &str = "heim.log";
const MAX: u64 = 512 * 1024;

#[derive(Clone)]
pub struct FileLog {
    inner: Arc<Mutex<Option<(File, u64)>>>,
    path: PathBuf,
}

impl FileLog {
    pub fn new(dir: &Path) -> FileLog {
        let path = dir.join(FILE);
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .ok();
        let size = file
            .as_ref()
            .and_then(|f| f.metadata().ok())
            .map_or(0, |m| m.len());
        FileLog {
            inner: Arc::new(Mutex::new(file.map(|f| (f, size)))),
            path,
        }
    }

    fn write_all(&self, buf: &[u8]) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if g.as_ref().is_some_and(|(_, n)| *n + buf.len() as u64 > MAX) {
            *g = None;
            let _ = std::fs::rename(&self.path, self.path.with_extension("log.1"));
            *g = OpenOptions::new()
                .create(true)
                .append(true)
                .open(&self.path)
                .ok()
                .map(|f| (f, 0));
        }
        if let Some((f, n)) = g.as_mut()
            && f.write_all(buf).is_ok()
        {
            *n += buf.len() as u64;
        }
    }
}

pub struct Writer(FileLog);

impl Write for Writer {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.write_all(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for FileLog {
    type Writer = Writer;

    fn make_writer(&'a self) -> Writer {
        Writer(self.clone())
    }
}

/// Les dernières lignes (l'ancien fichier puis l'actuel), `max` octets au plus.
pub fn tail(dir: &Path, max: usize) -> String {
    let mut all = std::fs::read(dir.join(FILE).with_extension("log.1")).unwrap_or_default();
    all.extend(std::fs::read(dir.join(FILE)).unwrap_or_default());
    let start = all.len().saturating_sub(max);
    let text = String::from_utf8_lossy(&all[start..]).to_string();
    // Commencer à une ligne entière.
    match (start > 0, text.find('\n')) {
        (true, Some(i)) => text[i + 1..].to_string(),
        _ => text,
    }
}
