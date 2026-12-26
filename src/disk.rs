//! `std::fs`, except that Windows is given a path exactly as it is written.
//! It would otherwise drop a space or dot that ends a folder's name, where
//! Node keeps it. Everywhere else this is `std::fs` itself.

#[allow(unused_imports)]
pub use std::fs::*;

/// A path as `std::fs` must be given it.
#[cfg(not(windows))]
pub fn exact<P>(p: P) -> P { p }

#[cfg(windows)]
mod exact {
    use std::fs;
    use std::io::Result;
    use std::path::{Path, PathBuf};

    /// The `\\?\` form of a path that Windows would read as another one.
    pub fn exact(p: impl AsRef<Path>) -> PathBuf {
        let p = p.as_ref();
        let t = p.to_string_lossy().replace('/', "\\");
        let trimmed = |s: &str| s != "." && s != ".." && s.ends_with([' ', '.']);
        let on_a_drive = t.as_bytes().get(1..3) == Some(b":\\");
        if on_a_drive && t.split('\\').any(trimmed) { format!(r"\\?\{}", crate::path::resolve(&[&t])).into() } else { p.into() }
    }
    pub fn metadata(p: impl AsRef<Path>) -> Result<fs::Metadata> { fs::metadata(exact(p)) }
    pub fn symlink_metadata(p: impl AsRef<Path>) -> Result<fs::Metadata> { fs::symlink_metadata(exact(p)) }
    pub fn canonicalize(p: impl AsRef<Path>) -> Result<PathBuf> { fs::canonicalize(exact(p)) }
    pub fn read(p: impl AsRef<Path>) -> Result<Vec<u8>> { fs::read(exact(p)) }
    pub fn read_to_string(p: impl AsRef<Path>) -> Result<String> { fs::read_to_string(exact(p)) }
    pub fn read_dir(p: impl AsRef<Path>) -> Result<fs::ReadDir> { fs::read_dir(exact(p)) }
    pub fn read_link(p: impl AsRef<Path>) -> Result<PathBuf> { fs::read_link(exact(p)) }
    pub fn write(p: impl AsRef<Path>, data: impl AsRef<[u8]>) -> Result<()> { fs::write(exact(p), data) }
    pub fn copy(from: impl AsRef<Path>, to: impl AsRef<Path>) -> Result<u64> { fs::copy(exact(from), exact(to)) }
    pub fn rename(from: impl AsRef<Path>, to: impl AsRef<Path>) -> Result<()> { fs::rename(exact(from), exact(to)) }
    pub fn create_dir_all(p: impl AsRef<Path>) -> Result<()> { fs::create_dir_all(exact(p)) }
    pub fn remove_dir(p: impl AsRef<Path>) -> Result<()> { fs::remove_dir(exact(p)) }
    pub fn remove_dir_all(p: impl AsRef<Path>) -> Result<()> { fs::remove_dir_all(exact(p)) }
    pub fn remove_file(p: impl AsRef<Path>) -> Result<()> { fs::remove_file(exact(p)) }

    #[test]
    fn a_folder_keeps_the_space_it_ends_in() {
        for (given, want) in [(r"C:\a \b", r"\\?\C:\a \b"), ("C:/a./b", r"\\?\C:\a.\b"), (r"C:\a\..\b", r"C:\a\..\b"), (r"C:\a b\c.d", r"C:\a b\c.d"), (r"\\?\C:\a \b", r"\\?\C:\a \b"), ("a ", "a ")] {
            assert_eq!(exact(given), PathBuf::from(want));
        }
    }
}
#[cfg(windows)]
pub use exact::{
    canonicalize, copy, create_dir_all, exact, metadata, read, read_dir, read_link, read_to_string, remove_dir,
    remove_dir_all, remove_file, rename, symlink_metadata, write,
};
