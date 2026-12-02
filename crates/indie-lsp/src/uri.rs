//! `file://` URIs: parsing, percent-encoding and the spelling rules that editors differ on.
//!
//! A URI is parsed into a plain path string in the convention it came from: `F:\a\b` for
//! a Windows drive path, `\\host\share\x` for UNC, `/x/y` for POSIX. That string is what a
//! backend translates (`F:\a\b` to `/mnt/f/a/b`); [`path_to_uri`] builds a URI again.

use std::collections::HashMap;
use std::sync::Mutex;

/// How a client spells Windows drive URIs: VS Code sends `file:///c%3A/x`, others send
/// `file:///C:/x`. New URIs for files the client never mentioned follow what it did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DriveStyle {
    pub lowercase_drive: bool,
    pub encode_colon: bool,
}

pub fn is_file_uri(s: &str) -> bool {
    s.len() >= 7 && s.as_bytes()[..7].eq_ignore_ascii_case(b"file://") && !s.contains(['\n', '\r'])
}

/// Decodes `%XX` escapes. Invalid escapes stay as written. A literal space stays a space,
/// because slang-server emits unencoded URIs.
pub fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2]))
        {
            out.push(h * 16 + l);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

/// Encodes everything except unreserved characters, `/` and `:`.
pub fn percent_encode_path(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for &b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' | b':' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Parses a `file://` URI into a path string, or `None` for anything else.
pub fn uri_to_path(uri: &str) -> Option<String> {
    if !is_file_uri(uri) {
        return None;
    }
    let rest = &uri[7..];
    // Fragment and query have no meaning for files.
    let rest = rest.split(['?', '#']).next().unwrap_or(rest);
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    let path = percent_decode(path);
    let authority = percent_decode(authority);
    if !authority.is_empty() && !authority.eq_ignore_ascii_case("localhost") {
        // file://server/share/x  ->  \\server\share\x
        return Some(format!(r"\\{authority}{}", path.replace('/', "\\")));
    }
    let b = path.as_bytes();
    if b.len() >= 3 && b[0] == b'/' && b[1].is_ascii_alphabetic() && b[2] == b':' {
        let drive = (b[1] as char).to_ascii_uppercase();
        let tail = path[3..].replace('/', "\\");
        return Some(if tail.is_empty() {
            format!("{drive}:\\")
        } else {
            format!("{drive}:{tail}")
        });
    }
    if path.is_empty() {
        return None;
    }
    Some(path)
}

/// Builds a URI from a path string produced by [`uri_to_path`] (or a backend).
pub fn path_to_uri(path: &str, style: DriveStyle) -> String {
    let b = path.as_bytes();
    if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
        let drive = if style.lowercase_drive {
            (b[0] as char).to_ascii_lowercase()
        } else {
            (b[0] as char).to_ascii_uppercase()
        };
        let tail = path[2..].replace('\\', "/");
        let tail = tail.trim_start_matches('/');
        let colon = if style.encode_colon { "%3A" } else { ":" };
        let enc = percent_encode_path(tail);
        return if enc.is_empty() {
            format!("file:///{drive}{colon}/")
        } else {
            format!("file:///{drive}{colon}/{enc}")
        };
    }
    if let Some(unc) = path.strip_prefix(r"\\") {
        let unc = unc.replace('\\', "/");
        let (host, rest) = unc.split_once('/').unwrap_or((&unc, ""));
        return format!("file://{host}/{}", percent_encode_path(rest));
    }
    let p = path.replace('\\', "/");
    if p.starts_with('/') {
        format!("file://{}", percent_encode_path(&p))
    } else {
        format!("file:///{}", percent_encode_path(&p))
    }
}

/// The drive style of a URI, when it names a Windows drive path.
pub fn drive_style_of(uri: &str) -> Option<DriveStyle> {
    if !is_file_uri(uri) {
        return None;
    }
    let rest = uri[7..].strip_prefix('/')?;
    let b = rest.as_bytes();
    if b.len() >= 2 && b[0].is_ascii_alphabetic() && (b[1] == b':' || rest[1..].starts_with("%3")) {
        return Some(DriveStyle {
            lowercase_drive: b[0].is_ascii_lowercase(),
            encode_colon: b[1] == b'%',
        });
    }
    None
}

/// Comparison key for a path: Windows paths are case-insensitive.
pub fn path_key(path: &str) -> String {
    let b = path.as_bytes();
    let windows = path.starts_with(r"\\") || (b.len() >= 2 && b[1] == b':');
    if windows {
        path.replace('\\', "/").to_lowercase()
    } else {
        path.to_string()
    }
}

/// Remembers how the client spelled each URI, so the server's URIs for the same files
/// come back spelled the same way. Clients compare URIs as strings.
#[derive(Debug, Default)]
pub struct Spellings {
    inner: Mutex<SpellingsInner>,
}

#[derive(Debug, Default)]
struct SpellingsInner {
    style: DriveStyle,
    by_key: HashMap<String, String>,
}

impl Spellings {
    /// Records a URI as the client wrote it.
    pub fn learn(&self, uri: &str, path: &str) {
        let mut g = self.inner.lock().unwrap();
        if let Some(s) = drive_style_of(uri) {
            g.style = s;
        }
        g.by_key.insert(path_key(path), uri.to_string());
    }

    pub fn style(&self) -> DriveStyle {
        self.inner.lock().unwrap().style
    }

    /// The URI for `path`, spelled like the client's earlier URI for it when there was one.
    pub fn uri_for(&self, path: &str) -> String {
        let g = self.inner.lock().unwrap();
        match g.by_key.get(&path_key(path)) {
            Some(u) => u.clone(),
            None => path_to_uri(path, g.style),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_vscode_windows_uris() {
        assert_eq!(
            uri_to_path("file:///c%3A/Users/me/My%20Chip/rtl/a.sv").unwrap(),
            r"C:\Users\me\My Chip\rtl\a.sv"
        );
        assert_eq!(
            uri_to_path("file:///F:/Projects/x/a.sv").unwrap(),
            r"F:\Projects\x\a.sv"
        );
        assert_eq!(uri_to_path("file:///f:/").unwrap(), r"F:\");
        assert_eq!(uri_to_path("file:///f%3a").unwrap(), r"F:\");
    }

    #[test]
    fn accepts_the_unencoded_spaces_slang_server_emits() {
        assert_eq!(
            uri_to_path("file:///F:/Projects/my proj/rtl/a.sv").unwrap(),
            r"F:\Projects\my proj\rtl\a.sv"
        );
    }

    #[test]
    fn decodes_posix_unc_and_localhost() {
        assert_eq!(
            uri_to_path("file:///mnt/f/x%20y/a%25b.sv").unwrap(),
            "/mnt/f/x y/a%b.sv"
        );
        assert_eq!(uri_to_path("file://localhost/home/me").unwrap(), "/home/me");
        assert_eq!(
            uri_to_path("file://wsl.localhost/Ubuntu/home/me/p").unwrap(),
            r"\\wsl.localhost\Ubuntu\home\me\p"
        );
        assert!(uri_to_path("http://example.com/x").is_none());
        assert!(uri_to_path("untitled:Untitled-1").is_none());
        assert!(uri_to_path("file://").is_none());
    }

    #[test]
    fn non_ascii_and_invalid_escapes() {
        assert_eq!(
            uri_to_path("file:///home/me/caf%C3%A9.sv").unwrap(),
            "/home/me/café.sv"
        );
        assert_eq!(uri_to_path("file:///a/100%/b").unwrap(), "/a/100%/b");
        assert_eq!(uri_to_path("file:///a/%zz").unwrap(), "/a/%zz");
        assert_eq!(uri_to_path("file:///a/b%2").unwrap(), "/a/b%2");
    }

    #[test]
    fn encodes_paths_with_spaces_and_specials() {
        let style = DriveStyle::default();
        assert_eq!(
            path_to_uri(r"F:\My Projects\a#b\x.sv", style),
            "file:///F:/My%20Projects/a%23b/x.sv"
        );
        assert_eq!(
            path_to_uri(
                r"c:\Users\me\x.sv",
                DriveStyle {
                    lowercase_drive: true,
                    encode_colon: true
                }
            ),
            "file:///c%3A/Users/me/x.sv"
        );
        assert_eq!(
            path_to_uri("/mnt/f/x y/café.sv", style),
            "file:///mnt/f/x%20y/caf%C3%A9.sv"
        );
        assert_eq!(
            path_to_uri(r"\\wsl.localhost\Ubuntu\home\me", style),
            "file://wsl.localhost/Ubuntu/home/me"
        );
    }

    #[test]
    fn round_trips() {
        for p in [
            r"F:\My Projects\a b\x.sv",
            r"C:\x",
            "/mnt/f/Program Files/x.sv",
            r"\\server\share\dir with space\f.sv",
        ] {
            let u = path_to_uri(p, DriveStyle::default());
            assert_eq!(uri_to_path(&u).unwrap(), p, "{u}");
        }
    }

    #[test]
    fn learns_drive_style() {
        assert_eq!(
            drive_style_of("file:///c%3A/x").unwrap(),
            DriveStyle {
                lowercase_drive: true,
                encode_colon: true
            }
        );
        assert_eq!(
            drive_style_of("file:///F:/x").unwrap(),
            DriveStyle {
                lowercase_drive: false,
                encode_colon: false
            }
        );
        assert!(drive_style_of("file:///mnt/f/x").is_none());
    }

    #[test]
    fn spellings_reuse_the_clients_uri_and_ignore_drive_case() {
        let s = Spellings::default();
        let client = "file:///f%3A/Projects/My%20Chip/rtl/a.sv";
        s.learn(client, r"F:\Projects\My Chip\rtl\a.sv");
        // The server spelled it with a raw space and a capital drive letter.
        assert_eq!(s.uri_for(r"F:\Projects\My Chip\rtl\a.sv"), client);
        assert_eq!(s.uri_for(r"f:\projects\my chip\RTL\a.sv"), client);
        // A file the client never named follows the client's drive style.
        assert_eq!(
            s.uri_for(r"F:\Projects\My Chip\rtl\b.sv"),
            "file:///f%3A/Projects/My%20Chip/rtl/b.sv"
        );
    }

    #[test]
    fn posix_paths_are_case_sensitive() {
        let s = Spellings::default();
        s.learn("file:///home/me/A.sv", "/home/me/A.sv");
        assert_eq!(s.uri_for("/home/me/a.sv"), "file:///home/me/a.sv");
    }
}
