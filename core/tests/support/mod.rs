// Repeated fsync calls can dominate property runs on a busy disk.
pub fn tempdir() -> std::io::Result<tempfile::TempDir> {
    tempfile::tempdir_in("/dev/shm").or_else(|_| tempfile::tempdir())
}
