use std::{
    collections::BTreeMap,
    io::{self, Read, Seek, SeekFrom, Write},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, ToSocketAddrs},
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError, RwLock,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant, SystemTime},
};

use nsh_scene::{DisplayItem, DisplayList};
use rustc_hash::FxHashMap;
use skrifa::raw::{FontData, FontRead as _, tables::name::Name, types::NameId};

use crate::{Error, render::Cancel, segment_cache::Stamp};

const MAX_BYTES: u64 = 512 << 20;
const MAX_PREALLOC: usize = 256 << 10;
const TIMEOUT: Duration = Duration::from_secs(60);
const MAX_REDIRECTS: usize = 5;
const RETRIES: u32 = 2;
const RETRY_DELAY: Duration = Duration::from_millis(250);
const USER_AGENT: &str = concat!("supermotion/", env!("CARGO_PKG_VERSION"));
const CACHE_ENV: &str = "SUPERMOTION_CACHE";
const DEFAULT_CACHE: &str = ".supermotion/cache";
const MEDIA: &str = "media";
pub(crate) const SEGMENTS: &str = "segments";
const GOOGLE_CSS: &str = "https://fonts.googleapis.com/css2";
const HEAD_BYTES: usize = 16;
const DNS_CACHE_TTL: Duration = Duration::from_secs(60);
const DNS_CACHE_CAP: usize = 256;
const MAX_FETCH_WORKERS: usize = 8;
const MAX_NAME_TABLE_BYTES: usize = 4 << 20;
const FONT_FAMILY_CACHE_CAP: usize = 4096;

#[derive(Clone, Debug)]
pub struct RemoteAccess {
    network: bool,
    private_network: bool,
    cache: PathBuf,
    cancel: Cancel,
}

impl Default for RemoteAccess {
    fn default() -> Self {
        Self::new(false, false)
    }
}

impl RemoteAccess {
    pub fn new(network: bool, private_network: bool) -> Self {
        Self { network, private_network, cache: cache_root(), cancel: Cancel::new() }
    }

    pub fn with_cache(mut self, cache: impl Into<PathBuf>) -> Self {
        self.cache = cache.into();
        self
    }

    pub fn with_cancel(mut self, cancel: Cancel) -> Self {
        self.cancel = cancel;
        self
    }

    pub(crate) fn cache(&self) -> &Path {
        &self.cache
    }

    pub fn network(&self) -> bool {
        self.network
    }
}

pub fn cache_root() -> PathBuf {
    std::env::var_os(CACHE_ENV)
        .filter(|value| !value.is_empty())
        .map_or_else(|| PathBuf::from(DEFAULT_CACHE), PathBuf::from)
}

static POLICY: RwLock<Option<RemoteAccess>> = RwLock::new(None);

pub fn install(access: RemoteAccess) {
    *POLICY.write().unwrap_or_else(PoisonError::into_inner) = Some(access);
}

pub fn current() -> RemoteAccess {
    POLICY.read().unwrap_or_else(PoisonError::into_inner).clone().unwrap_or_default()
}

pub fn is_remote(src: &str) -> bool {
    let bytes = src.as_bytes();
    bytes.get(..7).is_some_and(|scheme| scheme.eq_ignore_ascii_case(b"http://"))
        || bytes.get(..8).is_some_and(|scheme| scheme.eq_ignore_ascii_case(b"https://"))
}

pub fn fetch(url: &str) -> Result<PathBuf, Error> {
    fetch_file(url).map_err(Error::invalid)
}

pub(crate) struct Fetched {
    pub url: String,
    pub bytes: Vec<u8>,
}

pub(crate) fn fetch_fresh(url: &str, limit: u64) -> Result<Fetched, String> {
    let access = current();
    if !access.network {
        return Err(format!("{url} needs --allow-network"));
    }
    download_bytes(url, &access, limit)
}

pub(crate) fn media_directory() -> Result<PathBuf, String> {
    let cache = current().cache;
    std::path::absolute(cache.join(MEDIA)).map_err(|error| format!("the cache folder {}: {error}", cache.display()))
}

fn fetch_file(url: &str) -> Result<PathBuf, String> {
    let access = current();
    if !access.network {
        return Err(format!("remote media needs --allow-network: {url}"));
    }
    if !is_remote(url) {
        return Err(format!("{url}: only http and https addresses are remote"));
    }
    let memo = (access.cache.clone(), url.to_owned());
    if let Some(path) = lock(&RESOLVED).get(&memo).filter(|path| path.is_file()).cloned() {
        return Ok(path);
    }
    let key = blake3::hash(url.as_bytes()).to_hex().to_string();
    let dir = media_directory()?;
    let path = share(dir.join(&key), || {
        if let Some(path) = cached(&dir, &key) {
            return Ok(path);
        }
        download(url, &access, &dir, MAX_BYTES)?.store(&dir, &key, url)
    })?;
    lock(&RESOLVED).insert(memo, path.clone());
    Ok(path)
}

pub(crate) fn fetch_all(urls: &[&str]) -> Result<Vec<PathBuf>, Error> {
    if urls.is_empty() {
        return Ok(Vec::new());
    }
    if urls.len() == 1 {
        return fetch(urls[0]).map(|path| vec![path]);
    }
    let mut unique: Vec<&str> = Vec::with_capacity(urls.len());
    let mut unique_map: FxHashMap<&str, usize> = FxHashMap::default();
    let mut indices: Vec<usize> = Vec::with_capacity(urls.len());
    for &url in urls {
        let index = *unique_map.entry(url).or_insert_with(|| {
            let index = unique.len();
            unique.push(url);
            index
        });
        indices.push(index);
    }
    if unique.len() == 1 {
        let path = fetch(unique[0])?;
        return Ok(vec![path; urls.len()]);
    }
    let outcomes: Vec<Mutex<Option<Result<PathBuf, Error>>>> = (0..unique.len()).map(|_| Mutex::new(None)).collect();
    let next = AtomicUsize::new(0);
    let workers = unique.len().min(MAX_FETCH_WORKERS);
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(&url) = unique.get(index) else {
                        break;
                    };
                    *lock(&outcomes[index]) = Some(fetch(url));
                }
            });
        }
    });
    let mut resolved = Vec::with_capacity(unique.len());
    for slot in outcomes {
        let result = lock(&slot).take().unwrap_or_else(|| Err(Error::invalid("remote fetch did not complete")));
        resolved.push(result?);
    }
    Ok(indices.into_iter().map(|index| resolved[index].clone()).collect())
}

pub(crate) fn resolve_images(list: &mut DisplayList) -> Result<(), Error> {
    let mut urls: Vec<Arc<str>> = Vec::new();
    list.visit(&mut |item| {
        if let DisplayItem::Image(image) = item
            && is_remote(&image.key)
            && !urls.iter().any(|known| known == &image.key)
        {
            urls.push(image.key.clone());
        }
    });
    if urls.is_empty() {
        return Ok(());
    }
    let refs: Vec<&str> = urls.iter().map(Arc::as_ref).collect();
    let paths = fetch_all(&refs)?;
    let map: FxHashMap<&str, Arc<str>> =
        refs.into_iter().zip(paths).map(|(url, path)| (url, Arc::from(path.display().to_string()))).collect();
    list.visit_mut(&mut |item| {
        if let DisplayItem::Image(image) = item
            && let Some(local) = map.get(image.key.as_ref())
        {
            image.key = local.clone();
        }
    });
    Ok(())
}

#[derive(Default)]
struct Flight {
    outcome: Mutex<Option<Result<PathBuf, String>>>,
    done: Condvar,
}

static FLIGHTS: Mutex<BTreeMap<PathBuf, Arc<Flight>>> = Mutex::new(BTreeMap::new());

static RESOLVED: Mutex<BTreeMap<(PathBuf, String), PathBuf>> = Mutex::new(BTreeMap::new());

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn share(key: PathBuf, load: impl FnOnce() -> Result<PathBuf, String>) -> Result<PathBuf, String> {
    let (flight, leader) = {
        let mut flights = lock(&FLIGHTS);
        match flights.get(&key) {
            Some(flight) => (flight.clone(), false),
            None => {
                let flight = Arc::new(Flight::default());
                flights.insert(key.clone(), flight.clone());
                (flight, true)
            }
        }
    };
    if !leader {
        let mut outcome = lock(&flight.outcome);
        loop {
            if let Some(found) = outcome.as_ref() {
                return found.clone();
            }
            outcome = flight.done.wait(outcome).unwrap_or_else(PoisonError::into_inner);
        }
    }
    let outcome = load();
    lock(&FLIGHTS).remove(&key);
    *lock(&flight.outcome) = Some(outcome.clone());
    flight.done.notify_all();
    outcome
}

struct DirIndex {
    mtime: Option<SystemTime>,
    files: FxHashMap<String, PathBuf>,
}

fn media_index() -> &'static Mutex<FxHashMap<PathBuf, DirIndex>> {
    static INDEX: OnceLock<Mutex<FxHashMap<PathBuf, DirIndex>>> = OnceLock::new();
    INDEX.get_or_init(Mutex::default)
}

fn scan_media_dir(dir: &Path) -> Option<DirIndex> {
    let mtime = std::fs::metadata(dir).ok().and_then(|meta| meta.modified().ok());
    let entries = std::fs::read_dir(dir).ok()?;
    let mut files = FxHashMap::default();
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let Some((stem, _)) = name.split_once('.') else {
            continue;
        };
        if !stem.is_empty() {
            files.entry(stem.to_owned()).or_insert(path);
        }
    }
    Some(DirIndex { mtime, files })
}

fn cached(dir: &Path, key: &str) -> Option<PathBuf> {
    let mtime = std::fs::metadata(dir).ok().and_then(|meta| meta.modified().ok());
    {
        let mut index = lock(media_index());
        if let Some(entry) = index.get_mut(dir)
            && mtime.is_some()
            && entry.mtime == mtime
        {
            if let Some(path) = entry.files.get(key) {
                if path.is_file() {
                    return Some(path.clone());
                }
                entry.files.remove(key);
            }
            return None;
        }
    }
    let scanned = scan_media_dir(dir)?;
    let found = scanned.files.get(key).filter(|path| path.is_file()).cloned();
    lock(media_index()).insert(dir.to_path_buf(), scanned);
    found
}

fn record_cached_media(dir: &Path, key: &str, path: &Path) {
    let mtime = std::fs::metadata(dir).ok().and_then(|meta| meta.modified().ok());
    let mut index = lock(media_index());
    if let Some(entry) = index.get_mut(dir) {
        entry.files.insert(key.to_owned(), path.to_path_buf());
        entry.mtime = mtime;
    }
}

fn invalidate_media_dir(dir: &Path) {
    let abs = std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf());
    let mut index = lock(media_index());
    index.remove(dir);
    index.remove(&abs);
    drop(index);
    lock(&RESOLVED).retain(|_, path| !path.starts_with(dir) && !path.starts_with(&abs));
}

enum Attempt {
    Retry(String),
    Fail(String),
}

struct Download {
    file: tempfile::NamedTempFile,
    head: Vec<u8>,
    content_type: Option<String>,
}

impl Download {
    fn store(self, dir: &Path, key: &str, url: &str) -> Result<PathBuf, String> {
        let path = dir.join(format!("{key}.{}", extension(&self.head, url, self.content_type.as_deref())));
        self.file.persist(&path).map_err(|error| format!("saving {}: {}", path.display(), error.error))?;
        record_cached_media(dir, key, &path);
        Ok(path)
    }
}

fn download(url: &str, access: &RemoteAccess, dir: &Path, limit: u64) -> Result<Download, String> {
    std::fs::create_dir_all(dir).map_err(|error| format!("creating {}: {error}", dir.display()))?;
    let mut retries: u32 = 0;
    loop {
        match get(url, access, dir, limit) {
            Ok(found) => return Ok(found),
            Err(Attempt::Retry(_)) if retries < RETRIES && !access.cancel.is_cancelled() => {
                retries += 1;
                std::thread::sleep(RETRY_DELAY * retries);
            }
            Err(Attempt::Retry(message) | Attempt::Fail(message)) => return Err(message),
        }
    }
}

#[expect(
    deprecated,
    reason = "ring is the provider that avoids cmake; media downloads need no post-quantum key exchange"
)]
fn tls_config() -> ureq::tls::TlsConfig {
    ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::Rustls)
        .unversioned_rustls_crypto_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .build()
}

pub(crate) fn one_shot_agent(timeout: Duration) -> ureq::Agent {
    ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .max_redirects(0)
            .user_agent(USER_AGENT)
            .proxy(None)
            .tls_config(tls_config())
            .timeout_global(Some(timeout))
            .build(),
    )
}

fn shared_agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::Agent::new_with_config(
            ureq::Agent::config_builder()
                .http_status_as_error(false)
                .max_redirects(0)
                .user_agent(USER_AGENT)
                .proxy(None)
                .tls_config(tls_config())
                .timeout_connect(Some(TIMEOUT))
                .timeout_resolve(Some(TIMEOUT))
                .timeout_recv_response(Some(TIMEOUT))
                .timeout_per_read(Some(TIMEOUT))
                .build(),
        )
    })
}

fn request_ok(
    url: &str,
    access: &RemoteAccess,
    limit: u64,
) -> Result<(String, ureq::http::Response<ureq::Body>, Option<u64>), Attempt> {
    let agent = shared_agent();
    let mut current = url.to_owned();
    for _ in 0..=MAX_REDIRECTS {
        let (host, port) = origin(&current).map_err(Attempt::Fail)?;
        check_address(&host, port, access).map_err(Attempt::Fail)?;
        let response = agent.get(current.as_str()).call().map_err(|error| transport_failure(&current, error))?;
        let status = response.status().as_u16();
        if (300..400).contains(&status) {
            let location = response
                .headers()
                .get("location")
                .and_then(|value| value.to_str().ok())
                .ok_or_else(|| Attempt::Fail(format!("{current}: HTTP {status} without a location")))?;
            current = redirect_target(&current, location).map_err(Attempt::Fail)?;
            continue;
        }
        if !(200..300).contains(&status) {
            let message = format!("{url}: HTTP {status}");
            return Err(if (500..600).contains(&status) { Attempt::Retry(message) } else { Attempt::Fail(message) });
        }
        let declared = response
            .headers()
            .get("content-length")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse::<u64>().ok());
        if declared.is_some_and(|length| length > limit) {
            return Err(Attempt::Fail(too_large(url, limit)));
        }
        return Ok((current, response, declared));
    }
    Err(Attempt::Fail(format!("{url}: more than {MAX_REDIRECTS} redirects")))
}

fn get(url: &str, access: &RemoteAccess, dir: &Path, limit: u64) -> Result<Download, Attempt> {
    let (_, response, _) = request_ok(url, access, limit)?;
    let content_type = response.headers().get("content-type").and_then(|value| value.to_str().ok()).map(str::to_owned);
    let mut file = tempfile::NamedTempFile::new_in(dir)
        .map_err(|error| Attempt::Fail(format!("writing {}: {error}", dir.display())))?;
    let head = read_body(response.into_body().into_reader(), &mut file, url, access, limit)?;
    Ok(Download { file, head, content_type })
}

fn origin(url: &str) -> Result<(String, u16), String> {
    match nsh_core::access::parse_url(url) {
        Some(parts) if matches!(parts.scheme.as_str(), "http" | "https") => {
            let default = if parts.scheme == "https" { 443 } else { 80 };
            let host = parts.host.trim_start_matches('[').trim_end_matches(']');
            Ok((host.to_owned(), parts.port.unwrap_or(default)))
        }
        _ => Err(format!("{url}: only http and https addresses are remote")),
    }
}

fn redirect_target(from: &str, location: &str) -> Result<String, String> {
    if let Some(scheme) = scheme_of(location)
        && !scheme.eq_ignore_ascii_case("http")
        && !scheme.eq_ignore_ascii_case("https")
    {
        return Err(format!("{from}: a redirect to {location} is not http or https"));
    }
    let next = resolve_location(from, location)
        .ok_or_else(|| format!("{from}: a redirect to {location:?} does not name an address"))?;
    if is_https(from) && !is_https(&next) {
        return Err(format!("{from}: a redirect from https to http is refused: {next}"));
    }
    Ok(next)
}

fn scheme_of(location: &str) -> Option<&str> {
    let head = location.split(['/', '?', '#']).next()?;
    let (scheme, _) = head.split_once(':')?;
    let valid = scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    valid.then_some(scheme)
}

pub(crate) fn resolve_location(base: &str, location: &str) -> Option<String> {
    if is_remote(location) {
        return Some(location.to_owned());
    }
    let (scheme, rest) = base.split_once("://")?;
    if let Some(network_path) = location.strip_prefix("//") {
        return Some(format!("{scheme}://{network_path}"));
    }
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, base_path) = rest.split_at(authority_end);
    let base_path = base_path.split(['?', '#']).next().unwrap_or_default();
    let (path, tail) = location.find(['?', '#']).map_or((location, ""), |at| location.split_at(at));
    let joined = if path.is_empty() {
        base_path.to_owned()
    } else if path.starts_with('/') {
        remove_dot_segments(path)
    } else {
        let directory = base_path.rfind('/').map_or("/", |at| &base_path[..=at]);
        remove_dot_segments(&format!("{directory}{path}"))
    };
    Some(format!("{scheme}://{authority}{joined}{tail}"))
}

fn remove_dot_segments(path: &str) -> String {
    let mut out = vec![""];
    let mut trailing = false;
    for segment in path.strip_prefix('/').unwrap_or(path).split('/') {
        trailing = false;
        match segment {
            "." => trailing = true,
            ".." => {
                if out.len() > 1 {
                    out.pop();
                }
                trailing = true;
            }
            other => out.push(other),
        }
    }
    let mut joined = out.join("/");
    if trailing {
        joined.push('/');
    }
    joined
}

fn is_https(url: &str) -> bool {
    url.as_bytes().get(..8).is_some_and(|scheme| scheme.eq_ignore_ascii_case(b"https://"))
}

fn transport_failure(url: &str, error: ureq::Error) -> Attempt {
    let message = format!("{url}: {error}");
    if matches!(error, ureq::Error::Timeout(_)) { Attempt::Retry(message) } else { Attempt::Fail(message) }
}

fn download_bytes(url: &str, access: &RemoteAccess, limit: u64) -> Result<Fetched, String> {
    let mut retries: u32 = 0;
    loop {
        match get_bytes(url, access, limit) {
            Ok(found) => return Ok(found),
            Err(Attempt::Retry(_)) if retries < RETRIES && !access.cancel.is_cancelled() => {
                retries += 1;
                std::thread::sleep(RETRY_DELAY * retries);
            }
            Err(Attempt::Retry(message) | Attempt::Fail(message)) => return Err(message),
        }
    }
}

fn prealloc_cap(declared: Option<u64>, limit: u64) -> usize {
    declared.map_or(0, |length| (length.min(limit) as usize).min(MAX_PREALLOC))
}

fn get_bytes(url: &str, access: &RemoteAccess, limit: u64) -> Result<Fetched, Attempt> {
    let (current, response, declared) = request_ok(url, access, limit)?;
    let mut bytes = Vec::with_capacity(prealloc_cap(declared, limit));
    read_body(response.into_body().into_reader(), &mut bytes, url, access, limit)?;
    Ok(Fetched { url: current, bytes })
}

fn read_body(
    mut body: impl Read,
    out: &mut impl Write,
    url: &str,
    access: &RemoteAccess,
    limit: u64,
) -> Result<Vec<u8>, Attempt> {
    let mut head = Vec::with_capacity(HEAD_BYTES);
    let mut total: u64 = 0;
    let mut chunk = vec![0; 64 << 10];
    loop {
        if access.cancel.is_cancelled() {
            return Err(Attempt::Fail(format!("{url}: the download was cancelled")));
        }
        let read = body.read(&mut chunk).map_err(|error| io_failure(url, error))?;
        if read == 0 {
            return Ok(head);
        }
        total += read as u64;
        if total > limit {
            return Err(Attempt::Fail(too_large(url, limit)));
        }
        let room = HEAD_BYTES - head.len();
        head.extend_from_slice(&chunk[..read.min(room)]);
        out.write_all(&chunk[..read]).map_err(|error| Attempt::Fail(format!("writing {url}: {error}")))?;
    }
}

fn io_failure(url: &str, error: io::Error) -> Attempt {
    let timed_out = error.kind() == io::ErrorKind::TimedOut
        || error
            .get_ref()
            .and_then(|inner| inner.downcast_ref::<ureq::Error>())
            .is_some_and(|inner| matches!(inner, ureq::Error::Timeout(_)));
    let message = format!("{url}: {error}");
    if timed_out { Attempt::Retry(message) } else { Attempt::Fail(message) }
}

fn too_large(url: &str, limit: u64) -> String {
    format!("{url}: larger than {} MB", limit >> 20)
}

fn check_address(host: &str, port: u16, access: &RemoteAccess) -> Result<(), String> {
    if access.private_network {
        return Ok(());
    }
    match resolve_host(host, port)?.into_iter().find(|ip| is_private(*ip)) {
        Some(ip) => Err(format!(
            "{host} is {ip}: private, loopback and link-local addresses are refused without --allow-private-network"
        )),
        None => Ok(()),
    }
}

type DnsCacheMap = FxHashMap<(String, u16), (Instant, Vec<IpAddr>)>;

fn dns_cache() -> &'static Mutex<DnsCacheMap> {
    static CACHE: OnceLock<Mutex<DnsCacheMap>> = OnceLock::new();
    CACHE.get_or_init(Mutex::default)
}

fn resolve_host(host: &str, port: u16) -> Result<Vec<IpAddr>, String> {
    if let Ok(address) = host.parse::<IpAddr>() {
        return Ok(vec![address]);
    }
    let key = (host.to_ascii_lowercase(), port);
    if let Some((stored, ips)) = lock(dns_cache()).get(&key)
        && stored.elapsed() < DNS_CACHE_TTL
    {
        return Ok(ips.clone());
    }
    let (sender, receiver) = std::sync::mpsc::channel();
    let target = (host.to_owned(), port);
    std::thread::spawn(move || {
        let found = target.to_socket_addrs().map(|addresses| addresses.map(|address| address.ip()).collect::<Vec<_>>());
        let _ = sender.send(found);
    });
    let resolved = match receiver.recv_timeout(TIMEOUT) {
        Ok(found) => found.map_err(|error| format!("{host}: {error}"))?,
        Err(_) => return Err(format!("{host}: the name did not resolve within {} s", TIMEOUT.as_secs())),
    };
    let mut cache = lock(dns_cache());
    if cache.len() >= DNS_CACHE_CAP {
        cache.retain(|_, (stored, _)| stored.elapsed() < DNS_CACHE_TTL);
        if cache.len() >= DNS_CACHE_CAP {
            cache.clear();
        }
    }
    cache.insert(key, (Instant::now(), resolved.clone()));
    Ok(resolved)
}

fn is_private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_private_v4(v4),
        IpAddr::V6(v6) => embedded_v4(v6).is_some_and(is_private_v4) || is_private_v6(v6),
    }
}

fn embedded_v4(ip: Ipv6Addr) -> Option<Ipv4Addr> {
    let segments = ip.segments();
    if let Some(mapped) = ip.to_ipv4_mapped() {
        Some(mapped)
    } else if segments[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
        Some(from_segments(segments[6], segments[7]))
    } else if segments[0] == 0x2002 {
        Some(from_segments(segments[1], segments[2]))
    } else {
        None
    }
}

fn from_segments(high: u16, low: u16) -> Ipv4Addr {
    let [a, b] = high.to_be_bytes();
    let [c, d] = low.to_be_bytes();
    Ipv4Addr::new(a, b, c, d)
}

fn is_private_v4(ip: Ipv4Addr) -> bool {
    let [first, second, third, _] = ip.octets();
    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || first == 0
        || first >= 224
        || (first == 100 && (64..128).contains(&second))
        || (first == 192 && second == 0 && third == 0)
        || (first == 198 && (18..20).contains(&second))
}

fn is_private_v6(ip: Ipv6Addr) -> bool {
    let first = ip.segments()[0];
    ip.is_loopback()
        || ip.is_unspecified()
        || first & 0xffc0 == 0xfe80
        || first & 0xffc0 == 0xfec0
        || first & 0xfe00 == 0xfc00
        || first & 0xff00 == 0xff00
}

pub(crate) fn extension(bytes: &[u8], url: &str, content_type: Option<&str>) -> String {
    sniff(bytes)
        .map(str::to_owned)
        .or_else(|| content_type.and_then(type_extension).map(str::to_owned))
        .or_else(|| url_extension(url))
        .unwrap_or_else(|| "bin".to_owned())
}

fn at(bytes: &[u8], start: usize, pattern: &[u8]) -> bool {
    bytes.get(start..start + pattern.len()) == Some(pattern)
}

pub(crate) fn sniff(bytes: &[u8]) -> Option<&'static str> {
    let kind = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        "png"
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        "jpg"
    } else if bytes.starts_with(b"GIF8") {
        "gif"
    } else if bytes.starts_with(b"RIFF") && at(bytes, 8, b"WEBP") {
        "webp"
    } else if bytes.starts_with(b"RIFF") && at(bytes, 8, b"WAVE") {
        "wav"
    } else if at(bytes, 4, b"ftyp") && at(bytes, 8, b"M4A ") {
        "m4a"
    } else if at(bytes, 4, b"ftyp") && at(bytes, 8, b"qt  ") {
        "mov"
    } else if at(bytes, 4, b"ftyp") && (at(bytes, 8, b"avif") || at(bytes, 8, b"avis")) {
        "avif"
    } else if at(bytes, 4, b"ftyp") && [b"heic", b"heix", b"mif1"].iter().any(|brand| at(bytes, 8, *brand)) {
        "heic"
    } else if at(bytes, 4, b"ftyp") {
        "mp4"
    } else if bytes.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
        "webm"
    } else if bytes.starts_with(b"OggS") {
        "ogg"
    } else if bytes.starts_with(b"fLaC") {
        "flac"
    } else if bytes.starts_with(b"ID3") || (bytes.len() > 1 && bytes[0] == 0xFF && (bytes[1] & 0xE0) == 0xE0) {
        "mp3"
    } else if bytes.starts_with(b"wOFF") {
        "woff"
    } else if bytes.starts_with(b"wOF2") {
        "woff2"
    } else if bytes.starts_with(&[0, 1, 0, 0]) || bytes.starts_with(b"true") {
        "ttf"
    } else if bytes.starts_with(b"OTTO") {
        "otf"
    } else if bytes.starts_with(b"<svg") {
        "svg"
    } else {
        return None;
    };
    Some(kind)
}

fn type_extension(content_type: &str) -> Option<&'static str> {
    let essence = content_type.split(';').next()?.trim().to_ascii_lowercase();
    Some(match essence.as_str() {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/svg+xml" => "svg",
        "image/apng" => "apng",
        "image/avif" => "avif",
        "image/heic" | "image/heif" => "heic",
        "video/mp4" => "mp4",
        "video/quicktime" => "mov",
        "video/webm" => "webm",
        "audio/mpeg" => "mp3",
        "audio/wav" | "audio/x-wav" => "wav",
        "audio/ogg" => "ogg",
        "audio/mp4" | "audio/x-m4a" => "m4a",
        "audio/flac" => "flac",
        "font/ttf" | "font/sfnt" | "application/x-font-ttf" | "application/font-sfnt" => "ttf",
        "font/otf" => "otf",
        "font/woff" => "woff",
        "font/woff2" => "woff2",
        "application/json" => "json",
        "text/css" => "css",
        "text/plain" => "txt",
        _ => return None,
    })
}

fn url_extension(url: &str) -> Option<String> {
    let path = nsh_core::access::parse_url(url)?.path;
    let name = path.split(['?', '#']).next()?.rsplit('/').next()?;
    let (_, extension) = name.rsplit_once('.')?;
    let lower = extension.to_ascii_lowercase();
    (!lower.is_empty() && lower.len() <= 5 && lower.bytes().all(|byte| byte.is_ascii_alphanumeric())).then_some(lower)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CacheInfo {
    pub directory: PathBuf,
    pub files: u64,
    pub bytes: u64,
}

pub fn cache_info(cache: &Path) -> Result<CacheInfo, Error> {
    folder_info(cache.join(MEDIA))
}

pub fn segment_cache_info(cache: &Path) -> Result<CacheInfo, Error> {
    folder_info(cache.join(SEGMENTS))
}

pub fn bake_cache_info(cache: &Path) -> Result<CacheInfo, Error> {
    folder_info(cache.join(crate::bake::BAKES))
}

fn folder_info(directory: PathBuf) -> Result<CacheInfo, Error> {
    let mut info = CacheInfo { directory: directory.clone(), files: 0, bytes: 0 };
    for path in files_in(&directory)? {
        info.files += 1;
        info.bytes +=
            std::fs::metadata(&path).map_err(|error| Error::io(format!("reading {}", path.display()), error))?.len();
    }
    Ok(info)
}

pub fn clear_cache(cache: &Path) -> Result<u64, Error> {
    let media = cache.join(MEDIA);
    let removed = clear_folder(&media)?;
    invalidate_media_dir(&media);
    Ok(removed)
}

pub fn clear_segment_cache(cache: &Path) -> Result<u64, Error> {
    clear_folder(&cache.join(SEGMENTS))
}

pub fn clear_bake_cache(cache: &Path) -> Result<u64, Error> {
    clear_folder(&cache.join(crate::bake::BAKES))
}

fn clear_folder(directory: &Path) -> Result<u64, Error> {
    let paths = files_in(directory)?;
    for path in &paths {
        std::fs::remove_file(path).map_err(|error| Error::io(format!("removing {}", path.display()), error))?;
    }
    Ok(paths.len() as u64)
}

fn files_in(directory: &Path) -> Result<Vec<PathBuf>, Error> {
    let entries = match std::fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(Error::io(format!("reading {}", directory.display()), error)),
    };
    let mut paths = Vec::new();
    for entry in entries {
        let path = entry.map_err(|error| Error::io(format!("reading {}", directory.display()), error))?.path();
        if path.is_file() {
            paths.push(path);
        }
    }
    paths.sort();
    Ok(paths)
}

#[derive(Clone, Debug)]
pub struct LocalFont {
    pub family: String,
    pub path: PathBuf,
    pub bytes: Vec<u8>,
}

type FontFamilyCacheMap = FxHashMap<(PathBuf, Stamp), Option<String>>;

fn font_family_cache() -> &'static Mutex<FontFamilyCacheMap> {
    static CACHE: OnceLock<Mutex<FontFamilyCacheMap>> = OnceLock::new();
    CACHE.get_or_init(Mutex::default)
}

fn read_name_table_family(path: &Path) -> Option<String> {
    let mut file = std::fs::File::open(path).ok()?;
    let mut header = [0u8; 12];
    file.read_exact(&mut header).ok()?;
    let table_header = if &header[0..4] == b"ttcf".as_slice() {
        let num_fonts = u32::from_be_bytes([header[8], header[9], header[10], header[11]]);
        if num_fonts == 0 {
            return None;
        }
        let mut first_offset = [0u8; 4];
        file.read_exact(&mut first_offset).ok()?;
        file.seek(SeekFrom::Start(u64::from(u32::from_be_bytes(first_offset)))).ok()?;
        let mut sub = [0u8; 12];
        file.read_exact(&mut sub).ok()?;
        sub
    } else {
        header
    };
    let sfnt = [table_header[0], table_header[1], table_header[2], table_header[3]];
    if !matches!(&sfnt, b"\x00\x01\x00\x00" | b"true" | b"OTTO") {
        return None;
    }
    let num_tables = usize::from(u16::from_be_bytes([table_header[4], table_header[5]]));
    if num_tables == 0 {
        return None;
    }
    let mut dir = vec![0u8; num_tables * 16];
    file.read_exact(&mut dir).ok()?;
    let mut has_head = false;
    let mut name_span: Option<(u32, u32)> = None;
    for record in dir.as_chunks::<16>().0 {
        let tag = &record[0..4];
        let offset = u32::from_be_bytes([record[8], record[9], record[10], record[11]]);
        let length = u32::from_be_bytes([record[12], record[13], record[14], record[15]]);
        if tag == b"head".as_slice() && length >= 54 {
            has_head = true;
        } else if tag == b"name".as_slice() {
            name_span = Some((offset, length));
        }
    }
    if !has_head {
        return None;
    }
    let (offset, length) = name_span?;
    let length = usize::try_from(length).ok()?;
    if length == 0 || length > MAX_NAME_TABLE_BYTES {
        return None;
    }
    file.seek(SeekFrom::Start(u64::from(offset))).ok()?;
    let mut name_bytes = vec![0u8; length];
    file.read_exact(&mut name_bytes).ok()?;
    let name = Name::read(FontData::new(&name_bytes)).ok()?;
    let find = |id: NameId| -> Option<String> {
        name.name_record()
            .iter()
            .filter(|r| r.name_id() == id && matches!((r.platform_id(), r.encoding_id()), (0, _) | (3, 0 | 1)))
            .find_map(|r| r.string(name.string_data()).ok())
            .map(|s| s.chars().collect())
    };
    find(NameId::TYPOGRAPHIC_FAMILY_NAME).or_else(|| find(NameId::FAMILY_NAME))
}

fn font_family_of_file(path: &Path) -> Result<String, Error> {
    if let Some(stamp) = Stamp::of(path)
        && let Some(Some(cached)) = lock(font_family_cache()).get(&(path.to_path_buf(), stamp)).cloned()
    {
        return Ok(cached);
    }
    if let Some(family) = read_name_table_family(path) {
        if let Some(stamp) = Stamp::of(path) {
            let mut cache = lock(font_family_cache());
            if cache.len() >= FONT_FAMILY_CACHE_CAP {
                cache.clear();
            }
            cache.insert((path.to_path_buf(), stamp), Some(family.clone()));
        }
        return Ok(family);
    }
    let bytes = std::fs::read(path).map_err(|error| Error::io(format!("reading {}", path.display()), error))?;
    let family =
        nsh_core::font_family(&bytes).map_err(|error| Error::invalid(format!("{}: {error}", path.display())))?;
    if let Some(stamp) = Stamp::of(path) {
        let mut cache = lock(font_family_cache());
        if cache.len() >= FONT_FAMILY_CACHE_CAP {
            cache.clear();
        }
        cache.insert((path.to_path_buf(), stamp), Some(family.clone()));
    }
    Ok(family)
}

fn font_family_cached_opt(path: &Path) -> Option<String> {
    let stamp = Stamp::of(path)?;
    let key = (path.to_path_buf(), stamp);
    if let Some(hit) = lock(font_family_cache()).get(&key).cloned() {
        return hit;
    }
    let family = read_name_table_family(path).or_else(|| {
        let bytes = std::fs::read(path).ok()?;
        nsh_core::font_family(&bytes).ok()
    });
    let mut cache = lock(font_family_cache());
    if cache.len() >= FONT_FAMILY_CACHE_CAP {
        cache.clear();
    }
    cache.insert(key, family.clone());
    family
}

fn sorted_font_paths(dir: &Path) -> Result<Vec<PathBuf>, Error> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(Error::io(format!("reading {}", dir.display()), error)),
    };
    let mut paths = Vec::new();
    for entry in entries {
        let path = entry.map_err(|error| Error::io(format!("reading {}", dir.display()), error))?.path();
        if is_font_file(&path) {
            paths.push(path);
        }
    }
    paths.sort();
    Ok(paths)
}

pub fn local_fonts(dir: &Path) -> Result<Vec<LocalFont>, Error> {
    let mut fonts = Vec::new();
    for path in sorted_font_paths(dir)? {
        let bytes = std::fs::read(&path).map_err(|error| Error::io(format!("reading {}", path.display()), error))?;
        let family =
            nsh_core::font_family(&bytes).map_err(|error| Error::invalid(format!("{}: {error}", path.display())))?;
        fonts.push(LocalFont { family, path, bytes });
    }
    Ok(fonts)
}

pub(crate) struct LocalFontHeader {
    pub(crate) family: String,
    pub(crate) path: PathBuf,
}

pub(crate) fn local_font_headers(dir: &Path) -> Result<Vec<LocalFontHeader>, Error> {
    let mut headers = Vec::new();
    for path in sorted_font_paths(dir)? {
        let family = font_family_of_file(&path)?;
        headers.push(LocalFontHeader { family, path });
    }
    Ok(headers)
}

pub(crate) fn local_fonts_matching(dir: &Path, family: &str) -> Result<Vec<LocalFont>, Error> {
    let mut fonts = Vec::new();
    for path in sorted_font_paths(dir)? {
        let found = font_family_of_file(&path)?;
        if found.eq_ignore_ascii_case(family) {
            let bytes =
                std::fs::read(&path).map_err(|error| Error::io(format!("reading {}", path.display()), error))?;
            fonts.push(LocalFont { family: found, path, bytes });
        }
    }
    Ok(fonts)
}

fn is_font_file(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("ttf") || extension.eq_ignore_ascii_case("otf"))
}

fn squeezed(name: &str) -> String {
    name.chars().filter(|c| !c.is_whitespace() && *c != '-').flat_map(char::to_lowercase).collect()
}

pub fn installed_fonts(family: &str) -> Vec<LocalFont> {
    let wanted = squeezed(family);
    let mut paths = Vec::new();
    for dir in system_font_dirs() {
        collect_candidates(&dir, &wanted, 0, &mut paths);
    }
    paths.sort();
    paths
        .into_iter()
        .filter_map(|path| {
            let found = font_family_cached_opt(&path)?;
            if !found.eq_ignore_ascii_case(family) {
                return None;
            }
            let bytes = std::fs::read(&path).ok()?;
            Some(LocalFont { family: found, path, bytes })
        })
        .collect()
}

pub(crate) fn system_font_dirs() -> Vec<PathBuf> {
    system_font_dirs_for(
        std::env::consts::OS,
        std::env::var_os("HOME").as_deref(),
        std::env::var_os("WINDIR").as_deref(),
        std::env::var_os("PREFIX").as_deref(),
    )
}

fn system_font_dirs_for(
    target_os: &str,
    home: Option<&std::ffi::OsStr>,
    windir: Option<&std::ffi::OsStr>,
    prefix: Option<&std::ffi::OsStr>,
) -> Vec<PathBuf> {
    let home = home.filter(|value| !value.is_empty()).map(PathBuf::from);
    match target_os {
        "macos" => {
            let mut dirs = vec![PathBuf::from("/System/Library/Fonts"), PathBuf::from("/Library/Fonts")];
            dirs.extend(home.map(|home| home.join("Library/Fonts")));
            dirs
        }
        "windows" => {
            windir.filter(|value| !value.is_empty()).map(|root| PathBuf::from(root).join("Fonts")).into_iter().collect()
        }
        "android" => {
            let mut dirs = vec![
                PathBuf::from("/system/fonts"),
                PathBuf::from("/product/fonts"),
                PathBuf::from("/system_ext/fonts"),
                PathBuf::from("/data/fonts/files"),
            ];
            if let Some(prefix) = prefix.filter(|value| !value.is_empty()) {
                dirs.push(PathBuf::from(prefix).join("share/fonts"));
            }
            if let Some(home) = home {
                dirs.push(home.join(".local/share/fonts"));
                dirs.push(home.join(".fonts"));
            }
            dirs
        }
        _ => {
            let mut dirs = vec![PathBuf::from("/usr/share/fonts"), PathBuf::from("/usr/local/share/fonts")];
            if let Some(home) = home {
                dirs.push(home.join(".local/share/fonts"));
                dirs.push(home.join(".fonts"));
            }
            dirs
        }
    }
}

fn collect_candidates(dir: &Path, wanted: &str, depth: u32, found: &mut Vec<PathBuf>) {
    const MAX_DEPTH: u32 = 3;
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for path in entries.filter_map(Result::ok).map(|entry| entry.path()) {
        if path.is_dir() {
            if depth < MAX_DEPTH {
                collect_candidates(&path, wanted, depth + 1, found);
            }
        } else if is_font_file(&path)
            && path.file_stem().and_then(|stem| stem.to_str()).is_some_and(|stem| squeezed(stem).starts_with(wanted))
        {
            found.push(path);
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FontFile {
    pub weight: u16,
    pub italic: bool,
    pub url: String,
}

pub fn google_font_files(family: &str, weights: &[u16], italic: bool) -> Result<Vec<FontFile>, Error> {
    if family.is_empty() || !family.chars().all(|c| c.is_ascii_alphanumeric() || c == ' ' || c == '-') {
        return Err(Error::invalid(format!("{family:?} is not a font family name Google Fonts takes")));
    }
    let mut weights = weights.to_vec();
    weights.sort_unstable();
    weights.dedup();
    let slants: &[bool] = if italic { &[false, true] } else { &[false] };
    let axes = slants
        .iter()
        .flat_map(|&slanted| weights.iter().map(move |&weight| (slanted, weight)))
        .map(|(slanted, weight)| if italic { format!("{},{weight}", u8::from(slanted)) } else { weight.to_string() })
        .collect::<Vec<_>>()
        .join(";");
    let axes = if italic { format!("ital,wght@{axes}") } else { format!("wght@{axes}") };
    let url = format!("{GOOGLE_CSS}?family={}:{axes}&display=swap", family.replace(' ', "+"));
    let css = fetch(&url).map_err(|error| refused(error, family, &weights))?;
    let css = std::fs::read_to_string(&css).map_err(|error| Error::io(format!("reading {}", css.display()), error))?;
    let faces = parse_faces(&css);
    slants
        .iter()
        .flat_map(|&slanted| weights.iter().map(move |&weight| (slanted, weight)))
        .map(|(slanted, weight)| {
            faces
                .iter()
                .find(|face| face.weight == weight && face.italic == slanted)
                .map(|face| FontFile { weight, italic: slanted, url: face.url.clone() })
                .ok_or_else(|| missing_face(family, weight, slanted, &faces))
        })
        .collect()
}

fn refused(error: Error, family: &str, weights: &[u16]) -> Error {
    if !error.to_string().ends_with("HTTP 400") {
        return error;
    }
    Error::invalid(format!(
        "Google Fonts has no {family:?} at weight {}: check the name and the weights at {}",
        listed(weights.iter().copied()),
        google_font_page(family)
    ))
}

pub(crate) fn google_font_page(family: &str) -> String {
    format!("https://fonts.google.com/specimen/{}", family.replace(' ', "+"))
}

fn missing_face(family: &str, weight: u16, italic: bool, faces: &[Face]) -> Error {
    let style = if italic { "italic " } else { "" };
    let has = listed(faces.iter().filter(|face| face.italic == italic).map(|face| face.weight));
    let has = if has.is_empty() { String::new() } else { format!("; it has {has}") };
    Error::invalid(format!("Google Fonts has no {style}face of {family:?} at weight {weight}{has}"))
}

fn listed(weights: impl IntoIterator<Item = u16>) -> String {
    weights.into_iter().map(|weight| weight.to_string()).collect::<Vec<_>>().join(", ")
}

#[derive(Debug, PartialEq, Eq)]
struct Face {
    weight: u16,
    italic: bool,
    url: String,
}

fn parse_faces(css: &str) -> Vec<Face> {
    css.split("@font-face")
        .skip(1)
        .filter_map(|block| block.split_once('{')?.1.split_once('}'))
        .filter_map(|(body, _)| face_of(body))
        .collect()
}

fn face_of(block: &str) -> Option<Face> {
    let mut italic = false;
    let mut weight = None;
    let mut url = None;
    for declaration in block.split(';') {
        let Some((name, value)) = declaration.split_once(':') else {
            continue;
        };
        let value = value.trim();
        match name.trim() {
            "font-style" => italic = value == "italic",
            "font-weight" => weight = value.parse::<u16>().ok(),
            "src" => {
                url = value.find("url(").and_then(|at| {
                    let tail = &value[at + 4..];
                    let end = tail.find(')')?;
                    Some(tail[..end].trim().trim_matches(['\'', '"']).to_owned())
                });
            }
            _ => {}
        }
    }
    Some(Face { weight: weight?, italic, url: url? })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_bytes_name_the_kind_and_the_type_or_url_name_it_otherwise() {
        assert_eq!(sniff(b"\x89PNG\r\n\x1a\nrest"), Some("png"));
        assert_eq!(sniff(b"RIFF\0\0\0\0WEBPVP8 "), Some("webp"));
        assert_eq!(sniff(b"\0\0\0\x18ftypmp42"), Some("mp4"));
        assert_eq!(sniff(b"\0\0\0\x18ftypM4A "), Some("m4a"));
        assert_eq!(sniff(b"{\"a\": 1}"), None);
        assert_eq!(extension(b"{}", "https://h.test/data.JSON?x=1", Some("application/json")), "json");
        assert_eq!(extension(b"{}", "https://h.test/feed", Some("text/css; charset=utf-8")), "css");
        assert_eq!(extension(b"{}", "https://h.test/feed", None), "bin");
    }

    #[test]
    fn private_addresses_are_the_ones_a_remote_source_may_not_reach() {
        assert!(is_private(IpAddr::V4(Ipv4Addr::LOCALHOST)));
        assert!(is_private(IpAddr::V4(Ipv4Addr::new(10, 1, 2, 3))));
        assert!(is_private(IpAddr::V4(Ipv4Addr::new(169, 254, 1, 1))));
        assert!(is_private(IpAddr::V4(Ipv4Addr::new(100, 64, 0, 1))));
        assert!(is_private(IpAddr::V6(Ipv6Addr::LOCALHOST)));
        assert!(is_private(IpAddr::V6("fd00::1".parse().unwrap())));
        assert!(is_private(IpAddr::V6("::ffff:127.0.0.1".parse().unwrap())));
        assert!(is_private(IpAddr::V4(Ipv4Addr::new(198, 19, 0, 1))));
        assert!(is_private(IpAddr::V4(Ipv4Addr::new(192, 0, 0, 8))));
        assert!(is_private(IpAddr::V4(Ipv4Addr::new(224, 0, 0, 251))));
        assert!(is_private(IpAddr::V4(Ipv4Addr::new(240, 0, 0, 1))));
        assert!(is_private(IpAddr::V6("ff02::1".parse().unwrap())));
        assert!(is_private(IpAddr::V6("fec0::1".parse().unwrap())));
        assert!(is_private(IpAddr::V6("64:ff9b::7f00:1".parse().unwrap())));
        assert!(is_private(IpAddr::V6("2002:7f00:1::".parse().unwrap())));
        assert!(!is_private(IpAddr::V6("64:ff9b::5db8:d822".parse().unwrap())));
        assert!(!is_private(IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34))));
        assert!(!is_private(IpAddr::V6("2606:4700::1111".parse().unwrap())));
    }

    #[test]
    fn the_css_api_answers_with_one_bare_face_per_weight_and_style() {
        let css = "@font-face {\n  font-family: 'Poppins';\n  font-style: normal;\n  font-weight: 400;\n  font-display: swap;\n  src: url(https://fonts.gstatic.com/s/poppins/v24/a.ttf) format('truetype');\n}\n@font-face {\n  font-family: 'Poppins';\n  font-style: italic;\n  font-weight: 700;\n  font-display: swap;\n  src: url(https://fonts.gstatic.com/s/poppins/v24/b.ttf) format('truetype');\n}\n";
        let faces = parse_faces(css);
        assert_eq!(faces.len(), 2);
        assert_eq!((faces[0].weight, faces[0].italic), (400, false));
        assert_eq!(faces[0].url, "https://fonts.gstatic.com/s/poppins/v24/a.ttf");
        assert_eq!((faces[1].weight, faces[1].italic), (700, true));
        assert_eq!(faces[1].url, "https://fonts.gstatic.com/s/poppins/v24/b.ttf");
    }

    #[test]
    fn a_weight_google_fonts_lacks_is_an_error_that_names_the_weights_it_has() {
        let face = |weight| Face { weight, italic: false, url: String::new() };
        let error = missing_face("Noto Color Emoji", 700, false, &[face(400)]).to_string();
        assert!(error.ends_with("has no face of \"Noto Color Emoji\" at weight 700; it has 400"), "{error}");
        let refusal = || Error::invalid("https://fonts.googleapis.com/css2?family=X: HTTP 400");
        let error = refused(refusal(), "Noto Color Emoji", &[600, 700]).to_string();
        assert!(error.contains("has no \"Noto Color Emoji\" at weight 600, 700"), "{error}");
        assert!(error.contains("https://fonts.google.com/specimen/Noto+Color+Emoji"), "{error}");
        let offline = refused(Error::invalid("no network"), "Poppins", &[400]).to_string();
        assert!(offline.ends_with("no network"), "{offline}");
    }

    #[test]
    fn a_missing_cache_is_empty_and_a_font_directory_that_is_missing_has_no_fonts() {
        let dir = tempfile::tempdir().expect("a temp dir");
        assert_eq!(cache_info(dir.path()).expect("reads").files, 0);
        assert_eq!(clear_cache(dir.path()).expect("clears"), 0);
        assert!(local_fonts(&dir.path().join("fonts")).expect("reads").is_empty());
    }
    #[test]
    fn a_redirect_keeps_the_scheme_secure_and_resolves_root_relative_locations() {
        assert_eq!(redirect_target("http://a.test:8080/x.png", "/y.png").expect("follows"), "http://a.test:8080/y.png");
        assert_eq!(redirect_target("https://a.test/x.png", "/y.png").expect("follows"), "https://a.test/y.png");
        assert_eq!(redirect_target("http://a.test/x", "https://b.test/z").expect("follows"), "https://b.test/z");
        let refused = redirect_target("https://a.test/x", "http://b.test/z").expect_err("refused");
        assert!(refused.contains("from https to http is refused"), "{refused}");
        assert!(redirect_target("http://a.test/x", "ftp://b.test/z").is_err());
        assert_eq!(
            redirect_target("https://a.test/x.png", "//cdn.test/y.png").expect("follows"),
            "https://cdn.test/y.png"
        );
        assert_eq!(redirect_target("http://a.test/dir/x.png", "y.png").expect("follows"), "http://a.test/dir/y.png");
        assert_eq!(redirect_target("http://a.test/dir/x.png", "../y.png").expect("follows"), "http://a.test/y.png");
        assert_eq!(redirect_target("http://a.test/x.png", "?size=2").expect("follows"), "http://a.test/x.png?size=2");
        assert_eq!(redirect_target("http://[::1]:8080/x", "/y").expect("follows"), "http://[::1]:8080/y");
        assert_eq!(redirect_target("http://a.test", "x.png").expect("follows"), "http://a.test/x.png");
        assert_eq!(
            redirect_target("http://a.test/x", "/r?u=http://b.test/y").expect("follows"),
            "http://a.test/r?u=http://b.test/y"
        );
    }

    #[test]
    fn an_ipv6_literal_host_is_checked_without_its_brackets() {
        assert_eq!(origin("http://[::1]:8080/x").expect("parses"), ("::1".to_owned(), 8080));
        assert_eq!(origin("https://[2606:4700::1111]/x").expect("parses"), ("2606:4700::1111".to_owned(), 443));
        let public = IpAddr::V6("2606:4700::1111".parse().expect("an address"));
        assert_eq!(resolve_host("2606:4700::1111", 443).expect("a literal needs no lookup"), vec![public]);
        let refused = check_address("::1", 8080, &RemoteAccess::new(true, false)).expect_err("refused");
        assert!(refused.contains("private, loopback"), "{refused}");
    }

    #[test]
    fn only_http_and_https_sources_are_remote() {
        assert!(is_remote("https://h.test/a.png"));
        assert!(is_remote("HTTP://h.test/a.png"));
        assert!(!is_remote("https:/h.test/a.png"));
        assert!(!is_remote("asset:/a.png"));
        assert!(!is_remote("data:image/png;base64,AAAA"));
    }

    #[test]
    fn a_fonts_folder_lists_the_family_of_each_font_file() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/remote/fonts");
        let fonts = local_fonts(&dir).expect("reads");
        assert_eq!(fonts.iter().map(|font| font.family.as_str()).collect::<Vec<_>>(), ["Custom"]);
        let headers = local_font_headers(&dir).expect("reads headers");
        assert_eq!(headers.iter().map(|header| header.family.as_str()).collect::<Vec<_>>(), ["Custom"]);
        assert_eq!(read_name_table_family(&headers[0].path).as_deref(), Some("Custom"));
    }

    #[test]
    fn prealloc_cap_bounds_untrusted_content_length() {
        assert_eq!(prealloc_cap(None, MAX_BYTES), 0);
        assert_eq!(prealloc_cap(Some(1024), MAX_BYTES), 1024);
        assert_eq!(prealloc_cap(Some(500 << 20), MAX_BYTES), MAX_PREALLOC);
        assert_eq!(prealloc_cap(Some(4096), 2048), 2048);
    }

    #[test]
    fn system_font_dirs_covers_android_system_and_termux_paths() {
        use std::ffi::OsStr;

        let dirs = system_font_dirs_for(
            "android",
            Some(OsStr::new("/data/data/com.termux/files/home")),
            None,
            Some(OsStr::new("/data/data/com.termux/files/usr")),
        );
        assert_eq!(
            dirs,
            [
                PathBuf::from("/system/fonts"),
                PathBuf::from("/product/fonts"),
                PathBuf::from("/system_ext/fonts"),
                PathBuf::from("/data/fonts/files"),
                PathBuf::from("/data/data/com.termux/files/usr/share/fonts"),
                PathBuf::from("/data/data/com.termux/files/home/.local/share/fonts"),
                PathBuf::from("/data/data/com.termux/files/home/.fonts"),
            ]
        );
    }
}
