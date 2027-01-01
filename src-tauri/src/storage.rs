//! Where torrents keep their files. Downloads are ordinary files. What the user shares is
//! theirs: it is opened for reading only, and nothing here can change or delete it.

use std::{
    any::TypeId,
    collections::HashMap,
    fs::File,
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
        Ok(Box::new(
            FilesystemStorageFactory::default().create(torrent, metadata)?,
        ))
    }

    /// The engine saves only torrents that live in ordinary files, which ours do.
    fn is_type_id(&self, id: TypeId) -> bool {
        id == TypeId::of::<Self>() || id == TypeId::of::<FilesystemStorageFactory>()
    }

    fn clone_box(&self) -> BoxStorageFactory {
        self.clone().boxed()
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
                File::open(self.folder.join(&f.relative_filename))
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
