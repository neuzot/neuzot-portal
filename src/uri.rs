use std::ffi::OsStr;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

/// Convert an absolute filesystem path into a RFC 3986 `file://` URI.
pub fn path_to_file_uri(path: &Path) -> String {
    let bytes = path.as_os_str().as_bytes();
    let mut out = String::with_capacity(7 + bytes.len());
    out.push_str("file://");
    for &b in bytes {
        match b {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'.'
            | b'_'
            | b'~'
            | b'/' => out.push(b as char),
            _ => {
                use std::fmt::Write;
                let _ = write!(out, "%{b:02X}");
            }
        }
    }
    out
}

/// Parse a NUL-terminated byte array (`ay` in XDG portal options) into a `PathBuf`.
pub fn parse_c_bytes_path(bytes: &[u8]) -> Option<PathBuf> {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    if end == 0 {
        return None;
    }
    let os = std::ffi::OsString::from_vec(bytes[..end].to_vec());
    Some(PathBuf::from(os))
}

/// Extract a valid starting directory from portal `current_folder` or `current_file` bytes.
pub fn resolve_start_dir(folder_bytes: Option<&[u8]>, file_bytes: Option<&[u8]>) -> PathBuf {
    if let Some(p) = folder_bytes.and_then(parse_c_bytes_path)
        && p.is_dir()
    {
        return p;
    }
    if let Some(p) = file_bytes.and_then(parse_c_bytes_path) {
        if p.is_dir() {
            return p;
        }
        if let Some(parent) = p.parent()
            && parent.is_dir()
        {
            return parent.to_path_buf();
        }
    }
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .unwrap_or_else(|| PathBuf::from("/"))
}

/// Extract filename hint from `current_file` if `current_name` is absent.
pub fn filename_from_bytes(file_bytes: Option<&[u8]>) -> Option<String> {
    let path = file_bytes.and_then(parse_c_bytes_path)?;
    path.file_name()
        .map(OsStr::to_string_lossy)
        .map(|s| s.into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_spaces_and_unicode_in_file_uri() {
        let p = Path::new("/home/han/Documents/Obsidian Vault/개발일지.md");
        let uri = path_to_file_uri(p);
        assert!(uri.starts_with("file:///home/han/Documents/Obsidian%20Vault/"));
        assert!(uri.ends_with(".md"));
        assert!(!uri.contains(' '));
    }

    #[test]
    fn parses_nul_terminated_portal_path() {
        let raw = b"/tmp/test\0";
        assert_eq!(parse_c_bytes_path(raw), Some(PathBuf::from("/tmp/test")));
        assert_eq!(parse_c_bytes_path(b"\0"), None);
    }
}
