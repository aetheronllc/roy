//! Where torrents keep their files. Downloads are ordinary files. What the user shares is
//! theirs: it is opened for reading only, and nothing here can change or delete it.

use std::{
    any::TypeId,
    collections::HashMap,
    fs::File,
    io::IoSlice,
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Context, bail};
use librqbit::{
    ManagedTorrentShared, TorrentMetadata,
    storage::{
        BoxStorageFactory, StorageFactory, StorageFactoryExt, TorrentStorage,
        filesystem::{FilesystemStorageFactory, OurFileExt},
    },
};
use parking_lot::RwLock;

use crate::safety::name_in_torrent;

/// Torrents made from the user's own files: info hash, and the folder the files are in.
pub type Shared = Arc<RwLock<HashMap<String, PathBuf>>>;

#[derive(Clone)]
pub struct Factory {
    pub shared: Shared,
}

impl StorageFactory for Factory {
    type Storage = Box<dyn TorrentStorage>;

    fn create(
        &self,
        torrent: &ManagedTorrentShared,
        metadata: &TorrentMetadata,
    ) -> anyhow::Result<Self::Storage> {
        if let Some(folder) = self.shared.read().get(&torrent.info_hash.as_string()) {
            return Ok(Box::new(ReadOnly {
                folder: folder.clone(),
                files: Vec::new(),
            }));
        }
        let files = FilesystemStorageFactory::default().create(torrent, metadata)?;
        Ok(Box::new(Downloads {
            files: Box::new(files),
            own_folder: metadata.file_infos.len() > 1,
        }))
    }

    /// The engine saves only torrents that live in ordinary files, which ours do.
    fn is_type_id(&self, id: TypeId) -> bool {
        id == TypeId::of::<Self>() || id == TypeId::of::<FilesystemStorageFactory>()
    }

    fn clone_box(&self) -> BoxStorageFactory {
        self.clone().boxed()
    }
}

/// Ordinary files, except for one thing: the engine tidies up after a removed torrent by
/// deleting its folder when it is empty, and for a single file that is the user's own
/// download folder.
struct Downloads {
    files: Box<dyn TorrentStorage>,
    /// The torrent has a folder to itself.
    own_folder: bool,
}

impl TorrentStorage for Downloads {
    fn remove_directory_if_empty(&self, path: &Path) -> anyhow::Result<()> {
        if path.as_os_str().is_empty() && !self.own_folder {
            return Ok(());
        }
        self.files.remove_directory_if_empty(path)
    }

    fn take(&self) -> anyhow::Result<Box<dyn TorrentStorage>> {
        Ok(Box::new(Self {
            files: self.files.take()?,
            own_folder: self.own_folder,
        }))
    }

    fn init(&mut self, t: &ManagedTorrentShared, m: &TorrentMetadata) -> anyhow::Result<()> {
        self.files.init(t, m)
    }

    fn pread_exact(&self, file: usize, offset: u64, buf: &mut [u8]) -> anyhow::Result<()> {
        self.files.pread_exact(file, offset, buf)
    }

    fn pwrite_all(&self, file: usize, offset: u64, buf: &[u8]) -> anyhow::Result<()> {
        self.files.pwrite_all(file, offset, buf)
    }

    fn pwrite_all_vectored(
        &self,
        file: usize,
        offset: u64,
        bufs: [IoSlice<'_>; 2],
    ) -> anyhow::Result<usize> {
        self.files.pwrite_all_vectored(file, offset, bufs)
    }

    fn remove_file(&self, file: usize, name: &Path) -> anyhow::Result<()> {
        self.files.remove_file(file, name)
    }

    fn ensure_file_length(&self, file: usize, len: u64) -> anyhow::Result<()> {
        self.files.ensure_file_length(file, len)
    }
}

struct ReadOnly {
    folder: PathBuf,
    /// None where a file has gone missing; reading it then fails, and the rest goes on.
    files: Vec<Option<Arc<File>>>,
}

impl TorrentStorage for ReadOnly {
    fn init(&mut self, _: &ManagedTorrentShared, m: &TorrentMetadata) -> anyhow::Result<()> {
        self.files = m
            .file_infos
            .iter()
            .map(|f| {
                // The user's own files have their own names, whatever they look like.
                File::open(self.folder.join(name_in_torrent(&f.relative_filename)))
                    .ok()
                    .map(Arc::new)
            })
            .collect();
        Ok(())
    }

    fn pread_exact(&self, file: usize, offset: u64, buf: &mut [u8]) -> anyhow::Result<()> {
        let f = self
            .files
            .get(file)
            .and_then(Option::as_ref)
            .context("the file is missing")?;
        OurFileExt::pread_exact(&**f, offset, buf)
    }

    fn pwrite_all(&self, _: usize, _: u64, _: &[u8]) -> anyhow::Result<()> {
        bail!("shared files are never written to")
    }

    fn remove_file(&self, _: usize, _: &Path) -> anyhow::Result<()> {
        bail!("shared files are never deleted")
    }

    fn remove_directory_if_empty(&self, _: &Path) -> anyhow::Result<()> {
        Ok(())
    }

    fn ensure_file_length(&self, _: usize, _: u64) -> anyhow::Result<()> {
        Ok(())
    }

    fn take(&self) -> anyhow::Result<Box<dyn TorrentStorage>> {
        Ok(Box::new(Self {
            folder: self.folder.clone(),
            files: self.files.clone(),
        }))
    }
}
