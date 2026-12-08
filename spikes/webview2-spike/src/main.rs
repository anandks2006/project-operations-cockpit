//! Limited feasibility spike: one isolated WebView2 profile.
//!
//! Usage: webview2-spike <profile-directory> [url]
//! Runs until killed; the harness measures msedgewebview2 memory meanwhile.

use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::window::{Window, WindowId};
use wry::{WebContext, WebView, WebViewBuilder};

struct Spike {
    profile_directory: String,
    url: String,
    window: Option<Window>,
    webview: Option<WebView>,
    _web_context: Option<WebContext>,
}

impl ApplicationHandler for Spike {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let window = event_loop
            .create_window(Window::default_attributes().with_visible(false))
            .expect("window");
        let mut web_context = WebContext::new(Some(std::path::PathBuf::from(&self.profile_directory)));
        let webview = WebViewBuilder::new_with_web_context(&mut web_context)
            .with_url(self.url.clone())
            .with_devtools(false)
            .build(&window)
            .expect("webview");
        eprintln!("profile: {}", self.profile_directory);
        eprintln!("url: {}", self.url);
        self.window = Some(window);
        self.webview = Some(webview);
        self._web_context = Some(web_context);
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        if matches!(event, WindowEvent::CloseRequested) {
            event_loop.exit();
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let profile_directory = std::env::args()
        .nth(1)
        .expect("profile directory is required");
    let url = std::env::args()
        .nth(2)
        .unwrap_or_else(|| "https://github.com".to_string());
    let event_loop = EventLoop::new()?;
    let mut spike = Spike {
        profile_directory,
        url,
        window: None,
        webview: None,
        _web_context: None,
    };
    event_loop.run_app(&mut spike)?;
    Ok(())
}
