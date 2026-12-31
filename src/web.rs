//! Scans and books from websites for the agent, which opens web pages with its own tools: slowly, and each only once.
//! What was fetched stays in the computer's local data until the user clears it.

use crate::convert;
use crate::pdf;
use crate::project::{ending, fold};
use crate::research::hash;
use crate::settings::local_dir;
use djvu_rs::{DjVuDocument, djvu_render::RenderOptions, djvu_render::render_pixmap};
use encoding_rs::Encoding;
use image::imageops::FilterType;
use image::{DynamicImage, ImageReader, Limits};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::io::Cursor;
use std::net::{IpAddr, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{Duration, SystemTime};
use url::Url;

/// Between two requests to one site, unless its robots.txt asks for more
const PAUSE: Duration = Duration::from_secs(2);
const LONGEST_PAUSE: Duration = Duration::from_secs(120);
/// A scanned church book can have hundreds of megabytes
const LARGEST_FILE: u64 = if cfg!(test) { 1 << 20 } else { 600 << 20 };
pub const LARGEST_SIDE: f32 = 8000.0;
/// How a DjVu file begins
const DJVU: &[u8] = b"AT&TFORM";
/// How a TIFF file begins, in each order of bytes. Archives put many pages into one.
const TIFF: [&[u8]; 2] = [b"II*\0", b"MM\0*"];
/// Characters of a text and pixels of a picture that the AI gets at once
const PART: usize = 30_000;
const VIEW: u32 = 1568;
/// Handwriting is read at least this much larger than the whole page is shown
const LEAST_ZOOM: f32 = 3.0;
/// How many places in a long text are told at once
const FINDS: usize = 40;
/// How many slices of a picture are shown at once
const SLICES: usize = 6;

pub const AGENT: &str = concat!("Heartwood/", env!("CARGO_PKG_VERSION"), " (family tree app)");

/// Something fetched, with its bytes in a file beside it
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Page {
    pub url: String,
    /// The media type, such as text/html
    pub kind: String,
    charset: Option<String>,
    #[serde(skip)]
    pub body: PathBuf,
}

impl Page {
    pub fn is_web_page(&self) -> bool {
        HTML.contains(&self.kind.as_str())
    }
}

/// What the AI is shown
#[derive(Debug)]
pub enum Shown {
    Text(String),
    /// A JPEG
    Picture(Vec<u8>),
}

fn site(url: &Url) -> Option<String> {
    url.host_str().map(|host| host.trim_start_matches("www.").to_lowercase())
}

/// Is a site another one, or a part of it?
pub fn within(site: &str, whole: &str) -> bool {
    site == whole || site.strip_suffix(whole).is_some_and(|rest| rest.ends_with('.'))
}

/// The site of an address, without "www."
pub fn site_of(url: &str) -> Option<String> {
    Url::parse(url).ok().and_then(|url| site(&url))
}

/// Do two addresses lead to the same page, however they are written?
pub fn same_page(a: &str, b: &str) -> bool {
    let plain = |url: &str| {
        let url = Url::parse(url.trim()).ok()?;
        Some((site(&url)?, url.port(), url.path().trim_end_matches('/').to_string(), url.query().map(String::from)))
    };
    plain(a).is_some_and(|a| plain(b) == Some(a))
}

/// May this address be opened for the AI?
fn allowed(url: &Url) -> Result<(), String> {
    if !matches!(url.scheme(), "http" | "https") || !url.username().is_empty() || url.password().is_some() {
        return Err("Only plain web addresses can be opened.".into());
    }
    site(url).ok_or("This address has no site.")?;
    Ok(())
}

/// Trees can come from other people, and must not lead the AI into the user's own network
fn public(url: &Url) -> Result<(), String> {
    let own = |ip: IpAddr| match ip.to_canonical() {
        IpAddr::V4(ip) => {
            let shared = ip.octets()[0] == 100 && ip.octets()[1] & 0xc0 == 64;
            ip.is_loopback()
                || ip.is_private()
                || ip.is_link_local()
                || ip.is_unspecified()
                || ip.is_broadcast()
                || shared
        }
        IpAddr::V6(ip) => ip.is_loopback() || ip.is_unspecified() || ip.is_unique_local() || ip.is_unicast_link_local(),
    };
    let address =
        (url.host_str().unwrap_or_default().trim_matches(['[', ']']), url.port_or_known_default().unwrap_or(80));
    // a name that is not found here may be known to a proxy, and otherwise the request fails
    let mut found = address.to_socket_addrs().into_iter().flatten();
    if !cfg!(test) && found.any(|address| own(address.ip())) {
        return Err("This address is inside the user's own network.".into());
    }
    Ok(())
}

pub fn pages_dir(tree: &Path) -> Result<PathBuf, String> {
    Ok(local_dir(tree)?.join("pages"))
}

/// Files that the user gave to the AI to read
pub fn documents_dir(tree: &Path) -> Result<PathBuf, String> {
    Ok(local_dir(tree)?.join("documents"))
}

fn site_dir(tree: &Path, url: &Url) -> Result<PathBuf, String> {
    let site: String = site(url).unwrap_or_default().replace(|c: char| !c.is_ascii_alphanumeric() && c != '.', "_");
    Ok(pages_dir(tree)?.join(format!("site-{site}"))) // the name can't be a reserved one
}

/// A page that was fetched before
pub fn kept(tree: &Path, url: &str) -> Option<Page> {
    let url = address(url).ok()?;
    let file = site_dir(tree, &url).ok()?.join(format!("{:016x}.json", hash(url.as_str())));
    let page: Page = serde_json::from_str(&fs::read_to_string(&file).ok()?).ok()?;
    let body = file.with_extension("bin");
    (page.url == url.as_str() && body.is_file()).then_some(Page { body, ..page })
}

fn address(url: &str) -> Result<Url, String> {
    let mut url = Url::parse(url.trim()).map_err(|_| "This is not a web address.")?;
    url.set_fragment(None);
    Ok(url)
}

struct Answer {
    status: u16,
    kind: String,
    charset: Option<String>,
    location: Option<String>,
    body: Vec<u8>,
}

fn request(url: &Url) -> Result<Answer, String> {
    static CLIENT: LazyLock<ureq::Agent> = LazyLock::new(|| {
        let config = ureq::Agent::config_builder().user_agent(AGENT).max_redirects(0).http_status_as_error(false);
        let config = config.timeout_connect(Some(Duration::from_secs(30)));
        let config = config.timeout_recv_response(Some(Duration::from_secs(60)));
        config.timeout_recv_body(Some(Duration::from_secs(20 * 60))).build().into()
    });
    let failed = |e| match e {
        ureq::Error::BodyExceedsLimit(_) => format!(
            "{url} is larger than {}, the most that Heartwood fetches. The user can download it in a browser and attach \
             the pages that matter.",
            size_text(LARGEST_FILE)
        ),
        e => format!("{url} could not be opened: {e}"),
    };
    let mut answer = CLIENT.get(url.as_str()).call().map_err(failed)?;
    let location = answer.headers().get("location").and_then(|to| to.to_str().ok()).map(String::from);
    let kind = answer.body().mime_type().unwrap_or("application/octet-stream").to_lowercase();
    let charset = answer.body().charset().map(String::from);
    let body = answer.body_mut().with_config().limit(LARGEST_FILE).read_to_vec().map_err(failed)?;
    Ok(Answer { status: answer.status().as_u16(), kind, charset, location, body })
}

/// Opens a page, or takes it from what was fetched before
pub fn open(tree: &Path, url: &str, again: bool) -> Result<Page, String> {
    let first = address(url)?;
    allowed(&first)?;
    if !again && let Some(page) = kept(tree, url) {
        return Ok(page);
    }
    let mut at = first.clone();
    for _ in 0..6 {
        allowed(&at)?;
        public(&at)?;
        let dir = site_dir(tree, &at)?;
        fs::create_dir_all(&dir).map_err(|e| format!("Could not make {}: {e}", dir.display()))?;
        let robots = robots(&dir, &at);
        if !robots.allows(&at) {
            return Err(format!(
                "{at} does not allow Heartwood to fetch it. Try it with your own browser tools before asking the user to \
                 open it."
            ));
        }
        wait(&dir, robots.pause);
        let answer = request(&at)?;
        if let (300..=399, Some(to)) = (answer.status, &answer.location) {
            at = at.join(to).map_err(|_| "The page leads to an address that is not valid.")?;
            at.set_fragment(None);
            continue;
        }
        if !(200..=299).contains(&answer.status) {
            return Err(format!("{at} answered with the error {}.", answer.status));
        }
        // kept under the address that was asked for
        let dir = site_dir(tree, &first)?;
        let body = dir.join(format!("{:016x}.bin", hash(first.as_str())));
        let page = Page { url: first.to_string(), kind: answer.kind, charset: answer.charset, body };
        let text = serde_json::to_string(&page).expect("a page is plain data");
        fs::create_dir_all(&dir)
            .and_then(|()| fs::write(&page.body, answer.body))
            .and_then(|()| fs::write(page.body.with_extension("json"), text))
            .map_err(|e| format!("Could not keep the page: {e}"))?;
        return Ok(page);
    }
    Err(format!("{first} leads from one page to the next without an end."))
}

/// So that a site is not asked faster than it likes, also by the next question to the AI
fn wait(dir: &Path, pause: Duration) {
    let last = dir.join("last");
    let since = fs::metadata(&last).and_then(|file| file.modified()).ok();
    let since = since.and_then(|time| SystemTime::now().duration_since(time).ok());
    if let Some(left) = since.and_then(|since| pause.checked_sub(since)) {
        std::thread::sleep(if cfg!(test) { Duration::ZERO } else { left });
    }
    fs::write(last, "").ok();
}

// ---------- robots.txt ----------

struct Robots {
    /// Whether a rule allows, and its pattern, for every program
    rules: Vec<(bool, String)>,
    pause: Duration,
}

/// Looked up once a day
fn robots(dir: &Path, url: &Url) -> Robots {
    let file = dir.join("robots.txt");
    let age = fs::metadata(&file).and_then(|file| file.modified()).ok().and_then(|time| time.elapsed().ok());
    if age.is_none_or(|age| age > Duration::from_secs(86_400)) {
        let answer = url.join("/robots.txt").map_err(|e| e.to_string()).and_then(|url| request(&url));
        // a site without the file has no rules
        let text = answer.ok().filter(|answer| answer.status == 200).map(|answer| answer.body);
        fs::write(&file, text.unwrap_or_default()).ok();
    }
    Robots::read(&String::from_utf8_lossy(&fs::read(&file).unwrap_or_default()))
}

impl Robots {
    fn read(text: &str) -> Self {
        let mut robots = Robots { rules: Vec::new(), pause: PAUSE };
        let (mut ours, mut naming) = (false, false);
        for line in text.lines() {
            let line = line.split('#').next().unwrap_or_default();
            let Some((key, value)) = line.split_once(':') else { continue };
            let (key, value) = (key.trim().to_lowercase(), value.trim());
            if key == "user-agent" {
                // several names can share the rules below them
                let name = value.to_lowercase();
                ours = (name == "*" || name == "heartwood") || naming && ours;
                naming = true;
                continue;
            }
            naming = false;
            match key.as_str() {
                "allow" | "disallow" if !value.is_empty() && ours => {
                    robots.rules.push((key == "allow", value.to_string()));
                }
                "crawl-delay" if ours => {
                    let seconds = value.parse::<f32>().ok().filter(|s| (0.0..=3600.0).contains(s)).unwrap_or(0.0);
                    robots.pause = Duration::from_secs_f32(seconds).clamp(robots.pause, LONGEST_PAUSE);
                }
                _ => {}
            }
        }
        robots
    }

    /// The longest rule that fits decides
    fn allows(&self, url: &Url) -> bool {
        let path = &url[url::Position::BeforePath..];
        let fits = |pattern: &str| {
            let end = if pattern.ends_with('$') { "$" } else { "" };
            let pattern = regex::escape(pattern.trim_end_matches('$')).replace("\\*", ".*");
            Regex::new(&format!("^{pattern}{end}")).is_ok_and(|pattern| pattern.is_match(path))
        };
        let rules = self.rules.iter().filter(|(_, pattern)| fits(pattern));
        rules.max_by_key(|(allow, pattern)| (pattern.len(), *allow)).is_none_or(|(allow, _)| *allow)
    }
}

// ---------- what the AI is shown ----------

const HTML: [&str; 2] = ["text/html", "application/xhtml+xml"];

/// Texts have parts and books have pages, which count from 1. With words to find, only the places that have them.
pub fn show(page: &Page, part: usize, find: &str) -> Result<Vec<Shown>, String> {
    let bytes = fs::read(&page.body).map_err(|e| format!("Could not read the page: {e}"))?;
    match page.kind.as_str() {
        kind if HTML.contains(&kind) => Err(scans_on(&markdown(page)?)),
        kind if kind.starts_with("text/") || kind == "application/json" => {
            show_text(&decode(&bytes, page.charset.as_deref()), part, find)
        }
        _ => show_file(&bytes, part, find),
    }
}

/// A web page as Markdown
fn markdown(page: &Page) -> Result<String, String> {
    let bytes = fs::read(&page.body).map_err(|e| format!("Could not read the page: {e}"))?;
    Ok(convert::page(&decode(&bytes, page.charset.as_deref()), Url::parse(&page.url).ok().as_ref()))
}

/// Small pictures that lead to the scans: the address of each, and where it leads. The others on a page are logos and
/// buttons, so it is the folder with the most of them.
fn previews(page: &Page, text: &str) -> Vec<(String, String)> {
    static PREVIEW: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\[!\[.*?\]\((https?://[^\s)]+)\)[^\]]*\]\((https?://[^\s)]+)\)").unwrap());
    let folder = |url: &str| url.rsplit_once('/').map(|(folder, _)| folder.to_string());
    let mut all: Vec<(String, String)> = Vec::new();
    for found in PREVIEW.captures_iter(text) {
        let (small, to) = (found[1].to_string(), found[2].to_string());
        // a book has a list of its own
        let leads = (is_picture(&to) || !is_scan(&to)) && site_of(&to) == site_of(&page.url) && to != page.url;
        if leads && !all.iter().any(|(_, known)| *known == to) {
            all.push((small, to));
        }
    }
    let count = |of: &str| all.iter().filter(|(small, _)| folder(small) == folder(of)).count();
    let Some(most) = all.iter().rev().max_by_key(|(small, _)| count(small)).map(|(small, _)| folder(small)) else {
        return all;
    };
    all.retain(|(small, _)| folder(small) == most);
    if all.len() > 1 { all } else { Vec::new() }
}

/// The name of a picture without what tells its size
fn picture_name(url: &str) -> String {
    static SIZE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)^(thumb(nail)?|small|th|tn)[-_.]|[-_.](thumb(nail)?|small|medium|large|full|th|tn|\d+x\d+|[smlt])$",
        )
        .unwrap()
    });
    let name = url.rsplit('/').next().unwrap_or_default();
    let name = name.split(['?', '#']).next().unwrap_or_default();
    SIZE.replace_all(name.rsplit_once('.').map_or(name, |(name, _)| name), "").to_lowercase()
}

/// What is on a page that shows small pictures of scans. None if it is another page.
pub fn gallery(page: &Page) -> Result<Option<String>, String> {
    if !page.is_web_page() {
        return Ok(None);
    }
    let all = previews(page, &markdown(page)?);
    let names = (1..).zip(&all).take(100).map(|(i, (small, _))| format!("\n{i}. {}", picture_name(small)));
    let names: String = names.collect();
    Ok((!all.is_empty()).then(|| {
        format!(
            "This web page shows {} scans as small previews. Open one in full size with this address and its number as \
             `part`. More of them can be on further pages, which your own tools for web pages show.{names}",
            all.len()
        )
    }))
}

/// The address of the large picture behind a preview on a page, and how many previews there are
pub fn gallery_scan(tree: &Path, page: &Page, number: usize, again: bool) -> Result<Option<(String, usize)>, String> {
    static ADDRESS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\]\((https?://[^\s)]+)\)").unwrap());
    if !page.is_web_page() {
        return Ok(None);
    }
    let text = markdown(page)?;
    let all = previews(page, &text);
    if all.is_empty() {
        return Ok(None);
    }
    let one = number.checked_sub(1).and_then(|i| all.get(i));
    let (small, to) = one.ok_or_else(|| format!("This page shows only {} scans.", all.len()))?;
    if is_picture(to) {
        return Ok(Some((to.clone(), all.len())));
    }
    let own = open(tree, to, again)?;
    if own.kind.starts_with("image/") {
        return Ok(Some((to.clone(), all.len())));
    }
    if !own.is_web_page() {
        return Err(format!("{to} is behind this preview, and is no picture. Open it by its own address."));
    }
    let own = markdown(&own)?;
    let pictures = ADDRESS.captures_iter(&own).map(|found| found[1].to_string());
    // what is on both pages belongs to the site
    let pictures: Vec<String> = pictures.filter(|url| is_picture(url) && !text.contains(&format!("({url})"))).collect();
    let same = pictures.iter().find(|url| picture_name(url) == picture_name(small));
    match same.or(if pictures.len() == 1 { pictures.first() } else { None }) {
        Some(url) => Ok(Some((url.clone(), all.len()))),
        None => Err(format!(
            "The full size of this scan was not found on {to}. Open that page with your own tools and look for the \
             address of the picture."
        )),
    }
}

/// What is said to someone who opens a web page as a scan
fn scans_on(page: &str) -> String {
    static LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\]\((https?://[^\s)]+)\)").unwrap());
    let links = LINK.captures_iter(page).map(|link| link.get(1).expect("it is in the pattern").as_str());
    let mut scans: Vec<&str> = links.filter(|url| is_scan(url)).collect();
    scans.dedup();
    let text = "This is a web page and not a scan. Open it with your own tools for web pages: first your fetch tool, then \
                a browser such as Claude in Chrome (also in Edge) or Lightpanda if fetching fails, before asking the user.";
    match scans.len() {
        0 => text.into(),
        n => format!("{text} These {n} pictures and books are on it:\n{}", scans[..n.min(100)].join("\n")),
    }
}

/// The path of an address in lower case, and its ending
fn path_of(url: &str) -> (String, String) {
    let path = Url::parse(url).map(|url| url.path().to_lowercase()).unwrap_or_default();
    let ending = path.rsplit_once('.').map_or(String::new(), |(_, ending)| ending.into());
    (path, ending)
}

fn is_picture(url: &str) -> bool {
    ["jpg", "jpeg", "png", "webp"].contains(&&*path_of(url).1)
}

fn is_scan(url: &str) -> bool {
    let (path, ending) = path_of(url);
    path.ends_with("/manifest") || is_picture(url) || BOOKS.contains(&&*ending)
}

/// The address of a page in a list of scans, as archives and libraries give it to their viewers (iiif.io), and how many
/// there are. Versions 2 and 3 name things differently.
pub fn listed_scan(page: &Page, number: usize) -> Result<Option<(String, usize)>, String> {
    let list = fs::read(&page.body).ok().filter(|body| body.first() == Some(&b'{'));
    let Some(list) = list.and_then(|body| serde_json::from_slice::<Value>(&body).ok()) else { return Ok(None) };
    let old = list["sequences"][0]["canvases"].as_array();
    let Some(scans) =
        old.or(list["items"].as_array()).filter(|_| list.to_string().contains("iiif.io/api/presentation"))
    else {
        return Ok(None);
    };
    let scan = number.checked_sub(1).and_then(|i| scans.get(i));
    let scan = scan.ok_or_else(|| format!("This book has {} pages.", scans.len()))?;
    let (picture, size) = match old {
        Some(_) => (&scan["images"][0]["resource"], "full"),
        None => (&scan["items"][0]["items"][0]["body"], "max"),
    };
    let id = |value: &Value| value["@id"].as_str().or(value["id"].as_str()).map(String::from);
    let service = if picture["service"].is_array() { &picture["service"][0] } else { &picture["service"] };
    let whole = id(service).map(|service| format!("{}/full/{size}/0/default.jpg", service.trim_end_matches('/')));
    let url = whole.or(id(picture)).ok_or("This page of the book has no picture.")?;
    let url =
        Url::parse(&page.url).and_then(|base| base.join(&url)).map_err(|_| "The picture has no valid address.")?;
    Ok(Some((url.to_string(), scans.len())))
}

/// The endings of files that are read as text. Web pages are here too, as a browser saves them.
pub const TEXTS: [&str; 8] = ["html", "htm", "txt", "md", "csv", "tsv", "ged", "json"];

/// The endings of the other files that can be shown, besides pictures
pub const BOOKS: [&str; 9] = ["pdf", "djvu", "djv", "tif", "tiff", "docx", "xlsx", "odt", "ods"];

/// A file that the user attached, or that belongs to a source
pub fn show_document(path: &Path, part: usize, find: &str) -> Result<Vec<Shown>, String> {
    let bytes = fs::read(path).map_err(|e| format!("Could not read the document: {e}"))?;
    match &*ending(path) {
        "html" | "htm" => show_text(&convert::page(&decode(&bytes, None), None), part, find),
        text if TEXTS.contains(&text) => show_text(&decode(&bytes, None), part, find),
        _ => show_file(&bytes, part, find),
    }
}

/// A picture, a book or an office file, whatever its name says
pub fn show_file(bytes: &[u8], part: usize, find: &str) -> Result<Vec<Shown>, String> {
    if let Some(text) = convert::office(bytes) {
        return show_text(&text?, part, find);
    }
    let part = part.max(1);
    let mut below = None;
    if bytes.starts_with(b"%PDF") || bytes.starts_with(DJVU) {
        // they read what strangers made, and a mistake in them must not end the conversation
        let read = std::panic::catch_unwind(|| book_text(bytes, part, find));
        match read.unwrap_or_else(|_| Err("The text in this book can't be read.".into())) {
            Ok(BookText::Whole(text)) => return Ok(vec![Shown::Text(text)]),
            Ok(BookText::Recognized(text)) if !text.trim().is_empty() => {
                below = Some(format!("Text of this page as a program recognized it, often with mistakes:\n\n{text}"));
            }
            Err(e) if !find.is_empty() => return Err(e),
            _ => {}
        }
    } else if !find.is_empty() {
        return Err("This is a picture, and only text can be searched.".into());
    }
    let (about, picture) = decoded(bytes, part)?;
    let mut shown = whole(about, picture)?;
    shown.extend(below.map(Shown::Text));
    Ok(shown)
}

/// A picture as large as the AI can see it at once
fn whole(mut about: String, mut picture: DynamicImage) -> Result<Vec<Shown>, String> {
    if picture.width().max(picture.height()) > VIEW {
        picture = picture.resize(VIEW, VIEW, FilterType::Triangle);
        about += " It is shown smaller than it is.";
    }
    Ok(vec![Shown::Text(about + " Use `zoom` to read writing in it."), Shown::Picture(jpeg_of(&picture)?)])
}

/// How a scan is made easier to read
#[derive(Clone, Copy, Default, PartialEq)]
pub struct Look {
    /// Degrees clockwise: 0, 90, 180 or 270
    pub turn: u64,
    /// Even out the paper and darken the ink
    pub contrast: bool,
}

impl Look {
    fn at(self, (mut about, picture): (String, DynamicImage)) -> (String, DynamicImage) {
        let picture = match self.turn {
            90 => picture.rotate90(),
            180 => picture.rotate180(),
            270 => picture.rotate270(),
            _ => picture,
        };
        if self.turn > 0 {
            about += &format!(" Turned by {} degrees, it is {} × {}.", self.turn, picture.width(), picture.height());
        }
        (about, if self.contrast { clearer(&picture) } else { picture })
    }
}

/// Every place is compared with the paper around it, so that stains and shadows go and faded ink stays
fn clearer(picture: &DynamicImage) -> DynamicImage {
    let mut grey = picture.to_luma8();
    let (width, height) = grey.dimensions();
    let small = image::imageops::resize(&grey, (width / 40).max(1), (height / 40).max(1), FilterType::Triangle);
    let paper = image::imageops::resize(&small, width, height, FilterType::Triangle);
    for (dot, paper) in grey.pixels_mut().zip(paper.pixels()) {
        let part = f32::from(dot.0[0]) / f32::from(paper.0[0].max(1));
        // half as dark as the paper is ink
        dot.0[0] = ((part - 0.5) / 0.5 * 255.0).clamp(0.0, 255.0) as u8;
    }
    grey.into()
}

/// A picture or a page of a book, made easier to read
pub fn show_clearer(bytes: &[u8], part: usize, look: Look) -> Result<Vec<Shown>, String> {
    let (about, picture) = look.at(decoded(bytes, part)?);
    whole(about, picture)
}

enum BookText {
    /// All there is to show: pages that are only text, or what was searched for
    Whole(String),
    /// What belongs to a scan
    Recognized(String),
}

fn book_text(bytes: &[u8], part: usize, find: &str) -> Result<BookText, String> {
    if bytes.starts_with(DJVU) {
        let book = DjVuDocument::parse(bytes).map_err(|e| format!("This DjVu book can't be read: {e}."))?;
        let text = |i: usize| book.page(i).ok().and_then(|page| page.text().ok()).flatten().unwrap_or_default();
        if find.is_empty() {
            return Ok(BookText::Recognized(if part <= book.page_count() { text(part - 1) } else { String::new() }));
        }
        return found((0..book.page_count()).map(|i| (i + 1, text(i))), "page", find).map(BookText::Whole);
    }
    let book = pdf::Book::open(bytes)?;
    if !find.is_empty() {
        return found(book.contents(1).map(|(number, page)| (number, page.text)), "page", find).map(BookText::Whole);
    }
    // short pages of text come together
    let (mut text, mut last) = (String::new(), part);
    for (number, page) in book.contents(part) {
        let written = !page.scan && page.text.chars().filter(|c| c.is_alphanumeric()).count() >= 20;
        if number == part && !written {
            return Ok(BookText::Recognized(page.text));
        }
        if !written || number > part && text.chars().count() + page.text.chars().count() > PART {
            break;
        }
        text += &format!("\n\n## Page {number}\n\n{}", page.text.trim());
        last = number;
    }
    if text.is_empty() {
        return Err(format!("This PDF has only {} pages.", book.len()));
    }
    let more = if last < book.len() { format!(" Go on with part: {}.", last + 1) } else { String::new() };
    Ok(BookText::Whole(format!(
        "Text of pages {part} to {last} of {} in the PDF.{more} `zoom` shows how a page looks.{text}",
        book.len()
    )))
}

fn show_text(text: &str, part: usize, find: &str) -> Result<Vec<Shown>, String> {
    if find.trim().is_empty() {
        return Ok(vec![part_of(text, part)]);
    }
    let characters: Vec<char> = text.chars().collect();
    let parts = characters.chunks(PART).map(|part| part.iter().collect());
    found((1..).zip(parts), "part", find).map(|text| vec![Shown::Text(text)])
}

/// The lines that have all the words, or have them together with the next line, and one line around them
fn found(parts: impl Iterator<Item = (usize, String)>, name: &str, find: &str) -> Result<String, String> {
    let words: Vec<String> = fold(find).split_whitespace().map(String::from).collect();
    if words.is_empty() {
        return Err("There are no words to find.".into());
    }
    let (mut out, mut count, mut empty, mut all) = (String::new(), 0, 0, 0);
    for (number, text) in parts {
        all += 1;
        empty += usize::from(text.trim().is_empty());
        let lines = wrapped(&text);
        let known: Vec<String> = lines.iter().map(|line| fold(line)).collect();
        let has = |i: usize, word: &String| known.get(i).is_some_and(|line| line.contains(word));
        let hit = |i: &usize| {
            words.iter().all(|word| has(*i, word) || has(i + 1, word))
                && words.iter().any(|word| has(*i, word))
                && (words.iter().all(|word| has(*i, word)) || !words.iter().all(|word| has(i + 1, word)))
        };
        let hits: Vec<usize> = (0..lines.len()).filter(hit).collect();
        let mut told = 0;
        for i in &hits {
            count += 1;
            if count > FINDS {
                continue;
            }
            let (from, to) = (i.saturating_sub(1).max(told), (i + 2).min(lines.len()));
            if told == 0 {
                out += &format!("\n\n## {} {number}\n", if name == "page" { "Page" } else { "Part" });
            } else if from > told {
                out += "\n…";
            }
            (from..to).for_each(|i| out += &format!("\n{}", lines[i]));
            told = told.max(to);
        }
    }
    let unread = match empty {
        0 => String::new(),
        _ if empty == all => return Err(format!("There is no text in this file, only pictures of {all} {name}s.")),
        _ => format!(" {empty} of {all} {name}s are only pictures, and were not searched."),
    };
    Ok(match count {
        0 => format!("Nothing has all of these words. Try fewer, or only the beginning of a name.{unread}"),
        1..=FINDS => format!("{count} places in {all} {name}s.{unread}{out}"),
        _ => {
            format!("{count} places in {all} {name}s, the first {FINDS} are below. More words give fewer.{unread}{out}")
        }
    })
}

/// Lines short enough to be told
pub fn wrapped(text: &str) -> Vec<String> {
    let mut lines = Vec::new();
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        let mut short = String::new();
        for word in line.split(' ') {
            if short.len() + word.len() > 300 && !short.is_empty() {
                lines.push(std::mem::take(&mut short));
            }
            short += if short.is_empty() { "" } else { " " };
            short += word;
        }
        lines.push(short);
    }
    lines
}

/// What to look at closely
pub struct Zoom {
    pub part: usize,
    /// Left, top, right and bottom in percent
    pub area: [f32; 4],
    /// How much larger than the whole picture is shown
    pub times: f32,
    /// The first slice to show, from 1
    pub from: usize,
    pub look: Look,
}

/// Cuts an area into enlarged slices, in the order of reading. They overlap, so that every word is whole in one.
pub fn zoom(bytes: &[u8], zoom: &Zoom) -> Result<Vec<Shown>, String> {
    let (about, picture) = zoom.look.at(decoded(bytes, zoom.part)?);
    let (width, height) = (picture.width() as f32, picture.height() as f32);
    let [left, top, right, bottom] = zoom.area.map(|percent| percent.clamp(0.0, 100.0) / 100.0);
    let (left, top, right, bottom) = (left * width, top * height, right * width, bottom * height);
    if right - left < 10.0 || bottom - top < 10.0 {
        return Err("The area is left, top, right and bottom in percent, and this one is empty.".into());
    }
    let times = zoom.times.clamp(LEAST_ZOOM, 10.0);
    let scale = times * (VIEW as f32 / width.max(height)).min(1.0);
    // where slices of this size begin
    let cut = |from: f32, to: f32, size: f32| -> Vec<(f32, f32)> {
        let size = size.min(to - from);
        let count = ((to - from - size) / (size * 0.85)).ceil() as usize + 1;
        let step = if count > 1 { (to - from - size) / (count - 1) as f32 } else { 0.0 };
        (0..count).map(|i| (from + step * i as f32, size)).collect()
    };
    let (columns, rows) = (cut(left, right, VIEW as f32 / scale), cut(top, bottom, VIEW as f32 / 2.0 / scale));
    let slices: Vec<_> = rows.iter().flat_map(|y| columns.iter().map(move |x| (*x, *y))).collect();
    let (count, first) = (slices.len(), zoom.from.max(1));
    if first > count {
        return Err(format!("This area has only {count} slices."));
    }
    let last = count.min(first + SLICES - 1);
    let mut shown = vec![Shown::Text(format!("{about} Enlarged {times} times, slices {first} to {last} of {count}."))];
    for (number, ((x, w), (y, h))) in (1..).zip(slices).skip(first - 1).take(SLICES) {
        let slice = picture.crop_imm(x as u32, y as u32, w.ceil() as u32, h.ceil() as u32);
        let size = |length: u32| ((length as f32 * scale) as u32).clamp(1, VIEW);
        let slice = slice.resize_exact(size(slice.width()), size(slice.height()), FilterType::CatmullRom);
        let place = [x / width, y / height, (x + w) / width, (y + h) / height].map(|part| (part * 100.0).round());
        shown.push(Shown::Text(format!("Slice {number}, area {place:?}:")));
        shown.push(Shown::Picture(jpeg_of(&slice)?));
    }
    if last < count {
        shown.push(Shown::Text(format!("For the rest, call this again with from: {}, or a smaller area.", last + 1)));
    }
    Ok(shown)
}

/// A file that can have many pages: a PDF, a DjVu book or a TIFF
pub fn is_book(bytes: &[u8]) -> bool {
    bytes.starts_with(b"%PDF") || bytes.starts_with(DJVU) || TIFF.iter().any(|start| bytes.starts_with(start))
}

/// One page of a book as a JPEG, to keep it without the others
pub fn page_of(bytes: &[u8], part: usize) -> Result<Vec<u8>, String> {
    jpeg_of(&decoded(bytes, part)?.1)
}

/// The picture in a file, or on a page of a book, and what there is to say about it
fn decoded(bytes: &[u8], part: usize) -> Result<(String, DynamicImage), String> {
    let part = part.max(1);
    let (page, picture) = if bytes.starts_with(DJVU) {
        // it reads what strangers made, and a mistake in it must not end the conversation
        let read = std::panic::catch_unwind(|| djvu(bytes, part));
        let (picture, count) = read.unwrap_or_else(|_| Err("This DjVu book is damaged.".into()))?;
        (format!("Page {part} of {count} in the DjVu book. "), picture)
    } else if bytes.starts_with(b"%PDF") {
        let read = std::panic::catch_unwind(|| pdf::Book::open(bytes).and_then(|b| Ok((b.picture(part)?, b.len()))));
        let (picture, count) = read.unwrap_or_else(|_| Err("This page of the PDF is damaged.".into()))?;
        (format!("Page {part} of {count} in the PDF. "), picture)
    } else if is_book(bytes) {
        let (page, count) = tiff_page(bytes, part)?;
        (format!("Page {part} of {count} in the TIFF. "), self::picture(&page)?)
    } else {
        (String::new(), picture(bytes)?)
    };
    Ok((format!("{page}It is {} × {}.", picture.width(), picture.height()), picture))
}

/// A page of a DjVu book, and how many there are
fn djvu(bytes: &[u8], number: usize) -> Result<(DynamicImage, usize), String> {
    let failed = |e: &dyn std::fmt::Display| format!("This DjVu book can't be read: {e}.");
    let book = DjVuDocument::parse(bytes).map_err(|e| failed(&e))?;
    let count = book.page_count();
    if number > count {
        return Err(format!("This book has only {count} pages."));
    }
    let failed = |e: &dyn std::fmt::Display| format!("Page {number} of this DjVu book can't be read: {e}. Others may.");
    let page = book.page(number - 1).map_err(|e| failed(&e))?;
    let (width, height) = (u32::from(page.width()), u32::from(page.height()));
    let scale = (LARGEST_SIDE / width.max(height).max(1) as f32).min(1.0);
    let size = |length: u32| ((length as f32 * scale) as u32).max(1);
    let options = RenderOptions { width: size(width), height: size(height), ..Default::default() };
    let page = render_pixmap(page, &options).map_err(|e| failed(&e))?;
    let picture = image::RgbaImage::from_raw(page.width, page.height, page.data).ok_or("This page can't be shown.")?;
    Ok((picture.into(), count))
}

/// A TIFF that begins with another of its pages, and how many there are. Its pages are a chain, in which each says
/// where the next one is.
fn tiff_page(bytes: &[u8], number: usize) -> Result<(Vec<u8>, usize), String> {
    let small = bytes[0] == b'I';
    let read = |at: usize, size: usize| -> Option<usize> {
        let number = bytes.get(at..at.checked_add(size)?)?.iter();
        let add = |all: usize, byte: &u8| all << 8 | usize::from(*byte);
        Some(if small { number.rev().fold(0, add) } else { number.fold(0, add) })
    };
    let mut pages = Vec::new();
    let mut at = read(4, 4).unwrap_or(0);
    // a damaged one could lead in a circle
    while at != 0 && !pages.contains(&at) && pages.len() < 10_000 {
        let Some(entries) = read(at, 2) else { break };
        pages.push(at);
        at = read(at + 2 + entries * 12, 4).unwrap_or(0);
    }
    let start = pages.get(number - 1).ok_or_else(|| format!("This TIFF has only {} pages.", pages.len()))?;
    let start = *start as u32;
    let mut page = bytes.to_vec();
    page[4..8].copy_from_slice(&if small { start.to_le_bytes() } else { start.to_be_bytes() });
    Ok((page, pages.len()))
}

fn picture(bytes: &[u8]) -> Result<DynamicImage, String> {
    let unreadable = "This is no kind of file that can be shown. Ask the user to look at it, or to attach it as a PDF \
                      or a picture.";
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format().map_err(|e| e.to_string())?;
    let mut limits = Limits::default();
    limits.max_alloc = Some(1 << 30);
    reader.limits(limits);
    reader.decode().map_err(|_| unreadable.into())
}

fn jpeg_of(picture: &DynamicImage) -> Result<Vec<u8>, String> {
    let mut jpeg = Vec::new();
    let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 85);
    DynamicImage::from(picture.to_rgb8()).write_with_encoder(encoder).map_err(|e| e.to_string())?;
    Ok(jpeg)
}

fn part_of(text: &str, number: usize) -> Shown {
    let characters = text.chars().count();
    let (number, parts) = (number.max(1), characters.div_ceil(PART).max(1));
    let part: String = text.chars().skip((number - 1) * PART).take(PART).collect();
    Shown::Text(if parts == 1 { part } else { format!("Part {number} of {parts}.\n\n{part}") })
}

fn decode(bytes: &[u8], charset: Option<&str>) -> String {
    static META: LazyLock<regex::bytes::Regex> =
        LazyLock::new(|| regex::bytes::Regex::new(r#"(?i)<meta[^>]{0,200}charset=["']?([a-z0-9_-]+)"#).unwrap());
    let start = &bytes[..bytes.len().min(4096)];
    let named = charset.map(|name| name.as_bytes().to_vec()).or_else(|| Some(META.captures(start)?[1].to_vec()));
    let encoding = named.and_then(|name| Encoding::for_label(&name)).unwrap_or(encoding_rs::UTF_8);
    encoding.decode(bytes).0.into_owned()
}

// ---------- what is kept ----------

/// The trees that have pages or documents in the local data: a name, the folder, and bytes
pub fn storage() -> Vec<(String, PathBuf, u64)> {
    fn size(dir: &Path) -> u64 {
        let entries = fs::read_dir(dir).into_iter().flatten().flatten();
        entries
            .map(
                |entry| {
                    if entry.path().is_dir() { size(&entry.path()) } else { entry.metadata().map_or(0, |m| m.len()) }
                },
            )
            .sum()
    }
    let trees = crate::settings::local_data().and_then(|dir| fs::read_dir(dir).ok()).into_iter().flatten().flatten();
    let trees = trees.filter(|entry| entry.path().is_dir()).map(|entry| {
        let name = entry.file_name().to_string_lossy().into_owned();
        let name = name.rsplit_once('-').map_or(name.clone(), |(name, _)| name.to_string());
        let dir = entry.path();
        (name, dir.clone(), size(&dir.join("pages")) + size(&dir.join("documents")))
    });
    let mut trees: Vec<_> = trees.filter(|(_, _, size)| *size > 0).collect();
    trees.sort_by_key(|(_, _, size)| std::cmp::Reverse(*size));
    trees
}

/// Removes the pages and documents of a tree. Chats and proposals stay, and so does the tree itself.
pub fn clear(dir: &Path) -> Result<(), String> {
    for part in ["pages", "documents"].map(|part| dir.join(part)) {
        if part.exists() {
            fs::remove_dir_all(&part).map_err(|e| format!("Could not remove {}: {e}", part.display()))?;
        }
    }
    Ok(())
}

/// "12 MB"
pub fn size_text(bytes: u64) -> String {
    match bytes {
        0..1_000 => format!("{bytes} bytes"),
        1_000..1_000_000 => format!("{} KB", bytes / 1_000),
        1_000_000..1_000_000_000 => format!("{} MB", bytes / 1_000_000),
        _ => format!("{:.1} GB", bytes as f64 / 1e9),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    /// A small website: paths with their answers. Returns its address and the paths that were asked for.
    pub fn website(pages: Vec<(&'static str, String, Vec<u8>)>) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let asked = Arc::new(Mutex::new(Vec::new()));
        let log = asked.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut lines = BufReader::new(stream.try_clone().unwrap()).lines().map_while(Result::ok);
                let Some(first) = lines.next() else { continue };
                lines.take_while(|line| !line.is_empty()).for_each(drop);
                let path = first.split(' ').nth(1).unwrap().to_string();
                let page = pages.iter().find(|(known, _, _)| *known == path);
                let none = ("", "404 Not Found\r\n".to_string(), Vec::new());
                let (_, head, body) = page.unwrap_or(&none);
                log.lock().unwrap().push(path);
                write!(stream, "HTTP/1.1 {head}Content-Length: {}\r\nConnection: close\r\n\r\n", body.len()).unwrap();
                stream.write_all(body).unwrap();
            }
        });
        (address, asked)
    }

    pub fn jpeg(width: u32, height: u32) -> Vec<u8> {
        let noise = |x: u32, y: u32| image::Rgb([((x * 7) ^ (y * 13)) as u8, (x * y) as u8, (x ^ y) as u8]);
        let mut jpeg = Cursor::new(Vec::new());
        let picture = DynamicImage::from(image::RgbImage::from_fn(width, height, noise));
        picture.write_to(&mut jpeg, image::ImageFormat::Jpeg).unwrap();
        jpeg.into_inner()
    }

    #[test]
    fn opens_scans() {
        let dir = tempfile::tempdir().unwrap();
        let html = "200 OK\r\nContent-Type: text/html; charset=windows-1257\r\n".to_string();
        let picture = "200 OK\r\nContent-Type: image/jpeg\r\n".to_string();
        let (site, asked) = website(vec![
            ("/robots.txt", "200 OK\r\n".into(), b"User-agent: *\nDisallow: /private\nCrawl-delay: 10".to_vec()),
            ("/", html, b"<p>\xd0ilal\xeb</p><a href=/12.djvu>1</a><a href=/b>2</a><img src=/1.jpg>".to_vec()),
            ("/1.jpg", picture.clone(), jpeg(300, 300)),
            ("/old", "302 Found\r\nLocation: /1.jpg#top\r\n".into(), vec![]),
            ("/large", picture, vec![0; LARGEST_FILE as usize + 1]),
        ]);
        let open = |path: &str| open(dir.path(), &format!("{site}{path}"), false);
        for _ in 0..2 {
            assert!(matches!(&show(&open("/1.jpg").unwrap(), 1, "").unwrap()[..], [_, Shown::Picture(_)]));
        }
        assert_eq!(*asked.lock().unwrap(), ["/robots.txt", "/1.jpg"], "the second time from the cache");
        let Err(told) = show(&open("/").unwrap(), 1, "") else { panic!() };
        assert!(
            told.ends_with(&format!("These 2 pictures and books are on it:\n{site}/12.djvu\n{site}/1.jpg")),
            "{told}"
        );
        assert_eq!(fs::read(open("/old").unwrap().body).unwrap(), jpeg(300, 300));
        assert!(open("/private/1").unwrap_err().contains("browser"));
        assert!(open("/none").unwrap_err().contains("404"));
        assert!(open("/large").unwrap_err().contains("larger than"));

        clear(&local_dir(dir.path()).unwrap()).unwrap();
        assert!(kept(dir.path(), &site).is_none());
    }

    #[test]
    fn galleries() {
        let dir = tempfile::tempdir().unwrap();
        let head = |kind: &str| format!("200 OK\r\nContent-Type: {kind}\r\n");
        let index = "<a href=/><img src=/logo.png></a>
            <a href='1_large.html'><img src='thumb/01%20List.jpg'></a><a href='2_large.html'><img src='thumb/02.jpg'></a>
            <a href='3.html'><img src='thumb/03.jpg'></a><a href='/full/04.jpg'><img src='thumb/04.jpg'></a>";
        let (site, _) = website(vec![
            ("/g/index.html", head("text/html"), index.into()),
            (
                "/g/1_large.html",
                head("text/html"),
                "<img src=/logo.png><a href=index.html><img src='large/01%20List.jpg'></a><img src=ad.jpg>".into(),
            ),
            ("/g/2_large.html", head("text/html"), "<img src=/logo.png><img src=x.jpg>".into()),
            ("/g/3.html", head("text/html"), "<img src=x.jpg><img src=y.jpg>".into()),
        ]);
        let page = open(dir.path(), &format!("{site}/g/index.html"), false).unwrap();
        let told = gallery(&page).unwrap().unwrap();
        assert!(told.contains("shows 4 scans") && told.ends_with("3. 03\n4. 04"), "{told}");
        let scan = |number| gallery_scan(dir.path(), &page, number, false);
        assert_eq!(scan(1), Ok(Some((format!("{site}/g/large/01%20List.jpg"), 4))));
        assert_eq!(scan(2), Ok(Some((format!("{site}/g/x.jpg"), 4))));
        assert!(scan(3).unwrap_err().contains("/g/3.html"));
        assert_eq!(scan(4), Ok(Some((format!("{site}/full/04.jpg"), 4))));
        assert!(scan(5).is_err() && scan(0).is_err());
        assert_eq!(gallery(&open(dir.path(), &format!("{site}/g/3.html"), false).unwrap()), Ok(None));
        assert_eq!(picture_name("https://a.org/tn_Page_7-150x150.jpg?x=1"), "page_7");
    }

    #[test]
    fn turned_and_clearer() {
        // faint ink on a page that gets darker to the right
        let page = image::GrayImage::from_fn(400, 200, |x, y| {
            let paper = 230 - (x / 4) as u8;
            image::Luma([if x % 40 < 3 && y < 100 { paper / 10 * 7 } else { paper }])
        });
        let (about, turned) = Look { turn: 90, contrast: true }.at(("It.".into(), page.into()));
        assert!(about.ends_with("it is 200 × 400."), "{about}");
        let grey = turned.to_luma8();
        let (ink, paper) = (grey.get_pixel(150, 361).0[0], grey.get_pixel(150, 380).0[0]);
        assert!(ink < 130 && paper > 230, "{ink} {paper}");
        assert!(show_clearer(b"text", 1, Look::default()).is_err());
    }

    #[test]
    fn which_sites() {
        let allowed = |url: &str| allowed(&address(url).unwrap()).is_ok();
        assert!(allowed("https://example.org/b") && allowed("https://www.geni.com/"));
        assert!(!allowed("https://a:b@example.org/") && !allowed("file:///etc/passwd"));
        assert!(within("scans.example.org", "example.org") && !within("badexample.org", "example.org"));
    }

    #[test]
    fn robots_rules() {
        let robots = Robots::read(
            "User-agent: Other\nDisallow: /\n\nUser-agent: *\nUser-agent: X\nDisallow: /a\nAllow: /a/b # yes\n\
             Disallow: /*.zip$\nCrawl-delay: 10",
        );
        let allows = |path: &str| robots.allows(&Url::parse(&format!("https://example.org{path}")).unwrap());
        assert!(allows("/") && allows("/a/b/c") && allows("/x.zip?1"));
        assert!(!allows("/a") && !allows("/a/c") && !allows("/x.zip"));
        assert_eq!(robots.pause, Duration::from_secs(10));
        assert_eq!(Robots::read("").pause, PAUSE);
        let page = Url::parse("https://example.org/x").unwrap();
        assert!(Robots::read("User-agent: *\nAllow: /\n\nUser-agent: ClaudeBot\nDisallow: /").allows(&page));
        assert!(Robots::read("User-agent: *\nAllow: /\n\nUser-agent: GPTBot\nDisallow: /").allows(&page));
        assert!(Robots::read("User-agent: ClaudeBot\nDisallow: /").allows(&page));
    }

    #[test]
    fn lists_of_scans() {
        let html = "<iframe src='/viewer/?manifest=/iiif/5/manifest&amp;lang=lt'></iframe>";
        let base = Url::parse("https://example.org/view/5").unwrap();
        assert!(convert::page(html, Some(&base)).contains("(https://example.org/iiif/5/manifest)"));

        let dir = tempfile::tempdir().unwrap();
        let scan = |list: &str, number| {
            let page =
                Page { url: base.to_string(), kind: String::new(), charset: None, body: dir.path().join("list") };
            fs::write(&page.body, list).unwrap();
            listed_scan(&page, number)
        };
        let old = r#"{"@context":"http://iiif.io/api/presentation/2/context.json","sequences":[{"canvases":[{},
            {"images":[{"resource":{"@id":"/2.jpg","service":{"@id":"https://example.org/iiif/a%2F2.jp2"}}}]}]}]}"#;
        assert_eq!(scan(old, 2), Ok(Some(("https://example.org/iiif/a%2F2.jp2/full/full/0/default.jpg".into(), 2))));
        assert!(scan(old, 1).is_err() && scan(old, 3).is_err() && scan(old, 0).is_err());
        let new = r#"{"@context":"http://iiif.io/api/presentation/3/context.json","items":[{"items":[{"items":[
            {"body":{"id":"/1.jpg"}}]}]}]}"#;
        assert_eq!(scan(new, 1), Ok(Some(("https://example.org/1.jpg".into(), 1))));
        assert_eq!(scan(r#"{"items":[1]}"#, 1), Ok(None));
        assert_eq!(scan("<html>", 1), Ok(None));
    }

    /// A white page with a black square at the top left, by the encoder of the same library
    pub fn djvu_book() -> Vec<u8> {
        let mut page = djvu_rs::Pixmap::white(600, 900);
        for (x, y) in (100..200).flat_map(|x| (100..200).map(move |y| (x, y))) {
            page.set_rgb(x, y, 0, 0, 0);
        }
        djvu_rs::djvu_encode::PageEncoder::from_pixmap(&page).encode().unwrap()
    }

    #[test]
    fn djvu_books() {
        let book = djvu_book();
        let [Shown::Text(about), Shown::Picture(page)] = &show_file(&book, 1, "").unwrap()[..] else { panic!() };
        assert!(about.contains("Page 1 of 1") && about.contains("600 × 900"), "{about}");
        let page = image::load_from_memory(page).unwrap().to_luma8();
        assert!(page.get_pixel(150, 150)[0] < 60 && page.get_pixel(400, 400)[0] > 200);
        assert!(show_file(&book, 2, "").unwrap_err().contains("only 1"));
        for end in (0..book.len()).step_by(book.len() / 20) {
            show_file(&book[..end], 1, "").ok(); // whatever is damaged, it answers
        }
    }

    /// 71 million pixels, as in registers scanned at 600 dpi
    #[test]
    fn large_djvu_pages() {
        let (width, height) = (7000, 10200);
        let mut ink = djvu_rs::Bitmap::new(width, height);
        for (x, y) in (1000..2000).flat_map(|x| (1000..2000).map(move |y| (x, y))) {
            ink.set_black(x, y);
        }
        let chunk = |name: &[u8], data: &[u8]| {
            let padding = &[0][..data.len() % 2];
            [name, &(data.len() as u32).to_be_bytes(), data, padding].concat()
        };
        let size = [(width as u16).to_be_bytes(), (height as u16).to_be_bytes()].concat();
        let about = [&size[..], &[24, 0, 88, 2, 22, 1]].concat(); // version, 600 dpi, gamma, not turned
        let ink = djvu_rs::jb2_encode::encode_jb2_dict(&ink);
        let page = [&b"DJVU"[..], &chunk(b"INFO", &about), &chunk(b"Sjbz", &ink)].concat();
        let (page, count) = djvu(&[&b"AT&T"[..], &chunk(b"FORM", &page)].concat(), 1).unwrap();
        assert_eq!((page.width().max(page.height()), count), (LARGEST_SIDE as u32, 1));
        let page = page.to_luma8();
        assert!(page.get_pixel(1200, 1200)[0] < 60 && page.get_pixel(4000, 4000)[0] > 200);
    }

    /// Pages with lines of text, or a picture that fills them
    pub fn pdf_book(pages: &[Result<&str, Vec<u8>>]) -> Vec<u8> {
        let mut objects: Vec<Vec<u8>> = vec![
            b"<</Type/Catalog/Pages 2 0 R>>".into(),
            vec![],
            b"<</Type/Font/Subtype/Type1/BaseFont/Helvetica/Encoding/WinAnsiEncoding>>".into(),
        ];
        let stream = |about: &str, data: &[u8]| {
            [format!("<<{about}/Length {}>>stream\n", data.len()).as_bytes(), data, b"\nendstream"].concat()
        };
        let mut kids = String::new();
        for page in pages {
            let at = objects.len() + 1;
            kids += &format!("{at} 0 R ");
            let content = match page {
                Ok(text) => {
                    let lines = text.lines().map(|line| format!("({line}) Tj 0 -14 Td\n"));
                    format!("BT /F 12 Tf 50 500 Td\n{}ET", lines.collect::<String>())
                }
                Err(_) => "600 0 0 300 0 0 cm /P Do".into(),
            };
            let height = if page.is_ok() { 600 } else { 300 };
            let resources = format!("<</Font<</F 3 0 R>>/XObject<</P {} 0 R>>>>", at + 2);
            objects.push(
                format!(
                    "<</Type/Page/Parent 2 0 R/MediaBox[0 0 600 {height}]/Contents {} 0 R/Resources{resources}>>",
                    at + 1
                )
                .into(),
            );
            objects.push(stream("", content.as_bytes()));
            let about =
                "/Subtype/Image/Width 2400/Height 1200/BitsPerComponent 8/ColorSpace/DeviceRGB/Filter/DCTDecode";
            objects.push(page.as_ref().err().map_or(b"null".to_vec(), |jpeg| stream(about, jpeg)));
        }
        objects[1] = format!("<</Type/Pages/Kids[{kids}]/Count {}>>", pages.len()).into();
        let (mut pdf, mut places) = (b"%PDF-1.4\n".to_vec(), String::new());
        for (number, object) in (1..).zip(&objects) {
            places += &format!("{:010} 00000 n \n", pdf.len());
            pdf.extend([format!("{number} 0 obj\n").as_bytes(), object, b"\nendobj\n"].concat());
        }
        let (start, count) = (pdf.len(), objects.len() + 1);
        let end = format!("trailer<</Root 1 0 R/Size {count}>>\nstartxref\n{start}\n%%EOF");
        pdf.extend(format!("xref\n0 {count}\n0000000000 65535 f \n{places}{end}").bytes());
        pdf
    }

    fn told(shown: Result<Vec<Shown>, String>) -> String {
        match &shown.unwrap()[..] {
            [Shown::Text(text)] => text.clone(),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn written_books() {
        let long = "Baptisms in the parish of Hull\n".repeat(700);
        let first = "Births in Hull, 1926\nEdith M\\344rsh, daughter of\nWilliam Marsh, weaver";
        let pdf = pdf_book(&[Ok(first), Ok("Burials in Hull, 1927\nWilliam Marsh"), Ok(&long), Err(jpeg(2400, 1200))]);
        let text = told(show_file(&pdf, 1, ""));
        assert!(text.contains("pages 1 to 3 of 4") && text.contains("part: 4"), "{}", &text[..200]);
        assert!(text.contains("## Page 1\n\nBirths in Hull, 1926\nEdith M") && text.contains("## Page 2\n\nBurials"));
        assert!(told(show_file(&pdf, 2, "")).contains("pages 2 to 3"));
        assert_eq!(show_file(&pdf, 4, "").unwrap().len(), 2, "a scan");
        assert!(show_file(&pdf, 5, "").is_err());
        let found = told(show_file(&pdf, 1, "marsh WILL"));
        assert!(found.starts_with("2 places in 4 pages. 1 of 4 pages are only pictures"), "{found}");
        assert!(found.contains("## Page 1") && found.contains("## Page 2\n\nBurials in Hull, 1927\nWilliam Marsh"));
        assert!(told(show_file(&pdf, 1, "Nobody")).contains("Nothing has"));
        // how it looks
        let [_, _, Shown::Picture(line)] =
            &zoom(&pdf, &Zoom { part: 1, area: [5.0, 15.0, 30.0, 20.0], times: 3.0, from: 1, look: Look::default() })
                .unwrap()[..]
        else {
            panic!()
        };
        assert!(image::load_from_memory(line).unwrap().to_luma8().pixels().any(|p| p[0] < 60));
        for end in (0..pdf.len()).step_by(pdf.len() / 20) {
            show_file(&pdf[..end], 1, "").ok(); // whatever is damaged, it answers
        }
    }

    #[test]
    fn finds_names() {
        let text = "Šimkus\nJonas Šim-\nkus\nnothing\nx\ny\nPetras\nŠimkus, 1873";
        let find = |words: &str| told(show_text(text, 1, words));
        assert_eq!(find("petr simkus"), "1 places in 1 parts.\n\n## Part 1\n\ny\nPetras\nŠimkus, 1873");
        assert!(find("simkus").starts_with("2 places") && find("simkus").contains("Jonas Šim-\n…\nPetras"));
        let long = "word ".repeat(20_000) + "Edith Marsh";
        let found = told(show_text(&long, 1, "edith"));
        assert!(found.contains("## Part 4") && found.len() < 800, "{found}");
    }

    /// Two pages in one file, the second in the other half of it
    #[test]
    fn tiff_files() {
        let page = |shade: u8| {
            let mut tiff = Cursor::new(Vec::new());
            let picture = DynamicImage::from(image::GrayImage::from_pixel(40, 30, image::Luma([shade])));
            picture.write_to(&mut tiff, image::ImageFormat::Tiff).unwrap();
            tiff.into_inner()
        };
        let number = |bytes: &[u8]| u32::from_le_bytes(bytes.try_into().unwrap()) as usize;
        let (mut both, second) = (page(10), page(200));
        let shift = both.len() as u32;
        let first = number(&both[4..8]);
        let count = usize::from(both[first]);
        let next = first + 2 + count * 12;
        // the second page, moved behind the first
        let mut moved = second.clone();
        let start = number(&second[4..8]);
        for entry in (0..usize::from(second[start])).map(|i| start + 2 + i * 12) {
            let size = [0, 1, 1, 2, 4, 8, 1, 1, 2, 4, 8, 4, 8][usize::from(second[entry + 2])];
            if size * number(&second[entry + 4..entry + 8]) > 4 || second[entry] == 0x11 && second[entry + 1] == 1 {
                let to = number(&second[entry + 8..entry + 12]) as u32 + shift;
                moved[entry + 8..entry + 12].copy_from_slice(&to.to_le_bytes());
            }
        }
        both[next..next + 4].copy_from_slice(&(shift + start as u32).to_le_bytes());
        both.extend(moved);
        for (part, shade) in [(1, 10), (2, 200)] {
            let [Shown::Text(about), Shown::Picture(jpeg)] = &show_file(&both, part, "").unwrap()[..] else { panic!() };
            assert!(about.contains(&format!("Page {part} of 2 in the TIFF")), "{about}");
            let seen = image::load_from_memory(jpeg).unwrap().to_luma8().get_pixel(20, 15)[0];
            assert!(seen.abs_diff(shade) < 4, "{seen}");
        }
        assert!(show_file(&both, 3, "").unwrap_err().contains("only 2"));
        both[next..next + 4].copy_from_slice(&(first as u32).to_le_bytes()); // in a circle
        assert!(show_file(&both, 2, "").unwrap_err().contains("only 1"));
        assert!(show_file(b"II*\0", 1, "").is_err());
    }

    #[test]
    fn pictures_and_scanned_books() {
        let pdf = pdf_book(&[Err(jpeg(2400, 1200)), Err(jpeg(2400, 1200))]);
        let [Shown::Text(about), Shown::Picture(whole)] = &show_file(&pdf, 2, "").unwrap()[..] else { panic!() };
        assert!(about.contains("2 of 2") && about.contains("2400 × 1200"), "{about}");
        assert_eq!(image::load_from_memory(whole).unwrap().width(), VIEW);
        assert!(show_file(b"%PDF-1.4 damaged", 1, "").is_err());
        assert!(show_file(b"AT&TFORM", 1, "").is_err());
        assert_eq!(image::load_from_memory(&page_of(&pdf, 2).unwrap()).unwrap().width(), 2400);
        assert!(show_file(&pdf, 3, "").unwrap_err().contains("only 2"));
        assert!(show_file(&pdf, 1, "Marsh").unwrap_err().contains("no text"));

        let slices = |area: [f32; 4], times: f32, from: usize| {
            let shown = zoom(&pdf, &Zoom { part: 1, area, times, from, look: Look::default() })?;
            let pictures = shown.iter().filter_map(|shown| match shown {
                Shown::Picture(jpeg) => image::load_from_memory(jpeg).ok().map(|p| (p.width(), p.height())),
                Shown::Text(_) => None,
            });
            Ok::<_, String>(pictures.collect::<Vec<_>>())
        };
        // the whole is shown 1568 wide, so a fifth of it is 314, and three times that
        assert_eq!(slices([0.0, 0.0, 20.0, 20.0], 1.0, 1).unwrap(), [(940, 470)]);
        let all = [0.0, 0.0, 100.0, 100.0];
        assert_eq!(slices(all, 3.0, 1).unwrap().len(), SLICES);
        assert_eq!(slices(all, 3.0, 13).unwrap().len(), 4, "4 columns and 4 rows");
        assert!(slices(all, 3.0, 17).is_err());
        assert!(slices([50.0, 0.0, 50.0, 100.0], 3.0, 1).is_err());
    }
}
