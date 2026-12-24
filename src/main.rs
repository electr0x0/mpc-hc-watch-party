#![windows_subsystem = "windows"]

mod app;
mod download;
mod library;
mod movies;
mod net;
mod party;
mod player;
mod settings;
mod share;
mod system;
mod text;

use app::{App, Event};
use std::time::{Duration, Instant};
use tao::event::{Event as WindowEvents, StartCause, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::platform::windows::IconExtWindows;
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use wry::http::Response;
use wry::{DragDropEvent, NewWindowResponse, WebContext, WebViewBuilder, WebViewBuilderExtWindows};

const TICK: Duration = Duration::from_millis(250);
const PAGE: &str = "http://app.localhost/";

fn main() {
    let settings = settings::Settings::load(settings::data_folder().join("settings.txt"));
    // Two copies would overwrite each other's settings and history.
    let Some(_only) = system::only_copy() else { return };
    if let Err(error) = run(settings) {
        rfd::MessageDialog::new().set_title("Watch Party").set_level(rfd::MessageLevel::Error)
            .set_description(format!("Watch Party could not start. It needs Microsoft Edge WebView2, which is part of Windows 11 and can be installed from microsoft.com.\n\n{error}")).show();
    }
}

fn run(settings: settings::Settings) -> Result<(), Box<dyn std::error::Error>> {
    let events = EventLoopBuilder::<Event>::with_user_event().build();
    let window = tao::window::WindowBuilder::new().with_title("Watch Party").with_visible(false)
        .with_inner_size(tao::dpi::LogicalSize::new(1080, 700)).with_min_inner_size(app::MIN_SIZE)
        .with_always_on_top(settings.topmost).with_window_icon(tao::window::Icon::from_resource(1, None).ok()).build(&events)?;

    let mut context = WebContext::new(Some(settings::cache_folder().join("webview")));
    let (ipc, drag) = (events.create_proxy(), events.create_proxy());
    let webview = WebViewBuilder::new_with_web_context(&mut context)
        .with_custom_protocol("app".into(), |_, request| {
            let (kind, body): (_, &'static [u8]) = match request.uri().path() {
                "/" => ("text/html; charset=utf-8", include_bytes!("../ui/index.html")),
                "/style.css" => ("text/css; charset=utf-8", include_bytes!("../ui/style.css")),
                "/app.js" => ("text/javascript; charset=utf-8", include_bytes!("../ui/app.js")),
                _ => return Response::builder().status(404).body(Default::default()).unwrap(),
            };
            Response::builder().header("Content-Type", kind).body(body.into()).unwrap()
        })
        .with_url("app://localhost/")
        .with_navigation_handler(|url| url.starts_with(PAGE) || url.starts_with("app://localhost"))
        .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
        .with_download_started_handler(|_, _| false)
        .with_ipc_handler(move |request| {
            if request.uri().to_string().starts_with(PAGE) {
                let _ = ipc.send_event(Event::Ui(request.into_body()));
            }
        })
        .with_drag_drop_handler(move |event| {
            let _ = drag.send_event(match event {
                DragDropEvent::Enter { .. } => Event::DragOver(true),
                DragDropEvent::Drop { paths, .. } => Event::Dropped(paths),
                DragDropEvent::Leave => Event::DragOver(false),
                _ => return true,
            });
            true
        })
        .with_general_autofill_enabled(false)
        .with_hotkeys_zoom(false)
        .with_devtools(cfg!(debug_assertions))
        .with_browser_accelerator_keys(false)
        .with_scroll_bar_style(wry::ScrollBarStyle::FluentOverlay)
        .build(&window)?;

    let menu = Menu::new();
    let line = PredefinedMenuItem::separator();
    let item = |id: &str, text: &str| MenuItem::with_id(id, text, true, None);
    menu.append_items(&[&item("show", "Open Watch Party"), &item("play", "Play or pause"), &item("ready", "Ready or not ready"), &item("invite", "Copy invite"), &line, &item("quit", "Quit")])?;
    let _tray = TrayIconBuilder::new().with_tooltip("Watch Party").with_menu(Box::new(menu)).with_menu_on_left_click(false)
        .with_icon(tray_icon::Icon::from_resource(1, None)?).build()?;
    let (clicks, choices) = (events.create_proxy(), events.create_proxy());
    TrayIconEvent::set_event_handler(Some(move |event| {
        if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
            let _ = clicks.send_event(Event::Tray("show".into()));
        }
    }));
    MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |event: MenuEvent| { let _ = choices.send_event(Event::Tray(event.id.0)); })));

    let mut app = App::new(settings, window, webview, events.create_proxy())?;
    let mut next = Instant::now() + TICK;
    events.run(move |event, _, flow| {
        match event {
            WindowEvents::UserEvent(event) => app.handle(event),
            WindowEvents::NewEvents(StartCause::ResumeTimeReached { .. }) => {}
            WindowEvents::WindowEvent { event, .. } => match event {
                WindowEvent::CloseRequested => app.close(),
                WindowEvent::Resized(_) => app.resized(),
                WindowEvent::ThemeChanged(_) => app.apply_theme(),
                _ => return,
            },
            WindowEvents::LoopDestroyed => return app.save(),
            _ => return,
        }
        let now = Instant::now();
        if now >= next {
            app.tick();
            next = now + TICK;
        }
        app.show();
        *flow = if app.quitting { ControlFlow::Exit } else { ControlFlow::WaitUntil(next) };
    });
}
