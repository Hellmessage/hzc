//! HZC1 encrypted multi-file archive format.

use crate::crypto::{self, NONCE_LEN, SALT_LEN};
use rand::Rng;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

pub const MAGIC: &[u8; 4] = b"HZC1";
pub const VERSION: u8 = 1;
pub const FLAG_ENCRYPTED: u8 = 0x01;
pub const HEADER_SIZE: usize = 48;

#[derive(Debug, Clone)]
pub struct ArchiveEntry {
    pub path: String,
    pub data: Vec<u8>,
}

fn archive_entry_name_for_file(path: &Path) -> io::Result<String> {
    if path.is_absolute() {
        path.file_name()
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid file path"))
    } else {
        normalize_archive_path(path)
    }
}

fn normalize_archive_path(path: &Path) -> io::Result<String> {
    let rel_str = path
        .components()
        .filter(|c| {
            !matches!(
                c,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/");
    if rel_str.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid file path",
        ));
    }
    Ok(rel_str)
}

/// Collect files from paths (files or directories) into archive entries.
pub fn collect_entries(sources: &[PathBuf]) -> io::Result<Vec<ArchiveEntry>> {
    let mut entries = Vec::new();
    for source in sources {
        if source.is_file() {
            let name = archive_entry_name_for_file(source)?;
            let data = fs::read(source)?;
            entries.push(ArchiveEntry { path: name, data });
        } else if source.is_dir() {
            collect_dir(source, source, &mut entries)?;
        } else {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("not found: {}", source.display()),
            ));
        }
    }
    if entries.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "no files to compress",
        ));
    }
    Ok(entries)
}

/// Skip OS metadata, VCS dirs, and other junk when walking directories.
fn should_skip_entry(name: &str) -> bool {
    matches!(
        name,
        ".DS_Store"
            | "Thumbs.db"
            | "desktop.ini"
            | ".git"
            | ".svn"
            | "__MACOSX"
            | ".Spotlight-V100"
            | ".Trashes"
            | ".fseventsd"
    )
}

fn collect_dir(root: &Path, dir: &Path, entries: &mut Vec<ArchiveEntry>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        if should_skip_entry(&name.to_string_lossy()) {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            collect_dir(root, &path, entries)?;
        } else if path.is_file() {
            let rel = path.strip_prefix(root).unwrap_or(&path);
            let rel_str = match normalize_archive_path(rel) {
                Ok(s) => s,
                Err(_) => continue,
            };
            let data = fs::read(&path)?;
            entries.push(ArchiveEntry {
                path: rel_str,
                data,
            });
        }
    }
    Ok(())
}

fn pack_entry(data: &[u8], parser: hzc_core::Parser) -> io::Result<Vec<u8>> {
    hzc_core::safe_pack_to_vec_with(data, parser)
        .map_err(|e| io::Error::new(io::ErrorKind::Other, format!("compression error: {e}")))
}

fn unpack_entry(packed: &[u8]) -> io::Result<Vec<u8>> {
    hzc_core::safe_depack_to_vec(packed)
        .map_err(|e| io::Error::new(io::ErrorKind::Other, format!("decompression error: {e}")))
}

fn encode_payload(entries: &[ArchiveEntry], parser: hzc_core::Parser) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    let count = u32::try_from(entries.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "too many entries"))?;
    out.extend_from_slice(&count.to_le_bytes());
    for entry in entries {
        let packed = pack_entry(&entry.data, parser)?;
        let path_bytes = entry.path.as_bytes();
        if path_bytes.len() > u16::MAX as usize {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("path too long: {}", entry.path),
            ));
        }
        out.extend_from_slice(&(path_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(path_bytes);
        out.extend_from_slice(&(entry.data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(packed.len() as u32).to_le_bytes());
        out.extend_from_slice(&packed);
    }
    Ok(out)
}

fn decode_payload(payload: &[u8]) -> io::Result<Vec<ArchiveEntry>> {
    if payload.len() < 4 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "truncated archive",
        ));
    }
    let count = u32::from_le_bytes(payload[0..4].try_into().unwrap()) as usize;
    let mut pos = 4;
    let mut entries = Vec::with_capacity(count);
    for _ in 0..count {
        if pos + 2 > payload.len() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "truncated entry",
            ));
        }
        let path_len = u16::from_le_bytes(payload[pos..pos + 2].try_into().unwrap()) as usize;
        pos += 2;
        if pos + path_len + 8 > payload.len() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "truncated entry path",
            ));
        }
        let path = std::str::from_utf8(&payload[pos..pos + path_len])
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid path encoding"))?
            .to_string();
        pos += path_len;
        let _orig_size = u32::from_le_bytes(payload[pos..pos + 4].try_into().unwrap());
        pos += 4;
        let packed_len = u32::from_le_bytes(payload[pos..pos + 4].try_into().unwrap()) as usize;
        pos += 4;
        if pos + packed_len > payload.len() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "truncated entry data",
            ));
        }
        let packed = &payload[pos..pos + packed_len];
        pos += packed_len;
        let data = unpack_entry(packed)?;
        entries.push(ArchiveEntry { path, data });
    }
    Ok(entries)
}

fn write_header(buf: &mut [u8], salt: &[u8; SALT_LEN], nonce: &[u8; NONCE_LEN]) {
    buf[0..4].copy_from_slice(MAGIC);
    buf[4] = VERSION;
    buf[5] = FLAG_ENCRYPTED;
    buf[6..6 + SALT_LEN].copy_from_slice(salt);
    buf[6 + SALT_LEN..6 + SALT_LEN + NONCE_LEN].copy_from_slice(nonce);
}

fn parse_header(data: &[u8]) -> io::Result<([u8; SALT_LEN], [u8; NONCE_LEN])> {
    if data.len() < HEADER_SIZE {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "file too small"));
    }
    if &data[0..4] != MAGIC {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "not an HZC archive",
        ));
    }
    if data[4] != VERSION {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("unsupported version: {}", data[4]),
        ));
    }
    if data[5] & FLAG_ENCRYPTED == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "archive is not encrypted",
        ));
    }
    let mut salt = [0u8; SALT_LEN];
    let mut nonce = [0u8; NONCE_LEN];
    salt.copy_from_slice(&data[6..6 + SALT_LEN]);
    nonce.copy_from_slice(&data[6 + SALT_LEN..6 + SALT_LEN + NONCE_LEN]);
    Ok((salt, nonce))
}

/// Compress and encrypt entries into an archive file.
pub fn write_archive(
    output: &Path,
    password: &str,
    entries: &[ArchiveEntry],
    parser: hzc_core::Parser,
) -> io::Result<()> {
    let plaintext = encode_payload(entries, parser)?;
    let mut salt = [0u8; SALT_LEN];
    let mut nonce = [0u8; NONCE_LEN];
    let mut rng = rand::rng();
    rng.fill_bytes(&mut salt);
    rng.fill_bytes(&mut nonce);
    let key = crypto::derive_key(password, &salt)?;
    let ciphertext = crypto::encrypt(&key, &nonce, &plaintext)?;

    let mut file = Vec::with_capacity(HEADER_SIZE + ciphertext.len());
    file.resize(HEADER_SIZE, 0);
    write_header(&mut file, &salt, &nonce);
    file.extend_from_slice(&ciphertext);
    fs::write(output, &file)?;

    let total_in: usize = entries.iter().map(|e| e.data.len()).sum();
    eprintln!(
        "Archived {} file(s), {} -> {} bytes",
        entries.len(),
        total_in,
        file.len()
    );
    Ok(())
}

/// Decrypt archive and extract entries to `output_dir`.
pub fn extract_archive(archive: &Path, password: &str, output_dir: &Path) -> io::Result<()> {
    let data = fs::read(archive)?;
    let (salt, nonce) = parse_header(&data)?;
    let key = crypto::derive_key(password, &salt)?;
    let plaintext = crypto::decrypt(&key, &nonce, &data[HEADER_SIZE..])?;
    let entries = decode_payload(&plaintext)?;

    fs::create_dir_all(output_dir)?;
    for entry in &entries {
        let out_path = output_dir.join(&entry.path);
        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&out_path, &entry.data)?;
        eprintln!("  extracted {}", entry.path);
    }
    eprintln!(
        "Decompressed {} file(s) to {}",
        entries.len(),
        output_dir.display()
    );
    Ok(())
}
