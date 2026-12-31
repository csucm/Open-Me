//! Synchronous WinHTTP, system TLS/proxy. No forwarded headers or URL logging.
use crate::{
    catalog::{self, Release},
    wire::Failure::*,
    Result,
};
use std::{
    ffi::c_void,
    ptr,
    time::{Duration, Instant},
};
use windows::{
    core::{w, HSTRING, PCWSTR},
    Win32::Networking::WinHttp::*,
};
pub struct Response {
    pub code: u16,
    pub length: Option<u64>,
    pub range: Option<String>,
    pub location: Option<String>,
    pub body: Box<dyn std::io::Read>,
}
pub trait Transport {
    fn get(&self, url: &str, offset: u64) -> Result<Response>;
}
struct Handle(*mut c_void);
impl Handle {
    fn new(h: *mut c_void) -> Result<Self> {
        if h.is_null() {
            Err(Network)
        } else {
            Ok(Self(h))
        }
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}
struct Stream {
    req: Handle,
    _connection: Handle,
    _session: Handle,
}
impl std::io::Read for Stream {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        let mut n = 0;
        unsafe {
            WinHttpReadData(
                self.req.0,
                b.as_mut_ptr().cast(),
                b.len().min(65536) as u32,
                &mut n,
            )?;
        }
        Ok(n as usize)
    }
}
fn header(h: &Handle, kind: u32) -> Result<Option<String>> {
    let mut index = 0;
    let mut value = None;
    for _ in 0..2 {
        let mut b = [0u16; 8192];
        let mut len = (b.len() * 2) as u32;
        match unsafe {
            WinHttpQueryHeaders(
                h.0,
                kind,
                PCWSTR::null(),
                Some(b.as_mut_ptr().cast()),
                &mut len,
                &mut index,
            )
        } {
            Ok(()) if value.is_none() && len % 2 == 0 => {
                value = Some(String::from_utf16(&b[..len as usize / 2]).map_err(|_| Integrity)?)
            }
            Err(e) if e.code().0 as u32 & 0xffff == 12150 => return Ok(value),
            _ => return Err(Integrity),
        }
        if kind == WINHTTP_QUERY_STATUS_CODE {
            return Ok(value);
        }
    }
    Err(Integrity)
}
fn parts(url: &str) -> Result<(&str, &str)> {
    if !url
        .bytes()
        .all(|b| b.is_ascii_graphic() && !matches!(b, b'#' | b'\\'))
    {
        return Err(Integrity);
    }
    let raw = url.strip_prefix("https://").ok_or(Integrity)?;
    let n = raw.find('/').ok_or(Integrity)?;
    let host = raw[..n].strip_suffix(":443").unwrap_or(&raw[..n]);
    if host.is_empty() || host.contains(['@', ':', '?', '%']) {
        return Err(Integrity);
    }
    Ok((host, &raw[n..]))
}
fn allowed(url: &str, r: &Release, mirror: bool) -> bool {
    let Ok((host, path)) = parts(url) else {
        return false;
    };
    let path = path.split('?').next().unwrap_or("");
    match (mirror, host) {
        (false, "release-assets.githubusercontent.com" | "objects.githubusercontent.com") => true,
        (true, "foruda.gitee.com") => path.len() > 1 && !path.starts_with("//"),
        (false, "github.com") | (true, "gitee.com") => {
            parts(&r.url(mirror)).is_ok_and(|(_, p)| p == path)
                || (mirror
                    && path
                        .strip_prefix("/ysrx2004/Open-Me/attach_files/")
                        .is_some_and(|tail| {
                            // No dot segments, escaped separators or normalization outside this repo.
                            tail.split('/').all(|s| {
                                !matches!(s, "" | "." | "..")
                                    && s.bytes()
                                        .all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b))
                            })
                        }))
        }
        _ => false,
    }
}
pub struct Http;
impl Transport for Http {
    fn get(&self, url: &str, offset: u64) -> Result<Response> {
        let (host, path) = parts(url)?;
        let mut headers = "Accept-Encoding: identity\r\n".to_string();
        if url == catalog::CATALOG {
            headers.push_str("Accept: application/vnd.github+json\r\n")
        }
        if offset != 0 {
            headers += &format!("Range: bytes={offset}-\r\n")
        }
        let stream = unsafe {
            let session = Handle::new(WinHttpOpen(
                w!("Open-Me-Updater/0.7.7"),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                None,
                None,
                0,
            ))?;
            WinHttpSetTimeouts(session.0, 5000, 6000, 6000, 10000).map_err(|_| Network)?;
            let connection = Handle::new(WinHttpConnect(session.0, &HSTRING::from(host), 443, 0))?;
            let req = Handle::new(WinHttpOpenRequest(
                connection.0,
                w!("GET"),
                &HSTRING::from(path),
                None,
                None,
                ptr::null(),
                WINHTTP_FLAG_SECURE,
            ))?;
            for (k, v) in [
                (
                    WINHTTP_OPTION_DISABLE_FEATURE,
                    WINHTTP_DISABLE_COOKIES
                        | WINHTTP_DISABLE_AUTHENTICATION
                        | WINHTTP_DISABLE_REDIRECTS,
                ),
                (
                    WINHTTP_OPTION_AUTOLOGON_POLICY,
                    WINHTTP_AUTOLOGON_SECURITY_LEVEL_HIGH,
                ),
            ] {
                WinHttpSetOption(Some(req.0), k, Some(&v.to_ne_bytes())).map_err(|_| Network)?;
            }
            WinHttpSendRequest(
                req.0,
                Some(&headers.encode_utf16().collect::<Vec<_>>()),
                None,
                0,
                0,
                0,
            )
            .map_err(|_| Network)?;
            WinHttpReceiveResponse(req.0, ptr::null_mut()).map_err(|_| Network)?;
            Stream {
                req,
                _connection: connection,
                _session: session,
            }
        };
        let h = &stream.req;
        let code = header(h, WINHTTP_QUERY_STATUS_CODE)?
            .ok_or(Network)?
            .parse()
            .map_err(|_| Network)?;
        if matches!(code, 408 | 429 | 500 | 502 | 503 | 504) {
            return Err(Network);
        }
        if matches!(code, 200 | 206) {
            validate_type(
                header(h, WINHTTP_QUERY_CONTENT_TYPE)?.as_deref(),
                header(h, WINHTTP_QUERY_CONTENT_ENCODING)?.as_deref(),
            )?;
        }
        Ok(Response {
            code,
            length: header(h, WINHTTP_QUERY_CONTENT_LENGTH)?
                .map(|n| n.parse().map_err(|_| Integrity))
                .transpose()?,
            range: header(h, WINHTTP_QUERY_CONTENT_RANGE)?,
            location: header(h, WINHTTP_QUERY_LOCATION)?,
            body: Box::new(stream),
        })
    }
}
pub fn validate_type(kind: Option<&str>, encoding: Option<&str>) -> Result<()> {
    if encoding.is_some_and(|s| !s.eq_ignore_ascii_case("identity"))
        || kind.is_some_and(|s| {
            matches!(
                s.split(';')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .to_ascii_lowercase()
                    .as_str(),
                "text/html" | "application/xhtml+xml"
            )
        })
    {
        return Err(Integrity);
    }
    Ok(())
}
pub fn check(t: &impl Transport, live: &impl Fn() -> Result<()>) -> Result<Option<Release>> {
    let end = Instant::now() + Duration::from_secs(18);
    let once = || {
        live()?;
        if Instant::now() >= end {
            return Err(Timeout);
        }
        let mut response = t.get(catalog::CATALOG, 0)?;
        if response.code != 200 || response.length.is_some_and(|n| n > catalog::LIMIT as u64) {
            return Err(Catalog);
        }
        let mut bytes = vec![];
        let mut buf = [0; 16384];
        loop {
            live()?;
            if Instant::now() >= end {
                return Err(Timeout);
            }
            let n = response.body.read(&mut buf).map_err(|_| Network)?;
            if n == 0 {
                break;
            }
            if bytes.len() + n > catalog::LIMIT {
                return Err(Catalog);
            }
            bytes.extend_from_slice(&buf[..n]);
        }
        if response.length.is_some_and(|n| n != bytes.len() as u64) {
            return Err(Network);
        }
        catalog::parse(&bytes)
    };
    for _ in 0..2 {
        match once() {
            Err(Network) => (),
            v => return v,
        }
    }
    once()
}
pub fn asset(
    t: &impl Transport,
    r: &Release,
    mirror: bool,
    offset: u64,
    live: &impl Fn() -> Result<()>,
) -> Result<Response> {
    let mut url = r.url(mirror);
    for hop in 0..=5 {
        live()?;
        if !allowed(&url, r, mirror) {
            return Err(Integrity);
        }
        let res = t.get(&url, offset)?;
        if !matches!(res.code, 301 | 302 | 303 | 307 | 308) {
            return Ok(res);
        }
        if hop == 5 {
            return Err(Integrity);
        }
        let next = res.location.ok_or(Integrity)?;
        url = if mirror && parts(&url)?.0 == "gitee.com" && next.starts_with("/ysrx2004/Open-Me/") {
            format!("https://gitee.com{next}")
        } else {
            next
        };
    }
    Err(Integrity)
}
