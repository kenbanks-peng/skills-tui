//! Bounded preview reads happen on a separate worker, never during drawing.
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
};

const LIMIT: u64 = 256 * 1024;
const CACHE_ENTRIES: usize = 64;
type Request = (u64, PathBuf);
type Reply = (u64, PathBuf, Option<String>);

pub(super) struct Preview {
    generation: u64,
    cache: BTreeMap<PathBuf, Option<String>>,
    pending: BTreeSet<PathBuf>,
    requests: mpsc::Sender<Request>,
    replies: mpsc::Receiver<Reply>,
}
impl Default for Preview {
    fn default() -> Self {
        let (requests, rx) = mpsc::channel::<Request>();
        let (tx, replies) = mpsc::channel();
        thread::spawn(move || {
            while let Ok(request) = rx.recv() {
                // Rapid navigation needs only the most recent requested preview.
                let (generation, path) = rx.try_iter().last().unwrap_or(request);
                let content = read(&path);
                if tx.send((generation, path, content)).is_err() {
                    break;
                }
            }
        });
        Self {
            generation: 0,
            cache: BTreeMap::new(),
            pending: BTreeSet::new(),
            requests,
            replies,
        }
    }
}
fn read(path: &Path) -> Option<String> {
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    let truncated = bytes.len() as u64 > LIMIT;
    bytes.truncate(LIMIT as usize);
    let mut text = String::from_utf8_lossy(&bytes).into_owned();
    if truncated {
        text.push_str("\n[Preview truncated]");
    }
    Some(text)
}
impl Preview {
    pub fn invalidate(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.cache.clear();
        self.pending.clear();
    }
    pub fn poll(&mut self, path: Option<&Path>) {
        for (generation, path, content) in self.replies.try_iter() {
            if generation == self.generation {
                self.pending.remove(&path);
                if self.cache.len() >= CACHE_ENTRIES {
                    self.cache.clear();
                }
                self.cache.insert(path, content);
            }
        }
        if let Some(path) = path
            && !self.cache.contains_key(path)
        {
            // Coalesced requests may not reply. Re-request when navigation returns
            // to one of them, while avoiding duplicate reads of the current path.
            if !self.pending.contains(path) {
                self.pending.clear();
                self.pending.insert(path.to_owned());
                let _ = self.requests.send((self.generation, path.to_owned()));
            }
        }
    }
    pub fn get(&self, path: &Path) -> Option<Option<&str>> {
        self.cache.get(path).map(|text| text.as_deref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        time::{Duration, Instant},
    };

    fn wait(preview: &mut Preview, path: &Path) {
        let deadline = Instant::now() + Duration::from_secs(3);
        while preview.get(path).is_none() {
            assert!(Instant::now() < deadline);
            preview.poll(Some(path));
            thread::sleep(Duration::from_millis(5));
        }
    }
    #[test]
    fn caches_reads_and_invalidates_after_a_snapshot() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("SKILL.md");
        fs::write(&path, "old").unwrap();
        let mut preview = Preview::default();
        wait(&mut preview, &path);
        fs::write(&path, "new").unwrap();
        preview.poll(Some(&path));
        assert_eq!(preview.get(&path), Some(Some("old")));
        preview.invalidate();
        wait(&mut preview, &path);
        assert_eq!(preview.get(&path), Some(Some("new")));
        fs::remove_file(&path).unwrap();
        preview.invalidate();
        wait(&mut preview, &path);
        assert_eq!(preview.get(&path), Some(None));
    }
    #[test]
    fn bounds_large_preview_reads() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("SKILL.md");
        fs::write(&path, vec![b'x'; LIMIT as usize + 100]).unwrap();
        let content = read(&path).unwrap();
        assert!(content.ends_with("[Preview truncated]"));
        assert!(content.len() < LIMIT as usize + 100);
    }
    #[test]
    fn ignores_replies_from_before_invalidation() {
        let (tx, replies) = mpsc::channel();
        let (requests, _rx) = mpsc::channel();
        let path = PathBuf::from("SKILL.md");
        let mut preview = Preview {
            generation: 0,
            cache: BTreeMap::new(),
            pending: BTreeSet::new(),
            requests,
            replies,
        };
        tx.send((0, path.clone(), Some("old".into()))).unwrap();
        preview.invalidate();
        preview.poll(None);
        assert_eq!(preview.get(&path), None);
        tx.send((1, path.clone(), Some("new".into()))).unwrap();
        preview.poll(None);
        assert_eq!(preview.get(&path), Some(Some("new")));
    }
}
