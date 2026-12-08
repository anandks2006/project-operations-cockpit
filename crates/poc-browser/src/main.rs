//! Native WebView2 helper window for one student GitHub profile.
//!
//! It is a separate native window managed by Rivet, not an embedded pane in
//! the local web UI. Each invocation uses one isolated WebView2 profile
//! directory. A device-wide lock file guarantees at most one active browser
//! window, and all WebView2 processes are released when the window closes.
//!
//! Rivet never reads cookies or profile contents; the operator signs in to
//! GitHub manually inside the window.

use fs2::FileExt;
use std::fs::{File, OpenOptions};
use std::path::PathBuf;
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::window::{Window, WindowId};
use wry::{WebContext, WebView, WebViewBuilder};

struct Args {
    profile: PathBuf,
    lock: PathBuf,
    url: String,
    title: String,
}

fn next_value(args: &mut impl Iterator<Item = String>, flag: &str) -> Result<String, String> {
    args.next()
        .ok_or_else(|| format!("{flag} requires a value"))
}

fn parse_args() -> Result<Args, String> {
    let mut profile = None;
    let mut lock = None;
    let mut url = "https://github.com".to_string();
    let mut title = "Rivet GitHub".to_string();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--profile" => profile = Some(PathBuf::from(next_value(&mut args, "--profile")?)),
            "--lock" => lock = Some(PathBuf::from(next_value(&mut args, "--lock")?)),
            "--url" => url = next_value(&mut args, "--url")?,
            "--title" => title = next_value(&mut args, "--title")?,
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    Ok(Args {
        profile: profile.ok_or("--profile is required")?,
        lock: lock.ok_or("--lock is required")?,
        url,
        title,
    })
}

/// This window is for GitHub only; it is not a general-purpose browser.
fn navigation_allowed(url: &str) -> bool {
    url == "https://github.com"
        || url.starts_with("https://github.com/")
        || url.starts_with("https://accounts.github.com/")
        || url.starts_with("https://gist.github.com/")
}

struct Browser {
    args: Args,
    _lock: File,
    window: Option<Window>,
    webview: Option<WebView>,
    web_context: Option<WebContext>,
}

impl ApplicationHandler for Browser {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let window = event_loop
            .create_window(
                Window::default_attributes()
                    .with_title(&self.args.title)
                    .with_inner_size(winit::dpi::LogicalSize::new(1200.0, 820.0)),
            )
            .expect("window");
        let mut web_context = WebContext::new(Some(self.args.profile.clone()));
        let webview = WebViewBuilder::new_with_web_context(&mut web_context)
            .with_url(&self.args.url)
            .with_navigation_handler(|url: String| navigation_allowed(&url))
            .build(&window)
            .expect("webview");
        self.window = Some(window);
        self.webview = Some(webview);
        self.web_context = Some(web_context);
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        if matches!(event, WindowEvent::CloseRequested) {
            // Dropping the webview on exit releases every WebView2 process.
            self.webview.take();
            event_loop.exit();
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = parse_args()?;
    if let Some(parent) = args.profile.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if let Some(parent) = args.lock.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let lock = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(&args.lock)?;
    if lock.try_lock_exclusive().is_err() {
        eprintln!("Another Rivet browser window is already active on this device.");
        std::process::exit(3);
    }

    let event_loop = EventLoop::new()?;
    let mut browser = Browser {
        args,
        _lock: lock,
        window: None,
        webview: None,
        web_context: None,
    };
    event_loop.run_app(&mut browser)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::navigation_allowed;

    #[test]
    fn navigation_is_limited_to_github() {
        assert!(navigation_allowed("https://github.com/login"));
        assert!(navigation_allowed("https://github.com"));
        assert!(navigation_allowed("https://gist.github.com/abc"));
        assert!(!navigation_allowed("https://example.com"));
        assert!(!navigation_allowed("http://github.com"));
    }
}
