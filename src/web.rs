//! Pages for the agent: only from the places that the user listed under Resources, slowly, and each only once.
//! What was fetched stays in the computer's local data until the user clears it.

use crate::browser;
use crate::project::Resource;
use crate::research::hash;
use crate::settings::local_dir;
use djvu_rs::{DjVuDocument, djvu_render::RenderOptions, djvu_render::render_pixmap};
use encoding_rs::Encoding;
use image::imageops::FilterType;
use image::{DynamicImage, ImageReader, Limits};
use regex::{Captures, Regex};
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
const LARGEST_SIDE: f32 = 8000.0;
/// How a DjVu file begins
const DJVU: &[u8] = b"AT&TFORM";
/// Characters of a text and pixels of a picture that Claude gets at once
const PART: usize = 30_000;
const VIEW: u32 = 1568;
/// Handwriting is read at least this much larger than the whole page is shown
const LEAST_ZOOM: f32 = 3.0;
/// How many slices of a picture are shown at once
const SLICES: usize = 6;

/// Sites whose terms forbid programs to fetch pages. The user can download from them and attach the file.
const BY_HAND: [&str; 5] = ["familysearch.org", "ancestry.com", "myheritage.com", "geni.com", "findagrave.com"];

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

/// What Claude is shown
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

pub fn by_hand(url: &str) -> bool {
    site_of(url).is_some_and(|site| BY_HAND.iter().any(|whole| within(&site, whole)))
}

/// May Claude open this address? Without a tree there is no list of resources, and every public site is open whose
/// terms and robots.txt do not forbid it.
fn allowed(resources: Option<&[Resource]>, url: &Url) -> Result<(), String> {
    if !matches!(url.scheme(), "http" | "https") || !url.username().is_empty() || url.password().is_some() {
        return Err("Only plain web addresses can be opened.".into());
    }
    let site = site(url).ok_or("This address has no site.")?;
    let covers = |r: &&Resource| {
        let own = r.url.as_deref().and_then(site_of);
        own.is_some_and(|own| within(&site, &own))
    };
    let login = match resources {
        None => false,
        Some(resources) => resources.iter().find(covers).map(|resource| resource.login).ok_or_else(|| {
            format!("{site} is not among the user's resources. If it is needed, propose it with suggest_resource.")
        })?,
    };
    if login || by_hand(url.as_str()) {
        return Err(format!(
            "{site} can only be used by the user, who signs in there or has agreed to its terms. Say exactly what to \
             look for, and ask the user to download it and attach the files or their folder."
        ));
    }
    Ok(())
}

/// Does a site need the user's account, without forbidding programs?
pub fn signs_in(resource: &Resource) -> bool {
    resource.login && resource.url.as_deref().is_some_and(|url| !by_hand(url))
}

/// Is this a page for the user's own browser? Then the site must not turn Claude away.
pub fn for_browser(tree: &Path, resources: &[Resource], url: &str) -> Result<bool, String> {
    let url = address(url)?;
    let open: Vec<Resource> = resources.iter().filter(|r| signs_in(r)).cloned().collect();
    let open: Vec<Resource> = open.into_iter().map(|r| Resource { login: false, ..r }).collect();
    if allowed(Some(resources), &url).is_ok() || allowed(Some(&open), &url).is_err() {
        return Ok(false);
    }
    public(&url)?;
    let dir = site_dir(tree, &url)?;
    fs::create_dir_all(&dir).map_err(|e| format!("Could not make {}: {e}", dir.display()))?;
    if !robots(&dir, &url).allows(&url) {
        return Err(format!("{url} asks programs not to open this page, so not in the user's browser either."));
    }
    Ok(true)
}

/// Trees can come from other people, and must not lead Claude into the user's own network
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

/// Files that the user gave to Claude to read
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
pub fn open(tree: &Path, resources: Option<&[Resource]>, url: &str, again: bool) -> Result<Page, String> {
    let first = address(url)?;
    allowed(resources, &first)?;
    if !again && let Some(page) = kept(tree, url) {
        return Ok(page);
    }
    let mut at = first.clone();
    for _ in 0..6 {
        allowed(resources, &at)?;
        public(&at)?;
        let dir = site_dir(tree, &at)?;
        fs::create_dir_all(&dir).map_err(|e| format!("Could not make {}: {e}", dir.display()))?;
        let robots = robots(&dir, &at);
        if !robots.allows(&at) {
            return Err(format!("{at} asks programs not to open this page. The user can look at it in a browser."));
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
        let mut answer = answer;
        if needs_scripts(&answer.kind, &decode(&answer.body, answer.charset.as_deref()))
            && let Some(browser) = browser::find()
        {
            let site = site(&at).unwrap_or_default();
            answer.body = browser::page(&browser, &at, &site)?.into_bytes();
            answer.charset = Some("utf-8".into());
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

/// So that a site is not asked faster than it likes, also by the next question to Claude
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
    /// Whether a rule allows, and its pattern. First those for every program, then those for Claude: a site that
    /// turns Claude away has to be respected, although Heartwood does the asking.
    rules: [Vec<(bool, String)>; 2],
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
        let mut robots = Robots { rules: Default::default(), pause: PAUSE };
        let (mut ours, mut naming) = ([false; 2], false);
        for line in text.lines() {
            let line = line.split('#').next().unwrap_or_default();
            let Some((key, value)) = line.split_once(':') else { continue };
            let (key, value) = (key.trim().to_lowercase(), value.trim());
            if key == "user-agent" {
                // several names can share the rules below them
                let name = value.to_lowercase();
                let named = [name == "*" || name == "heartwood", name.contains("claude") || name.contains("anthropic")];
                ours = [0, 1].map(|i| named[i] || naming && ours[i]);
                naming = true;
                continue;
            }
            naming = false;
            match key.as_str() {
                "allow" | "disallow" if !value.is_empty() => {
                    for (rules, _) in robots.rules.iter_mut().zip(ours).filter(|(_, ours)| *ours) {
                        rules.push((key == "allow", value.to_string()));
                    }
                }
                "crawl-delay" if ours.contains(&true) => {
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
        self.rules.iter().all(|rules| {
            let rules = rules.iter().filter(|(_, pattern)| fits(pattern));
            rules.max_by_key(|(allow, pattern)| (pattern.len(), *allow)).is_none_or(|(allow, _)| *allow)
        })
    }
}

// ---------- what Claude is shown ----------

const HTML: [&str; 2] = ["text/html", "application/xhtml+xml"];

/// Is a page nearly empty until its scripts have run?
fn needs_scripts(kind: &str, html: &str) -> bool {
    HTML.contains(&kind) && html.contains("<script") && readable(html, None).chars().count() < 200
}

/// Texts have parts and PDFs have pages, which count from 1
pub fn show(page: &Page, part: usize) -> Result<Vec<Shown>, String> {
    let bytes = fs::read(&page.body).map_err(|e| format!("Could not read the page: {e}"))?;
    match page.kind.as_str() {
        kind if HTML.contains(&kind) => {
            let html = decode(&bytes, page.charset.as_deref());
            let text = readable(&html, Url::parse(&page.url).ok().as_ref());
            if needs_scripts(kind, &html) {
                let empty = "This page shows its content only with scripts, and that did not work here. Only the user \
                             can use it, in a browser: tell them what to look for, and to attach what they find.";
                return Ok(vec![Shown::Text(format!("{text}\n\n{empty}"))]);
            }
            Ok(vec![part_of(&text, part)])
        }
        kind if kind.starts_with("text/") || kind == "application/json" => {
            Ok(vec![part_of(&decode(&bytes, page.charset.as_deref()), part)])
        }
        _ => show_file(&bytes, part),
    }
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

/// A file that the user attached, or that belongs to a source
pub fn show_document(path: &Path, part: usize) -> Result<Vec<Shown>, String> {
    let bytes = fs::read(path).map_err(|e| format!("Could not read the document: {e}"))?;
    let ending = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    match ending.as_str() {
        "html" | "htm" => Ok(vec![part_of(&readable(&decode(&bytes, None), None), part)]),
        text if TEXTS.contains(&text) => Ok(vec![part_of(&decode(&bytes, None), part)]),
        _ => show_file(&bytes, part),
    }
}

/// A picture or a book, whatever its name says
pub fn show_file(bytes: &[u8], part: usize) -> Result<Vec<Shown>, String> {
    let (mut about, mut picture) = decoded(bytes, part)?;
    if picture.width().max(picture.height()) > VIEW {
        picture = picture.resize(VIEW, VIEW, FilterType::Triangle);
        about += " It is shown smaller than it is.";
    }
    Ok(vec![Shown::Text(about + " Use `zoom` to read writing in it."), Shown::Picture(jpeg_of(&picture)?)])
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
}

/// Cuts an area into enlarged slices, in the order of reading. They overlap, so that every word is whole in one.
pub fn zoom(bytes: &[u8], zoom: &Zoom) -> Result<Vec<Shown>, String> {
    let (about, picture) = decoded(bytes, zoom.part)?;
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

/// A file with many pages: a PDF or a DjVu book
pub fn is_book(bytes: &[u8]) -> bool {
    bytes.starts_with(b"%PDF") || bytes.starts_with(DJVU)
}

/// One page of a book as a JPEG, to keep it without the others
pub fn page_of(bytes: &[u8], part: usize) -> Result<Vec<u8>, String> {
    if bytes.starts_with(DJVU) { jpeg_of(&decoded(bytes, part)?.1) } else { Ok(scan(bytes, part)?.0.to_vec()) }
}

/// The picture in a file, or on a page of a book, and what there is to say about it
fn decoded(bytes: &[u8], part: usize) -> Result<(String, DynamicImage), String> {
    let (page, picture) = if bytes.starts_with(DJVU) {
        // it reads what strangers made, and a mistake in it must not end the conversation
        let read = std::panic::catch_unwind(|| djvu(bytes, part.max(1)));
        let (picture, count) = read.unwrap_or_else(|_| Err("This DjVu book is damaged.".into()))?;
        (format!("Page {} of {count} in the DjVu book. ", part.max(1)), picture)
    } else if bytes.starts_with(b"%PDF") {
        let (scan, count) = scan(bytes, part)?;
        (format!("Picture {} of {count} in the PDF, usually one a page. ", part.max(1)), picture(scan)?)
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

/// A photograph in a PDF, and how many there are
fn scan(pdf: &[u8], part: usize) -> Result<(&[u8], usize), String> {
    let scans = scans(pdf);
    if scans.is_empty() {
        return Err("This PDF has no photographs in it that can be shown here. Ask the user to save the page that \
                    matters as a picture and attach that."
            .into());
    }
    let scan = scans.get(part.max(1) - 1).ok_or_else(|| format!("This PDF has only {} pictures.", scans.len()))?;
    Ok((scan, scans.len()))
}

/// The photographs in a PDF, in the order of the file: scanned books are one JPEG a page, stored as it is
fn scans(pdf: &[u8]) -> Vec<&[u8]> {
    static START: LazyLock<regex::bytes::Regex> =
        LazyLock::new(|| regex::bytes::Regex::new(r"(?-u)stream\r?\n(\xff\xd8\xff)").unwrap());
    static END: LazyLock<regex::bytes::Regex> = LazyLock::new(|| regex::bytes::Regex::new("endstream").unwrap());
    let starts = START.captures_iter(pdf).map(|found| found.get(1).unwrap().start());
    let scans = starts.filter_map(|start| Some(&pdf[start..END.find_at(pdf, start)?.start()]));
    scans.filter(|scan| scan.len() > 20_000).collect() // not a logo
}

fn picture(bytes: &[u8]) -> Result<DynamicImage, String> {
    let unreadable = "This is neither a page, a picture nor a PDF that can be shown. Ask the user to look at it, or to \
                      attach it as a picture.";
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

/// The text of a web page, with its links and pictures as in Markdown
fn readable(html: &str, base: Option<&Url>) -> String {
    macro_rules! pattern {
        ($name:ident, $pattern:literal) => {
            static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($pattern).unwrap());
        };
    }
    pattern!(
        HIDDEN,
        r"(?is)<!--.*?-->|<script\b.*?</script\s*>|<style\b.*?</style\s*>|<noscript\b.*?</noscript\s*>|<svg\b.*?</svg\s*>"
    );
    pattern!(LINK, r#"(?is)<a\b[^>]*?\bhref\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+))[^>]*>(.*?)</a\s*>"#);
    pattern!(PICTURE, r#"(?is)<img\b[^>]*?\bsrc\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+))[^>]*>"#);
    pattern!(FRAME, r#"(?is)<(?:iframe|embed)\b[^>]*?\bsrc\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+))[^>]*>"#);
    pattern!(CELL, r"(?i)</t[dh]\s*>");
    pattern!(
        BLOCK,
        r"(?i)</?(?:p|div|br|li|tr|table|ul|ol|h[1-6]|section|article|header|footer|title|option|dt|dd)\b[^>]*>"
    );
    pattern!(TAG, r"(?s)<[^>]*>");
    pattern!(SPACES, r"[ \t\u{a0}]+");
    pattern!(LINES, r"\s*\n\s*");
    let first = |found: &Captures| (1..=3).find_map(|i| found.get(i)).map(|m| entities(m.as_str())).unwrap_or_default();
    let full = |address: &str| {
        let url = base.and_then(|base| base.join(address.trim()).ok()).or_else(|| Url::parse(address.trim()).ok());
        url.filter(|url| matches!(url.scheme(), "http" | "https")).map(|url| url.to_string())
    };
    let text = html.replace(['\n', '\r'], " ");
    let text = HIDDEN.replace_all(&text, " ");
    let text = PICTURE.replace_all(&text, |found: &Captures| match full(&first(found)) {
        Some(url) => format!(" ![picture]({url}) "),
        None => String::new(),
    });
    let text = FRAME.replace_all(&text, |found: &Captures| match full(&first(found)) {
        Some(url) => {
            // the viewer of an archive is told where the list of its scans is
            let list = Url::parse(&url).ok().and_then(|viewer| {
                let list = viewer.query_pairs().find(|(key, _)| key == "manifest")?.1.into_owned();
                viewer.join(&list).ok()
            });
            match list {
                Some(list) => format!(" [scanned book, open it with `part` for each page]({list}) "),
                None => format!(" [shown inside the page]({url}) "),
            }
        }
        None => String::new(),
    });
    let text = LINK.replace_all(&text, |found: &Captures| {
        let label = TAG.replace_all(&found[4], " ").split_whitespace().collect::<Vec<_>>().join(" ");
        match full(&first(found)) {
            Some(url) if !label.is_empty() => format!("[{label}]({url})"),
            _ => label,
        }
    });
    let text = CELL.replace_all(&text, " | ");
    let text = BLOCK.replace_all(&text, "\n");
    let text = entities(&TAG.replace_all(&text, ""));
    LINES.replace_all(&SPACES.replace_all(&text, " "), "\n").trim().to_string()
}

/// "&amp;" -> "&"
fn entities(text: &str) -> String {
    static ENTITY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"&(#x?[0-9a-fA-F]{1,6}|[a-z]{2,6});").unwrap());
    let decoded = ENTITY.replace_all(text, |found: &Captures| {
        let code = |text: &str, radix| u32::from_str_radix(text, radix).ok().and_then(char::from_u32).map(String::from);
        let decoded = match &found[1] {
            "amp" => Some("&".into()),
            "lt" => Some("<".into()),
            "gt" => Some(">".into()),
            "quot" => Some("\"".into()),
            "apos" => Some("'".into()),
            "nbsp" => Some(" ".into()),
            "ndash" => Some("–".into()),
            "mdash" => Some("—".into()),
            number if number.starts_with("#x") => code(&number[2..], 16),
            number if number.starts_with('#') => code(&number[1..], 10),
            _ => None,
        };
        decoded.unwrap_or_else(|| found[0].to_string())
    });
    decoded.into_owned()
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

    pub fn resource(url: &str) -> Resource {
        Resource { id: "A".into(), title: "A".into(), url: Some(url.into()), ..Default::default() }
    }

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
    fn opens_only_what_is_listed() {
        let dir = tempfile::tempdir().unwrap();
        let html = "200 OK\r\nContent-Type: text/html; charset=windows-1257\r\n".to_string();
        let (site, asked) = website(vec![
            ("/robots.txt", "200 OK\r\n".into(), b"User-agent: *\nDisallow: /private\nCrawl-delay: 10".to_vec()),
            ("/", html.clone(), b"<p>\xd0ilal\xeb</p>".to_vec()),
            ("/old", "302 Found\r\nLocation: /#top\r\n".into(), vec![]),
            ("/large", "200 OK\r\nContent-Type: image/jpeg\r\n".into(), vec![0; LARGEST_FILE as usize + 1]),
            ("/away", "302 Found\r\nLocation: http://example.org/\r\n".into(), vec![]),
        ]);
        let resources = [resource(&site)];
        let open = |path: &str| open(dir.path(), Some(&resources), &format!("{site}{path}"), false);
        for _ in 0..2 {
            let page = open("/").unwrap();
            let [Shown::Text(text)] = &show(&page, 1).unwrap()[..] else { panic!() };
            assert_eq!(text, "Šilalė");
        }
        assert_eq!(*asked.lock().unwrap(), ["/robots.txt", "/"], "the second time from the cache");
        assert_eq!(fs::read(open("/old").unwrap().body).unwrap(), b"<p>\xd0ilal\xeb</p>");
        assert!(open("/away").unwrap_err().contains("not among"));
        assert!(open("/private/1").unwrap_err().contains("asks programs"));
        assert!(open("/none").unwrap_err().contains("404"));
        assert!(open("/large").unwrap_err().contains("larger than"));
        assert!(
            self::open(dir.path(), Some(&resources), "http://example.org/", false).unwrap_err().contains("not among")
        );

        clear(&local_dir(dir.path()).unwrap()).unwrap();
        assert!(kept(dir.path(), &site).is_none());
    }

    #[test]
    fn which_sites() {
        let allowed = |own: &str, url: &str| allowed(Some(&[resource(own)]), &address(url).unwrap()).is_ok();
        assert!(allowed("https://www.example.org/a", "https://example.org/b"));
        assert!(allowed("https://example.org", "https://scans.example.org/b"));
        assert!(!allowed("https://example.org", "https://badexample.org/"));
        assert!(!allowed("https://example.org", "https://example.org.evil.net/"));
        assert!(!allowed("https://example.org", "https://a:b@example.org/"));
        assert!(!allowed("https://example.org", "file:///etc/passwd"));
        assert!(!allowed("https://www.familysearch.org", "https://www.familysearch.org/ark"));
        let login = Resource { login: true, ..resource("https://example.org") };
        assert!(self::allowed(Some(&[login]), &address("https://example.org/").unwrap()).is_err());
        let anywhere = |url: &str| self::allowed(None, &address(url).unwrap()).is_ok();
        assert!(
            anywhere("https://example.org/") && !anywhere("https://www.geni.com/") && !anywhere("file:///etc/passwd")
        );
        let login = |url| Resource { login: true, ..resource(url) };
        assert!(signs_in(&login("https://example.org")) && !signs_in(&login("https://www.geni.com")));
        assert!(!signs_in(&resource("https://example.org")));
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
        assert!(!Robots::read("User-agent: *\nAllow: /\n\nUser-agent: ClaudeBot\nDisallow: /").allows(&page));
        assert!(Robots::read("User-agent: *\nAllow: /\n\nUser-agent: GPTBot\nDisallow: /").allows(&page));
    }

    #[test]
    fn pages_become_text() {
        let html = "<head><title>Births</title><style>p {}</style></head><script>var a = '<p>';</script>\n<table><tr>\
                    <td>Jonas&nbsp;P.</td><td><a class=x href='/s?a=1&amp;b=2'><b>Page</b> 3</a></td></tr></table>\
                    <img alt='' src=\"scan 1.jpg\"><a href='javascript:x()'>no</a> &#352;ilal&#x117; &unknown;";
        let base = Url::parse("https://example.org/book/").unwrap();
        assert_eq!(
            readable(html, Some(&base)),
            "Births\nJonas P. | [Page 3](https://example.org/s?a=1&b=2) |\n\
             ![picture](https://example.org/book/scan%201.jpg) no Šilalė &unknown;"
        );
    }

    #[test]
    fn lists_of_scans() {
        let html = "<iframe src='/viewer/?manifest=/iiif/5/manifest&amp;lang=lt'></iframe>";
        let base = Url::parse("https://example.org/view/5").unwrap();
        assert!(readable(html, Some(&base)).contains("(https://example.org/iiif/5/manifest)"));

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
        let [Shown::Text(about), Shown::Picture(page)] = &show_file(&book, 1).unwrap()[..] else { panic!() };
        assert!(about.contains("Page 1 of 1") && about.contains("600 × 900"), "{about}");
        let page = image::load_from_memory(page).unwrap().to_luma8();
        assert!(page.get_pixel(150, 150)[0] < 60 && page.get_pixel(400, 400)[0] > 200);
        assert!(show_file(&book, 2).unwrap_err().contains("only 1"));
        for end in (0..book.len()).step_by(book.len() / 20) {
            show_file(&book[..end], 1).ok(); // whatever is damaged, it answers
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

    #[test]
    fn pictures_and_scanned_books() {
        let scan = jpeg(2400, 1200);
        let mut pdf = b"%PDF-1.4\n1 0 obj <</Filter /DCTDecode>> stream\n".to_vec();
        for _ in 0..2 {
            pdf.extend(&scan);
            pdf.extend(b"\nendstream endobj 2 0 obj <<>> stream\r\n");
        }
        let [Shown::Text(about), Shown::Picture(whole)] = &show_file(&pdf, 2).unwrap()[..] else { panic!() };
        assert!(about.contains("2 of 2") && about.contains("2400 × 1200"), "{about}");
        assert_eq!(image::load_from_memory(whole).unwrap().width(), VIEW);
        assert!(show_file(b"%PDF-1.4 text only", 1).is_err());
        assert!(show_file(b"AT&TFORM", 1).is_err());
        assert!(page_of(&pdf, 2).unwrap().starts_with(&scan));
        assert!(show_file(&pdf, 3).is_err());

        let slices = |area: [f32; 4], times: f32, from: usize| {
            let shown = zoom(&pdf, &Zoom { part: 1, area, times, from })?;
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
