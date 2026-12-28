//! Runs the browser that is already on the computer, without a window, for pages that build themselves with scripts. It
//! gets an empty profile, so it knows nothing of the user, and reaches only the site that was asked for.

use crate::claude::command;
use crate::web::AGENT;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use url::Url;

/// Its id in the Chrome Web Store
const EXTENSION: &str = "fcoeoabgfenejglbffodgkkbkcdhcgfn";

/// Some archives take half a minute for a page
const PATIENCE: Duration = Duration::from_secs(60);

/// Edge, which every Windows has, or another one of its family
pub fn find() -> Option<PathBuf> {
    let programs = ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"].into_iter().filter_map(std::env::var_os);
    let windows = programs.flat_map(|dir| {
        ["Microsoft/Edge/Application/msedge.exe", "Google/Chrome/Application/chrome.exe"]
            .map(|program| Path::new(&dir).join(program))
    });
    let mac = ["Google Chrome", "Microsoft Edge", "Chromium"]
        .map(|name| PathBuf::from(format!("/Applications/{name}.app/Contents/MacOS/{name}")));
    let path = std::env::var_os("PATH").unwrap_or_default();
    let names = ["google-chrome", "chromium", "chromium-browser", "microsoft-edge"];
    let linux = std::env::split_paths(&path).filter(|dir| dir.is_absolute()).flat_map(|dir| names.map(|n| dir.join(n)));
    let found = windows.chain(mac).chain(linux.collect::<Vec<_>>()).find(|path| path.is_file());
    found.filter(|_| !cfg!(test))
}

/// Is Claude in Chrome, Anthropic's extension, in one of the browsers?
pub fn has_extension() -> bool {
    let dir = |name: &str| std::env::var_os(name).map(PathBuf::from).unwrap_or_default();
    let (windows, home) = (dir("LOCALAPPDATA"), dir("HOME"));
    let mac = home.join("Library/Application Support");
    let browsers = [
        windows.join("Google/Chrome/User Data"),
        windows.join("Microsoft/Edge/User Data"),
        windows.join("BraveSoftware/Brave-Browser/User Data"),
        mac.join("Google/Chrome"),
        mac.join("Microsoft Edge"),
        home.join(".config/google-chrome"),
        home.join(".config/microsoft-edge"),
        home.join(".config/chromium"),
    ];
    let profiles = browsers.iter().filter_map(|dir| std::fs::read_dir(dir).ok()).flatten().flatten();
    profiles.map(|profile| profile.path().join("Extensions").join(EXTENSION)).any(|dir| dir.is_dir())
}

/// The page as it is after its scripts have run
pub fn page(browser: &Path, url: &Url, site: &str) -> Result<String, String> {
    static ONE: Mutex<()> = Mutex::new(()); // a profile can't be used twice at once
    let _one = ONE.lock();
    let profile = std::env::temp_dir().join(format!("heartwood-browser-{}", std::process::id()));
    let failed = |e: &dyn std::fmt::Display| format!("{url} needs a browser, which did not start: {e}");
    let mut child = command(browser)
        .args(["--headless=new", "--disable-gpu", "--no-first-run", "--disable-extensions", "--disable-sync"])
        .args(["--dump-dom", "--virtual-time-budget=10000"])
        .arg(format!("--user-agent={AGENT}"))
        .arg(format!("--host-resolver-rules=MAP * ~NOTFOUND , EXCLUDE {site} , EXCLUDE *.{site}"))
        .arg(format!("--user-data-dir={}", profile.display()))
        .arg(url.as_str())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| failed(&e))?;
    let mut stdout = child.stdout.take().expect("it was asked for");
    let html = std::thread::spawn(move || {
        let mut html = Vec::new();
        stdout.read_to_end(&mut html).ok();
        String::from_utf8_lossy(&html).into_owned()
    });
    let start = Instant::now();
    while start.elapsed() < PATIENCE && matches!(child.try_wait(), Ok(None)) {
        std::thread::sleep(Duration::from_millis(100));
    }
    let late = matches!(child.try_wait(), Ok(None));
    child.kill().ok();
    child.wait().ok();
    // what the browser started may hold on to the output, so a late one is not waited for
    let html = if late { String::new() } else { html.join().unwrap_or_default() };
    std::fs::remove_dir_all(&profile).ok();
    // it ends well and says nothing when a page can't be loaded
    if html.trim().is_empty() {
        return Err(format!("{url} did not load in {} seconds. Try again later.", PATIENCE.as_secs()));
    }
    Ok(html)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web::tests::website;

    /// `HEARTWOOD_BROWSER=/usr/bin/chromium cargo test real_browser -- --ignored`
    #[test]
    #[ignore = "needs a browser"]
    fn real_browser_runs_scripts() {
        let html = "<div id=a></div><script>fetch('/data').then(r => r.text()).then(t => a.textContent = t + ' ' + \
                    navigator.userAgent);fetch('http://example.org').catch(() => document.title = 'alone')</script>";
        let kind = "200 OK\r\nContent-Type: text/html\r\n".to_string();
        let (site, _) = website(vec![("/", kind.clone(), html.into()), ("/data", kind, b"Births 1873".to_vec())]);
        let browser = std::env::var("HEARTWOOD_BROWSER").expect("set HEARTWOOD_BROWSER to the program");
        let page = page(Path::new(&browser), &Url::parse(&site).unwrap(), "127.0.0.1").unwrap();
        assert!(page.contains(&format!("Births 1873 {AGENT}")) && page.contains("alone"), "{page}");
    }
}
